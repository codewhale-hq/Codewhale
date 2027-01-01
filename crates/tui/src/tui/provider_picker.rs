//! `/provider` picker modal — pick a provider (DeepSeek / NVIDIA NIM /
//! hosted providers / self-hosted providers) and, if it lacks credentials, type the API key
//! inline before completing the switch (#52).
//!
//! The picker is intentionally a single modal with guided stages (#3875):
//!
//! 1. **List** — pick a provider; each row carries
//!    one short state such as "key saved" or "add a key". Enter on a
//!    connected provider opens its models. Ctrl+U uses the current model
//!    ([`ViewEvent::ProviderPickerApplied`]). Enter on an unconfigured one
//!    transitions the same modal into the key-entry state.
//! 2. **Key entry** — masked input box with a link to the provider's page; F1
//!    adds the env-var name and docs link. Enter submits
//!    [`ViewEvent::ProviderPickerApiKeySubmitted`] for live validation, which
//!    this stage shows and Esc cancels. Failed verification stays on this
//!    stage with the provider error and never persists the rejected secret.
//! 3. **Model pick** — after a key validates, choose a default model from
//!    the provider catalog (provider default pre-selected). Enter emits
//!    [`ViewEvent::ProviderPickerSetupConfirmed`], which the UI handler
//!    persists (comment-preserving) before switching.
//! 4. **Custom form** — a named OpenAI-compatible endpoint form. Enter submits
//!    [`ViewEvent::ProviderPickerCustomProviderSubmitted`], which persists a
//!    `[providers.<name>]` table without storing raw secrets.
//!
//! Pressing Esc backs out one stage at a time; from the list it closes the
//! modal without changes.

mod list_actions;
mod model_search;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::{
    buffer::Buffer,
    layout::{Constraint, Direction, Layout, Position, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Paragraph, Widget, Wrap},
};

use crate::tui::views::{
    ActionHint, ModalKind, ModalView, SurfaceFrame, ViewAction, ViewEvent,
    active_modal_accent_color, centered_modal_area, render_modal_footer, render_modal_surface,
    render_rounded_card,
};
use codewhale_config::ProviderKind;
use codewhale_config::catalog::CatalogOffering;
use codewhale_config::descriptors::{
    ProviderDescriptor, active_provider_descriptors, provider_descriptor,
};
use codewhale_config::provider::{CredentialAcquisition, WireFormat};
use codewhale_config::route::{PricingSku, RequestProtocol};
use codewhale_engine::core::ops::ProviderRuntimeStatus;
use codewhale_engine::model_profile::{
    SupportState, resolved_capability_profile, resolved_capability_profile_for_route,
};
use codewhale_engine::provider_lake::{
    catalog_model_count_for_provider, catalog_offering_for_model,
    configured_catalog_offering_for_route,
};
use codewhale_engine::provider_readiness::{
    CredentialState, ProviderReadinessSnapshot, ProviderRouteIdentity, ResolvedProviderReadiness,
    credential_state_for_provider, route_identity_for_model,
};
use codewhale_engine::reasoning_preference::ReasoningEffort;
use codewhale_localization::{Locale, MessageId, tr};
use codewhale_palette as palette;
use codewhale_runtime::config::{
    Config, ProviderIdentity, base_url_uses_local_host, provider_is_configured,
};
use codewhale_tui_kit::list_nav::{self, Motion};
use codewhale_tui_kit::menu_style;
use serde_json::Value;
use std::borrow::Cow;
use std::cell::RefCell;

mod browser_sign_in;
mod connection_check;
mod details;
mod key_entry;
mod list_row;
mod list_view;
mod setup_screens;
mod shelf;

use codewhale_config::descriptors::defaults::{
    DS4_BASE_URL, DS4_DEFAULT_MODEL, LM_STUDIO_BASE_URL,
};

mod scope;
use scope::ActiveProvider;

const DS4_PROVIDER_ID: &str = "ds4";
const LM_STUDIO_PROVIDER_ID: &str = "lm_studio";
/// Rows a PageUp/PageDown travels in the provider lists. Both views are
/// short modal surfaces; a page is a readable jump, not a screenful measured
/// at paint time — the same rule as `fleet_detail`'s page constant.
const PROVIDER_PAGE: usize = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    List,
    /// Choose an API key or a provider-specific account route.
    SubscriptionAuthChoice,
    /// Official ChatGPT plan sign-in/account management; imported CLI
    /// credentials cannot grant plan permission to this route.
    ChatgptAuthChoice,
    ChatgptSignOutConfirm,
    KeySourceChoice,
    BrowserSignIn,
    KeyEntry,
    /// Explicit disabled/read-only/managed external-credential policy choice.
    ExternalConsentChoice,
    /// Full owner/path/side-effect disclosure before a read grant is saved.
    ExternalConsentConfirm,
    /// Explicit confirmation before revoking external access; revocation
    /// clears only Codewhale-owned consent state (#5772).
    ExternalConsentRevokeConfirm,
    /// Default model pick after a key has been live-validated (#3875).
    ModelPick,
    /// Kimi Code membership plan selection for the exact `api.kimi.com` route.
    PlanTier,
    /// StepFun pay-as-you-go vs Step Plan endpoint choice, asked before key
    /// entry so the selected route is the one that gets live-validated (#4526).
    StepfunBillingRoute,
    CustomForm,
}

const SUGGESTED_PROVIDERS: &[&str] = &[
    "anthropic",
    "openai",
    "openai-codex",
    "google",
    "deepseek",
    "openrouter",
    "ollama",
    "lmstudio",
];

pub(crate) fn suggested_provider_rank(provider_id: &str) -> Option<usize> {
    let lower = provider_id.to_ascii_lowercase();
    let normalized = match lower.as_str() {
        "gemini" => "google",
        "lm_studio" | "lm-studio" => "lmstudio",
        _ => lower.as_str(),
    };
    SUGGESTED_PROVIDERS
        .iter()
        .position(|candidate| candidate.eq_ignore_ascii_case(normalized))
}

pub(crate) fn model_connection_name(provider: ProviderKind, id: &str) -> Option<&'static str> {
    match (provider, id) {
        (ProviderKind::Openai, "openai") => Some("OpenAI API"),
        (ProviderKind::OpenaiCodex, "openai-codex") => Some("ChatGPT"),
        (ProviderKind::Google, "google" | "gemini") => Some("Gemini API"),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ExternalConsentChoice {
    Disabled,
    ReadOnly,
    ManagedUnavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SubscriptionAuthChoice {
    ApiKey,
    Account,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KimiCodePlanTier {
    Safe262k,
    OneMillion,
}

/// StepFun's two billing tracks. They are separate endpoints, not separate
/// keys, so the setup wizard has to pick one before a key can be validated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StepfunBillingRoute {
    PayAsYouGo,
    StepPlan,
}

impl StepfunBillingRoute {
    fn base_url(self) -> &'static str {
        match self {
            Self::PayAsYouGo => codewhale_config::descriptors::defaults::DEFAULT_STEPFUN_BASE_URL,
            Self::StepPlan => {
                codewhale_config::descriptors::defaults::DEFAULT_STEPFUN_PLAN_BASE_URL
            }
        }
    }
}

/// Whether the StepFun billing-route choice applies to `base_url`.
///
/// Only the two endpoints Codewhale can classify are offered. A hand-edited
/// endpoint (regional proxy, gateway, anything unrecognized) is a deliberate
/// user choice, so the stage is skipped rather than silently rewriting it.
fn stepfun_route_is_selectable(provider: ProviderKind, base_url: &str) -> bool {
    provider == ProviderKind::Stepfun
        && matches!(
            codewhale_engine::pricing::billing_surface_for_route(provider, Some(base_url)),
            Some(codewhale_engine::pricing::STEPFUN_PAYG_BILLING_SURFACE)
                | Some(codewhale_engine::pricing::STEPFUN_PLAN_BILLING_SURFACE)
        )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CustomProviderField {
    Name,
    BaseUrl,
    Model,
    ApiKeyEnv,
}

/// Which subset of `rows` the list stage shows (#3830). `Configured` is the
/// normal `/provider` default; first-run onboarding opens `Catalog` so a user
/// can pick a hosted API or a local runtime immediately. `A` still exposes the
/// full catalog and `L` filters to local routes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ProviderListView {
    Configured,
    Catalog,
    Local,
}

pub struct ProviderPickerView {
    route_config: Config,
    rows: Vec<ProviderDashboardRow>,
    selected_idx: usize,
    stage: Stage,
    list_usage: list_actions::ListUsage,
    view: ProviderListView,
    setup_mode: bool,
    /// First-run/recovery keeps the canonical provider engine but removes
    /// the advanced management hotkeys from the decision surface. They remain
    /// available from `/provider` after onboarding.
    onboarding_mode: bool,
    show_all_providers: bool,
    toggle_row_selected: bool,
    query: String,
    /// Explicit search keeps provider names from invoking legacy letter actions.
    search_mode: bool,
    search_origin: Option<(String, bool)>,
    api_key_input: String,
    key_check: Option<key_entry::RunningKeyCheck>,
    connection_check: Option<key_entry::RunningKeyCheck>,
    key_page_opened: Option<bool>,
    setup_screen: setup_screens::SetupScreen,
    key_page_hitbox: RefCell<Option<Rect>>,
    model_pick_connection_checked: bool,
    suggested_model: Option<String>,
    /// An error surfaced after a failed key verification, shown inline
    /// in the key-entry stage. Cleared when the user edits the input.
    key_entry_error: Option<String>,
    locale: Locale,
    subscription_auth_choice: SubscriptionAuthChoice,
    chatgpt_choice: usize,
    chatgpt_sign_out_selected: bool,
    key_source: browser_sign_in::KeySource,
    browser_sign_in: Option<browser_sign_in::BrowserSignIn>,
    key_env_var: Option<String>,
    key_from_browser: bool,
    key_has_narrower_scope: bool,
    external_consent_choice: ExternalConsentChoice,
    /// Where Esc returns from the revoke confirmation. Revocation is reachable
    /// both from the list (`x`) and from the policy choice, and "back" has to
    /// mean the step the user actually came from.
    external_revoke_return: Stage,
    /// Validated key held only in memory until the confirm stage persists it.
    pending_api_key: Option<String>,
    /// Catalog models offered during the model-pick stage.
    model_options: Vec<String>,
    model_search: model_search::ModelSearch,
    model_selected_idx: usize,
    /// Model chosen on the model-pick stage (and shown on confirm).
    selected_model: Option<String>,
    selected_context_window: Option<u32>,
    kimi_code_plan_tier: KimiCodePlanTier,
    stepfun_billing_route: StepfunBillingRoute,
    /// Endpoint chosen in the setup wizard, carried unpersisted through key
    /// validation and only written on confirm (#4526).
    pending_base_url: Option<String>,
    custom_provider_field: CustomProviderField,
    custom_provider_id: String,
    custom_provider_base_url: String,
    custom_provider_model: String,
    custom_provider_api_key_env: String,
    /// Bundled descriptor the custom form was prefilled from, so the form can
    /// show that host's credential console, docs and guidance (#6616). `None`
    /// for a hand-entered host and the other prefilled local routes.
    custom_provider_descriptor: Option<ProviderDescriptor>,
    /// Pointer geometry for the two-pane picker (Slice D): provider-strip
    /// rows on the left, model rows on the right/under, recorded during
    /// render like the consent hitboxes below.
    list_row_hitboxes: RefCell<Vec<(Rect, usize)>>,
    toggle_row_hitbox: RefCell<Option<Rect>>,
    model_row_hitboxes: RefCell<Vec<(Rect, usize)>>,
    consent_row_hitboxes: RefCell<Vec<(Rect, usize)>>,
    choice_row_hitboxes: RefCell<Vec<(Rect, char)>>,
    list_screen: list_view::ListScreen,
    hovered_choice: Option<char>,
    last_choice_mouse_selected: Option<(Stage, char)>,
    /// Pointer hover positions. Advisory only — hover never moves the
    /// keyboard selection; it renders with the shared
    /// [`codewhale_tui_kit::menu_style::hovered_row_style`] primitive.
    hovered_list_idx: Option<usize>,
    hovered_model_idx: Option<usize>,
    hovered_consent_idx: Option<usize>,
    /// Last clicked row per pane for single-click-select /
    /// double-click-activate rhythm (mirrors the model picker).
    last_list_mouse_selected: Option<usize>,
    last_model_mouse_selected: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderDashboardRow {
    pub provider: ProviderKind,
    pub(crate) identity: Option<ProviderIdentity>,
    pub provider_id: String,
    pub display_name: String,
    pub kind: String,
    pub base_url: String,
    pub auth_status: ProviderAuthStatus,
    pub catalog_status: ProviderCatalogStatus,
    pub supported_protocols: Vec<String>,
    pub available_model_count: usize,
    pub default_route: ProviderDefaultRoute,
    pub request_concurrency: ProviderRequestConcurrencySummary,
    pub reasoning: ProviderReasoningSummary,
    pub capabilities: ProviderCapabilityBadges,
    pub model_origin: ProviderModelOrigin,
    pub(crate) readiness: ResolvedProviderReadiness,
    billing_presentation: codewhale_engine::route_billing::BillingPresentation,
    pub maturity: ProviderMaturity,
    pub messages: Vec<String>,
    external_credential_status: Option<codewhale_config::ExternalCredentialConsentStatus>,
    pub is_active: bool,
    has_key: bool,
    /// Human-readable name of the place this row's credential resolved from,
    /// or "not found". Ported from pi-mono's `AuthResult.source`; a label
    /// only, never secret material.
    pub(crate) credential_source: String,
    key_place: list_view::KeyPlace,
    credential_state: CredentialState,
    route_identity: Option<ProviderRouteIdentity>,
    route_ok: bool,
    /// Whether this provider should appear in the default `/provider`
    /// manager view (#3830) without the user explicitly browsing the full
    /// catalog: the active provider, one with working credentials/OAuth, a
    /// custom provider entry, or any provider with a non-default
    /// `[providers.<name>]` table entry. A self-hosted provider type
    /// (Ollama/Sglang/Vllm) does *not* auto-qualify just because its auth is
    /// optional — that would clutter the default view with every untouched
    /// local-provider slot.
    pub is_configured: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderAuthStatus {
    Configured,
    Missing,
    NoAuth,
    Optional,
    OAuthReady,
    OAuthConsented,
    OAuthMissing,
    ImportedTokenUnavailable,
    Local,
    Legacy,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProviderCatalogStatus {
    Bundled,
    DefaultOnly,
    Legacy,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderDefaultRoute {
    pub logical_model: String,
    pub wire_model: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProviderRequestConcurrencySummary {
    pub limit: Option<usize>,
    pub active: Option<usize>,
}

/// How battle-tested a provider integration is, independent of whether the
/// user has credentials configured (which `ProviderReadiness` already tracks).
/// Kept intentionally minimal — the only two honest states today are an
/// experimental integration and a supported one (#2984).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderMaturity {
    Experimental,
    Supported,
}

impl ProviderMaturity {
    /// Maturity is seeded from a small table keyed by provider. Only the
    /// OpenAI Codex bridge is experimental today; everything else is supported.
    fn for_provider(provider: ProviderKind) -> Self {
        match provider {
            ProviderKind::OpenaiCodex => Self::Experimental,
            _ => Self::Supported,
        }
    }

    /// Compact tag for the picker hint. Returns `None` when the integration is
    /// supported so the common case stays noise-free (#2984).
    fn tag(self) -> Option<&'static str> {
        match self {
            Self::Experimental => Some("experimental"),
            Self::Supported => None,
        }
    }
}

/// Where the row's current model came from, so the dashboard can distinguish a
/// provider default from a saved override or a custom pass-through id (#3083).
/// Live-catalog/static origins are not yet distinguishable here; they arrive
/// with the #3385 live-fetch layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderModelOrigin {
    Default,
    Saved,
    Custom,
}

impl ProviderModelOrigin {
    fn for_provider(provider: ProviderKind, has_saved_model: bool) -> Self {
        if has_saved_model {
            Self::Saved
        } else if provider == ProviderKind::Custom {
            Self::Custom
        } else {
            Self::Default
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Saved => "saved",
            Self::Custom => "custom",
        }
    }
}

/// Capability + metadata badges projected from the resolved capability profile
/// (#3083). Tri-state so "unknown" stays distinct from "unsupported"; metadata
/// is `None` when not resolvable. Reasoning is tracked separately in
/// [`ProviderReasoningSummary`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderCapabilityBadges {
    pub context_window: Option<u32>,
    /// Source receipt for the route-effective context-window badge.
    pub context_window_source: Option<String>,
    pub max_output: Option<u32>,
    pub tools: SupportState,
    pub structured: SupportState,
    pub streaming: SupportState,
    pub cache: SupportState,
    pub vision: SupportState,
}

impl ProviderCapabilityBadges {
    fn for_route(provider: ProviderKind, wire_model: &str) -> Self {
        let cap = catalog_offering_for_model(provider, wire_model).map_or_else(
            || resolved_capability_profile(provider, wire_model),
            |offering| {
                let route_offering = offering.to_offering();
                resolved_capability_profile_for_route(
                    provider,
                    wire_model,
                    route_offering.capabilities,
                    route_offering.limits,
                )
            },
        );
        Self {
            context_window: cap.context_window,
            context_window_source: None,
            max_output: cap.max_output,
            tools: cap.native_tool_calls,
            structured: cap.structured_output,
            streaming: cap.streaming,
            cache: cap.prompt_caching,
            vision: cap.image_input,
        }
    }

    fn unknown() -> Self {
        Self {
            context_window: None,
            context_window_source: None,
            max_output: None,
            tools: SupportState::Unknown,
            structured: SupportState::Unknown,
            streaming: SupportState::Unknown,
            cache: SupportState::Unknown,
            vision: SupportState::Unknown,
        }
    }

    fn label(&self) -> String {
        let sep = if crate::tui::color_compat::ascii_safe_enabled() {
            " - "
        } else {
            " · "
        };
        let mut parts = Vec::new();
        if self.context_window.is_some() || self.context_window_source.is_some() {
            let ctx = humanize_token_count(self.context_window);
            match self.context_window_source.as_deref() {
                Some(source) if !source.is_empty() && source != "catalog" => {
                    parts.push(format!("{ctx} ctx ({source})"));
                }
                _ => parts.push(format!("{ctx} ctx")),
            }
        }
        if self.max_output.is_some() {
            parts.push(format!("{} out", humanize_token_count(self.max_output)));
        }
        for (state, name) in [
            (self.tools, "tools"),
            (self.structured, "json"),
            (self.streaming, "stream"),
            (self.cache, "cache"),
            (self.vision, "vision"),
        ] {
            if state == SupportState::Supported {
                parts.push(name.to_string());
            }
        }
        if parts.is_empty() {
            "capabilities unknown".to_string()
        } else {
            parts.join(sep)
        }
    }
}

fn humanize_token_count(value: Option<u32>) -> String {
    match value {
        None => "?".to_string(),
        Some(v) if v >= 1_000_000 && v % 1_000_000 == 0 => format!("{}M", v / 1_000_000),
        Some(v) if v >= 1_000_000 => format!("{:.1}M", f64::from(v) / 1_000_000.0),
        Some(v) if v >= 1_000 => format!("{}K", v / 1_000),
        Some(v) => v.to_string(),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderReasoningSummary {
    pub support: ProviderReasoningSupport,
    pub controls: Vec<String>,
    pub stream_visibility: ProviderReasoningStreamVisibility,
    pub selected_control: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderReasoningSupport {
    Supported,
    Unsupported,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderReasoningStreamVisibility {
    StructuredThinking,
    InlineTags,
    SummaryOnly,
    NotExposed,
    Unknown,
}

impl ProviderDashboardRow {
    #[cfg(test)]
    fn from_config(provider: ProviderKind, active: ProviderKind, config: &Config) -> Self {
        Self::from_config_with_runtime_status(provider, active, config, None)
    }

    fn from_config_with_runtime_status(
        provider: ProviderKind,
        active: ProviderKind,
        config: &Config,
        runtime_status: Option<&ProviderRuntimeStatus>,
    ) -> Self {
        Self::from_config_with_provider_id(
            provider,
            active,
            config,
            None,
            config.provider.as_deref(),
            runtime_status,
        )
    }

    fn from_custom_config_with_runtime_status(
        provider_id: &str,
        active: ProviderKind,
        config: &Config,
        runtime_status: Option<&ProviderRuntimeStatus>,
    ) -> Self {
        Self::from_config_with_provider_id(
            ProviderKind::Custom,
            active,
            config,
            Some(provider_id),
            config.provider.as_deref(),
            runtime_status,
        )
    }

    fn from_config_with_provider_id(
        provider: ProviderKind,
        _active: ProviderKind,
        config: &Config,
        provider_id_override: Option<&str>,
        _active_provider_id: Option<&str>,
        runtime_status: Option<&ProviderRuntimeStatus>,
    ) -> Self {
        let presentation = (provider != ProviderKind::Custom)
            .then(|| {
                codewhale_config::descriptors::compatibility_for_id(
                    provider_id_override.unwrap_or(provider.as_str()),
                )
            })
            .flatten();
        let provider_id = provider_id_override
            .unwrap_or(provider.as_str())
            .to_string();
        let active = config.active_provider_identity().ok();
        let admitted = active
            .as_ref()
            .filter(|identity| {
                provider_id_override.is_none()
                    && identity.key.as_str() == provider_id
                    && identity.provider == provider
            })
            .cloned()
            .map(Ok)
            .unwrap_or_else(|| config.resolve_provider_pin_identity(&provider_id))
            .and_then(|identity| {
                (identity.provider == provider)
                    .then_some(identity)
                    .ok_or_else(|| {
                        "configured provider identity conflicts with this catalog row".to_string()
                    })
            });
        let identity = match admitted {
            Ok(identity) => identity,
            Err(error) => {
                // Broken/manual entries stay visible. These facts cannot grant a
                // credential lookup, health reuse, or activation capability.
                let configured = config.providers.as_ref().and_then(|providers| {
                    if provider == ProviderKind::Custom {
                        providers.custom_provider_config(&provider_id)
                    } else {
                        presentation.and_then(
                            |row| codewhale_config::provider_config_table!(@read providers, row.id),
                        )
                    }
                });
                let is_active = config.provider.as_deref() == Some(provider_id.as_str());
                return Self {
                    provider,
                    identity: None,
                    provider_id: provider_id.clone(),
                    // The blank `Custom` catalog slot is not a configured route,
                    // so admission fails by design; it keeps its catalog label.
                    display_name: presentation
                        .or_else(|| {
                            (provider == ProviderKind::Custom && configured.is_none())
                                .then(|| {
                                    codewhale_config::descriptors::compatibility_for_id(
                                        &provider_id,
                                    )
                                })
                                .flatten()
                        })
                        .map(|row| row.display_label())
                        .unwrap_or_else(|| format!("{provider_id} (custom)")),
                    kind: configured
                        .and_then(|entry| entry.kind.clone())
                        .unwrap_or_else(|| "unavailable".into()),
                    base_url: configured
                        .and_then(|entry| entry.base_url.clone())
                        .or_else(|| presentation.map(|row| row.base_url.to_string()))
                        .unwrap_or_default(),
                    auth_status: ProviderAuthStatus::Legacy,
                    catalog_status: ProviderCatalogStatus::Legacy,
                    supported_protocols: Vec::new(),
                    available_model_count: 0,
                    default_route: ProviderDefaultRoute {
                        logical_model: configured
                            .and_then(|entry| entry.model.clone())
                            .or_else(|| presentation.map(|row| row.default_model.to_string()))
                            .unwrap_or_default(),
                        wire_model: "unresolved".into(),
                    },
                    request_concurrency: ProviderRequestConcurrencySummary {
                        limit: None,
                        active: None,
                    },
                    reasoning: ProviderReasoningSummary {
                        support: ProviderReasoningSupport::Unknown,
                        controls: Vec::new(),
                        stream_visibility: ProviderReasoningStreamVisibility::Unknown,
                        selected_control: None,
                    },
                    capabilities: ProviderCapabilityBadges::unknown(),
                    model_origin: ProviderModelOrigin::for_provider(
                        provider,
                        configured.is_some_and(|entry| entry.model.is_some()),
                    ),
                    readiness: ResolvedProviderReadiness::Legacy,
                    billing_presentation:
                        codewhale_engine::route_billing::BillingPresentation::Unknown,
                    maturity: ProviderMaturity::for_provider(provider),
                    messages: if provider == ProviderKind::Custom
                        && !is_active
                        && configured.is_none()
                        && provider_descriptor(&provider_id).is_none()
                    {
                        Vec::new()
                    } else {
                        vec![format!("provider admission failed: {error}")]
                    },
                    external_credential_status: None,
                    is_active,
                    has_key: false,
                    credential_source: "not checked (unadmitted route)".into(),
                    key_place: list_view::KeyPlace::Unknown,
                    credential_state: CredentialState::Legacy,
                    route_identity: None,
                    route_ok: false,
                    is_configured: is_active || configured.is_some(),
                };
            }
        };
        let is_active = active.as_ref() == Some(&identity);
        let display_name = model_connection_name(provider, &provider_id)
            .map(str::to_string)
            .or_else(|| identity.compatibility().map(|row| row.display_label()))
            .unwrap_or_else(|| format!("{provider_id} (custom)"));
        // Capture product presentation without activating an inactive row.
        let billing_presentation = codewhale_engine::route_billing::for_route(config, &identity);
        let configured = config.provider_config_for(&identity);
        let configured_base_url = configured
            .and_then(|entry| entry.base_url.as_deref())
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        let uses_kimi_imported_token = provider == ProviderKind::Moonshot
            && configured
                .is_some_and(codewhale_runtime::config::provider_config_uses_kimi_imported_token);
        let configured_base_url = configured_base_url.or_else(|| {
            uses_kimi_imported_token.then(|| {
                codewhale_config::descriptors::defaults::DEFAULT_KIMI_CODE_BASE_URL.to_string()
            })
        });
        let explicitly_configured_model = configured
            .and_then(|entry| entry.model.as_deref())
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        let has_configured_model = explicitly_configured_model.is_some();
        let configured_model = explicitly_configured_model.or_else(|| {
            uses_kimi_imported_token.then(|| {
                codewhale_config::descriptors::defaults::DEFAULT_KIMI_CODE_MODEL.to_string()
            })
        });
        let model_origin = ProviderModelOrigin::for_provider(provider, has_configured_model);
        // One sourced resolution per row: the picker must be able to say WHERE
        // it looked, not just that it found nothing (pi-mono's `AuthResult`
        // source, ported in `codewhale_runtime::credentials`).
        let credential_resolution =
            codewhale_runtime::config::resolve_credential_source(config, &identity);
        let has_key = if provider == ProviderKind::Custom {
            custom_provider_has_auth(configured)
        } else {
            credential_resolution.is_present()
        };
        // #5772: normal picker copy never carries an external file path —
        // the exact path is disclosed only inside the explicit reuse
        // confirmation.
        let credential_source = match &credential_resolution.source {
            codewhale_runtime::credentials::CredentialSource::ExternalGrant { cli, .. } => {
                format!("{cli} credentials (read-only)")
            }
            // Name the signed-in subscription account (label only) so two
            // accounts on one machine are told apart before a limit is hit.
            // The resolver read it with the sign-in it just proved usable;
            // the picker opens no credential file of its own. Known limit:
            // that structural read (`usable_sign_in`, formerly
            // `credentials_present`) still runs synchronously when a row is
            // built, as it did before #6715; naming the account adds no read.
            codewhale_runtime::credentials::CredentialSource::OAuth {
                account: Some(account),
                ..
            } => format!("{} · {account}", credential_resolution.source.label()),
            other => other.label().into_owned(),
        };
        let credential_state = credential_state_for_provider(config, &identity);
        let auth_mode = config.auth_mode_for_provider(&identity);
        let no_auth = codewhale_config::auth_mode_disables_api_key(auth_mode.as_deref());
        let api_key_required = codewhale_config::auth_mode_requires_api_key(auth_mode.as_deref());
        let official_endpoint = !config.provider_uses_custom_endpoint(&identity);
        let auth_base_url = config.base_url_for_route(&identity);
        let xai_oauth_ready = provider == ProviderKind::Xai
            && official_endpoint
            && codewhale_runtime::oauth::credentials_valid(
                codewhale_runtime::oauth::OAuthProvider::Xai,
                config,
            );
        let auth_status = if credential_state == CredentialState::ExternalConsent {
            ProviderAuthStatus::OAuthConsented
        } else {
            auth_status_for(
                provider,
                &auth_base_url,
                has_key,
                configured,
                no_auth,
                api_key_required,
                official_endpoint,
                xai_oauth_ready,
            )
        };
        // Slice D: cost lives at the model level (per-model $/mtok in the
        // models pane and the model-pick stage), never on the provider row.
        // Auth guidance that used to ride the provider meter (e.g. the Kimi
        // imported-token hint) travels on `messages` via
        // `missing_auth_message` below instead.
        let request_concurrency = ProviderRequestConcurrencySummary::for_row(
            &identity,
            config,
            runtime_status,
            is_active,
        );
        // The provider-level snapshot (Models.dev plus bundled seeds) is one
        // source; the exact route's own roster further down is another. Keep
        // them separate so the status below can weigh both — a custom relay
        // ships no bundled seeds, so this count alone says nothing about
        // whether the route has a listing.
        let bundled_model_count = catalog_model_count_for_provider(provider);
        let mut messages = Vec::new();
        // Use the same route-effective resolver as the active runtime. In
        // particular, Kimi Code's bare K3 model has a conservative 262K
        // membership-plan baseline (or an explicit configured override), not
        // the generic catalog's unknown-model fallback.
        let route_base = config.base_url_for_route(&identity);
        let configured_model = configured_model.or_else(|| {
            (is_active
                && config.literal_auto_for(&identity)
                && config.default_model_uses_root_default_text_model())
            .then(|| config.default_model())
            .filter(|model| model.eq_ignore_ascii_case("auto"))
        });
        let declared_default = configured_model
            .as_deref()
            .or_else(|| {
                is_active
                    .then_some(config.default_text_model.as_deref())
                    .flatten()
            })
            .filter(|model| {
                codewhale_runtime::config::configured_model_for_route(
                    config,
                    provider,
                    &provider_id,
                    &route_base,
                    model,
                )
                .is_some()
            });
        // The receipt's protocol label must match the wire a turn would
        // mint: a custom table row passes its own `wire` dialect exactly as
        // resolve_runtime_route does.
        let wire_override = (provider == ProviderKind::Custom)
            .then(|| {
                codewhale_config::provider::wire_dialect_override(
                    identity.key.as_str(),
                    config.provider_wire_dialect(&identity),
                )
            })
            .flatten();
        let responses_profile_override = codewhale_config::provider::responses_profile_override(
            provider,
            identity.key.as_str(),
            config.provider_wire_dialect(&identity),
            config.provider_responses_profile(&identity),
        );
        let route = responses_profile_override.and_then(|responses_profile_override| {
            if let Some(model) = declared_default {
                codewhale_engine::route_runtime::resolve_declared_model_candidate_with_wire_override(
                    provider,
                    &provider_id,
                    model,
                    &route_base,
                    config.context_window_for_provider_config(&identity),
                    config.model_context_windows_for(&identity),
                    config.custom_models.as_deref().unwrap_or_default(),
                    wire_override,
                    responses_profile_override,
                    config.literal_auto_for(&identity),
                )
            } else {
                // Browsing a provider is a snapshot projection, not execution
                // admission. Actual local requests still require an explicit tag
                // or a fresh endpoint-owned roster in resolve_runtime_route.
                codewhale_engine::route_runtime::resolve_provider_snapshot_candidate(
                    provider,
                    configured_model
                        .as_deref()
                        .or_else(|| identity.compatibility().map(|row| row.default_model)),
                    None,
                    Some(route_base.clone()),
                    config.context_window_for_provider_config(&identity),
                    config.model_context_windows_for(&identity),
                    None,
                    wire_override,
                    responses_profile_override,
                    config.literal_auto_for(&identity),
                )
            }
        });
        let (
            base_url,
            supported_protocols,
            default_route,
            route_ok,
            route_context_window,
            route_context_window_source,
        ) = match route {
            Ok(resolution) => {
                let candidate = resolution.candidate;
                if !candidate.validation().messages.is_empty() {
                    messages.extend(candidate.validation().messages.clone());
                }
                (
                    candidate.endpoint().base_url.clone(),
                    vec![protocol_label(candidate.protocol()).to_string()],
                    ProviderDefaultRoute {
                        logical_model: candidate.logical_model().raw().to_string(),
                        wire_model: candidate.wire_model_id().as_str().to_string(),
                    },
                    candidate.validation().ok,
                    Some(resolution.context_window.tokens),
                    Some(resolution.context_window.source.label().to_string()),
                )
            }
            Err(error) => {
                messages.push(format!("route validation failed: {error}"));
                (
                    configured_base_url.unwrap_or_else(|| {
                        identity
                            .compatibility()
                            .map(|row| row.base_url)
                            .unwrap_or_default()
                            .to_string()
                    }),
                    vec![
                        provider
                            .provider()
                            .wire_policy()
                            .fixed()
                            .map(|protocol| protocol_label(protocol).to_string())
                            .unwrap_or_else(|| "model-aware".to_string()),
                    ],
                    ProviderDefaultRoute {
                        logical_model: configured_model.unwrap_or_else(|| "invalid".to_string()),
                        wire_model: "unresolved".to_string(),
                    },
                    false,
                    None,
                    None,
                )
            }
        };

        if matches!(
            auth_status,
            ProviderAuthStatus::Missing
                | ProviderAuthStatus::OAuthMissing
                | ProviderAuthStatus::ImportedTokenUnavailable
        ) {
            messages.push(missing_auth_message(
                provider,
                configured,
                &provider_id,
                &credential_resolution,
            ));
        }

        let route_identity =
            route_identity_for_model(config, &identity, &default_route.logical_model);
        let readiness = readiness_for(
            &route_identity,
            credential_state,
            route_ok,
            &ProviderReadinessSnapshot::default(),
        );
        let reasoning =
            ProviderReasoningSummary::for_route(&identity, &base_url, &default_route, config);
        let mut capabilities =
            ProviderCapabilityBadges::for_route(provider, &default_route.wire_model);
        if let Some(context_window) = route_context_window {
            capabilities.context_window = Some(context_window);
        }
        capabilities.context_window_source = route_context_window_source;
        if let Some(declared) = codewhale_runtime::config::configured_model_for_route(
            config,
            provider,
            &provider_id,
            &base_url,
            &default_route.wire_model,
        ) {
            capabilities = ProviderCapabilityBadges::unknown();
            capabilities.context_window = declared
                .limit
                .as_ref()
                .and_then(|limit| limit.context)
                .and_then(|value| u32::try_from(value).ok());
            capabilities.max_output = declared
                .limit
                .as_ref()
                .and_then(|limit| limit.output)
                .and_then(|value| u32::try_from(value).ok());
            capabilities.context_window_source = Some("user declared (unverified)".into());
            messages.push("Model metadata is user declared; availability and capabilities have not been verified.".into());
        }
        let available_model_count =
            codewhale_engine::provider_lake::configured_catalog_models_for_route(
                config,
                provider,
                &provider_id,
                &base_url,
            )
            .len();
        // "Snapshot missing" means the row has nothing but its default model.
        // A provider-level snapshot OR this route's own roster is enough to
        // show more, so judge the two sources together: reading only the
        // provider-level count told every custom relay its catalog was missing
        // while its live listing was already rendered underneath.
        let catalog_status = if bundled_model_count == 0 && available_model_count == 0 {
            ProviderCatalogStatus::DefaultOnly
        } else {
            ProviderCatalogStatus::Bundled
        };
        if catalog_status == ProviderCatalogStatus::DefaultOnly {
            messages.push("catalog snapshot missing; using provider default".to_string());
        }
        // #5772: the status projection needs an ambient candidate path to
        // report `ambient_path_changed`, so resolving it for a provider the
        // user never consented to would derive (and then render) another CLI's
        // credential location during ordinary browsing. Ask for it only once a
        // consent record exists.
        let external_credential_status = configured
            .and_then(|entry| entry.external_credentials.as_ref())
            .and_then(|_| config.external_credential_consent_status(&identity));

        Self {
            provider,
            identity: Some(identity),
            billing_presentation,
            provider_id,
            display_name,
            kind: configured
                .and_then(|entry| entry.kind.as_deref())
                .filter(|value| !value.trim().is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| format!("{provider:?}")),
            base_url,
            auth_status,
            catalog_status,
            supported_protocols,
            available_model_count,
            default_route,
            request_concurrency,
            reasoning,
            capabilities,
            model_origin,
            readiness,
            maturity: ProviderMaturity::for_provider(provider),
            messages,
            external_credential_status,
            is_active,
            has_key,
            credential_source,
            key_place: list_view::KeyPlace::of(&credential_resolution.source),
            credential_state,
            route_identity: Some(route_identity),
            route_ok,
            is_configured: provider_is_configured(
                provider,
                is_active,
                has_key,
                configured,
                provider == ProviderKind::Custom && provider_id_override.is_some(),
            ),
        }
    }

    /// Every fact the Details pane shows for this provider, as one string.
    ///
    /// Test-facing: the list row is deliberately short now, so assertions
    /// about a provider's capabilities, reasoning, concurrency or self-hosted
    /// posture belong against the surface that actually shows them.
    #[cfg(test)]
    fn detail_facts(&self) -> String {
        if self.is_custom_placeholder() {
            return "needs endpoint | OpenAI-compatible endpoint".to_string();
        }
        let self_hosted = if codewhale_runtime::config::provider_route_is_keyless_self_hosted(
            self.provider,
            &self.base_url,
        ) || matches!(
            self.auth_status,
            ProviderAuthStatus::Local | ProviderAuthStatus::Optional
        ) {
            " (self-hosted)"
        } else {
            ""
        };
        format!(
            "{} | Endpoint: {}{} | Protocol: {} | Capabilities: {} | Reasoning: {}{}",
            self.detail_state_line(),
            self.base_url,
            self_hosted,
            self.supported_protocols.join("+"),
            self.capabilities.label(),
            self.reasoning.label(),
            self.request_concurrency
                .label()
                .map(|label| format!(" | {label}"))
                .unwrap_or_default(),
        )
    }

    /// The Details pane's state line: everything the short list row no longer
    /// repeats. One owner so the renderer and the tests cannot disagree about
    /// what a provider's state reads as.
    fn detail_state_line(&self) -> String {
        if self.is_custom_placeholder() {
            return "needs endpoint".to_string();
        }
        let mut facts = vec![self.readiness.label().into_owned()];
        match self.auth_status {
            ProviderAuthStatus::Missing | ProviderAuthStatus::Configured => {}
            status => facts.push(status.label().to_string()),
        }
        let catalog = self.catalog_label();
        if !catalog.is_empty() {
            facts.push(catalog);
        }
        if let Some(tag) = self.maturity.tag() {
            facts.push(tag.to_string());
        }
        facts.join(" | ")
    }

    fn is_custom_placeholder(&self) -> bool {
        self.provider == ProviderKind::Custom
            && !self.is_configured
            && provider_descriptor(&self.provider_id).is_none()
    }

    fn category_label(&self) -> MessageId {
        if matches!(
            self.provider,
            ProviderKind::Ollama | ProviderKind::Sglang | ProviderKind::Vllm
        ) || base_url_uses_local_host(&self.base_url)
            || matches!(
                self.auth_status,
                ProviderAuthStatus::Local | ProviderAuthStatus::Optional
            )
        {
            MessageId::ProviderCategoryLocal
        } else if self.provider == ProviderKind::Custom {
            MessageId::RouterPresetCustomLabel
        } else if matches!(
            self.provider,
            ProviderKind::Openrouter
                | ProviderKind::Orcarouter
                | ProviderKind::NvidiaNim
                | ProviderKind::Together
                | ProviderKind::Fireworks
                | ProviderKind::Deepinfra
                | ProviderKind::Huggingface
                | ProviderKind::Siliconflow
                | ProviderKind::SiliconflowCN
                | ProviderKind::Novita
                | ProviderKind::Atlascloud
                | ProviderKind::Openmodel
                | ProviderKind::OpencodeGo
                | ProviderKind::OpencodeZen
        ) {
            MessageId::ProviderCategoryGateway
        } else {
            MessageId::ProviderCategoryDirect
        }
    }

    fn catalog_label(&self) -> String {
        if self.is_custom_placeholder() {
            return String::new();
        }
        match self.catalog_status {
            ProviderCatalogStatus::Bundled => format!("{} models", self.available_model_count),
            ProviderCatalogStatus::DefaultOnly => String::new(),
            ProviderCatalogStatus::Legacy => "legacy".to_string(),
        }
    }
}

pub(crate) fn provider_search_aliases(token: &str) -> &'static [&'static str] {
    match token {
        "claude" => &["anthropic"],
        "gpt" | "chatgpt" | "codex" => &["openai", "openai-codex"],
        "gemini" => &["google"],
        "grok" => &["xai"],
        "kimi" => &["moonshot", "kimi"],
        "vibe" => &["mistral"],
        "glm" | "zai" | "z-ai" => &["zhipu", "zai", "z-ai"],
        "qwen" | "dashscope" => &["alibaba", "dashscope", "qwen"],
        _ => &[],
    }
}

impl ProviderDashboardRow {
    fn query_match_rank(&self, query: &str, locale: Locale, view: ProviderListView) -> Option<u8> {
        let query = query.trim().to_lowercase();
        if query.is_empty() {
            return Some(0);
        }
        let name_fields = [
            self.provider_id.to_ascii_lowercase(),
            self.provider.as_str().to_ascii_lowercase(),
            self.display_name.to_ascii_lowercase(),
        ];
        let hint_lower = self.list_row_hint(locale, view).to_lowercase();
        let logical_lower = self.default_route.logical_model.to_ascii_lowercase();
        let wire_lower = self.default_route.wire_model.to_ascii_lowercase();

        let direct_name_rank = |needle: &str| -> Option<u8> {
            if name_fields.iter().any(|field| field == needle) {
                Some(0)
            } else if name_fields.iter().any(|field| field.starts_with(needle)) {
                Some(1)
            } else if name_fields.iter().any(|field| field.contains(needle)) {
                Some(2)
            } else {
                None
            }
        };

        let token_rank = |token: &str| -> Option<u8> {
            if let Some(rank) = direct_name_rank(token) {
                return Some(rank);
            }
            let aliases = provider_search_aliases(token);
            if !aliases.is_empty() {
                if aliases
                    .iter()
                    .any(|alias| name_fields.iter().any(|field| field == alias))
                {
                    return Some(1);
                }
                if aliases
                    .iter()
                    .any(|alias| name_fields.iter().any(|field| field.contains(alias)))
                {
                    return Some(2);
                }
            }
            if hint_lower.contains(token) || self.earlier_hint_words().contains(token) {
                return Some(3);
            }
            if logical_lower.starts_with(token) || wire_lower.starts_with(token) {
                return Some(4);
            }
            None
        };

        let tokens: Vec<&str> = query.split_whitespace().collect();
        if tokens.len() <= 1 {
            return token_rank(tokens.first().copied().unwrap_or(query.as_str()));
        }
        if let Some(rank) = direct_name_rank(&query) {
            return Some(rank);
        }
        let mut worst_rank = 0u8;
        for token in tokens {
            let rank = token_rank(token)?;
            worst_rank = worst_rank.max(rank);
        }
        Some(worst_rank)
    }

    fn matches_query(&self, query: &str, locale: Locale, view: ProviderListView) -> bool {
        self.query_match_rank(query, locale, view).is_some()
    }
}

impl ProviderRequestConcurrencySummary {
    fn for_row(
        identity: &ProviderIdentity,
        config: &Config,
        runtime_status: Option<&ProviderRuntimeStatus>,
        is_active: bool,
    ) -> Self {
        let mut summary = Self {
            limit: config.provider_max_concurrency(identity),
            active: None,
        };
        if is_active
            && let Some(status) = runtime_status
            && status.provider == identity.provider
        {
            summary.limit = status.request_concurrency_limit;
            summary.active = Some(status.active_provider_requests);
        }
        summary
    }

    fn label(self) -> Option<String> {
        match (self.limit, self.active) {
            (Some(limit), Some(active)) => Some(format!("req:{active}/{limit}")),
            (Some(limit), None) => Some(format!("req:cap {limit}")),
            (None, Some(active)) if active > 0 => Some(format!("req:{active}/uncapped")),
            _ => None,
        }
    }
}

impl ProviderReasoningSummary {
    fn for_route(
        identity: &ProviderIdentity,
        base_url: &str,
        route: &ProviderDefaultRoute,
        config: &Config,
    ) -> Self {
        let provider = identity.provider;
        if provider == ProviderKind::OpenaiCodex {
            let roster = codewhale_runtime::codex_model_roster::cached_roster_for(config);
            let metadata = roster.metadata_for(&route.wire_model);
            let controls = metadata
                .filter(|meta| !meta.efforts.is_empty())
                .map(|meta| codex_reasoning_controls_from_efforts(&meta.efforts))
                .filter(|controls| !controls.is_empty())
                .unwrap_or_else(codex_reasoning_controls);
            let support = match metadata.and_then(|meta| meta.reasoning) {
                Some(false) => ProviderReasoningSupport::Unsupported,
                _ => ProviderReasoningSupport::Supported,
            };
            return Self {
                support,
                controls,
                stream_visibility: configured_or_default_stream_visibility(
                    identity, config, support,
                ),
                selected_control: selected_reasoning_control(provider, config),
            };
        }

        // The bare `k3` ID is deliberately not listed as a generic Moonshot
        // model. Kimi Code owns this reasoning contract only at its exact
        // membership-plan endpoints (including the K3.1 family spellings,
        // which inherit the K3 contracts there), so surface the capability
        // before key entry without attributing it to neighboring Moonshot
        // routes.
        if codewhale_runtime::config::is_exact_kimi_code_k3_route(
            provider,
            base_url,
            &route.wire_model,
        ) || codewhale_runtime::config::is_kimi_code_k31_route(
            provider,
            base_url,
            &route.wire_model,
        ) {
            return Self {
                support: ProviderReasoningSupport::Supported,
                controls: vec!["low".to_string(), "high".to_string(), "max".to_string()],
                stream_visibility: configured_or_default_stream_visibility(
                    identity,
                    config,
                    ProviderReasoningSupport::Supported,
                ),
                selected_control: selected_reasoning_control(provider, config),
            };
        }

        if let Some(offering) = reasoning_catalog_offering(config, identity, base_url, route) {
            let support = match offering.reasoning {
                Some(true) => ProviderReasoningSupport::Supported,
                Some(false) => ProviderReasoningSupport::Unsupported,
                None => ProviderReasoningSupport::Unknown,
            };
            let controls = reasoning_controls_from_options(&offering.reasoning_options);
            return Self {
                support,
                controls,
                stream_visibility: configured_or_default_stream_visibility(
                    identity, config, support,
                ),
                selected_control: selected_reasoning_control(provider, config),
            };
        }

        Self::unknown(identity, config)
    }

    fn unknown(identity: &ProviderIdentity, config: &Config) -> Self {
        let provider = identity.provider;
        Self {
            support: ProviderReasoningSupport::Unknown,
            controls: Vec::new(),
            stream_visibility: configured_or_default_stream_visibility(
                identity,
                config,
                ProviderReasoningSupport::Unknown,
            ),
            selected_control: selected_reasoning_control(provider, config),
        }
    }

    fn label(&self) -> String {
        let support = match self.support {
            ProviderReasoningSupport::Supported if !self.controls.is_empty() => {
                format!("reasoning:{}", self.controls.join("/"))
            }
            ProviderReasoningSupport::Supported => "reasoning:yes".to_string(),
            ProviderReasoningSupport::Unsupported => "reasoning:no".to_string(),
            ProviderReasoningSupport::Unknown => "reasoning:unknown".to_string(),
        };
        let mut parts = vec![
            support,
            format!("stream:{}", self.stream_visibility.label()),
        ];
        if let Some(selected) = &self.selected_control {
            parts.push(format!("ctrl:{selected}"));
        }
        parts.join(" ")
    }
}

impl ProviderReasoningStreamVisibility {
    fn label(self) -> &'static str {
        match self {
            Self::StructuredThinking => "structured",
            Self::InlineTags => "inline-tags",
            Self::SummaryOnly => "summary-only",
            Self::NotExposed => "not-exposed",
            Self::Unknown => "unknown",
        }
    }
}

impl ProviderAuthStatus {
    fn label(self) -> &'static str {
        match self {
            Self::Configured => "key:configured",
            Self::Missing => "key:not-set",
            Self::NoAuth => "auth:none",
            Self::Optional => "key:optional",
            Self::OAuthReady => "auth:oauth-ready",
            Self::OAuthConsented => "auth:oauth-consented-select-to-check",
            Self::OAuthMissing => "auth:oauth-missing",
            Self::ImportedTokenUnavailable => "auth:imported-token-unavailable",
            Self::Local => "local",
            Self::Legacy => "legacy",
        }
    }
}

fn reasoning_catalog_offering(
    config: &Config,
    identity: &ProviderIdentity,
    base_url: &str,
    route: &ProviderDefaultRoute,
) -> Option<CatalogOffering> {
    configured_catalog_offering_for_route(
        config,
        identity.provider,
        identity.key.as_str(),
        base_url,
        &route.wire_model,
    )
}

fn codex_reasoning_controls_from_efforts(efforts: &[String]) -> Vec<String> {
    let mut controls = Vec::new();
    for raw in efforts {
        let token = raw.trim();
        if token.is_empty() {
            continue;
        }
        let label = ReasoningEffort::from_catalog_token(token).map_or_else(
            || token.to_ascii_lowercase(),
            |effort| {
                effort
                    .display_label_for_provider(ProviderKind::OpenaiCodex)
                    .to_string()
            },
        );
        push_reasoning_control(&mut controls, &label);
    }
    controls
}

fn codex_reasoning_controls() -> Vec<String> {
    [
        ReasoningEffort::Low,
        ReasoningEffort::Medium,
        ReasoningEffort::High,
        ReasoningEffort::Max,
    ]
    .iter()
    .map(|effort| {
        effort
            .display_label_for_provider(ProviderKind::OpenaiCodex)
            .to_string()
    })
    .collect()
}

fn reasoning_controls_from_options(options: &[Value]) -> Vec<String> {
    let mut controls = Vec::new();
    for option in options {
        collect_reasoning_controls(option, &mut controls);
    }
    controls
}

fn collect_reasoning_controls(value: &Value, controls: &mut Vec<String>) {
    match value {
        Value::String(text) => push_reasoning_control(controls, text),
        Value::Array(items) => {
            for item in items {
                collect_reasoning_controls(item, controls);
            }
        }
        Value::Object(map) => {
            if let Some(values) = map.get("values") {
                collect_reasoning_controls(values, controls);
            }
        }
        _ => {}
    }
}

fn push_reasoning_control(controls: &mut Vec<String>, value: &str) {
    let normalized = value.trim();
    if normalized.is_empty() || controls.iter().any(|item| item == normalized) {
        return;
    }
    controls.push(normalized.to_string());
}

fn selected_reasoning_control(provider: ProviderKind, config: &Config) -> Option<String> {
    let effort = ReasoningEffort::from_setting_for_provider(config.reasoning_effort()?, provider);
    Some(effort.display_label_for_provider(provider).to_string())
}

fn configured_or_default_stream_visibility(
    identity: &ProviderIdentity,
    config: &Config,
    support: ProviderReasoningSupport,
) -> ProviderReasoningStreamVisibility {
    if let Some(configured) = config
        .provider_config_for(identity)
        .and_then(|entry| entry.reasoning_stream_style.as_deref())
        && let Some(visibility) = parse_reasoning_stream_visibility(configured)
    {
        return visibility;
    }

    match support {
        ProviderReasoningSupport::Unsupported => ProviderReasoningStreamVisibility::NotExposed,
        ProviderReasoningSupport::Unknown => ProviderReasoningStreamVisibility::Unknown,
        ProviderReasoningSupport::Supported => {
            default_reasoning_stream_visibility(identity.provider)
        }
    }
}

fn parse_reasoning_stream_visibility(value: &str) -> Option<ProviderReasoningStreamVisibility> {
    match value.trim().to_ascii_lowercase().replace('-', "_").as_str() {
        "separate_field" | "separate" | "field" | "structured" | "structured_thinking" => {
            Some(ProviderReasoningStreamVisibility::StructuredThinking)
        }
        "inline_tags" | "inline" | "think_tags" | "thinking_tags" => {
            Some(ProviderReasoningStreamVisibility::InlineTags)
        }
        "summary" | "summary_only" => Some(ProviderReasoningStreamVisibility::SummaryOnly),
        "none" | "text" | "disabled" | "off" | "not_exposed" => {
            Some(ProviderReasoningStreamVisibility::NotExposed)
        }
        _ => None,
    }
}

fn default_reasoning_stream_visibility(
    provider: ProviderKind,
) -> ProviderReasoningStreamVisibility {
    match provider {
        ProviderKind::OpenaiCodex
        | ProviderKind::Deepseek
        | ProviderKind::NvidiaNim
        | ProviderKind::Openrouter
        | ProviderKind::XiaomiMimo
        | ProviderKind::Novita
        | ProviderKind::Fireworks
        | ProviderKind::Siliconflow
        | ProviderKind::SiliconflowCN
        | ProviderKind::Volcengine
        | ProviderKind::Arcee
        | ProviderKind::Minimax
        | ProviderKind::MinimaxAnthropic
        | ProviderKind::Sglang
        | ProviderKind::Vllm
        | ProviderKind::Zai
        | ProviderKind::Xai
        // Model Studio surfaces reasoning as structured Thinking on both
        // dialects: `delta.reasoning_content` on the OpenAI-compatible
        // routes, thinking blocks on the Anthropic-compatible routes.
        | ProviderKind::ModelstudioTokenPlan
        | ProviderKind::ModelstudioTokenPlanAnthropic
        | ProviderKind::ModelstudioCodingPlan
        | ProviderKind::ModelstudioCodingPlanAnthropic
        | ProviderKind::Moonshot => ProviderReasoningStreamVisibility::StructuredThinking,
        _ => ProviderReasoningStreamVisibility::Unknown,
    }
}

#[allow(clippy::too_many_arguments)]
fn auth_status_for(
    provider: ProviderKind,
    base_url: &str,
    has_key: bool,
    configured: Option<&codewhale_runtime::config::ProviderConfig>,
    no_auth: bool,
    api_key_required: bool,
    official_endpoint: bool,
    xai_oauth_ready: bool,
) -> ProviderAuthStatus {
    if no_auth {
        return ProviderAuthStatus::NoAuth;
    }
    if codewhale_runtime::config::provider_route_is_keyless_self_hosted(provider, base_url) {
        if api_key_required {
            return if has_key {
                ProviderAuthStatus::Configured
            } else {
                ProviderAuthStatus::Missing
            };
        }
        if provider == ProviderKind::Ollama {
            return ProviderAuthStatus::Local;
        }
        return if has_explicit_credential(provider, configured) {
            ProviderAuthStatus::Configured
        } else {
            ProviderAuthStatus::Optional
        };
    }
    if provider == ProviderKind::Custom {
        return if custom_provider_auth_is_optional(configured) {
            ProviderAuthStatus::Optional
        } else if has_key {
            ProviderAuthStatus::Configured
        } else {
            ProviderAuthStatus::Missing
        };
    }
    if provider == ProviderKind::Moonshot
        && official_endpoint
        && configured
            .is_some_and(codewhale_runtime::config::provider_config_uses_kimi_imported_token)
    {
        return ProviderAuthStatus::ImportedTokenUnavailable;
    }
    if provider == ProviderKind::OpenaiCodex && official_endpoint {
        return if has_key {
            ProviderAuthStatus::OAuthReady
        } else {
            ProviderAuthStatus::OAuthMissing
        };
    }
    if provider == ProviderKind::Xai
        && official_endpoint
        && let Some(status) = xai_oauth_status(configured, xai_oauth_ready)
    {
        return status;
    }
    if has_key {
        ProviderAuthStatus::Configured
    } else {
        ProviderAuthStatus::Missing
    }
}

fn xai_oauth_status(
    configured: Option<&codewhale_runtime::config::ProviderConfig>,
    oauth_credentials_present: bool,
) -> Option<ProviderAuthStatus> {
    let oauth_selected = configured
        .and_then(|entry| entry.auth_mode.as_deref())
        .is_some_and(codewhale_runtime::oauth::auth_mode_uses_xai_oauth);
    if !oauth_selected {
        return None;
    }
    Some(if oauth_credentials_present {
        ProviderAuthStatus::OAuthReady
    } else if has_explicit_credential(ProviderKind::Xai, configured) {
        ProviderAuthStatus::Configured
    } else {
        ProviderAuthStatus::OAuthMissing
    })
}

fn has_explicit_credential(
    provider: ProviderKind,
    configured: Option<&codewhale_runtime::config::ProviderConfig>,
) -> bool {
    provider
        .provider()
        .env_vars()
        .iter()
        .any(|var| std::env::var(var).is_ok_and(|value| !value.trim().is_empty()))
        || configured.is_some_and(|entry| {
            entry.api_key.as_deref().is_some_and(|value| {
                codewhale_config::classify_config_api_key_value(value)
                    == codewhale_config::ConfigApiKeyValueKind::Literal
            })
        })
}

fn custom_provider_has_auth(
    configured: Option<&codewhale_runtime::config::ProviderConfig>,
) -> bool {
    if custom_provider_auth_is_optional(configured) {
        return true;
    }
    configured.is_some_and(|entry| {
        entry.api_key.as_deref().is_some_and(|value| {
            codewhale_config::classify_config_api_key_value(value)
                == codewhale_config::ConfigApiKeyValueKind::Literal
        }) || entry
            .api_key_env
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .is_some_and(|name| std::env::var(name).is_ok_and(|value| !value.trim().is_empty()))
    })
}

fn custom_provider_auth_is_optional(
    configured: Option<&codewhale_runtime::config::ProviderConfig>,
) -> bool {
    configured.is_some_and(|entry| {
        entry
            .auth_mode
            .as_deref()
            .is_some_and(|mode| codewhale_config::auth_mode_disables_api_key(Some(mode)))
            || entry
                .base_url
                .as_deref()
                .is_some_and(base_url_uses_local_host)
    })
}

/// The actionable half of a failed credential resolution.
///
/// "missing DEEPSEEK_API_KEY" told a user nothing about *where* the picker
/// looked, which is why a key sitting in the secret store could read as
/// "missing key" while the request path found it. Every message now carries
/// the ordered places that were probed and the one command that fixes the
/// first of them. Places and fixes are labels only — never secret material.
fn missing_auth_message(
    provider: ProviderKind,
    configured: Option<&codewhale_runtime::config::ProviderConfig>,
    provider_id: &str,
    resolution: &codewhale_runtime::credentials::CredentialResolution,
) -> String {
    if provider == ProviderKind::Moonshot
        && configured
            .is_some_and(codewhale_runtime::config::provider_config_uses_kimi_imported_token)
    {
        return "Kimi OAuth is unavailable; configure a Kimi API key".to_string();
    }
    let headline = if provider == ProviderKind::Custom {
        match configured
            .and_then(|entry| entry.api_key_env.as_deref())
            .map(str::trim)
            .filter(|name| !name.is_empty())
        {
            Some(env_name) => format!("missing {env_name} for custom provider {provider_id}"),
            None => format!("missing custom provider auth for {provider_id}"),
        }
    } else {
        format!("missing {}", provider.provider().env_vars().join(" / "))
    };
    let mut message = headline;
    let checked = resolution.checked_places();
    if !checked.is_empty() {
        message.push_str(" · checked ");
        message.push_str(&checked);
    }
    if let Some(fix) = resolution.first_fix() {
        message.push_str(" · fix: ");
        message.push_str(fix);
    }
    message
}

fn readiness_for(
    identity: &ProviderRouteIdentity,
    credential: CredentialState,
    route_ok: bool,
    health: &ProviderReadinessSnapshot,
) -> ResolvedProviderReadiness {
    codewhale_engine::provider_readiness::resolve_with_identity(
        identity, credential, route_ok, health,
    )
}

/// Slice D: cost lives at the model level. Per-model $/mtok in/out projected
/// from the merged catalog offering, with honest non-token fallbacks. `None`
/// pricing is an unknown, never a fabricated zero.
///
/// Provider-agnostic fallbacks keep the label truthful when the catalog has
/// no row: self-hosted routes are local, Codex rides OAuth quota, and
/// everything else is honestly unknown.
fn configured_model_cost_label(config: &Config, row: &ProviderDashboardRow, model: &str) -> String {
    match row.billing_presentation {
        codewhale_engine::route_billing::BillingPresentation::Subscription(label) => {
            return label.to_string();
        }
        codewhale_engine::route_billing::BillingPresentation::Local => return "local".to_string(),
        _ => {}
    }
    if let Some(declared) = codewhale_runtime::config::configured_model_for_route(
        config,
        row.provider,
        &row.provider_id,
        &row.base_url,
        model,
    ) {
        let card = codewhale_config::model_reference::ModelReferenceCard::from_offering(
            &declared.to_catalog_offering(),
        );
        return format!("{} · user estimate", card.price_label());
    }
    model_cost_label(row.provider, model)
}

fn model_cost_label(provider: ProviderKind, model: &str) -> String {
    // OpenCode Go spends a subscription allowance, not per-token dollars, so
    // a catalog token price would misreport it as metered spend (#4526).
    if provider == ProviderKind::OpencodeGo {
        return "plan".to_string();
    }
    let pricing =
        catalog_offering_for_model(provider, model).map(|offering| offering.to_offering().pricing);
    let label = model_cost_label_for_pricing(provider, pricing.as_ref());
    if label != "price unknown" {
        return label;
    }
    // A catalog row can withhold a rate the reviewed table still owns:
    // DeepSeek bills by time of day (`pricing_withheld` in
    // catalog_corrections.json), and live roster rows carry no price at all.
    // Ask pricing.rs before calling the price unknown, as `/model` does.
    codewhale_engine::pricing::model_rate_label(
        provider,
        model,
        codewhale_config::pricing::CostCurrency::Usd,
    )
    .map_or(label, |rate| format!("{rate} per 1M"))
}

/// Slice D two-pane picker: `(model, per-model cost, is_default_route)` rows
/// for the models pane beside/under the provider strip. The route default
/// leads. The rest are the current id of each model line, round-robin by
/// author, so a gateway catalog cannot fill the pane with one family's
/// snapshots (`anthropic/claude-opus-4.6` beside `4.7` and `4.8`). ChatGPT
/// keeps account ordering. Older snapshots stay behind `M`.
fn provider_pane_models(
    config: &Config,
    row: &ProviderDashboardRow,
    limit: usize,
) -> Vec<(String, String, bool)> {
    let mut models = codewhale_engine::provider_lake::configured_catalog_models_for_route(
        config,
        row.provider,
        &row.provider_id,
        &row.base_url,
    );
    if row.provider != ProviderKind::OpenaiCodex
        && models.is_empty()
        && !row.default_route.logical_model.trim().is_empty()
    {
        models.push(row.default_route.logical_model.clone());
    }
    let default = row.default_route.logical_model.clone();
    let wire = row.default_route.wire_model.clone();
    let shown = if row.provider == ProviderKind::OpenaiCodex {
        models.into_iter().take(limit.max(1)).collect()
    } else {
        preview_provider_models(&models, &default, &wire, limit)
    };
    shown
        .into_iter()
        .map(|model| {
            let is_default =
                model.eq_ignore_ascii_case(&default) || model.eq_ignore_ascii_case(&wire);
            let price = configured_model_cost_label(config, row, &model);
            (model, price, is_default)
        })
        .collect()
}

fn preview_provider_models(
    models: &[String],
    default: &str,
    wire: &str,
    limit: usize,
) -> Vec<String> {
    let limit = limit.max(1);
    let current = codewhale_config::catalog::current_listed_models(models);
    let mut groups: std::collections::BTreeMap<String, Vec<String>> =
        std::collections::BTreeMap::new();
    for model in current {
        if model.eq_ignore_ascii_case(default) || model.eq_ignore_ascii_case(wire) {
            continue;
        }
        let namespace = model
            .split_once('/')
            .map(|(author, _)| author.to_ascii_lowercase())
            .unwrap_or_else(|| model.to_ascii_lowercase());
        groups.entry(namespace).or_default().push(model);
    }
    for rows in groups.values_mut() {
        rows.sort();
    }
    let mut ordered = Vec::new();
    if models
        .iter()
        .any(|model| model.eq_ignore_ascii_case(default))
    {
        ordered.push(default.to_string());
    } else if !wire.trim().is_empty() && models.iter().any(|model| model.eq_ignore_ascii_case(wire))
    {
        ordered.push(wire.to_string());
    }
    let keys: Vec<String> = groups.keys().cloned().collect();
    let mut turn = 0usize;
    while ordered.len() < limit && groups.values().any(|rows| !rows.is_empty()) {
        if keys.is_empty() {
            break;
        }
        let key = &keys[turn % keys.len()];
        if let Some(rows) = groups.get_mut(key)
            && !rows.is_empty()
        {
            ordered.push(rows.remove(0));
        }
        turn += 1;
        if turn > keys.len().saturating_mul(limit).saturating_add(2) {
            break;
        }
    }
    ordered.truncate(limit);
    ordered
}

fn model_cost_label_for_pricing(provider: ProviderKind, pricing: Option<&PricingSku>) -> String {
    // OpenCode Go spends a subscription allowance, not per-token dollars, so
    // a catalog token price would misreport it as metered spend (#4526).
    if provider == ProviderKind::OpencodeGo {
        return "plan".to_string();
    }
    match pricing {
        Some(PricingSku::Token {
            input_per_mtok,
            output_per_mtok,
        }) => match (input_per_mtok, output_per_mtok) {
            (Some(input), Some(output)) => format!("${input:.2}/${output:.2} per 1M"),
            _ => "token-priced".to_string(),
        },
        Some(PricingSku::SubscriptionQuota { .. }) => "plan".to_string(),
        Some(PricingSku::AccountCredits { .. }) => "credits".to_string(),
        Some(PricingSku::LocalOrNotApplicable) => "local".to_string(),
        Some(PricingSku::UnknownOrStale) | None => match provider {
            ProviderKind::Ollama | ProviderKind::Sglang | ProviderKind::Vllm => "local".to_string(),
            ProviderKind::OpenaiCodex => "oauth quota".to_string(),
            ProviderKind::OpencodeZen => "pay-as-you-go".to_string(),
            _ => "price unknown".to_string(),
        },
    }
}

fn protocol_label(protocol: RequestProtocol) -> &'static str {
    match protocol {
        WireFormat::ChatCompletions => "chat",
        WireFormat::Responses => "responses",
        WireFormat::AnthropicMessages => "anthropic",
        WireFormat::GenerateContent => "gemini",
    }
}

/// Whether a provider has a supported external credential owner at all.
///
/// Pure provider metadata. Unlike [`external_consent_target_for_provider`] it
/// resolves no path, so deciding whether to *offer* the reuse action never
/// derives a HOME-based candidate location (#5772).
#[must_use]
pub(crate) fn provider_supports_external_consent(provider: ProviderKind) -> bool {
    matches!(provider, ProviderKind::OpenaiCodex | ProviderKind::Xai)
}

/// Resolve the external credential target for a provider that supports
/// read-only external consent. This is the same lower-level fact the
/// provider picker uses to build its consent flow; Fleet setup reuses it
/// for route-scoped activation without switching the parent session.
///
/// #5772: only the disclosure and confirmation steps may call this. Ordinary
/// browsing and key entry must use [`provider_supports_external_consent`],
/// because the resolved candidate is exactly what the confirmation exists to
/// disclose.
#[must_use]
pub(crate) fn external_consent_target_for_provider(
    provider: ProviderKind,
) -> Option<(
    codewhale_config::ProviderKind,
    codewhale_config::ExternalCredentialSource,
    std::path::PathBuf,
)> {
    let (consent_provider, source, path) = match provider {
        ProviderKind::OpenaiCodex => (
            codewhale_config::ProviderKind::OpenaiCodex,
            codewhale_config::ExternalCredentialSource::CodexCli,
            codewhale_runtime::oauth::auth_file_path(),
        ),
        ProviderKind::Xai => (
            codewhale_config::ProviderKind::Xai,
            codewhale_config::ExternalCredentialSource::GrokCli,
            codewhale_runtime::oauth::grok_auth_file_path(),
        ),
        _ => return None,
    };
    let path = codewhale_config::resolve_external_credential_path(path).ok()?;
    Some((consent_provider, source, path))
}

impl ProviderPickerView {
    /// OAuth-only providers never collect a typed credential: the key entry
    /// stage for them is a routing step (device flow / external consent), so
    /// typed input and pastes are accepted events but never stored.
    fn selected_plugin_provider(&self) -> Option<String> {
        let identity = self.selected_identity()?;
        codewhale_plugins::providers::plugin_auth_entry(&self.route_config, identity.key.as_str())
            .ok()
            .map(|_| identity.key.as_str().to_owned())
    }

    fn key_entry_is_oauth_locked(&self) -> bool {
        if self.selected_plugin_provider().is_some() {
            return true;
        }
        self.selected_provider()
            .provider()
            .credential_help()
            .acquisition
            == CredentialAcquisition::OAuth
    }

    #[cfg(test)]
    #[must_use]
    pub fn new(active: impl Into<ActiveProvider>, config: &Config) -> Self {
        Self::new_with_runtime_status(active, config, None)
    }

    #[must_use]
    pub fn new_with_runtime_status(
        active: impl Into<ActiveProvider>,
        config: &Config,
        runtime_status: Option<ProviderRuntimeStatus>,
    ) -> Self {
        Self::new_with_runtime_status_and_memory(active, config, runtime_status, None)
    }

    #[must_use]
    pub fn new_with_runtime_status_and_memory(
        active: impl Into<ActiveProvider>,
        config: &Config,
        runtime_status: Option<ProviderRuntimeStatus>,
        memory: Option<&crate::tui::app::ProviderPickerMemory>,
    ) -> Self {
        // Build the setup/catalog universe directly from ProviderKind::all so
        // first-run and recovery use the same canonical provider surface as
        // the runtime, not a historical onboarding shortlist. The active
        // provider is highlighted via `selected_idx` below, so it is never
        // lost in the list.
        let ActiveProvider {
            provider: active,
            nothing_chosen,
        } = active.into();
        let runtime_status = runtime_status.as_ref();
        let custom_rows = custom_provider_dashboard_rows(active, config, runtime_status);
        // Catalog surface = ProviderKind::ALL (one identity per vendor). Dual
        // dialect / plan-variant kinds stay resolvable but are not separate
        // rows; plan is mode/base_url and dialect is providers.<id>.wire.
        let catalog_active = active;
        let mut rows: Vec<ProviderDashboardRow> =
            codewhale_config::descriptors::provider_compatibility()
                .iter()
                .filter(|row| ProviderKind::ALL.contains(&row.kind) && row.id == row.kind.as_str())
                .map(|row| row.kind)
                .filter(|provider| *provider != ProviderKind::Custom || custom_rows.is_empty())
                .filter(|provider| {
                    !custom_rows
                        .iter()
                        .any(|row| row.provider_id == provider.as_str())
                })
                .map(|p| {
                    ProviderDashboardRow::from_config_with_runtime_status(
                        p,
                        catalog_active,
                        config,
                        runtime_status,
                    )
                })
                .collect();
        rows.extend(custom_rows);
        let active_identity = config.active_provider_identity().ok();
        for row in codewhale_config::descriptors::provider_compatibility() {
            if row.kind == ProviderKind::Custom
                || rows.iter().any(|existing| existing.provider_id == row.id)
            {
                continue;
            }
            let active = active_identity
                .as_ref()
                .is_some_and(|identity| identity.key.as_str() == row.id);
            let configured = codewhale_runtime::config::provider_is_configured(
                row.kind,
                false,
                false,
                config.providers.as_ref().and_then(
                    |providers| codewhale_config::provider_config_table!(@read providers, row.id),
                ),
                false,
            );
            if active || configured {
                rows.push(ProviderDashboardRow::from_config_with_provider_id(
                    row.kind,
                    catalog_active,
                    config,
                    Some(row.id),
                    config.provider.as_deref(),
                    runtime_status,
                ));
            }
        }
        rows.extend(descriptor_dashboard_rows(active, config, runtime_status));
        scope::sort_rows(&mut rows);
        let selected_idx = rows
            .iter()
            .position(|row| row.is_active)
            .or_else(|| rows.iter().position(|row| row.provider == active))
            .unwrap_or(0);
        let show_all_providers = rows.get(selected_idx).is_some_and(|row| {
            !row.is_configured && suggested_provider_rank(&row.provider_id).is_none()
        });
        let view = scope::first_view(&rows);
        let mut picker = Self {
            route_config: config.clone(),
            rows,
            selected_idx,
            stage: Stage::List,
            list_usage: list_actions::ListUsage::default(),
            view,
            setup_mode: false,
            onboarding_mode: false,
            show_all_providers,
            toggle_row_selected: false,
            query: String::new(),
            search_mode: false,
            search_origin: None,
            api_key_input: String::new(),
            key_check: None,
            connection_check: None,
            key_page_opened: None,
            setup_screen: setup_screens::SetupScreen::default(),
            key_page_hitbox: RefCell::new(None),
            model_pick_connection_checked: false,
            suggested_model: None,
            key_entry_error: None,
            locale: Locale::En,
            subscription_auth_choice: SubscriptionAuthChoice::ApiKey,
            chatgpt_choice: 0,
            chatgpt_sign_out_selected: false,
            key_source: browser_sign_in::KeySource::Paste,
            browser_sign_in: None,
            key_env_var: None,
            key_from_browser: false,
            key_has_narrower_scope: false,
            external_consent_choice: ExternalConsentChoice::Disabled,
            external_revoke_return: Stage::List,
            pending_api_key: None,
            model_options: Vec::new(),
            model_search: Default::default(),
            model_selected_idx: 0,
            selected_model: None,
            selected_context_window: None,
            kimi_code_plan_tier: KimiCodePlanTier::Safe262k,
            stepfun_billing_route: StepfunBillingRoute::PayAsYouGo,
            pending_base_url: None,
            custom_provider_field: CustomProviderField::Name,
            custom_provider_id: String::new(),
            custom_provider_base_url: String::new(),
            custom_provider_model: String::new(),
            custom_provider_api_key_env: String::new(),
            custom_provider_descriptor: None,
            list_row_hitboxes: RefCell::new(Vec::new()),
            toggle_row_hitbox: RefCell::new(None),
            model_row_hitboxes: RefCell::new(Vec::new()),
            consent_row_hitboxes: RefCell::new(Vec::new()),
            choice_row_hitboxes: RefCell::new(Vec::new()),
            list_screen: list_view::ListScreen::default(),
            hovered_choice: None,
            last_choice_mouse_selected: None,
            hovered_list_idx: None,
            hovered_model_idx: None,
            hovered_consent_idx: None,
            last_list_mouse_selected: None,
            last_model_mouse_selected: None,
        };
        if nothing_chosen {
            picker.unmark_built_in_default();
        }
        picker.restore_memory(memory);
        picker
    }

    #[must_use]
    pub(crate) fn with_locale(mut self, locale: Locale) -> Self {
        self.locale = locale;
        self
    }

    fn tr(&self, id: MessageId) -> Cow<'static, str> {
        tr(self.locale, id)
    }

    /// Apply session-local request evidence after the static catalog rows are
    /// built. Saved credentials stay "not checked" until this snapshot proves
    /// success; a failed check remains visible and retryable with its reason.
    #[must_use]
    pub(crate) fn with_provider_health(mut self, health: &ProviderReadinessSnapshot) -> Self {
        for row in &mut self.rows {
            let Some(identity) = row.route_identity.as_ref() else {
                continue;
            };
            row.readiness = readiness_for(identity, row.credential_state, row.route_ok, health);
            if let Some(detail) = row.readiness.detail()
                && !row.messages.iter().any(|message| message == detail)
            {
                row.messages.push(detail.to_string());
            }
        }
        self
    }

    /// Restore browsing context from the last dismissed `/provider` picker.
    fn restore_memory(&mut self, memory: Option<&crate::tui::app::ProviderPickerMemory>) {
        let Some(memory) = memory else {
            return;
        };
        if memory.catalog_view {
            self.view = ProviderListView::Catalog;
        }
        if let Some(remembered_id) = memory.selected_provider_id.as_deref()
            && let Some(idx) = self
                .rows
                .iter()
                .position(|row| row.provider_id == remembered_id)
            && (self.row_visible(idx) || memory.catalog_view)
        {
            if memory.catalog_view {
                self.view = ProviderListView::Catalog;
                if !self.rows[idx].is_configured
                    && suggested_provider_rank(&self.rows[idx].provider_id).is_none()
                {
                    self.show_all_providers = true;
                }
            }
            self.selected_idx = idx;
        }
        if !self.rows.is_empty() && !self.row_visible(self.selected_idx) {
            self.selected_idx = (0..self.rows.len())
                .find(|idx| self.row_visible(*idx))
                .unwrap_or(0);
        }
    }

    /// Open the picker as a first-run/setup catalog: every built-in provider is
    /// visible, and an optional target is focused. Missing-auth targets open
    /// setup. ChatGPT always opens its account menu. Other configured/local
    /// targets stay on the list so Enter applies them normally.
    #[must_use]
    pub fn new_for_setup(
        active: impl Into<ActiveProvider>,
        target: Option<codewhale_config::ProviderId>,
        config: &Config,
        runtime_status: Option<ProviderRuntimeStatus>,
    ) -> Self {
        Self::new_for_setup_inner(active, target, config, runtime_status, true)
    }

    /// Open the named OpenAI-compatible form with DS4's keyless local
    /// defaults filled in. DS4 uses the existing transport, not a new adapter.
    #[must_use]
    pub fn new_for_ds4_setup(
        active: impl Into<ActiveProvider>,
        config: &Config,
        runtime_status: Option<ProviderRuntimeStatus>,
    ) -> Self {
        let mut picker = Self::new_with_runtime_status(active, config, runtime_status);
        picker.setup_mode = true;
        picker.enter_ds4_form();
        picker
    }

    /// Open the setup catalog for first-run/recovery onboarding (#4763).
    /// Identical to [`Self::new_for_setup`] except that a missing-auth
    /// `target` is only *focused*: onboarding must show the navigable
    /// provider list before it asks for a secret, so key/OAuth entry is
    /// reached by picking a row, never by opening straight into it.
    #[must_use]
    pub fn new_for_onboarding(
        active: impl Into<ActiveProvider>,
        target: Option<codewhale_config::ProviderId>,
        config: &Config,
        runtime_status: Option<ProviderRuntimeStatus>,
    ) -> Self {
        let mut picker = Self::new_for_setup_inner(active, target, config, runtime_status, false);
        picker.onboarding_mode = true;
        picker
    }

    fn new_for_setup_inner(
        active: impl Into<ActiveProvider>,
        target: Option<codewhale_config::ProviderId>,
        config: &Config,
        runtime_status: Option<ProviderRuntimeStatus>,
        key_entry_for_missing_auth: bool,
    ) -> Self {
        let mut picker = Self::new_with_runtime_status(active, config, runtime_status);
        // First-run setup shows the full provider catalog (hosted + local)
        // so a user can pick DeepSeek or any other API immediately. Local-only
        // is opt-in via "explore offline" and the L toggle. A local-first
        // default (introduced 2026-08-15) hid hosted providers behind a
        // keypress, which read as "only local models are supported."
        picker.view = ProviderListView::Catalog;
        picker.setup_mode = true;
        if let Some(target) = target.and_then(|key| {
            config
                .resolve_provider_selection_identity(key.as_str())
                .ok()
        }) && let Some(idx) = picker
            .rows
            .iter()
            .position(|row| row.identity.as_ref() == Some(&target))
        {
            picker.selected_idx = idx;
            if !picker.rows[idx].is_configured
                && suggested_provider_rank(&picker.rows[idx].provider_id).is_none()
            {
                picker.show_all_providers = true;
            }
            if key_entry_for_missing_auth
                && (!picker.selected_has_key()
                    || picker.selected_provider() == ProviderKind::OpenaiCodex)
            {
                picker.begin_setup();
            }
        }
        picker
    }

    /// Open the picker already focused on `target` in its key-entry stage —
    /// the missing-auth handoff (#3830): when a route switch is rejected for
    /// want of a key, drop the user straight onto that provider's key prompt
    /// instead of dead-ending with an error. Falls back to the normal list
    /// if the target has no row (e.g. an unknown custom id).
    #[must_use]
    /// Returns `None` when `target` has no picker row (an unknown/custom
    /// provider we could not focus or key-enter) so the caller can keep its
    /// honest error instead of opening a dead-end picker.
    pub fn new_for_missing_auth(
        active: impl Into<ActiveProvider>,
        target: &codewhale_runtime::config::ProviderIdentity,
        config: &Config,
        runtime_status: Option<ProviderRuntimeStatus>,
    ) -> Option<Self> {
        let mut picker = Self::new_showing(active, target, config, runtime_status)?;
        picker.begin_setup();
        Some(picker)
    }

    pub fn new_showing(
        active: impl Into<ActiveProvider>,
        target: &codewhale_runtime::config::ProviderIdentity,
        config: &Config,
        runtime_status: Option<ProviderRuntimeStatus>,
    ) -> Option<Self> {
        config.verify_provider_identity(target).ok()?;
        let mut picker = Self::new_with_runtime_status(active, config, runtime_status);
        let idx = picker
            .rows
            .iter()
            .position(|row| row.identity.as_ref() == Some(target))?;
        picker.selected_idx = idx;
        picker.view = ProviderListView::Catalog;
        if !picker.rows[idx].is_configured
            && suggested_provider_rank(&picker.rows[idx].provider_id).is_none()
        {
            picker.show_all_providers = true;
        }
        Some(picker)
    }

    fn catalog_collapsed(&self) -> bool {
        self.view == ProviderListView::Catalog
            && self.query.trim().is_empty()
            && !self.show_all_providers
    }

    fn hidden_catalog_provider_count(&self) -> usize {
        if !self.catalog_collapsed() {
            return 0;
        }
        self.rows
            .iter()
            .filter(|row| !row.is_configured && suggested_provider_rank(&row.provider_id).is_none())
            .count()
    }

    fn toggle_show_all_providers(&mut self) {
        if self.view != ProviderListView::Catalog || !self.query.trim().is_empty() {
            return;
        }
        let was_on_toggle = self.toggle_row_selected;
        self.show_all_providers = !self.show_all_providers;
        self.toggle_row_selected = false;
        if self.show_all_providers && was_on_toggle {
            if let Some(first_extra) = self.rows.iter().position(|row| {
                !row.is_configured && suggested_provider_rank(&row.provider_id).is_none()
            }) {
                self.selected_idx = first_extra;
            }
        } else if !self.rows.is_empty() && !self.row_visible(self.selected_idx) {
            self.selected_idx = (0..self.rows.len())
                .find(|idx| self.row_visible(*idx))
                .unwrap_or(0);
        }
    }

    fn row_visible(&self, idx: usize) -> bool {
        let query = self.query.trim();
        if !query.is_empty() {
            return self.rows[idx].matches_query(query, self.locale, self.view);
        }
        match self.view {
            ProviderListView::Catalog => {
                self.show_all_providers
                    || self.rows[idx].is_configured
                    || suggested_provider_rank(&self.rows[idx].provider_id).is_some()
            }
            ProviderListView::Configured => self.rows[idx].is_configured,
            ProviderListView::Local => {
                self.rows[idx]
                    .provider
                    .provider()
                    .credential_help()
                    .acquisition
                    == CredentialAcquisition::LocalOptional
            }
        }
    }

    #[cfg(test)]
    fn visible_row_count(&self) -> usize {
        (0..self.rows.len())
            .filter(|idx| self.row_visible(*idx))
            .count()
    }

    fn toggle_view(&mut self) {
        self.toggle_row_selected = false;
        self.view = match self.view {
            ProviderListView::Configured => {
                self.show_all_providers = true;
                ProviderListView::Catalog
            }
            ProviderListView::Catalog => ProviderListView::Configured,
            ProviderListView::Local => {
                self.show_all_providers = true;
                ProviderListView::Catalog
            }
        };
        if !self.rows.is_empty() && !self.row_visible(self.selected_idx) {
            self.selected_idx = (0..self.rows.len())
                .find(|idx| self.row_visible(*idx))
                .unwrap_or(0);
        }
    }

    fn show_local_routes(&mut self) {
        self.toggle_row_selected = false;
        self.view = ProviderListView::Local;
        self.search_mode = false;
        self.search_origin = None;
        self.query.clear();
        if !self.rows.is_empty() && !self.row_visible(self.selected_idx) {
            self.selected_idx = (0..self.rows.len())
                .find(|idx| self.row_visible(*idx))
                .unwrap_or(0);
        }
    }

    fn update_query(&mut self, next: String) {
        if self.query.is_empty() && !next.is_empty() {
            self.search_origin = self
                .rows
                .get(self.selected_idx)
                .map(|row| (row.provider_id.clone(), self.toggle_row_selected));
        }
        self.last_list_mouse_selected = None;
        self.hovered_list_idx = None;
        self.list_row_hitboxes.borrow_mut().clear();
        self.toggle_row_hitbox.borrow_mut().take();
        self.query = next;
        if self.query.is_empty()
            && let Some((provider_id, toggle)) = self.search_origin.take()
            && let Some(index) = self
                .rows
                .iter()
                .position(|row| row.provider_id == provider_id)
            && self.row_visible(index)
        {
            self.selected_idx = index;
            self.toggle_row_selected = toggle && self.last_row().is_some();
            return;
        }
        self.toggle_row_selected = false;
        self.selected_idx = self.visible_indices().first().copied().unwrap_or(0);
    }

    fn visible_indices(&self) -> Vec<usize> {
        if self.query.trim().is_empty() {
            return (0..self.rows.len())
                .filter(|&idx| self.row_visible(idx))
                .collect();
        }
        let mut matches: Vec<_> = self
            .rows
            .iter()
            .enumerate()
            .filter_map(|(idx, row)| {
                row.query_match_rank(&self.query, self.locale, self.view)
                    .map(|rank| (rank, idx))
            })
            .collect();
        matches.sort_unstable();
        matches.into_iter().map(|(_, idx)| idx).collect()
    }

    fn move_selection(&mut self, step: i64) {
        let visible = self.navigation_indices();
        let has_toggle = self.last_row().is_some();
        let slots = visible.len() + usize::from(has_toggle);
        if slots == 0 {
            return;
        }
        let current = if self.on_last_row() {
            visible.len()
        } else {
            visible
                .iter()
                .position(|&idx| idx == self.selected_idx)
                .unwrap_or(0)
        };
        let next = ((current as i64 + step).rem_euclid(slots as i64)) as usize;
        if has_toggle && next == visible.len() {
            self.toggle_row_selected = true;
        } else {
            self.toggle_row_selected = false;
            self.selected_idx = visible[next];
        }
    }

    fn move_up(&mut self) {
        self.move_selection(-1);
    }

    fn move_by_list_motion(&mut self, key: &KeyEvent) {
        let Some(motion) = list_nav::motion_while_typing(key) else {
            return;
        };
        match motion {
            Motion::Prev => self.move_selection(-1),
            Motion::Next => self.move_selection(1),
            Motion::PagePrev => self.move_selection_clamped(-(PROVIDER_PAGE as i64)),
            Motion::PageNext => self.move_selection_clamped(PROVIDER_PAGE as i64),
            Motion::First => self.select_first_visible(),
            Motion::Last => self.select_last_visible(),
            Motion::RegionPrev | Motion::RegionNext => {}
        }
    }

    fn move_selection_clamped(&mut self, step: i64) {
        let visible = self.navigation_indices();
        let has_toggle = self.last_row().is_some();
        let slots = visible.len() + usize::from(has_toggle);
        if slots == 0 {
            return;
        }
        let current = if self.on_last_row() {
            visible.len()
        } else {
            visible
                .iter()
                .position(|&idx| idx == self.selected_idx)
                .unwrap_or(0)
        };
        let target = (current as i64 + step).clamp(0, (slots - 1) as i64) as usize;
        if has_toggle && target == visible.len() {
            self.toggle_row_selected = true;
        } else {
            self.toggle_row_selected = false;
            self.selected_idx = visible[target];
        }
    }

    fn select_first_visible(&mut self) {
        self.toggle_row_selected = false;
        if let Some(&index) = self.navigation_indices().first() {
            self.selected_idx = index;
        }
    }

    fn select_last_visible(&mut self) {
        if self.last_row().is_some() {
            self.toggle_row_selected = true;
            return;
        }
        self.toggle_row_selected = false;
        if let Some(&index) = self.navigation_indices().last() {
            self.selected_idx = index;
        }
    }

    fn move_down(&mut self) {
        self.move_selection(1);
    }

    fn selected_provider(&self) -> ProviderKind {
        self.rows[self.selected_idx].provider
    }

    #[cfg(test)]
    fn selected_provider_id(&self) -> Option<String> {
        self.rows[self.selected_idx]
            .identity
            .as_ref()
            .and_then(|identity| identity.persisted_id().map(str::to_string))
    }

    fn selected_identity(&self) -> Option<ProviderIdentity> {
        let identity = self.rows[self.selected_idx].identity.as_ref()?;
        self.route_config.verify_provider_identity(identity).ok()?;
        Some(identity.clone())
    }

    fn selected_has_key(&self) -> bool {
        if self.selected_identity().is_none() {
            return false;
        }
        if self.selected_provider() == ProviderKind::OpenaiCodex {
            return self.chatgpt_signed_in();
        }
        matches!(
            self.rows[self.selected_idx].credential_state,
            CredentialState::Saved
                | CredentialState::ExternalConsent
                | CredentialState::ImportedToken
                | CredentialState::NoAuth
                | CredentialState::Local
                | CredentialState::Legacy
        )
    }

    fn selected_route_allows_setup(&self) -> bool {
        self.selected_route_is_valid()
            || (self.selected_provider() == ProviderKind::OpencodeGo
                && (!self.selected_has_key() || self.selected_credential_rejected())
                && self
                    .selected_identity()
                    .is_some_and(|id| !self.route_config.provider_uses_custom_endpoint(&id)))
    }

    fn selected_route_is_valid(&self) -> bool {
        self.rows[self.selected_idx].route_ok
    }

    /// The provider refused this row's credential in this session. Enter
    /// then asks for a new key instead of reusing the refused one, which
    /// only loops back into the same rejection.
    fn selected_credential_rejected(&self) -> bool {
        matches!(
            self.rows[self.selected_idx].readiness,
            ResolvedProviderReadiness::SavedLastCheckFailed {
                category: codewhale_error_taxonomy::ErrorCategory::Authentication,
                ..
            }
        )
    }

    fn enter_key_entry(&mut self) {
        self.stage = Stage::KeyEntry;
        self.forget_key_draft();
        self.browser_sign_in = None;
        self.key_check = None;
        self.key_page_opened = None;
        self.setup_screen.more_help = false;
        self.key_entry_error = None;
        self.pending_api_key = None;
        self.pending_base_url = None;
        self.model_options.clear();
        self.model_selected_idx = 0;
        self.selected_model = None;
    }

    fn offers_subscription_choice(&self) -> bool {
        matches!(
            self.selected_provider(),
            ProviderKind::Xai | ProviderKind::Mistral
        )
    }

    /// Start guided setup for the selected row. Providers that bill on more
    /// than one endpoint choose the route first so the key is validated
    /// against the endpoint it will actually be saved for (#4526).
    fn begin_setup(&mut self) {
        if self.offers_subscription_choice() {
            self.enter_subscription_auth_choice();
        } else if self.selected_provider() == ProviderKind::OpenaiCodex {
            self.enter_chatgpt_auth_choice();
        } else if self.browser_sign_in_spec().is_some() {
            self.enter_key_source_choice();
        } else if self.stepfun_billing_route_applies() {
            self.enter_stepfun_billing_route();
        } else {
            self.enter_key_entry();
        }
    }

    fn chatgpt_signed_in(&self) -> bool {
        self.selected_provider() == ProviderKind::OpenaiCodex
            && matches!(
                self.rows[self.selected_idx].key_place,
                list_view::KeyPlace::SignedIn(_)
            )
    }

    fn set_chatgpt_stage(&mut self, stage: Stage) {
        self.choice_row_hitboxes.get_mut().clear();
        self.chatgpt_sign_out_selected = false;
        self.stage = stage;
    }

    fn enter_chatgpt_auth_choice(&mut self) {
        self.set_chatgpt_stage(Stage::ChatgptAuthChoice);
        self.chatgpt_choice = 0;
        self.api_key_input.clear();
        self.key_entry_error = None;
        self.pending_api_key = None;
    }

    fn enter_subscription_auth_choice(&mut self) {
        self.subscription_auth_choice = SubscriptionAuthChoice::ApiKey;
        self.stage = Stage::SubscriptionAuthChoice;
        self.api_key_input.clear();
        self.key_entry_error = None;
        self.pending_api_key = None;
    }

    fn move_subscription_auth_choice(&mut self) {
        self.subscription_auth_choice = match self.subscription_auth_choice {
            SubscriptionAuthChoice::ApiKey => SubscriptionAuthChoice::Account,
            SubscriptionAuthChoice::Account => SubscriptionAuthChoice::ApiKey,
        };
    }

    fn stepfun_billing_route_applies(&self) -> bool {
        self.rows
            .get(self.selected_idx)
            .is_some_and(|row| stepfun_route_is_selectable(row.provider, &row.base_url))
    }

    fn enter_stepfun_billing_route(&mut self) {
        // Preselect whatever the row already resolves to so re-running setup
        // on a configured Step Plan route does not default back to PAYG.
        self.stepfun_billing_route = if codewhale_engine::pricing::billing_surface_for_route(
            ProviderKind::Stepfun,
            Some(&self.rows[self.selected_idx].base_url),
        ) == Some(
            codewhale_engine::pricing::STEPFUN_PLAN_BILLING_SURFACE,
        ) {
            StepfunBillingRoute::StepPlan
        } else {
            StepfunBillingRoute::PayAsYouGo
        };
        self.stage = Stage::StepfunBillingRoute;
    }

    fn apply_stepfun_billing_route(&mut self) {
        let base_url = self.stepfun_billing_route.base_url().to_string();
        self.enter_key_entry();
        self.rows[self.selected_idx].base_url.clone_from(&base_url);
        self.pending_base_url = Some(base_url);
    }

    fn selected_external_consent_target(
        &self,
    ) -> Option<(
        codewhale_config::ProviderKind,
        codewhale_config::ExternalCredentialSource,
        std::path::PathBuf,
    )> {
        external_consent_target_for_provider(self.selected_provider())
    }

    fn enter_external_consent_choice(&mut self) {
        // Capability only (#5772): the candidate path stays unresolved until
        // the user picks ReadOnly and the confirmation discloses it.
        if provider_supports_external_consent(self.selected_provider()) {
            self.external_consent_choice = ExternalConsentChoice::Disabled;
            self.stage = Stage::ExternalConsentChoice;
        }
    }

    fn move_external_consent_choice(&mut self, delta: isize) {
        let index = match self.external_consent_choice {
            ExternalConsentChoice::Disabled => 0,
            ExternalConsentChoice::ReadOnly => 1,
            ExternalConsentChoice::ManagedUnavailable => 2,
        };
        self.external_consent_choice = match (index as isize + delta).rem_euclid(3) {
            0 => ExternalConsentChoice::Disabled,
            1 => ExternalConsentChoice::ReadOnly,
            _ => ExternalConsentChoice::ManagedUnavailable,
        };
    }

    fn build_external_consent_event(&self) -> Option<ViewEvent> {
        let (provider, source, path) = self.selected_external_consent_target()?;
        Some(ViewEvent::ProviderPickerExternalConsentConfirmed {
            provider: self.selected_provider(),
            consent_provider: provider,
            source,
            path,
        })
    }

    /// Open the guided flow on the model-pick stage after a key has been
    /// live-validated (#3875). The key stays in memory only until confirm.
    #[must_use]
    pub fn new_for_model_pick_after_validation(
        active: impl Into<ActiveProvider>,
        target: &codewhale_runtime::config::ProviderIdentity,
        config: &Config,
        runtime_status: Option<ProviderRuntimeStatus>,
        api_key: String,
        base_url: Option<String>,
    ) -> Option<Self> {
        config.verify_provider_identity(target).ok()?;
        let mut picker = Self::new_with_runtime_status(active, config, runtime_status);
        let idx = picker
            .rows
            .iter()
            .position(|row| row.identity.as_ref() == Some(target))?;
        picker.selected_idx = idx;
        picker.view = ProviderListView::Catalog;
        picker.pending_api_key = Some(api_key);
        // The wizard's endpoint choice survives the validation round-trip so
        // confirm persists exactly the route the key was verified against.
        if let Some(base_url) = base_url {
            picker.rows[idx].base_url.clone_from(&base_url);
            picker.pending_base_url = Some(base_url);
        }
        picker.api_key_input.clear();
        picker.key_entry_error = None;
        picker.enter_model_pick();
        Some(picker)
    }

    pub(crate) fn select_verified_model(
        &mut self,
        preferred: Option<&str>,
        verified: Option<&std::collections::BTreeSet<String>>,
        connection_checked: bool,
    ) {
        self.reset_model_search();
        self.model_pick_connection_checked = connection_checked;
        if let Some(listed) = verified {
            self.model_options.retain(|model| listed.contains(model));
        }
        self.model_selected_idx = [preferred, self.selected_model.as_deref()]
            .into_iter()
            .flatten()
            .find_map(|candidate| {
                self.model_options
                    .iter()
                    .position(|model| model == candidate)
            })
            .unwrap_or(0);
        self.selected_model = self.model_options.get(self.model_selected_idx).cloned();
        self.suggested_model.clone_from(&self.selected_model);
    }

    pub(crate) fn has_model_choices(&self) -> bool {
        !self.model_options.is_empty()
    }

    fn enter_model_pick(&mut self) {
        self.reset_model_search();
        self.model_pick_connection_checked = false;
        self.stage = Stage::ModelPick;
        self.selected_context_window = None;
        let provider = self.selected_provider();
        let route = &self.rows[self.selected_idx].default_route;
        let base_url = &self.rows[self.selected_idx].base_url;
        let kimi_code_k3 = codewhale_runtime::config::is_exact_kimi_code_k3_route(
            provider,
            base_url,
            &route.wire_model,
        ) || codewhale_runtime::config::is_kimi_code_k31_route(
            provider,
            base_url,
            &route.wire_model,
        );
        // Recovery must restore the configured wire route, not replace bare
        // K3 (or a K3.1 membership spelling) with whichever generic Moonshot
        // catalog entry happens to sort first. Keep this route-local; the
        // membership ids are intentionally not added to the global Moonshot
        // catalog.
        let preferred = if kimi_code_k3 {
            route.wire_model.clone()
        } else {
            route.logical_model.clone()
        };
        let row = &self.rows[self.selected_idx];
        let mut models = codewhale_engine::provider_lake::configured_catalog_models_for_route(
            &self.route_config,
            provider,
            &row.provider_id,
            &row.base_url,
        );
        if kimi_code_k3
            && !preferred.trim().is_empty()
            && !models
                .iter()
                .any(|model| model.eq_ignore_ascii_case(preferred.trim()))
        {
            models.push(preferred.clone());
        }
        if provider != ProviderKind::OpenaiCodex
            && models.is_empty()
            && !preferred.trim().is_empty()
        {
            models.push(preferred.clone());
        }
        // Without a live roster the list is catalog rows, which can still name
        // a compatibility alias this route rewrites to another id (DeepSeek's
        // retired `deepseek-chat` -> `deepseek-v4-flash`). Offering both shows
        // one model twice under a name the provider no longer serves; keep
        // the id the route actually sends whenever that id is also listed.
        let base_url = self.rows[self.selected_idx].base_url.clone();
        let wire = |model: &str| {
            codewhale_config::route::resolve_model(provider, model, Some(&base_url))
                .map_or_else(|_| model.trim().to_string(), |resolved| resolved.wire_id)
        };
        let listed: Vec<String> = models.clone();
        models.retain(|model| {
            let target = wire(model);
            target == model.trim() || !listed.contains(&target)
        });
        let preferred_wire = wire(&preferred);
        let (selected, selected_model) =
            select_preferred_model_option(&models, preferred.trim(), preferred_wire.trim());
        self.model_options = models;
        self.model_selected_idx = selected.min(self.model_options.len().saturating_sub(1));
        self.suggested_model.clone_from(&selected_model);
        self.selected_model = selected_model;
    }

    fn selected_kimi_code_k3(&self) -> bool {
        let Some(model) = self.selected_model.as_deref() else {
            return false;
        };
        codewhale_runtime::config::is_exact_kimi_code_bare_k3_route(
            self.selected_provider(),
            &self.rows[self.selected_idx].base_url,
            model,
        )
    }

    fn enter_plan_tier(&mut self) {
        self.stage = Stage::PlanTier;
        self.kimi_code_plan_tier = KimiCodePlanTier::Safe262k;
    }

    fn apply_plan_tier(&mut self) -> ViewAction {
        self.selected_context_window = Some(match self.kimi_code_plan_tier {
            KimiCodePlanTier::Safe262k => codewhale_models::KIMI_CODE_K3_CONTEXT_WINDOW_TOKENS,
            KimiCodePlanTier::OneMillion => 1_048_576,
        });
        self.build_setup_confirmed_event()
            .map(ViewAction::EmitAndClose)
            .unwrap_or(ViewAction::None)
    }

    fn build_setup_confirmed_event(&self) -> Option<ViewEvent> {
        let api_key = self.pending_api_key.as_ref()?.trim();
        if api_key.is_empty() {
            return None;
        }
        let model = self
            .selected_model
            .as_ref()
            .map(|value| value.trim())
            .filter(|value| !value.is_empty())?;
        Some(ViewEvent::ProviderPickerSetupConfirmed {
            pin_model: self.suggested_model.as_deref() != Some(model),
            identity: self.selected_identity()?,
            api_key: api_key.to_string(),
            model: model.to_string(),
            context_window: self.selected_context_window,
            base_url: self.pending_base_url.clone(),
        })
    }

    /// Open the custom-provider form with whatever a known host already
    /// pins, leaving the cursor on the first field the user still has to
    /// decide. Every entry point into `Stage::CustomForm` goes through here.
    fn prefill_custom_form(
        &mut self,
        provider_id: &str,
        base_url: &str,
        model: &str,
        api_key_env: &str,
        field: CustomProviderField,
    ) {
        self.stage = Stage::CustomForm;
        self.custom_provider_field = field;
        self.custom_provider_id = provider_id.to_string();
        self.custom_provider_base_url = base_url.to_string();
        self.custom_provider_model = model.to_string();
        self.custom_provider_api_key_env = api_key_env.to_string();
        self.custom_provider_descriptor = None;
    }

    fn enter_custom_form(&mut self) {
        self.prefill_custom_form("", "", "", "", CustomProviderField::Name);
    }

    /// A bundled descriptor row (#6289) is set up as the named custom
    /// provider it describes: the JSON pins id, endpoint, bootstrap model and
    /// credential env var, so the only field left is which env var holds the
    /// key. Submitting writes `[providers.<id>]` through the same path a
    /// hand-entered custom provider uses.
    fn enter_descriptor_form(&mut self, descriptor: ProviderDescriptor) {
        self.prefill_custom_form(
            &descriptor.id,
            &descriptor.base_url,
            &descriptor.default_model,
            &descriptor.api_key_env,
            CustomProviderField::ApiKeyEnv,
        );
        self.custom_provider_descriptor = Some(descriptor);
    }

    fn enter_ds4_form(&mut self) {
        self.prefill_custom_form(
            DS4_PROVIDER_ID,
            DS4_BASE_URL,
            DS4_DEFAULT_MODEL,
            "",
            CustomProviderField::ApiKeyEnv,
        );
    }

    fn enter_lm_studio_form(&mut self) {
        // LM Studio model identifiers depend on what the user has loaded, so
        // leave the model editable instead of guessing a stale default.
        self.prefill_custom_form(
            LM_STUDIO_PROVIDER_ID,
            LM_STUDIO_BASE_URL,
            "",
            "",
            CustomProviderField::Model,
        );
    }

    fn custom_form_field_mut(&mut self) -> &mut String {
        match self.custom_provider_field {
            CustomProviderField::Name => &mut self.custom_provider_id,
            CustomProviderField::BaseUrl => &mut self.custom_provider_base_url,
            CustomProviderField::Model => &mut self.custom_provider_model,
            CustomProviderField::ApiKeyEnv => &mut self.custom_provider_api_key_env,
        }
    }

    fn custom_form_field_value(&self, field: CustomProviderField) -> &str {
        match field {
            CustomProviderField::Name => &self.custom_provider_id,
            CustomProviderField::BaseUrl => &self.custom_provider_base_url,
            CustomProviderField::Model => &self.custom_provider_model,
            CustomProviderField::ApiKeyEnv => &self.custom_provider_api_key_env,
        }
    }

    fn advance_custom_field(&mut self) {
        self.custom_provider_field = match self.custom_provider_field {
            CustomProviderField::Name => CustomProviderField::BaseUrl,
            CustomProviderField::BaseUrl => CustomProviderField::Model,
            CustomProviderField::Model => CustomProviderField::ApiKeyEnv,
            CustomProviderField::ApiKeyEnv => CustomProviderField::ApiKeyEnv,
        };
    }

    fn retreat_custom_field(&mut self) {
        self.custom_provider_field = match self.custom_provider_field {
            CustomProviderField::Name => CustomProviderField::Name,
            CustomProviderField::BaseUrl => CustomProviderField::Name,
            CustomProviderField::Model => CustomProviderField::BaseUrl,
            CustomProviderField::ApiKeyEnv => CustomProviderField::Model,
        };
    }

    fn build_custom_provider_event(&self) -> Option<ViewEvent> {
        let provider_id = self.custom_provider_id.trim();
        let base_url = self.custom_provider_base_url.trim();
        if provider_id.is_empty() || base_url.is_empty() {
            return None;
        }
        let model = non_empty_string(&self.custom_provider_model);
        let api_key_env = non_empty_string(&self.custom_provider_api_key_env);
        Some(ViewEvent::ProviderPickerCustomProviderSubmitted {
            provider_id: provider_id.to_string(),
            base_url: base_url.to_string(),
            model,
            api_key_env,
        })
    }

    fn env_var_for(provider: ProviderKind) -> String {
        provider.provider().env_vars().join(" / ")
    }

    /// Rows visible under the current `view` filter (#3830), as
    /// `(original_index, row)` pairs so callers can still compare against
    /// `self.selected_idx`.
    fn filtered_rows(&self) -> Vec<(usize, &ProviderDashboardRow)> {
        self.visible_indices()
            .into_iter()
            .map(|idx| (idx, &self.rows[idx]))
            .collect()
    }

    fn render_external_consent_choice(&self, area: Rect, buf: &mut Buffer) {
        let provider_name = self.rows[self.selected_idx].display_name.clone();
        let (inner, _) = render_rounded_card(
            area,
            buf,
            SurfaceFrame::new(
                self.tr(MessageId::ProviderExternalChoiceTitle)
                    .replace("{provider}", &provider_name),
            )
            .right_pill("Gate 1/2", Style::default().fg(palette::TEXT_MUTED)),
        );
        let content = render_modal_footer(
            inner,
            buf,
            &[
                ActionHint::new("↑↓", self.tr(MessageId::ProviderExternalActionChoose)),
                ActionHint::new("Enter", self.tr(MessageId::SetupActionContinue)),
                ActionHint::new("Esc", self.tr(MessageId::SetupActionBack)),
            ],
        );
        self.consent_row_hitboxes.borrow_mut().clear();
        let selected = self.external_consent_choice;
        let options = [
            (
                ExternalConsentChoice::Disabled,
                '1',
                self.tr(MessageId::ProviderExternalDisabledLabel),
                self.tr(MessageId::ProviderExternalDisabledDetail),
            ),
            (
                ExternalConsentChoice::ReadOnly,
                '2',
                self.tr(MessageId::ProviderExternalReadOnlyLabel),
                self.tr(MessageId::ProviderExternalReadOnlyDetail),
            ),
            (
                ExternalConsentChoice::ManagedUnavailable,
                '3',
                self.tr(MessageId::ProviderExternalManagedLabel),
                self.tr(MessageId::ProviderExternalManagedDetail),
            ),
        ];
        let mut lines = vec![Line::from(Span::styled(
            self.tr(MessageId::ProviderExternalGateOneHeading),
            Style::default()
                .fg(palette::TEXT_PRIMARY)
                .add_modifier(Modifier::BOLD),
        ))];
        for (slot, (choice, digit, label, detail)) in options.iter().enumerate() {
            let is_selected = selected == *choice;
            let is_hovered = self.hovered_consent_idx == Some(slot);
            let marker = codewhale_tui_kit::glyphs::selection_marker(is_selected);
            let label_style = if is_selected {
                menu_style::selected_row_style_with_fg(palette::WHALE_ACTION)
            } else if is_hovered {
                menu_style::hovered_row_style()
            } else {
                Style::default().fg(palette::TEXT_PRIMARY)
            };
            let mut label_line = Line::from(vec![
                Span::styled(format!("{marker} {digit}. {label}"), label_style),
                Span::styled(
                    format!(" · {detail}"),
                    if is_selected {
                        menu_style::selected_row_bg_style().fg(palette::SELECTION_TEXT)
                    } else {
                        Style::default().fg(palette::TEXT_MUTED)
                    },
                ),
            ]);
            if is_selected {
                label_line.style = menu_style::selected_row_bg_style();
            }
            lines.push(label_line);
            let row_y = content.y.saturating_add(1 + slot as u16);
            self.consent_row_hitboxes
                .borrow_mut()
                .push((Rect::new(content.x, row_y, content.width, 1), slot));
        }
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            self.tr(MessageId::ProviderExternalChoiceIntro),
            Style::default().fg(palette::TEXT_MUTED),
        )));
        lines.push(Line::from(Span::styled(
            self.tr(MessageId::ProviderExternalChoiceContinue)
                .replace("{key}", "Enter"),
            Style::default().fg(palette::TEXT_MUTED),
        )));
        Paragraph::new(lines)
            .wrap(Wrap { trim: true })
            .render(content, buf);
    }

    fn render_external_consent_confirm(&self, area: Rect, buf: &mut Buffer) {
        let Some((provider, source, path)) = self.selected_external_consent_target() else {
            return;
        };
        let (inner, _) = render_rounded_card(
            area,
            buf,
            SurfaceFrame::new(self.tr(MessageId::ProviderExternalConfirmTitle))
                .right_pill("Gate 2/2", Style::default().fg(palette::TEXT_MUTED)),
        );
        let content = render_modal_footer(
            inner,
            buf,
            &[
                ActionHint::new("Enter", self.tr(MessageId::ProviderExternalActionGrant)),
                ActionHint::new("Esc", self.tr(MessageId::SetupActionCancel)),
            ],
        );
        let provider_label = self.tr(MessageId::RouteProviderLabel);
        let route_label = self.tr(MessageId::ProviderExternalRouteLabel);
        let owner_label = self.tr(MessageId::ProviderExternalOwnerLabel);
        let exact_path_label = self.tr(MessageId::ProviderExternalExactPathLabel);
        let semantics_label = self.tr(MessageId::ProviderExternalSemanticsLabel);
        let revoke_label = self.tr(MessageId::ProviderExternalRevokeLabel);
        let row = &self.rows[self.selected_idx];
        Paragraph::new(vec![
            Line::from(Span::styled(
                "Gate 2 of 2 · review before granting",
                Style::default()
                    .fg(palette::TEXT_PRIMARY)
                    .add_modifier(Modifier::BOLD),
            )),
            Line::from(""),
            Line::from(format!("{provider_label}: {}", provider.as_str())),
            Line::from(format!(
                "{route_label}: {} · {}",
                row.base_url, row.default_route.logical_model
            )),
            Line::from(format!(
                "{owner_label}: {} ({})",
                source.owner_label(),
                source.as_str()
            )),
            Line::from(format!(
                "{exact_path_label}: {}",
                codewhale_config::quote_os_path(&path)
            )),
            Line::from(""),
            Line::from(format!(
                "{semantics_label}: {}.",
                self.tr(MessageId::ProviderExternalReadOnlySemantics)
            )),
            Line::from(self.tr(MessageId::ProviderExternalCustodyLine).into_owned()),
            Line::from(
                self.tr(MessageId::ProviderExternalBillingLine)
                    .replace("{owner}", source.owner_label()),
            ),
            Line::from(self.tr(MessageId::ProviderExternalRejectUnsafe)),
            Line::from(
                self.tr(MessageId::ProviderExternalRevokeScope)
                    .replace("{owner}", source.owner_label()),
            ),
            Line::from(format!(
                "{revoke_label}: codewhale auth external-revoke --provider {}",
                provider.as_str()
            )),
        ])
        .wrap(Wrap { trim: false })
        .render(content, buf);
    }

    fn render_external_consent_revoke_confirm(&self, area: Rect, buf: &mut Buffer) {
        let provider_name = self.rows[self.selected_idx].display_name.clone();
        let (inner, _) = render_rounded_card(
            area,
            buf,
            SurfaceFrame::new(self.tr(MessageId::ProviderExternalRevokeConfirmTitle)).right_pill(
                self.tr(MessageId::ProviderExternalRevokeLabel),
                Style::default().fg(palette::STATUS_WARNING),
            ),
        );
        let content = render_modal_footer(
            inner,
            buf,
            &[
                ActionHint::new("Enter", self.tr(MessageId::ProviderExternalActionRevoke)),
                ActionHint::new("Esc", self.tr(MessageId::SetupActionBack)),
            ],
        );
        let provider_label = self.tr(MessageId::RouteProviderLabel);
        let owner = self
            .rows
            .get(self.selected_idx)
            .and_then(|row| row.external_credential_status.as_ref())
            .map(|status| status.owner)
            .unwrap_or(self.selected_provider().provider().display_name());
        Paragraph::new(vec![
            Line::from(format!("{provider_label}: {provider_name}")),
            Line::from(
                self.tr(MessageId::ProviderExternalRevokeScope)
                    .replace("{owner}", owner),
            ),
        ])
        .wrap(Wrap { trim: false })
        .render(content, buf);
    }

    fn render_custom_form(&self, area: Rect, buf: &mut Buffer) {
        let (inner, _) = render_rounded_card(
            area,
            buf,
            SurfaceFrame::new("Custom provider").right_pill(
                "OpenAI-compatible",
                Style::default().fg(palette::TEXT_MUTED),
            ),
        );

        let content = render_modal_footer(
            inner,
            buf,
            &[
                ActionHint::new("Tab/↑↓", "field"),
                ActionHint::new("Enter", "next/save"),
                ActionHint::new("Esc", "back"),
            ],
        );
        let layout = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(1),
                Constraint::Length(1),
                Constraint::Length(1),
                Constraint::Length(1),
                Constraint::Length(1),
                Constraint::Min(0),
            ])
            .split(content);

        let hint = self.tr(MessageId::ProviderCustomFormHint).into_owned();
        Paragraph::new(Line::from(Span::styled(
            hint,
            Style::default().fg(palette::TEXT_MUTED),
        )))
        .wrap(Wrap { trim: true })
        .render(layout[0], buf);

        self.render_custom_form_field(layout[1], buf, CustomProviderField::Name, "Name", "acme_ai");
        self.render_custom_form_field(
            layout[2],
            buf,
            CustomProviderField::BaseUrl,
            &self.tr(MessageId::ProviderCustomFormBaseUrl),
            "https://api.example.com/v1",
        );
        self.render_custom_form_field(
            layout[3],
            buf,
            CustomProviderField::Model,
            &self.tr(MessageId::ProviderCustomFormModel),
            "optional",
        );
        self.render_custom_form_field(
            layout[4],
            buf,
            CustomProviderField::ApiKeyEnv,
            "API key env",
            "optional",
        );
        if let Some(descriptor) = &self.custom_provider_descriptor {
            Paragraph::new(descriptor_help_lines(descriptor))
                .wrap(Wrap { trim: true })
                .render(layout[5], buf);
        }
    }

    fn render_custom_form_field(
        &self,
        area: Rect,
        buf: &mut Buffer,
        field: CustomProviderField,
        label: &str,
        placeholder: &str,
    ) {
        let selected = self.custom_provider_field == field;
        let marker = codewhale_tui_kit::glyphs::selection_marker(selected);
        let value = self.custom_form_field_value(field);
        let display = if value.is_empty() { placeholder } else { value };
        let accent = active_modal_accent_color();
        let caret = if crate::tui::color_compat::ascii_safe_enabled() {
            "_"
        } else {
            "▏"
        };
        let value_style = if selected {
            menu_style::selected_row_style_with_fg(palette::SELECTION_TEXT)
        } else if value.is_empty() {
            Style::default().fg(palette::TEXT_MUTED)
        } else {
            Style::default().fg(palette::TEXT_PRIMARY)
        };
        let label_style = if selected {
            menu_style::selected_row_style_with_fg(accent)
        } else {
            Style::default().fg(palette::TEXT_MUTED)
        };
        let mut spans = vec![
            Span::styled(marker, label_style),
            Span::styled(" ", label_style),
            Span::styled(
                format!(
                    "{} ",
                    codewhale_tui_kit::ui_text::pad_to_display_width(label, 12)
                ),
                label_style,
            ),
            Span::styled(
                codewhale_tui_kit::ui_text::truncate_line_to_width(
                    display,
                    usize::from(area.width).saturating_sub(17),
                ),
                value_style,
            ),
        ];
        if selected {
            spans.push(Span::styled(caret, label_style));
            buf.set_style(area, menu_style::selected_row_bg_style());
        }
        let mut line = Line::from(spans);
        if selected {
            line.style = menu_style::selected_row_bg_style();
        }
        Paragraph::new(line).render(area, buf);
    }

    /// Slice D two-pane pointer support: hover is advisory (it never moves
    /// the keyboard selection) and renders with the shared
    /// [`codewhale_tui_kit::menu_style::hovered_row_style`] primitive; click selects
    /// and a second click activates, mirroring the model picker rhythm.
    fn list_hit_at(&self, mouse: MouseEvent) -> Option<usize> {
        let pos = Position::new(mouse.column, mouse.row);
        self.list_row_hitboxes
            .borrow()
            .iter()
            .find_map(|(rect, idx)| rect.contains(pos).then_some(*idx))
    }

    fn model_hit_at(&self, mouse: MouseEvent) -> Option<usize> {
        let pos = Position::new(mouse.column, mouse.row);
        self.model_row_hitboxes
            .borrow()
            .iter()
            .find_map(|(rect, idx)| rect.contains(pos).then_some(*idx))
    }

    fn consent_hit_at(&self, mouse: MouseEvent) -> Option<usize> {
        let pos = Position::new(mouse.column, mouse.row);
        self.consent_row_hitboxes
            .borrow()
            .iter()
            .find_map(|(rect, slot)| rect.contains(pos).then_some(*slot))
    }

    fn advance_from_model_pick(&mut self) -> ViewAction {
        if !self
            .matching_model_indices()
            .contains(&self.model_selected_idx)
        {
            return ViewAction::None;
        }
        self.selected_model = self.model_options.get(self.model_selected_idx).cloned();
        if self.selected_kimi_code_k3() {
            self.enter_plan_tier();
            ViewAction::None
        } else {
            self.build_setup_confirmed_event()
                .map(ViewAction::EmitAndClose)
                .unwrap_or(ViewAction::None)
        }
    }

    fn click_model_row(&mut self, mouse: MouseEvent) -> ViewAction {
        let Some(idx) = self.model_hit_at(mouse) else {
            return ViewAction::None;
        };
        if !self.matching_model_indices().contains(&idx) {
            return ViewAction::None;
        }
        let advance = self.last_model_mouse_selected == Some(idx) && self.model_selected_idx == idx;
        self.model_selected_idx = idx.min(self.model_options.len().saturating_sub(1));
        self.selected_model = self.model_options.get(self.model_selected_idx).cloned();
        self.last_model_mouse_selected = Some(idx);
        if advance {
            self.advance_from_model_pick()
        } else {
            ViewAction::None
        }
    }

    fn click_consent_row(&mut self, mouse: MouseEvent) {
        let Some(slot) = self.consent_hit_at(mouse) else {
            return;
        };
        // Single click chooses; Enter still commits, so a stray click can
        // never grant or revoke access by itself.
        self.external_consent_choice = match slot {
            0 => ExternalConsentChoice::Disabled,
            1 => ExternalConsentChoice::ReadOnly,
            _ => ExternalConsentChoice::ManagedUnavailable,
        };
    }
}

impl ProviderPickerView {
    fn picker_key(&mut self, key: KeyEvent) -> ViewAction {
        self.last_choice_mouse_selected = None;
        self.hovered_choice = None;
        if let Some(action) = self.connection_check_key(key) {
            return action;
        }
        if let Some(action) = self.list_overlay_key(key) {
            return action;
        }
        if self.move_in_shelf(key) {
            return ViewAction::None;
        }
        let bare = key.modifiers.is_empty() || key.modifiers == KeyModifiers::SHIFT;
        let shortcut = !self.onboarding_mode
            && (key.modifiers.difference(KeyModifiers::SHIFT) == KeyModifiers::ALT
                || (!self.search_mode
                    && self.query.is_empty()
                    && bare
                    && matches!(key.code, KeyCode::Char(c) if c.is_ascii_uppercase() || key.modifiers == KeyModifiers::SHIFT)));
        match self.stage {
            Stage::List => match key.code {
                _ if crate::tui::shell_key_routing::is_tool_details_shortcut(&key) => {
                    self.open_provider_details()
                }
                KeyCode::Char('/') if bare && !self.search_mode && self.query.is_empty() => {
                    self.search_mode = true;
                    ViewAction::None
                }
                KeyCode::Esc if self.search_mode || !self.query.is_empty() => {
                    self.search_mode = false;
                    self.update_query(String::new());
                    ViewAction::None
                }
                KeyCode::Esc => ViewAction::EmitAndClose(ViewEvent::ProviderPickerDismissed {
                    catalog_view: self.view == ProviderListView::Catalog,
                    selected_provider_id: self
                        .rows
                        .get(self.selected_idx)
                        .map(|row| row.provider_id.clone()),
                }),
                // Use typing-safe list navigation while filtering (#6290).
                KeyCode::Up
                | KeyCode::Down
                | KeyCode::PageUp
                | KeyCode::PageDown
                | KeyCode::Home
                | KeyCode::End
                    if key.modifiers.is_empty() =>
                {
                    self.move_by_list_motion(&key);
                    ViewAction::None
                }
                KeyCode::Tab
                    if key.modifiers.is_empty()
                        && self.view == ProviderListView::Catalog
                        && self.query.trim().is_empty() =>
                {
                    self.toggle_show_all_providers();
                    ViewAction::None
                }
                KeyCode::Char(' ')
                    if key.modifiers.is_empty() && self.on_last_row() && !self.search_mode =>
                {
                    self.open_last_row();
                    ViewAction::None
                }
                KeyCode::Enter if self.on_last_row() => {
                    self.open_last_row();
                    ViewAction::None
                }
                KeyCode::Enter => self.activate_selected_row(),
                KeyCode::Char('u' | 'U')
                    if key.modifiers == KeyModifiers::CONTROL && self.can_apply_directly() =>
                {
                    self.apply_directly()
                }
                KeyCode::Char(c)
                    if shortcut
                        && !self.on_last_row()
                        && c.eq_ignore_ascii_case(&'x')
                        && self.row_visible(self.selected_idx)
                        && self.rows[self.selected_idx].credential_state
                            == CredentialState::ExternalConsent =>
                {
                    self.external_revoke_return = Stage::List;
                    self.stage = Stage::ExternalConsentRevokeConfirm;
                    ViewAction::None
                }
                KeyCode::Char(c)
                    if shortcut
                        && !self.on_last_row()
                        && c.eq_ignore_ascii_case(&'e')
                        && self.row_visible(self.selected_idx)
                        && provider_supports_external_consent(self.selected_provider()) =>
                {
                    if self.selected_provider() == ProviderKind::OpenaiCodex {
                        self.enter_chatgpt_auth_choice();
                    } else {
                        self.enter_external_consent_choice();
                    }
                    ViewAction::None
                }
                KeyCode::Char(c)
                    if shortcut
                        && !self.on_last_row()
                        && c.eq_ignore_ascii_case(&'r')
                        && self.row_visible(self.selected_idx) =>
                {
                    self.begin_setup();
                    ViewAction::None
                }
                KeyCode::Char(c) if shortcut && c.eq_ignore_ascii_case(&'a') => {
                    self.toggle_view();
                    ViewAction::None
                }
                KeyCode::Char(c) if shortcut && c.eq_ignore_ascii_case(&'l') => {
                    self.show_local_routes();
                    ViewAction::None
                }
                KeyCode::Char(c) if shortcut && c.eq_ignore_ascii_case(&'i') => {
                    self.enter_lm_studio_form();
                    ViewAction::None
                }
                KeyCode::Char(c) if shortcut && c.eq_ignore_ascii_case(&'c') => {
                    self.enter_custom_form();
                    ViewAction::None
                }
                KeyCode::Char(c) if shortcut && c.eq_ignore_ascii_case(&'d') => {
                    self.enter_ds4_form();
                    ViewAction::None
                }
                KeyCode::Char(c)
                    if key.modifiers.contains(KeyModifiers::CONTROL)
                        && !self.on_last_row()
                        && c.eq_ignore_ascii_case(&'t')
                        && self.row_visible(self.selected_idx) =>
                {
                    let Some(identity) = self.selected_identity() else {
                        return ViewAction::None;
                    };
                    self.begin_connection_check(identity)
                }
                KeyCode::Char(c)
                    if shortcut
                        && !self.on_last_row()
                        && c.eq_ignore_ascii_case(&'m')
                        && self.row_visible(self.selected_idx) =>
                {
                    let Some(identity) = self.selected_identity() else {
                        return ViewAction::None;
                    };
                    ViewAction::EmitAndClose(ViewEvent::ProviderPickerOpenModels { identity })
                }
                KeyCode::Char(c)
                    if shortcut
                        && self.on_last_row()
                        && matches!(c.to_ascii_lowercase(), 'r' | 'e' | 'x' | 'm') =>
                {
                    ViewAction::None
                }
                KeyCode::Backspace if !self.query.is_empty() => {
                    let mut query = self.query.clone();
                    query.pop();
                    self.update_query(query);
                    ViewAction::None
                }
                KeyCode::Char(ch)
                    if (key.modifiers.is_empty() || key.modifiers == KeyModifiers::SHIFT)
                        && !key
                            .modifiers
                            .contains(crossterm::event::KeyModifiers::CONTROL) =>
                {
                    let mut query = self.query.clone();
                    query.push(ch);
                    self.update_query(query);
                    ViewAction::None
                }
                _ => ViewAction::None,
            },
            Stage::SubscriptionAuthChoice => match key.code {
                KeyCode::Esc => {
                    self.stage = Stage::List;
                    ViewAction::None
                }
                KeyCode::Up | KeyCode::Down => {
                    self.move_subscription_auth_choice();
                    ViewAction::None
                }
                KeyCode::Char('1') => {
                    self.subscription_auth_choice = SubscriptionAuthChoice::ApiKey;
                    ViewAction::None
                }
                KeyCode::Char('2') => {
                    self.subscription_auth_choice = SubscriptionAuthChoice::Account;
                    ViewAction::None
                }
                KeyCode::Char(c)
                    if self.selected_provider() == ProviderKind::Xai
                        && key.modifiers.is_empty()
                        && c.eq_ignore_ascii_case(&'e') =>
                {
                    self.enter_external_consent_choice();
                    ViewAction::None
                }
                KeyCode::Enter => match self.subscription_auth_choice {
                    SubscriptionAuthChoice::ApiKey => {
                        self.enter_key_entry();
                        ViewAction::None
                    }
                    SubscriptionAuthChoice::Account
                        if self.selected_provider() == ProviderKind::Mistral =>
                    {
                        ViewAction::EmitAndClose(ViewEvent::ExternalAgentSelected {
                            agent_id: "mistral-vibe".into(),
                            agent_name: "Mistral Vibe".into(),
                            new_session: true,
                        })
                    }
                    SubscriptionAuthChoice::Account => {
                        ViewAction::EmitAndClose(ViewEvent::ProviderPickerXaiOAuthRequested)
                    }
                },
                _ => ViewAction::None,
            },
            Stage::ChatgptAuthChoice => {
                let signed_in = self.chatgpt_signed_in();
                match key.code {
                    KeyCode::Esc => self.set_chatgpt_stage(Stage::List),
                    KeyCode::Up if signed_in && key.modifiers.is_empty() => {
                        self.chatgpt_choice = self.chatgpt_choice.saturating_sub(1);
                    }
                    KeyCode::Down if signed_in && key.modifiers.is_empty() => {
                        self.chatgpt_choice = (self.chatgpt_choice + 1).min(3);
                    }
                    KeyCode::Char(c @ '1'..='4') if signed_in && key.modifiers.is_empty() => {
                        self.chatgpt_choice = usize::from(c as u8 - b'1');
                    }
                    KeyCode::Enter | KeyCode::Char('e' | 'E')
                        if !signed_in && key.modifiers.is_empty() =>
                    {
                        return ViewAction::EmitAndClose(
                            ViewEvent::ProviderPickerChatgptOAuthRequested,
                        );
                    }
                    KeyCode::Enter if signed_in && key.modifiers.is_empty() => {
                        match self.chatgpt_choice {
                            0 => {
                                if let Some(identity) = self.selected_identity() {
                                    return ViewAction::EmitAndClose(
                                        ViewEvent::ProviderPickerOpenModels { identity },
                                    );
                                }
                            }
                            1 => {
                                return ViewAction::EmitAndClose(
                                    ViewEvent::ProviderPickerChatgptOAuthRequested,
                                );
                            }
                            2 => {
                                return ViewAction::EmitAndClose(
                                    ViewEvent::ProviderPickerChatgptReauthRequested,
                                );
                            }
                            3 => self.set_chatgpt_stage(Stage::ChatgptSignOutConfirm),
                            _ => {}
                        }
                    }
                    _ => {}
                }
                ViewAction::None
            }
            Stage::ChatgptSignOutConfirm => {
                match key.code {
                    KeyCode::Esc => self.set_chatgpt_stage(Stage::ChatgptAuthChoice),
                    KeyCode::Up | KeyCode::Char('1') if key.modifiers.is_empty() => {
                        self.chatgpt_sign_out_selected = false;
                    }
                    KeyCode::Down | KeyCode::Char('2') if key.modifiers.is_empty() => {
                        self.chatgpt_sign_out_selected = true;
                    }
                    KeyCode::Enter if key.modifiers.is_empty() => {
                        if self.chatgpt_sign_out_selected && self.chatgpt_signed_in() {
                            return ViewAction::EmitAndClose(
                                ViewEvent::ProviderPickerChatgptRevokeRequested,
                            );
                        }
                        self.set_chatgpt_stage(Stage::ChatgptAuthChoice);
                    }
                    _ => {}
                }
                ViewAction::None
            }
            Stage::KeySourceChoice => self.handle_key_source_key(key),
            Stage::BrowserSignIn => self.handle_browser_sign_in_key(key),
            Stage::KeyEntry => self.handle_key_entry_key(key),
            Stage::ExternalConsentChoice => match key.code {
                KeyCode::Esc => {
                    self.stage = if self.selected_provider() == ProviderKind::Xai {
                        Stage::SubscriptionAuthChoice
                    } else if self.selected_provider() == ProviderKind::OpenaiCodex {
                        Stage::ChatgptAuthChoice
                    } else {
                        Stage::KeyEntry
                    };
                    ViewAction::None
                }
                KeyCode::Up => {
                    self.move_external_consent_choice(-1);
                    ViewAction::None
                }
                KeyCode::Down => {
                    self.move_external_consent_choice(1);
                    ViewAction::None
                }
                KeyCode::Char('1') => {
                    self.external_consent_choice = ExternalConsentChoice::Disabled;
                    ViewAction::None
                }
                KeyCode::Char('2') => {
                    self.external_consent_choice = ExternalConsentChoice::ReadOnly;
                    ViewAction::None
                }
                KeyCode::Char('3') => {
                    self.external_consent_choice = ExternalConsentChoice::ManagedUnavailable;
                    ViewAction::None
                }
                KeyCode::Enter => match self.external_consent_choice {
                    ExternalConsentChoice::Disabled => {
                        // #5772: revocation is destructive to Codewhale-owned
                        // state, so it gets its own confirmation instead of a
                        // one-key commit.
                        self.external_revoke_return = Stage::ExternalConsentChoice;
                        self.stage = Stage::ExternalConsentRevokeConfirm;
                        ViewAction::None
                    }
                    ExternalConsentChoice::ReadOnly => {
                        self.stage = Stage::ExternalConsentConfirm;
                        ViewAction::None
                    }
                    ExternalConsentChoice::ManagedUnavailable => ViewAction::None,
                },
                _ => ViewAction::None,
            },
            Stage::ExternalConsentConfirm => match key.code {
                KeyCode::Esc => {
                    self.stage = Stage::ExternalConsentChoice;
                    ViewAction::None
                }
                KeyCode::Enter => self
                    .build_external_consent_event()
                    .map(ViewAction::EmitAndClose)
                    .unwrap_or(ViewAction::None),
                _ => ViewAction::None,
            },
            Stage::ExternalConsentRevokeConfirm => match key.code {
                KeyCode::Esc => {
                    self.stage = self.external_revoke_return;
                    ViewAction::None
                }
                KeyCode::Enter => {
                    ViewAction::EmitAndClose(ViewEvent::ProviderPickerExternalConsentRevoked {
                        provider: self.selected_provider(),
                    })
                }
                _ => ViewAction::None,
            },
            Stage::ModelPick => self.model_pick_key(key),
            Stage::StepfunBillingRoute => match key.code {
                KeyCode::Esc => {
                    self.stage = Stage::List;
                    self.pending_base_url = None;
                    ViewAction::None
                }
                KeyCode::Up | KeyCode::Down => {
                    self.stepfun_billing_route = match self.stepfun_billing_route {
                        StepfunBillingRoute::PayAsYouGo => StepfunBillingRoute::StepPlan,
                        StepfunBillingRoute::StepPlan => StepfunBillingRoute::PayAsYouGo,
                    };
                    ViewAction::None
                }
                KeyCode::Char('1') => {
                    self.stepfun_billing_route = StepfunBillingRoute::PayAsYouGo;
                    ViewAction::None
                }
                KeyCode::Char('2') => {
                    self.stepfun_billing_route = StepfunBillingRoute::StepPlan;
                    ViewAction::None
                }
                KeyCode::Enter => {
                    self.apply_stepfun_billing_route();
                    ViewAction::None
                }
                _ => ViewAction::None,
            },
            Stage::PlanTier => match key.code {
                KeyCode::Esc => {
                    self.stage = Stage::ModelPick;
                    ViewAction::None
                }
                KeyCode::Up | KeyCode::Down => {
                    self.kimi_code_plan_tier = match self.kimi_code_plan_tier {
                        KimiCodePlanTier::Safe262k => KimiCodePlanTier::OneMillion,
                        KimiCodePlanTier::OneMillion => KimiCodePlanTier::Safe262k,
                    };
                    ViewAction::None
                }
                KeyCode::Char('1') => {
                    self.kimi_code_plan_tier = KimiCodePlanTier::Safe262k;
                    ViewAction::None
                }
                KeyCode::Char('2') => {
                    self.kimi_code_plan_tier = KimiCodePlanTier::OneMillion;
                    ViewAction::None
                }
                KeyCode::Enter => self.apply_plan_tier(),
                _ => ViewAction::None,
            },
            Stage::CustomForm => match key.code {
                KeyCode::Esc => {
                    self.stage = Stage::List;
                    ViewAction::None
                }
                KeyCode::Tab | KeyCode::Down => {
                    self.advance_custom_field();
                    ViewAction::None
                }
                KeyCode::BackTab | KeyCode::Up => {
                    self.retreat_custom_field();
                    ViewAction::None
                }
                KeyCode::Backspace => {
                    self.custom_form_field_mut().pop();
                    ViewAction::None
                }
                KeyCode::Char('h') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    self.custom_form_field_mut().pop();
                    ViewAction::None
                }
                KeyCode::Enter if self.custom_provider_field != CustomProviderField::ApiKeyEnv => {
                    self.advance_custom_field();
                    ViewAction::None
                }
                KeyCode::Enter => self
                    .build_custom_provider_event()
                    .map(ViewAction::EmitAndClose)
                    .unwrap_or(ViewAction::None),
                KeyCode::Char(c)
                    if !key
                        .modifiers
                        .contains(crossterm::event::KeyModifiers::CONTROL) =>
                {
                    self.custom_form_field_mut().push(c);
                    ViewAction::None
                }
                _ => ViewAction::None,
            },
        }
    }

    fn picker_mouse(&mut self, mouse: MouseEvent) -> ViewAction {
        if let Some(action) = self.connection_check_mouse(mouse) {
            return action;
        }
        if let Some(action) = self.list_overlay_mouse(mouse) {
            return action;
        }
        match self.stage {
            Stage::List => match mouse.kind {
                MouseEventKind::ScrollUp => {
                    self.last_list_mouse_selected = None;
                    self.move_up();
                }
                MouseEventKind::ScrollDown => {
                    self.last_list_mouse_selected = None;
                    self.move_down();
                }
                MouseEventKind::Moved => {
                    self.hovered_list_idx = self.list_hit_at(mouse);
                }
                MouseEventKind::Down(MouseButton::Left) => {
                    if self
                        .toggle_row_hitbox
                        .borrow()
                        .is_some_and(|rect| rect.contains((mouse.column, mouse.row).into()))
                    {
                        self.open_last_row();
                        return ViewAction::None;
                    }
                    return self.click_list_row(mouse);
                }
                _ => {}
            },
            Stage::ModelPick => match mouse.kind {
                MouseEventKind::ScrollUp => {
                    self.last_model_mouse_selected = None;
                    self.move_model_selection(-1);
                }
                MouseEventKind::ScrollDown => {
                    self.last_model_mouse_selected = None;
                    self.move_model_selection(1);
                }
                MouseEventKind::Moved => {
                    self.hovered_model_idx = self.model_hit_at(mouse);
                }
                MouseEventKind::Down(MouseButton::Left) => {
                    return self.click_model_row(mouse);
                }
                _ => {}
            },
            Stage::ExternalConsentChoice => match mouse.kind {
                MouseEventKind::Moved => {
                    self.hovered_consent_idx = self.consent_hit_at(mouse);
                }
                MouseEventKind::Down(MouseButton::Left) => {
                    self.click_consent_row(mouse);
                }
                _ => {}
            },
            Stage::PlanTier
            | Stage::StepfunBillingRoute
            | Stage::SubscriptionAuthChoice
            | Stage::KeySourceChoice
            | Stage::ChatgptAuthChoice
            | Stage::ChatgptSignOutConfirm => {
                let hit = self
                    .choice_row_hitboxes
                    .borrow()
                    .iter()
                    .find_map(|(rect, key)| {
                        rect.contains((mouse.column, mouse.row).into())
                            .then_some(*key)
                    });
                match mouse.kind {
                    MouseEventKind::Moved => self.hovered_choice = hit,
                    MouseEventKind::Down(MouseButton::Left) => {
                        if let Some(key) = hit {
                            let stage = self.stage;
                            let activate = self.last_choice_mouse_selected == Some((stage, key));
                            let _ = self
                                .handle_key(KeyEvent::new(KeyCode::Char(key), KeyModifiers::NONE));
                            self.last_choice_mouse_selected = Some((stage, key));
                            if activate {
                                return self
                                    .handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
                            }
                        } else {
                            self.last_choice_mouse_selected = None;
                        }
                    }
                    _ => {}
                }
            }
            Stage::KeyEntry => {
                if mouse.kind == MouseEventKind::Down(MouseButton::Left) {
                    return self.click_key_page(mouse);
                }
            }
            Stage::BrowserSignIn => {
                if mouse.kind == MouseEventKind::Down(MouseButton::Left) {
                    return self.click_sign_in_link(mouse);
                }
            }
            Stage::ExternalConsentConfirm
            | Stage::ExternalConsentRevokeConfirm
            | Stage::CustomForm => {}
        }
        ViewAction::None
    }
}

impl ModalView for ProviderPickerView {
    fn kind(&self) -> ModalKind {
        ModalKind::ProviderPicker
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }

    fn tick(&mut self) -> ViewAction {
        self.poll_browser_sign_in()
    }

    fn handle_paste(&mut self, text: &str) -> bool {
        match self.stage {
            Stage::KeyEntry => {
                if self.key_check.is_some() || self.key_entry_is_oauth_locked() {
                    return true;
                }
                let sanitized: String = text.chars().filter(|c| !c.is_whitespace()).collect();
                if !sanitized.is_empty() {
                    self.add_to_key_draft(&sanitized);
                }
                true
            }
            Stage::KeySourceChoice => {
                self.paste_on_key_source(text);
                true
            }
            Stage::BrowserSignIn => {
                self.paste_on_browser_sign_in(text);
                true
            }
            Stage::CustomForm => {
                let sanitized = text
                    .trim_end_matches(['\r', '\n'])
                    .replace("\r\n", "\n")
                    .replace(char::is_control, " ");
                self.custom_form_field_mut().push_str(sanitized.trim());
                true
            }
            Stage::ModelPick => {
                self.paste_model_query(text);
                true
            }
            Stage::List => {
                if self.connection_check.is_some() {
                    return true;
                }
                self.close_key_list();
                let sanitized = text
                    .trim_end_matches(['\r', '\n'])
                    .replace("\r\n", "\n")
                    .replace(char::is_control, " ");
                if !sanitized.is_empty() {
                    self.update_query(format!("{}{}", self.query, sanitized));
                }
                true
            }
            Stage::SubscriptionAuthChoice
            | Stage::ChatgptAuthChoice
            | Stage::ChatgptSignOutConfirm
            | Stage::ExternalConsentChoice
            | Stage::ExternalConsentConfirm
            | Stage::ExternalConsentRevokeConfirm
            | Stage::PlanTier
            | Stage::StepfunBillingRoute => false,
        }
    }

    fn handle_key(&mut self, key: KeyEvent) -> ViewAction {
        let action = self.picker_key(key);
        self.list_usage.observe_close(action)
    }

    fn handle_mouse(&mut self, mouse: MouseEvent) -> ViewAction {
        let action = self.picker_mouse(mouse);
        self.list_usage.observe_close(action)
    }

    fn occupied_region(&self, area: Rect) -> Rect {
        let shelf = self.provider_shelf(area);
        match self.setup_window(shelf.as_ref()) {
            Some(window) => window.region(area),
            None if self.stage == Stage::List => self.everyday_region(area, shelf.as_ref()),
            None => area,
        }
    }

    fn render(&self, area: Rect, buf: &mut Buffer) {
        self.model_row_hitboxes.borrow_mut().clear();
        self.choice_row_hitboxes.borrow_mut().clear();
        self.list_row_hitboxes.borrow_mut().clear();
        *self.toggle_row_hitbox.borrow_mut() = None;
        self.list_screen.forget_hits();
        *self.key_page_hitbox.borrow_mut() = None;
        let area = area.intersection(buf.area);
        let shelf = self.provider_shelf(area);
        if shelf.is_none() {
            self.list_screen.shelf.borrow_mut().take();
        }
        if let Some(window) = self.setup_window(shelf.as_ref()) {
            self.render_setup_window(&window, area, buf, shelf);
            return;
        }
        let preferred_height = match self.stage {
            Stage::ExternalConsentConfirm => 20,
            Stage::CustomForm if self.custom_provider_descriptor.is_some() => 17,
            Stage::ExternalConsentChoice
            | Stage::ExternalConsentRevokeConfirm
            | Stage::CustomForm => 12,
            _ => {
                self.render_list(area, buf, shelf);
                return;
            }
        };
        let popup_area = centered_modal_area(area, 120, preferred_height, 64, 8);

        render_modal_surface(area, popup_area, buf);

        match self.stage {
            Stage::ExternalConsentChoice => self.render_external_consent_choice(popup_area, buf),
            Stage::ExternalConsentConfirm => self.render_external_consent_confirm(popup_area, buf),
            Stage::ExternalConsentRevokeConfirm => {
                self.render_external_consent_revoke_confirm(popup_area, buf)
            }
            _ => self.render_custom_form(popup_area, buf),
        }
    }
}

fn non_empty_string(value: &str) -> Option<String> {
    let trimmed = value.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

fn custom_provider_dashboard_rows(
    active: ProviderKind,
    config: &Config,
    runtime_status: Option<&ProviderRuntimeStatus>,
) -> Vec<ProviderDashboardRow> {
    let Some(providers) = config.providers.as_ref() else {
        return Vec::new();
    };
    let mut ids: Vec<_> = providers.custom.keys().cloned().collect();
    ids.sort_by_key(|id| id.to_ascii_lowercase());
    ids.into_iter()
        .map(|id| {
            ProviderDashboardRow::from_custom_config_with_runtime_status(
                &id,
                active,
                config,
                runtime_status,
            )
        })
        .collect()
}

/// Bundled compatible-host descriptors (#6289) that are not yet written to
/// `[providers.*]`, rendered through the same named-custom-provider row
/// builder a configured host uses. The descriptor JSON carries the endpoint,
/// bootstrap model and credential env var, so the row can report `missing
/// <ENV>` before anything is persisted.
///
/// Known limitations: these rows are a setup invitation, never a route. They
/// are deliberately not `is_configured`, so they sort with the rest of the
/// unconfigured catalog and stay out of the Configured view; activating one
/// opens the prefilled custom-provider form, and only that form's submit
/// writes `[providers.<id>]`. A descriptor whose id or alias already names a
/// `[providers.*]` entry is dropped here so the configured row is the only
/// one.
fn descriptor_dashboard_rows(
    active: ProviderKind,
    config: &Config,
    runtime_status: Option<&ProviderRuntimeStatus>,
) -> Vec<ProviderDashboardRow> {
    let configured: Vec<&str> = config
        .providers
        .as_ref()
        .map(|providers| providers.custom.keys().map(String::as_str).collect())
        .unwrap_or_default();
    active_provider_descriptors()
        .iter()
        .filter(|descriptor| !configured.iter().any(|id| descriptor.matches(id)))
        .map(|descriptor| descriptor_dashboard_row(descriptor, active, config, runtime_status))
        .collect()
}

/// Credential console, docs and guidance a bundled descriptor carries, as
/// `Credentials:` / `Docs:` lines on the custom form. A descriptor without a
/// console falls back to its guidance on the `Credentials:` line.
fn descriptor_help_lines(descriptor: &ProviderDescriptor) -> Vec<Line<'static>> {
    let muted = Style::default().fg(palette::TEXT_MUTED);
    let mut lines = vec![Line::from("")];
    match (&descriptor.credential_url, &descriptor.guidance) {
        (Some(url), _) => lines.push(Line::from(Span::styled(
            format!("Credentials: {url}"),
            muted,
        ))),
        (None, Some(guidance)) => {
            lines.push(Line::from(Span::styled(
                format!("Credentials: {guidance}"),
                muted,
            )));
        }
        (None, None) => {}
    }
    if let Some(url) = &descriptor.docs_url {
        lines.push(Line::from(Span::styled(format!("Docs: {url}"), muted)));
    }
    if descriptor.credential_url.is_some()
        && let Some(guidance) = &descriptor.guidance
    {
        lines.push(Line::from(Span::styled(guidance.clone(), muted)));
    }
    lines
}

fn descriptor_dashboard_row(
    descriptor: &ProviderDescriptor,
    active: ProviderKind,
    config: &Config,
    runtime_status: Option<&ProviderRuntimeStatus>,
) -> ProviderDashboardRow {
    // Project the descriptor into the `[providers.<id>]` shape the user would
    // write, so endpoint, model and credential reporting all come from the one
    // existing row builder instead of a second pipeline. `scoped` is a local
    // clone; nothing here touches the loaded or on-disk config.
    let mut scoped = config.clone();
    scoped
        .providers
        .get_or_insert_with(Default::default)
        .custom
        .insert(
            descriptor.id.clone(),
            codewhale_runtime::config::ProviderConfig {
                kind: Some("openai-compatible".to_string()),
                base_url: Some(descriptor.base_url.clone()),
                model: Some(descriptor.default_model.clone()),
                api_key_env: Some(descriptor.api_key_env.clone()),
                ..Default::default()
            },
        );
    let mut row = ProviderDashboardRow::from_custom_config_with_runtime_status(
        &descriptor.id,
        active,
        &scoped,
        runtime_status,
    );
    // The host's own name, not `<id> (custom)`: this is a catalog row.
    row.display_name = descriptor.label.clone();
    // Nothing is persisted yet, so this is an offer, not a configured host.
    row.is_configured = false;
    row.identity = None;
    row.route_identity = None;
    row.is_active = false;
    row
}

fn unique_ascii_case_insensitive_index(
    models: &[String],
    target: &str,
) -> Result<Option<usize>, ()> {
    if target.is_empty() {
        return Ok(None);
    }
    let mut matched = None;
    for (idx, model) in models.iter().enumerate() {
        if model.eq_ignore_ascii_case(target) {
            if matched.is_some() {
                return Err(());
            }
            matched = Some(idx);
        }
    }
    Ok(matched)
}

fn select_preferred_model_option(
    models: &[String],
    preferred: &str,
    preferred_wire: &str,
) -> (usize, Option<String>) {
    if let Some(idx) = models.iter().position(|model| model == preferred) {
        return (idx, models.get(idx).cloned());
    }
    if let Some(idx) = models.iter().position(|model| model == preferred_wire) {
        return (idx, models.get(idx).cloned());
    }
    match unique_ascii_case_insensitive_index(models, preferred) {
        Ok(Some(idx)) => return (idx, models.get(idx).cloned()),
        Err(()) => return (0, None),
        Ok(None) => {}
    }
    match unique_ascii_case_insensitive_index(models, preferred_wire) {
        Ok(Some(idx)) => return (idx, models.get(idx).cloned()),
        Err(()) => return (0, None),
        Ok(None) => {}
    }
    (0, models.first().cloned())
}

#[cfg(test)]
mod tests {
    mod chatgpt;

    use super::*;
    use crate::test_support::EnvVarGuard;
    use codewhale_config::descriptors::bundled_provider_descriptors;
    use codewhale_engine::provider_readiness::has_api_key_for;
    use crossterm::event::{KeyEvent, KeyModifiers};

    // Environment-mutating tests in this module hold the process-wide
    // `lock_test_env()` (via `crate::test_support`), the same barrier every
    // other module's env tests use. A module-private mutex cannot serialize
    // against the rest of the suite, so sibling tests raced on shared
    // provider env vars (EXAMPLE_API_KEY, OPENROUTER_API_KEY, ...) and a panic
    // while holding it cascaded PoisonError failures into unrelated tests.

    #[test]
    fn provider_inspector_keeps_exact_diagnostics_in_clickable_keyboard_pager() {
        let _env = crate::test_support::lock_test_env();
        let config = Config::default();
        let mut picker = ProviderPickerView::new(ProviderKind::Deepseek, &config);
        let message = "Recovery fixture · exact diagnostic source ".repeat(12);
        let selected = picker.selected_idx;
        picker.rows[selected].messages = vec![
            message.clone(),
            "second diagnostic".into(),
            "third diagnostic".into(),
        ];
        for (width, height) in [(40, 12), (60, 16), (80, 24), (100, 32), (140, 40)] {
            let overview = render_text(&picker, width, height);
            assert!(!overview.contains(&message));
            let ViewAction::Emit(ViewEvent::OpenTextPager { title, content }) =
                picker.handle_key(KeyEvent::new(KeyCode::Char('v'), KeyModifiers::ALT))
            else {
                panic!("the shared details shortcut must open the existing pager")
            };
            picker.handle_key(key(KeyCode::Char('?')));
            render_text(&picker, width, height);
            let hit = picker.list_screen.hit_for_key(0).expect("details key");
            assert!(content.contains(&message));
            assert!(content.contains("third diagnostic"));
            assert!(content.contains("Protocol:"));
            let ViewAction::Emit(ViewEvent::OpenTextPager {
                title: clicked_title,
                content: clicked_content,
            }) = picker.handle_mouse(MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                column: hit.x,
                row: hit.y,
                modifiers: KeyModifiers::NONE,
            })
            else {
                panic!("click must open the same pager")
            };
            assert_eq!(clicked_title, title);
            assert_eq!(clicked_content, content);
            assert_eq!(picker.selected_idx, selected);
        }
    }

    #[test]
    fn workbench_setup_choice_clicks_share_keyboard_confirmation_paths() {
        let _env = crate::test_support::lock_test_env();
        for stage in [
            Stage::PlanTier,
            Stage::StepfunBillingRoute,
            Stage::SubscriptionAuthChoice,
            Stage::ChatgptAuthChoice,
        ] {
            for (width, height) in [(40, 12), (60, 16), (80, 24), (100, 32), (140, 40)] {
                let config = Config::default();
                let mut pointer = ProviderPickerView::new(ProviderKind::Deepseek, &config);
                let mut keyboard = ProviderPickerView::new(ProviderKind::Deepseek, &config);
                pointer.stage = stage;
                keyboard.stage = stage;
                let area = Rect::new(0, 0, width, height);
                let mut buf = Buffer::empty(area);
                pointer.render(area, &mut buf);
                let hit = pointer
                    .choice_row_hitboxes
                    .borrow()
                    .iter()
                    .find(|(_, key)| {
                        *key == if stage == Stage::ChatgptAuthChoice {
                            '1'
                        } else {
                            '2'
                        }
                    })
                    .expect("setup choice visible")
                    .0;
                let event = MouseEvent {
                    kind: MouseEventKind::Down(MouseButton::Left),
                    column: hit.x,
                    row: hit.y,
                    modifiers: KeyModifiers::NONE,
                };
                assert!(matches!(pointer.handle_mouse(event), ViewAction::None));
                assert_eq!(pointer.stage, stage, "first click only selects");
                keyboard.handle_key(key(KeyCode::Char(if stage == Stage::ChatgptAuthChoice {
                    '1'
                } else {
                    '2'
                })));
                let actual = pointer.handle_mouse(event);
                let expected = keyboard.handle_key(key(KeyCode::Enter));
                assert_eq!(format!("{actual:?}"), format!("{expected:?}"));
                assert_eq!(pointer.stage, keyboard.stage);
                assert_eq!(pointer.pending_base_url, keyboard.pending_base_url);
                assert_eq!(
                    pointer.selected_context_window,
                    keyboard.selected_context_window
                );
            }
        }
    }

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn ctrl(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::CONTROL)
    }

    fn move_to_provider(picker: &mut ProviderPickerView, provider: ProviderKind) {
        if let Some(idx) = picker.rows.iter().position(|row| row.provider == provider)
            && !picker.row_visible(idx)
        {
            if picker.view != ProviderListView::Catalog {
                picker.toggle_view();
            }
            if !picker.row_visible(idx) {
                picker.toggle_show_all_providers();
            }
        }
        let max_steps = picker.rows.len() + 2;
        for _ in 0..max_steps {
            if !picker.toggle_row_selected && picker.selected_provider() == provider {
                return;
            }
            picker.handle_key(key(KeyCode::Down));
        }
        panic!("provider {provider:?} not found in picker");
    }

    fn render_text(picker: &ProviderPickerView, width: u16, height: u16) -> String {
        let area = Rect::new(0, 0, width, height);
        let mut buf = Buffer::empty(area);
        picker.render(area, &mut buf);
        (0..height)
            .map(|y| (0..width).map(|x| buf[(x, y)].symbol()).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn details(picker: &ProviderPickerView) -> String {
        let ViewAction::Emit(ViewEvent::OpenTextPager { content, .. }) =
            picker.open_provider_details()
        else {
            panic!("provider details must stay one key away")
        };
        content
    }

    fn words(picker: &ProviderPickerView, width: u16, height: u16) -> String {
        render_text(picker, width, height)
            .replace('│', " ")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn picker_usage_counts_one_activation_across_redraws_and_setup() {
        let _env = crate::test_support::lock_test_env();
        let mut picker = ProviderPickerView::new(ProviderKind::Deepseek, &Config::default());
        move_to_provider(&mut picker, ProviderKind::OpenaiCodex);
        render_text(&picker, 100, 36);
        render_text(&picker, 100, 36);
        assert_eq!(picker.list_usage.selection, None);
        picker.handle_key(key(KeyCode::Enter));
        assert_eq!(picker.list_usage.selection, Some(true));
        picker.stage = Stage::List;
        render_text(&picker, 100, 36);
        picker.handle_key(key(KeyCode::Enter));
        picker.stage = Stage::List;
        picker.handle_key(key(KeyCode::Esc));
        assert_eq!(picker.list_usage.selection, Some(true));
    }

    #[test]
    fn picker_usage_ignores_hidden_lists_and_counts_a_visible_dismissal() {
        let _env = crate::test_support::lock_test_env();
        let mut picker = ProviderPickerView::new(ProviderKind::Deepseek, &Config::default());
        picker.handle_key(key(KeyCode::Esc));
        assert_eq!(picker.list_usage.selection, None);
        render_text(&picker, 100, 36);
        picker.handle_key(key(KeyCode::Esc));
        assert_eq!(picker.list_usage.selection, Some(false));
    }

    #[test]
    fn picker_usage_counts_shortcut_closure_without_row_activation() {
        let _env = crate::test_support::lock_test_env();
        let mut picker = ProviderPickerView::new(ProviderKind::Deepseek, &Config::default());
        move_to_provider(&mut picker, ProviderKind::OpenaiCodex);
        render_text(&picker, 100, 36);
        picker.handle_key(key(KeyCode::Char('E')));
        assert_eq!(picker.stage, Stage::ChatgptAuthChoice);
        assert_eq!(picker.list_usage.selection, None);
        picker.handle_key(key(KeyCode::Enter));
        assert_eq!(picker.list_usage.selection, Some(false));
    }

    #[test]
    fn provider_picker_semantically_truncates_dense_rows_at_narrow_width() {
        let config = Config::default();
        let mut picker = ProviderPickerView::new(ProviderKind::Deepseek, &config);
        picker.toggle_view();

        // The invariant is that nothing overflows the frame at any width.
        // This used to also require an ellipsis at 64 columns, which only
        // held while every row carried a ten-field pipe dump; the rows are
        // short now and simply fit, which is the improvement rather than a
        // regression. Narrow widths still exercise the truncation path.
        for width in [40u16, 64, 100] {
            let text = render_text(&picker, width, 16);
            for (idx, line) in text.lines().enumerate() {
                assert!(
                    codewhale_tui_kit::ui_text::text_display_width(line) <= usize::from(width),
                    "line {idx} overflows at {width}: {line:?}"
                );
            }
        }
    }

    #[test]
    fn type_ahead_jumps_to_provider_by_first_letter() {
        let config = Config::default();
        let mut picker = ProviderPickerView::new(ProviderKind::Deepseek, &config);
        // Z.ai isn't configured, so it's hidden by the default view (#3830);
        // browse the full catalog like a user pressing `A` would.
        picker.toggle_view();
        // Search for "zai" — unique enough to match only Z.ai.
        for c in "zai".chars() {
            picker.handle_key(key(KeyCode::Char(c)));
        }
        assert_eq!(picker.query, "zai");
        let filtered = picker.filtered_rows();
        assert!(!filtered.is_empty(), "search for 'zai' must match Z.ai");
        assert!(
            filtered
                .iter()
                .any(|(_, row)| row.provider == ProviderKind::Zai),
            "Z.ai must be in filtered results: {:?}",
            filtered
                .iter()
                .map(|(_, r)| &r.display_name)
                .collect::<Vec<_>>()
        );
        assert_eq!(picker.selected_provider(), ProviderKind::Zai);
    }

    #[test]
    fn mouse_scroll_moves_selection_in_list_stage() {
        let config = Config::default();
        let mut picker = ProviderPickerView::new(ProviderKind::Deepseek, &config);
        // Scroll across the full catalog (#3830), not just the configured
        // subset, which would only contain the active provider here.
        picker.toggle_view();
        let before = picker.selected_idx;
        picker.handle_mouse(MouseEvent {
            kind: MouseEventKind::ScrollDown,
            column: 0,
            row: 0,
            modifiers: KeyModifiers::NONE,
        });
        assert_ne!(
            picker.selected_idx, before,
            "scroll down should advance the selection"
        );
    }

    #[test]
    fn picker_lists_all_providers() {
        let config = Config::default();
        let picker = ProviderPickerView::new(ProviderKind::Deepseek, &config);
        let names: Vec<_> = picker
            .rows
            .iter()
            .map(|row| row.display_name.as_str())
            .collect();

        // Catalog surface: one identity per vendor (not dual-wire / plan
        // kinds). Setup templates are retired (#6289); the compatible hosts
        // that replaced them are data rows from
        // `provider_descriptors.json`, one each, on top of the catalog.
        assert_eq!(
            names.len(),
            ProviderKind::all().len() + bundled_provider_descriptors().len()
        );
        assert!(names.contains(&"DeepSeek"));
        assert!(names.contains(&"Alibaba Cloud Model Studio"));
        // Dialect is wire config — no second MiniMax / Model Studio rows.
        assert_eq!(
            names
                .iter()
                .filter(|name| name.contains("Alibaba Cloud Model Studio"))
                .count(),
            1
        );
        assert_eq!(names.iter().filter(|name| **name == "MiniMax").count(), 1);
        assert_eq!(names.iter().filter(|name| **name == "DeepSeek").count(), 1);

        let configured_count = picker.rows.iter().filter(|row| row.is_configured).count();
        let (configured, rest) = picker.rows.split_at(configured_count);
        let suggested_count = rest
            .iter()
            .take_while(|row| suggested_provider_rank(&row.provider_id).is_some())
            .count();
        let (suggested, others) = rest.split_at(suggested_count);
        let configured_order: Vec<_> = configured
            .iter()
            .map(|row| {
                (
                    !row.is_active,
                    suggested_provider_rank(&row.provider_id).unwrap_or(usize::MAX),
                )
            })
            .collect();
        assert!(configured_order.is_sorted());
        let suggested_ranks: Vec<usize> = suggested
            .iter()
            .map(|row| suggested_provider_rank(&row.provider_id).expect("suggested rank"))
            .collect();
        let mut expected_ranks = suggested_ranks.clone();
        expected_ranks.sort_unstable();
        assert_eq!(suggested_ranks, expected_ranks);
        let other_names: Vec<&str> = others.iter().map(|row| row.display_name.as_str()).collect();
        let mut expected_others = other_names.clone();
        expected_others.sort_by_key(|name| name.to_ascii_lowercase());
        assert_eq!(other_names, expected_others);
        assert!(
            picker
                .rows
                .iter()
                .take(configured_count)
                .all(|row| row.is_configured),
            "configured providers lead the list"
        );
    }

    #[test]
    fn configured_picker_prioritizes_the_active_connection_then_suggestions() {
        let _lock = crate::test_support::lock_test_env();
        let config: Config = toml::from_str(
            r#"provider = "google"
[providers.google]
api_key = "fixture-google-key"
[providers.openai]
api_key = "fixture-openai-key"
[providers.moonshot]
api_key = "fixture-moonshot-key"
"#,
        )
        .unwrap();
        let picker = ProviderPickerView::new(ProviderKind::Google, &config);
        let configured: Vec<_> = picker
            .rows
            .iter()
            .filter(|row| row.is_configured)
            .map(|row| (row.provider_id.as_str(), row.display_name.as_str()))
            .collect();
        assert_eq!(configured.first(), Some(&("google", "Gemini API")));
        let openai = configured
            .iter()
            .position(|row| *row == ("openai", "OpenAI API"))
            .unwrap();
        let moonshot = configured
            .iter()
            .position(|(id, _)| *id == "moonshot")
            .unwrap();
        assert!(openai < moonshot);
    }

    /// A named custom provider appears exactly once, as a configured row.
    #[test]
    fn a_configured_custom_provider_appears_once() {
        let mut config = Config::default();
        config
            .providers
            .get_or_insert_with(Default::default)
            .custom
            .insert(
                "baseten".to_string(),
                codewhale_runtime::config::ProviderConfig {
                    kind: Some("openai-compatible".to_string()),
                    base_url: Some("https://inference.baseten.co/v1".to_string()),
                    model: Some("deepseek-ai/DeepSeek-V3.1".to_string()),
                    api_key_env: Some("BASETEN_API_KEY".to_string()),
                    ..Default::default()
                },
            );
        let picker = ProviderPickerView::new(ProviderKind::Deepseek, &config);
        let baseten: Vec<_> = picker
            .rows
            .iter()
            .filter(|row| row.provider_id == "baseten")
            .collect();
        assert_eq!(baseten.len(), 1, "one Baseten row, the configured one");
        assert!(baseten[0].is_configured);
    }

    /// #6289 moved the compatible hosts into
    /// `crates/config/assets/provider_descriptors.json` and wired the file to
    /// nothing, so SenseNova, Baseten, Groq, Cerebras, DashScope and Command
    /// Code silently lost their `/provider` rows (and AICraft never got one).
    /// Every bundled descriptor is a findable row again — exactly one each,
    /// carrying the host's own name, endpoint, bootstrap model and the
    /// credential env var it is still missing.
    #[test]
    fn every_bundled_descriptor_is_a_picker_row_exactly_once() {
        let _env = crate::test_support::lock_test_env();
        let _keys: Vec<_> = bundled_provider_descriptors()
            .iter()
            .map(|descriptor| crate::test_support::EnvVarGuard::remove(&descriptor.api_key_env))
            .collect();
        let config = Config::default();
        let picker = ProviderPickerView::new(ProviderKind::Deepseek, &config);
        assert!(
            !bundled_provider_descriptors().is_empty(),
            "the bundled descriptor file must not be empty"
        );
        for descriptor in bundled_provider_descriptors() {
            let rows: Vec<_> = picker
                .rows
                .iter()
                .filter(|row| row.provider_id == descriptor.id)
                .collect();
            assert_eq!(rows.len(), 1, "one row for {}", descriptor.id);
            let row = rows[0];
            assert_eq!(row.provider, ProviderKind::Custom, "{}", descriptor.id);
            assert_eq!(row.display_name, descriptor.label);
            assert_eq!(row.base_url, descriptor.base_url, "{}", descriptor.id);
            assert_eq!(
                row.default_route.logical_model, descriptor.default_model,
                "{}",
                descriptor.id
            );
            assert!(
                !row.has_key,
                "{} has no credential with its env var unset",
                descriptor.id
            );
            assert!(
                !row.is_configured,
                "{} is an offer to set up, not a configured host",
                descriptor.id
            );
            assert!(
                row.messages
                    .iter()
                    .any(|message| message.contains(&descriptor.api_key_env)),
                "{} must name the credential it is missing: {:?}",
                descriptor.id,
                row.messages
            );
        }
    }

    /// The bundled offer never doubles a host the user already wrote down:
    /// `[providers.groq]` keeps its own configured row and nothing else.
    #[test]
    fn a_configured_descriptor_id_does_not_duplicate_its_row() {
        let descriptor = provider_descriptor("groq").expect("groq descriptor");
        let mut config = Config::default();
        config
            .providers
            .get_or_insert_with(Default::default)
            .custom
            .insert(
                descriptor.id.clone(),
                codewhale_runtime::config::ProviderConfig {
                    kind: Some("openai-compatible".to_string()),
                    base_url: Some(descriptor.base_url.clone()),
                    model: Some(descriptor.default_model.clone()),
                    api_key_env: Some(descriptor.api_key_env.clone()),
                    ..Default::default()
                },
            );
        let picker = ProviderPickerView::new(ProviderKind::Deepseek, &config);
        let rows: Vec<_> = picker
            .rows
            .iter()
            .filter(|row| row.provider_id == descriptor.id)
            .collect();
        assert_eq!(rows.len(), 1, "the configured row wins");
        assert!(rows[0].is_configured);
        assert_eq!(rows[0].display_name, "groq (custom)");
    }

    /// #6616: a bundled descriptor's credential console, docs link and
    /// guidance reach the user on the form that sets it up, as
    /// `Credentials:` / `Docs:` lines.
    /// A hand-entered custom host carries none of them.
    #[test]
    fn descriptor_form_shows_the_hosts_credential_docs_and_guidance() {
        let _env = crate::test_support::lock_test_env();
        let descriptor = codewhale_config::descriptors::bundled_provider_descriptors()
            .iter()
            .find(|descriptor| descriptor.matches("aicraft"))
            .expect("aicraft descriptor");
        let _key = crate::test_support::EnvVarGuard::remove(&descriptor.api_key_env);
        let config = Config::default();
        let mut picker = ProviderPickerView::new(ProviderKind::Deepseek, &config);
        picker.view = ProviderListView::Catalog;
        picker.show_all_providers = true;
        picker.selected_idx = picker
            .rows
            .iter()
            .position(|row| row.provider_id == descriptor.id)
            .expect("an AICraft row");
        picker.handle_key(key(KeyCode::Enter));
        assert_eq!(picker.stage, Stage::CustomForm);

        let rendered = render_text(&picker, 120, 24);
        assert!(
            rendered.contains("Credentials: https://aicraftapi.com/dashboard.html"),
            "{rendered}"
        );
        assert!(
            rendered.contains("Docs: https://aicraftapi.com/docs.html#codewhale"),
            "{rendered}"
        );
        assert!(rendered.contains("Store AICRAFT_API_KEY"), "{rendered}");

        picker.enter_custom_form();
        let rendered = render_text(&picker, 120, 24);
        assert!(!rendered.contains("Credentials:"), "{rendered}");
        assert!(!rendered.contains("aicraftapi.com"), "{rendered}");
    }

    /// Setting a descriptor row up goes through the named-custom-provider
    /// submit a hand-entered host uses, so `[providers.<id>]` lands with the
    /// descriptor's endpoint and bootstrap model. The only field left open is
    /// which env var holds the key, and that is where the cursor starts.
    #[test]
    fn activating_a_descriptor_row_submits_it_as_a_named_custom_provider() {
        let _env = crate::test_support::lock_test_env();
        let descriptor = codewhale_config::descriptors::bundled_provider_descriptors()
            .iter()
            .find(|descriptor| descriptor.matches("groq"))
            .expect("groq descriptor");
        let _key = crate::test_support::EnvVarGuard::remove(&descriptor.api_key_env);
        let config = Config::default();
        let mut picker = ProviderPickerView::new(ProviderKind::Deepseek, &config);
        picker.view = ProviderListView::Catalog;
        picker.show_all_providers = true;
        picker.selected_idx = picker
            .rows
            .iter()
            .position(|row| row.provider_id == descriptor.id)
            .expect("a Groq row");

        assert!(matches!(
            picker.handle_key(key(KeyCode::Enter)),
            ViewAction::None
        ));
        assert_eq!(picker.stage, Stage::CustomForm);
        assert_eq!(picker.custom_provider_field, CustomProviderField::ApiKeyEnv);
        assert_eq!(picker.custom_provider_id, descriptor.id);
        assert_eq!(picker.custom_provider_base_url, descriptor.base_url);
        assert_eq!(picker.custom_provider_model, descriptor.default_model);

        match picker.handle_key(key(KeyCode::Enter)) {
            ViewAction::EmitAndClose(ViewEvent::ProviderPickerCustomProviderSubmitted {
                provider_id,
                base_url,
                model,
                api_key_env,
            }) => {
                assert_eq!(provider_id, descriptor.id);
                assert_eq!(base_url, descriptor.base_url);
                assert_eq!(model.as_deref(), Some(descriptor.default_model.as_str()));
                assert_eq!(
                    api_key_env.as_deref(),
                    Some(descriptor.api_key_env.as_str())
                );
            }
            other => panic!("expected custom provider submit event, got {other:?}"),
        }
    }

    /// First-run catalog: the blank Custom slot fails route admission by
    /// design, but it is the way into the endpoint form, not a legacy route.
    #[test]
    fn blank_custom_slot_reads_as_setup_not_legacy() {
        let config = Config::default();
        let picker = ProviderPickerView::new(ProviderKind::Deepseek, &config);
        let row = picker
            .rows
            .iter()
            .find(|row| row.provider_id == ProviderKind::Custom.as_str())
            .expect("blank custom slot");
        assert_eq!(row.display_name, "Custom (OpenAI-compatible)");
        assert!(row.is_custom_placeholder());
        assert_eq!(
            row.list_row_hint(Locale::En, ProviderListView::Catalog),
            "add your own"
        );
    }

    #[test]
    fn fresh_install_custom_slot_reads_needs_endpoint_without_legacy_or_error() {
        let picker = ProviderPickerView::new(ProviderKind::Custom, &Config::default());
        let row = picker
            .rows
            .iter()
            .find(|row| row.provider_id == ProviderKind::Custom.as_str())
            .expect("custom slot");
        assert!(row.is_custom_placeholder());
        assert_eq!(row.detail_state_line(), "needs endpoint");
        assert!(!row.detail_state_line().contains("legacy"));
        assert!(row.messages.is_empty(), "{:?}", row.messages);
    }

    #[test]
    fn selected_custom_route_without_an_endpoint_keeps_its_admission_error() {
        let mut config = Config::default();
        config.provider = Some("custom".to_string());
        let picker = ProviderPickerView::new(ProviderKind::Custom, &config);
        let row = picker
            .rows
            .iter()
            .find(|row| row.provider_id == ProviderKind::Custom.as_str())
            .expect("custom slot");
        assert!(!row.is_custom_placeholder());
        assert!(
            row.messages
                .iter()
                .any(|m| m.contains("provider admission failed")),
            "{:?}",
            row.messages
        );
    }

    #[test]
    fn custom_placeholder_in_configured_search_and_after_named_custom_route_reads_cleanly() {
        let _lock = crate::test_support::lock_test_env();
        let _deepseek_key = EnvVarGuard::set("DEEPSEEK_API_KEY", "sk-deepseek-test");
        let _acme_key = EnvVarGuard::set("ACME_API_KEY", "sk-acme-test");

        let mut fresh = ProviderPickerView::new(ProviderKind::Deepseek, &Config::default());
        assert_eq!(fresh.view, ProviderListView::Configured);
        fresh.update_query("custom".to_string());
        let fresh_idx = fresh
            .rows
            .iter()
            .position(|row| row.provider_id == ProviderKind::Custom.as_str())
            .expect("custom slot");
        fresh.selected_idx = fresh_idx;
        let fresh_row = &fresh.rows[fresh_idx];
        assert!(fresh_row.is_custom_placeholder());
        assert_eq!(
            fresh_row.list_row_hint(Locale::En, ProviderListView::Configured),
            "add your own"
        );
        assert_eq!(
            fresh_row.list_row_hint(Locale::En, ProviderListView::Catalog),
            "add your own"
        );
        assert!(fresh_row.catalog_label().is_empty());
        assert_eq!(fresh_row.detail_state_line(), "needs endpoint");
        assert!(!fresh_row.detail_facts().contains("legacy"));
        assert!(!fresh_row.detail_facts().contains("unresolved"));

        let fresh_rendered = render_text(&fresh, 120, 24);
        assert!(fresh_rendered.contains("Add your own"), "{fresh_rendered}");
        assert!(!fresh_rendered.contains("legacy"), "{fresh_rendered}");
        assert!(!fresh_rendered.contains("unadmitted"), "{fresh_rendered}");
        assert!(!fresh_rendered.contains("unresolved"), "{fresh_rendered}");
        assert!(!fresh_rendered.contains("! "), "{fresh_rendered}");
        let ViewAction::Emit(ViewEvent::OpenTextPager {
            content: fresh_pager,
            ..
        }) = fresh.open_provider_details()
        else {
            panic!("expected pager details for placeholder")
        };
        assert!(fresh_pager.contains("needs endpoint"), "{fresh_pager}");
        assert!(!fresh_pager.contains("legacy"), "{fresh_pager}");
        assert!(!fresh_pager.contains("unadmitted"), "{fresh_pager}");
        assert!(!fresh_pager.contains("unresolved"), "{fresh_pager}");

        let mut custom_config = Config::default();
        custom_config.provider = Some("acme".to_string());
        custom_config.providers = Some(codewhale_runtime::config::ProvidersConfig {
            custom: std::collections::HashMap::from([(
                "acme".to_string(),
                codewhale_runtime::config::ProviderConfig {
                    kind: Some("openai-compatible".to_string()),
                    base_url: Some("https://api.acme.example/v1".to_string()),
                    model: Some("acme/code-1".to_string()),
                    api_key_env: Some("ACME_API_KEY".to_string()),
                    ..Default::default()
                },
            )]),
            ..Default::default()
        });
        let saved_picker = ProviderPickerView::new(ProviderKind::Custom, &custom_config);
        assert_eq!(saved_picker.view, ProviderListView::Configured);
        let saved_row = saved_picker
            .rows
            .iter()
            .find(|row| row.provider_id == "acme")
            .expect("saved named custom route");
        assert!(!saved_row.is_custom_placeholder());
        assert_eq!(
            saved_row.list_row_hint(Locale::En, ProviderListView::Configured),
            "key saved"
        );
        assert!(!saved_row.detail_state_line().contains("legacy"));
        let saved_rendered = render_text(&saved_picker, 120, 24);
        assert!(!saved_rendered.contains("legacy"), "{saved_rendered}");
        assert!(!saved_rendered.contains("unadmitted"), "{saved_rendered}");
        assert!(!saved_rendered.contains("unresolved"), "{saved_rendered}");

        let remaining_slot = ProviderDashboardRow::from_config(
            ProviderKind::Custom,
            ProviderKind::Custom,
            &custom_config,
        );
        assert!(remaining_slot.is_custom_placeholder());
        assert!(
            remaining_slot.messages.is_empty(),
            "{:?}",
            remaining_slot.messages
        );
        assert_eq!(
            remaining_slot.list_row_hint(Locale::En, ProviderListView::Configured),
            "add your own"
        );
        assert_eq!(remaining_slot.detail_state_line(), "needs endpoint");
        let slot_detail_text = saved_picker
            .provider_detail_lines(&remaining_slot)
            .join("\n");
        assert!(
            slot_detail_text.contains("needs endpoint"),
            "{slot_detail_text}"
        );
        assert!(!slot_detail_text.contains("legacy"), "{slot_detail_text}");
        assert!(
            !slot_detail_text.contains("unadmitted"),
            "{slot_detail_text}"
        );
        assert!(
            !slot_detail_text.contains("unresolved"),
            "{slot_detail_text}"
        );
        assert!(!slot_detail_text.contains("! "), "{slot_detail_text}");
    }

    #[test]
    fn default_view_shows_only_configured_providers() {
        // #3830: with nothing but the active provider set up, the default
        // list view excludes the unconfigured catalog noise — even though
        // `rows` (the underlying data) still has every provider, per
        // `picker_lists_all_providers` above. Doesn't assert an exact count:
        // `OpenaiCodex` reads a real OAuth file from disk in
        // `has_api_key_for`, so it's legitimately "configured" on a machine
        // with a prior Codex login and must not make this test host-dependent.
        let config = Config::default();
        let picker = ProviderPickerView::new(ProviderKind::Deepseek, &config);

        assert_eq!(picker.view, ProviderListView::Configured);
        let visible: Vec<ProviderKind> = picker
            .filtered_rows()
            .iter()
            .map(|(_, row)| row.provider)
            .collect();
        assert!(visible.contains(&ProviderKind::Deepseek), "{visible:?}");
        assert!(
            !visible.contains(&ProviderKind::Custom),
            "the unused custom-provider placeholder slot isn't \"configured\": {visible:?}"
        );
        for unconfigured in [
            ProviderKind::Zai,
            ProviderKind::Openrouter,
            ProviderKind::Novita,
            ProviderKind::Ollama,
        ] {
            assert!(
                !visible.contains(&unconfigured),
                "{unconfigured:?} has no credentials and isn't active: {visible:?}"
            );
        }
        assert!(
            picker.rows.len() > visible.len(),
            "underlying data keeps every provider"
        );
    }

    #[test]
    fn explicit_provider_config_marks_provider_configured_without_active_or_key() {
        // #3830: a non-default `[providers.<name>]` entry (here just a base
        // URL override, no key) counts as "configured" even though the
        // provider is neither active nor has working credentials.
        let config = {
            let __cw_config_init_0_0 = Some(codewhale_runtime::config::ProvidersConfig {
                openrouter: codewhale_runtime::config::ProviderConfig {
                    base_url: Some("https://custom.openrouter.example/v1".to_string()),
                    ..Default::default()
                },
                ..Default::default()
            });
            let mut __cw_config_init_0_value: Config = Config::default();
            __cw_config_init_0_value.providers = __cw_config_init_0_0;
            __cw_config_init_0_value
        };
        let picker = ProviderPickerView::new(ProviderKind::Deepseek, &config);
        let row = picker
            .rows
            .iter()
            .find(|row| row.provider == ProviderKind::Openrouter)
            .expect("openrouter row");
        assert!(row.is_configured);
        assert!(!row.has_key, "explicit config doesn't imply a working key");
    }

    #[test]
    fn empty_provider_headers_do_not_mark_provider_configured() {
        let _env = crate::test_support::lock_test_env();
        let _anthropic_key = crate::test_support::EnvVarGuard::remove("ANTHROPIC_API_KEY");
        let config = {
            let __cw_config_init_1_0 = Some(codewhale_runtime::config::ProvidersConfig {
                anthropic: codewhale_runtime::config::ProviderConfig {
                    http_headers: Some(std::collections::HashMap::new()),
                    ..Default::default()
                },
                ..Default::default()
            });
            let mut __cw_config_init_1_value: Config = Config::default();
            __cw_config_init_1_value.providers = __cw_config_init_1_0;
            __cw_config_init_1_value
        };
        let picker = ProviderPickerView::new(ProviderKind::Deepseek, &config);
        let anthropic = picker
            .rows
            .iter()
            .find(|row| row.provider == ProviderKind::Anthropic)
            .expect("anthropic row");

        assert!(
            !anthropic.is_configured,
            "an empty deserialized header table is default state, not setup"
        );
    }

    #[test]
    fn non_empty_provider_headers_mark_provider_configured() {
        let config = {
            let __cw_config_init_2_0 = Some(codewhale_runtime::config::ProvidersConfig {
                anthropic: codewhale_runtime::config::ProviderConfig {
                    http_headers: Some(std::collections::HashMap::from([(
                        "X-Route".to_string(),
                        "custom".to_string(),
                    )])),
                    ..Default::default()
                },
                ..Default::default()
            });
            let mut __cw_config_init_2_value: Config = Config::default();
            __cw_config_init_2_value.providers = __cw_config_init_2_0;
            __cw_config_init_2_value
        };
        let picker = ProviderPickerView::new(ProviderKind::Deepseek, &config);
        let anthropic = picker
            .rows
            .iter()
            .find(|row| row.provider == ProviderKind::Anthropic)
            .expect("anthropic row");

        assert!(
            anthropic.is_configured,
            "a user-authored header is meaningful explicit provider setup"
        );
    }

    #[test]
    fn blank_provider_header_entries_do_not_mark_provider_configured() {
        let _env = crate::test_support::lock_test_env();
        let _anthropic_key = crate::test_support::EnvVarGuard::remove("ANTHROPIC_API_KEY");
        let config = {
            let __cw_config_init_3_0 = Some(codewhale_runtime::config::ProvidersConfig {
                anthropic: codewhale_runtime::config::ProviderConfig {
                    http_headers: Some(std::collections::HashMap::from([
                        (" ".to_string(), "value".to_string()),
                        ("X-Blank".to_string(), "   ".to_string()),
                    ])),
                    ..Default::default()
                },
                ..Default::default()
            });
            let mut __cw_config_init_3_value: Config = Config::default();
            __cw_config_init_3_value.providers = __cw_config_init_3_0;
            __cw_config_init_3_value
        };
        assert!(
            !codewhale_engine::provider_readiness::provider_is_configured_for_active(
                &config,
                &(config).test_identity_for_kind(ProviderKind::Anthropic),
                &(config).test_identity_for_kind(ProviderKind::Deepseek),
            )
        );
    }

    #[test]
    fn self_hosted_provider_not_auto_configured_without_explicit_setup() {
        // #3830: `has_api_key_for` always reports `true` for self-hosted
        // providers (no auth required to route to them) — that must not, on
        // its own, make Ollama/Sglang/Vllm show up in the default
        // configured-only view for every user regardless of setup.
        let config = Config::default();
        let picker = ProviderPickerView::new(ProviderKind::Deepseek, &config);
        let ollama = picker
            .rows
            .iter()
            .find(|row| row.provider == ProviderKind::Ollama)
            .expect("ollama row");
        assert!(
            ollama.has_key,
            "self-hosted providers report has_key unconditionally"
        );
        assert!(
            !ollama.is_configured,
            "but that alone must not mark them configured"
        );

        // Active self-hosted provider still counts as configured.
        let active_config = {
            let __cw_config_init_4_0 = Some("ollama".into());
            let mut __cw_config_init_4_value: Config = Config::default();
            __cw_config_init_4_value.provider = __cw_config_init_4_0;
            __cw_config_init_4_value
        };
        let active_picker = ProviderPickerView::new(ProviderKind::Ollama, &active_config);
        let active_ollama = active_picker
            .rows
            .iter()
            .find(|row| row.provider == ProviderKind::Ollama)
            .expect("ollama row");
        assert!(active_ollama.is_configured);
    }

    #[test]
    fn explicit_provider_search_accepts_shortcut_letters_and_escape_restores_actions() {
        let _env = crate::test_support::lock_test_env();
        let mut picker = ProviderPickerView::new(ProviderKind::Deepseek, &Config::default());
        let view = picker.view;
        picker.handle_key(key(KeyCode::Char('/')));
        for ch in "Anthropic".chars() {
            assert!(matches!(
                picker.handle_key(KeyEvent::new(
                    KeyCode::Char(ch),
                    if ch.is_uppercase() {
                        KeyModifiers::SHIFT
                    } else {
                        KeyModifiers::NONE
                    }
                )),
                ViewAction::None
            ));
        }
        assert_eq!(picker.query, "Anthropic");
        assert_eq!(picker.stage, Stage::List);
        assert_eq!(picker.view, view);
        // Modified commands retain their own meaning in explicit search.
        let _ = picker.handle_key(KeyEvent::new(KeyCode::Char('t'), KeyModifiers::CONTROL));
        assert!(picker.connection_check.is_some());
        picker.handle_key(key(KeyCode::Esc));
        assert!(picker.connection_check.is_none());
        assert!(picker.search_mode);
        assert_eq!(picker.query, "Anthropic");
        assert!(matches!(
            picker.handle_key(KeyEvent::new(KeyCode::Char('v'), KeyModifiers::ALT)),
            ViewAction::Emit(ViewEvent::OpenTextPager { .. })
        ));
        assert!(
            picker
                .filtered_rows()
                .iter()
                .any(|(_, row)| row.provider == ProviderKind::Anthropic)
        );
        picker.handle_key(key(KeyCode::Esc));
        picker.handle_key(key(KeyCode::Char('/')));
        assert!(picker.handle_paste("Anthropic"));
        assert_eq!(picker.query, "Anthropic");
        picker.handle_key(key(KeyCode::Esc));
        assert!(!picker.search_mode);
        assert!(picker.query.is_empty());
        picker.handle_key(key(KeyCode::Char('A')));
        assert_ne!(picker.view, view);
        picker.handle_key(key(KeyCode::Char('/')));
        picker.handle_key(key(KeyCode::Esc));
        assert!(!picker.search_mode);
        picker.handle_key(key(KeyCode::Char('/')));
        for ch in "anthropic".chars() {
            picker.handle_key(key(KeyCode::Char(ch)));
        }
        assert_eq!(picker.selected_provider(), ProviderKind::Anthropic);
        let action = picker.handle_key(key(KeyCode::Enter));
        assert!(
            matches!(action, ViewAction::EmitAndClose(_)) || picker.stage != Stage::List,
            "Enter on a search result must apply or open its setup"
        );
    }

    #[test]
    fn provider_catalog_header_click_matches_keyboard_and_clears_stale_hits() {
        let _env = crate::test_support::lock_test_env();
        let config = Config::default();
        for (width, height) in [(40, 12), (80, 24), (140, 40)] {
            let mut picker = ProviderPickerView::new(ProviderKind::Deepseek, &config);
            let mut keyboard = ProviderPickerView::new(ProviderKind::Deepseek, &config);
            render_text(&picker, width, height);
            let hit = picker
                .list_screen
                .hit_for_view(ProviderListView::Catalog)
                .expect("all providers choice");
            assert!(hit.right() <= width && hit.y < height);
            assert!(matches!(
                picker.handle_mouse(MouseEvent {
                    kind: MouseEventKind::Down(MouseButton::Left),
                    column: hit.x,
                    row: hit.y,
                    modifiers: KeyModifiers::NONE,
                }),
                ViewAction::None
            ));
            keyboard.handle_key(key(KeyCode::Char('A')));
            assert_eq!(picker.view, keyboard.view);
            assert_eq!(picker.selected_idx, keyboard.selected_idx);
            // No matches must not retain clickable provider rows from the
            // previous frame.
            picker.update_query("definitely-no-provider-matches-this".into());
            render_text(&picker, width, height);
            assert!(picker.list_row_hitboxes.borrow().is_empty());
            render_text(&picker, 0, 0);
            assert!(
                picker
                    .list_screen
                    .hit_for_view(ProviderListView::Catalog)
                    .is_none()
            );
        }
    }

    #[test]
    fn toggle_view_reveals_full_catalog_and_back() {
        let config = Config::default();
        let mut picker = ProviderPickerView::new(ProviderKind::Deepseek, &config);
        let configured_count = picker.filtered_rows().len();
        assert_eq!(picker.view, ProviderListView::Configured);

        let action = picker.handle_key(key(KeyCode::Char('A')));
        assert!(matches!(action, ViewAction::None));
        assert_eq!(picker.view, ProviderListView::Catalog);
        assert_eq!(picker.filtered_rows().len(), picker.rows.len());
        assert!(picker.filtered_rows().len() > configured_count);

        picker.handle_key(key(KeyCode::Char('A')));
        assert_eq!(picker.view, ProviderListView::Configured);
        assert_eq!(picker.filtered_rows().len(), configured_count);
    }

    #[test]
    fn key_entry_hint_uses_metadata_env_vars() {
        assert_eq!(
            ProviderPickerView::env_var_for(ProviderKind::NvidiaNim),
            "NVIDIA_API_KEY / NVIDIA_NIM_API_KEY"
        );
    }

    #[test]
    fn key_entry_hint_includes_provider_credential_url() {
        let config = Config::default();
        let mut picker = ProviderPickerView::new(ProviderKind::Deepseek, &config);
        move_to_provider(&mut picker, ProviderKind::NvidiaNim);
        picker.handle_key(key(KeyCode::Enter));

        assert!(!words(&picker, 120, 20).contains("NVIDIA_API_KEY"));
        picker.handle_key(key(KeyCode::F(1)));
        let rendered = words(&picker, 120, 20);

        assert!(rendered.contains("NVIDIA_API_KEY / NVIDIA_NIM_API_KEY"));
        assert!(rendered.contains("https://build.nvidia.com/settings/api-keys"));
    }

    #[test]
    fn zai_key_entry_wraps_long_environment_guidance_without_hiding_credentials_url() {
        let config = Config::default();
        let mut picker = ProviderPickerView::new(ProviderKind::Deepseek, &config);
        move_to_provider(&mut picker, ProviderKind::Zai);
        picker.handle_key(key(KeyCode::Enter));

        picker.handle_key(key(KeyCode::F(1)));
        // The width of the dogfood screenshot, where the long sentence was cut
        // and pushed the credentials URL off the screen.
        let rendered = words(&picker, 100, 20);

        for name in [
            "ZAI_API_KEY",
            "Z_AI_API_KEY",
            "ZHIPU_API_KEY",
            "GLM_API_KEY",
        ] {
            assert!(rendered.contains(name), "missing {name}:\n{rendered}");
        }
        assert!(rendered.contains("open /connect again."), "{rendered}");
        assert!(rendered.contains("https://z.ai/model-api"), "{rendered}");
    }

    #[test]
    fn kimi_key_entry_uses_the_direct_api_key_console_without_oauth_copy() {
        let config = Config::default();
        let mut picker = ProviderPickerView::new(ProviderKind::Deepseek, &config);
        move_to_provider(&mut picker, ProviderKind::Moonshot);
        picker.handle_key(key(KeyCode::Enter));

        let rendered = render_text(&picker, 120, 20);

        assert!(rendered.contains("https://platform.kimi.ai/console/api-keys"));
        assert!(rendered.contains("Paste your key here"));
        assert!(!rendered.contains("OAuth"));
        assert!(!rendered.contains("device login"));
    }

    #[test]
    fn kimi_code_plan_key_entry_uses_membership_route_guidance() {
        let config = {
            let __cw_config_init_5_0 = Some("moonshot".to_string());
            let __cw_config_init_5_1 = Some(codewhale_runtime::config::ProvidersConfig {
                moonshot: codewhale_runtime::config::ProviderConfig {
                    base_url: Some(
                        codewhale_config::descriptors::defaults::DEFAULT_KIMI_CODE_BASE_URL
                            .to_string(),
                    ),
                    model: Some(
                        codewhale_config::catalog::reviewed::constants::KIMI_CODE_K3_MODEL
                            .to_string(),
                    ),
                    ..Default::default()
                },
                ..Default::default()
            });
            let mut __cw_config_init_5_value: Config = Default::default();
            __cw_config_init_5_value.provider = __cw_config_init_5_0;
            __cw_config_init_5_value.providers = __cw_config_init_5_1;
            __cw_config_init_5_value
        };
        let mut picker = ProviderPickerView::new(ProviderKind::Moonshot, &config);
        assert_eq!(picker.selected_provider(), ProviderKind::Moonshot);
        picker.handle_key(key(KeyCode::Enter));

        let rendered = words(&picker, 120, 24);

        assert!(rendered.contains("https://www.kimi.com/code/console"));
        // Both membership hosts are listed with the locale-neutral `|`
        // separator: the `{route}` replacement must not embed a hard-coded
        // English connector into translated hints.
        assert!(rendered.contains("api.kimi.com/coding/v1 | api.kimi.ai/coding/v1"));
        assert!(rendered.contains("does not import Kimi CLI credentials"));
        assert!(!rendered.contains("https://platform.kimi.ai/console/api-keys"));
        assert!(!rendered.contains("OAuth"));
    }

    #[test]
    fn recovery_picker_keeps_active_route_and_esc_makes_no_change() {
        let config = {
            let __cw_config_init_6_0 = Some("moonshot".to_string());
            let __cw_config_init_6_1 = Some(codewhale_runtime::config::ProvidersConfig {
                moonshot: codewhale_runtime::config::ProviderConfig {
                    base_url: Some(
                        codewhale_config::descriptors::defaults::DEFAULT_KIMI_CODE_BASE_URL
                            .to_string(),
                    ),
                    model: Some(
                        codewhale_config::catalog::reviewed::constants::KIMI_CODE_K3_MODEL
                            .to_string(),
                    ),
                    ..Default::default()
                },
                ..Default::default()
            });
            let mut __cw_config_init_6_value: Config = Default::default();
            __cw_config_init_6_value.provider = __cw_config_init_6_0;
            __cw_config_init_6_value.providers = __cw_config_init_6_1;
            __cw_config_init_6_value
        };
        let mut picker = ProviderPickerView::new(ProviderKind::Moonshot, &config);

        assert_eq!(picker.stage, Stage::List);
        assert_eq!(picker.selected_provider(), ProviderKind::Moonshot);
        assert!(matches!(
            picker.handle_key(key(KeyCode::Esc)),
            ViewAction::EmitAndClose(ViewEvent::ProviderPickerDismissed { .. })
        ));
        assert_eq!(config.provider.as_deref(), Some("moonshot"));
        assert_eq!(
            config
                .provider_config_for(&config.test_identity_for_kind(ProviderKind::Moonshot))
                .and_then(|entry| entry.base_url.as_deref()),
            Some(codewhale_config::descriptors::defaults::DEFAULT_KIMI_CODE_BASE_URL)
        );
    }

    #[test]
    fn recovery_model_pick_restores_exact_kimi_code_k3_without_catalog_leakage() {
        let _catalog = codewhale_engine::provider_lake::lock_live_snapshot();
        let mut config = {
            let __cw_config_init_7_0 = Some("moonshot".to_string());
            let __cw_config_init_7_1 = Some(codewhale_runtime::config::ProvidersConfig {
                moonshot: codewhale_runtime::config::ProviderConfig {
                    base_url: Some(
                        codewhale_config::descriptors::defaults::DEFAULT_KIMI_CODE_BASE_URL
                            .to_string(),
                    ),
                    model: Some(
                        codewhale_config::catalog::reviewed::constants::KIMI_CODE_K3_MODEL
                            .to_string(),
                    ),
                    ..Default::default()
                },
                ..Default::default()
            });
            let mut __cw_config_init_7_value: Config = Default::default();
            __cw_config_init_7_value.provider = __cw_config_init_7_0;
            __cw_config_init_7_value.providers = __cw_config_init_7_1;
            __cw_config_init_7_value
        };
        let picker = ProviderPickerView::new_for_model_pick_after_validation(
            ProviderKind::Moonshot,
            &(config).test_identity_for_kind(ProviderKind::Moonshot),
            &config,
            None,
            "validated-key".to_string(),
            None,
        )
        .expect("Kimi route row");

        assert_eq!(picker.selected_model.as_deref(), Some("k3"));
        assert_eq!(
            picker
                .model_options
                .iter()
                .filter(|model| model.eq_ignore_ascii_case("k3"))
                .count(),
            1,
            "the current wire model must be appended once, case-insensitively"
        );

        config
            .providers
            .as_mut()
            .expect("providers")
            .moonshot
            .base_url =
            Some(codewhale_config::descriptors::defaults::DEFAULT_MOONSHOT_BASE_URL.to_string());
        let generic = ProviderPickerView::new_for_model_pick_after_validation(
            ProviderKind::Moonshot,
            &(config).test_identity_for_kind(ProviderKind::Moonshot),
            &config,
            None,
            "validated-key".to_string(),
            None,
        )
        .expect("generic Moonshot row");
        assert!(
            !generic
                .model_options
                .iter()
                .any(|model| model.eq_ignore_ascii_case("k3")),
            "bare K3 stays route-local and must not be added to generic Moonshot"
        );
    }

    #[test]
    fn setup_provider_key_entry_matrix_keeps_hosted_codex_and_local_hints_distinct() {
        let _guard = crate::test_support::lock_test_env();
        let tmp = tempfile::TempDir::new().expect("tempdir");
        let codewhale_home = tmp.path().join(".codewhale");
        let _home = crate::test_support::EnvVarGuard::set("HOME", tmp.path());
        let _userprofile = crate::test_support::EnvVarGuard::set("USERPROFILE", tmp.path());
        let _codewhale_home =
            crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", &codewhale_home);
        let _deepseek_key = crate::test_support::EnvVarGuard::remove("DEEPSEEK_API_KEY");
        let _deepseek_source = crate::test_support::EnvVarGuard::remove("DEEPSEEK_API_KEY_SOURCE");
        let _codex_key = crate::test_support::EnvVarGuard::remove("OPENAI_CODEX_ACCESS_TOKEN");
        let _codex_legacy_key = crate::test_support::EnvVarGuard::remove("CODEX_ACCESS_TOKEN");
        let config = Config::default();

        let mut hosted = ProviderPickerView::new_for_setup(
            ProviderKind::Openai,
            Some(ProviderKind::Deepseek.as_str().into()),
            &config,
            None,
        );
        assert_eq!(hosted.stage, Stage::KeyEntry);
        assert_eq!(hosted.selected_provider(), ProviderKind::Deepseek);
        hosted.handle_key(key(KeyCode::F(1)));
        let hosted_text = words(&hosted, 120, 20);
        assert!(hosted_text.contains("DEEPSEEK_API_KEY"), "{hosted_text}");
        assert!(
            hosted_text.contains("https://platform.deepseek.com/api_keys"),
            "{hosted_text}"
        );
        assert!(!hosted_text.contains("OAuth"), "{hosted_text}");

        let codex = ProviderPickerView::new_for_setup(
            ProviderKind::Deepseek,
            Some(ProviderKind::OpenaiCodex.as_str().into()),
            &config,
            None,
        );
        assert_eq!(codex.stage, Stage::ChatgptAuthChoice);
        assert_eq!(codex.selected_provider(), ProviderKind::OpenaiCodex);
        let codex_text = words(&codex, 120, 20);
        assert!(codex_text.contains("Sign in with ChatGPT"), "{codex_text}");
        assert!(codex_text.contains("subscription"), "{codex_text}");
        assert!(codex_text.contains("openai"), "{codex_text}");
        assert!(codex_text.contains("API-key"), "{codex_text}");
        assert!(!codex_text.contains("Import Codex CLI"), "{codex_text}");
        assert!(!codex_text.contains("Paste your key here"), "{codex_text}");

        let local = ProviderPickerView::new_for_setup(
            ProviderKind::Deepseek,
            Some(ProviderKind::Ollama.as_str().into()),
            &config,
            None,
        );
        assert_eq!(local.stage, Stage::List);
        assert_eq!(local.selected_provider(), ProviderKind::Ollama);
        let local_text = render_text(&local, 120, 20);
        assert!(!local_text.contains("Credentials:"), "{local_text}");

        let mut custom = std::collections::HashMap::new();
        custom.insert(
            "my_thing".to_string(),
            codewhale_runtime::config::ProviderConfig {
                kind: Some("openai-compatible".to_string()),
                base_url: Some("https://api.example.com/v1".to_string()),
                model: Some("vendor/custom-model-v1".to_string()),
                api_key_env: Some("EXAMPLE_API_KEY".to_string()),
                ..Default::default()
            },
        );
        let _custom_key = crate::test_support::EnvVarGuard::remove("EXAMPLE_API_KEY");
        let custom_config = {
            let __cw_config_init_8_0 = Some("my_thing".to_string());
            let __cw_config_init_8_1 = Some(codewhale_runtime::config::ProvidersConfig {
                custom,
                ..Default::default()
            });
            let mut __cw_config_init_8_value: Config = Config::default();
            __cw_config_init_8_value.provider = __cw_config_init_8_0;
            __cw_config_init_8_value.providers = __cw_config_init_8_1;
            __cw_config_init_8_value
        };
        let mut custom_picker =
            ProviderPickerView::new_for_setup(ProviderKind::Custom, None, &custom_config, None);
        let custom_row = &custom_picker.rows[custom_picker.selected_idx];
        assert_eq!(custom_row.provider, ProviderKind::Custom);
        assert_eq!(custom_row.provider_id, "my_thing");
        assert!(
            custom_row
                .messages
                .iter()
                .any(|message| message.contains("EXAMPLE_API_KEY")),
            "custom setup row should name its configured auth env var: {:?}",
            custom_row.messages
        );
        custom_picker.handle_key(key(KeyCode::F(1)));
        let custom_text = words(&custom_picker, 120, 20);
        assert!(custom_text.contains("my_thing"), "{custom_text}");
        let custom_text = details(&custom_picker);
        assert!(custom_text.contains("EXAMPLE_API_KEY"), "{custom_text}");
        assert!(!custom_text.contains("Credentials:"), "{custom_text}");
    }

    #[test]
    fn provider_dashboard_row_models_local_readiness_without_rendering() {
        let config = {
            let __cw_config_init_9_0 = Some("ollama".into());
            let mut __cw_config_init_9_value: Config = Config::default();
            __cw_config_init_9_value.provider = __cw_config_init_9_0;
            __cw_config_init_9_value
        };
        let row =
            ProviderDashboardRow::from_config(ProviderKind::Ollama, ProviderKind::Ollama, &config);

        assert_eq!(row.provider_id, "ollama");
        assert_eq!(row.auth_status, ProviderAuthStatus::Local);
        assert_eq!(row.readiness, ResolvedProviderReadiness::LocalUnchecked);
        assert_eq!(row.supported_protocols, vec!["chat".to_string()]);
        // Slice D: cost is model-level — a local model prices as local.
        assert_eq!(model_cost_label(ProviderKind::Ollama, "llama3"), "local");
        assert!(row.base_url.contains("localhost:11434"));
        assert!(row.is_active);
    }

    #[test]
    fn ollama_cloud_row_requires_credentials_and_is_not_labeled_local() {
        let _env_lock = crate::test_support::lock_test_env();
        let temp = tempfile::tempdir().expect("isolated credential home");
        let _home = EnvVarGuard::set("CODEWHALE_HOME", temp.path());
        let _backend = EnvVarGuard::set("CODEWHALE_SECRET_BACKEND", "file");
        let _ollama_cloud_key = EnvVarGuard::remove("OLLAMA_CLOUD_API_KEY");
        let _ollama_key = EnvVarGuard::remove("OLLAMA_API_KEY");
        let _cli_source = EnvVarGuard::remove("DEEPSEEK_API_KEY_SOURCE");
        let _cli_key = EnvVarGuard::remove("CODEWHALE_CLI_API_KEY");

        let mut config = {
            let __cw_config_init_10_0 = Some("ollama".to_string());
            let __cw_config_init_10_1 = Some(codewhale_runtime::config::ProvidersConfig {
                ollama: codewhale_runtime::config::ProviderConfig {
                    base_url: Some(codewhale_config::provider::OLLAMA_CLOUD_BASE_URL.to_string()),
                    ..Default::default()
                },
                ..Default::default()
            });
            let mut __cw_config_init_10_value: Config = Default::default();
            __cw_config_init_10_value.provider = __cw_config_init_10_0;
            __cw_config_init_10_value.providers = __cw_config_init_10_1;
            __cw_config_init_10_value
        };

        assert_eq!(
            config.active_provider_identity().unwrap().provider,
            ProviderKind::OllamaCloud
        );
        let missing = ProviderDashboardRow::from_config(
            ProviderKind::OllamaCloud,
            ProviderKind::OllamaCloud,
            &config,
        );
        assert_eq!(missing.auth_status, ProviderAuthStatus::Missing);
        assert_eq!(missing.readiness, ResolvedProviderReadiness::MissingKey);
        // Slice D: no provider-level cost leaks into the catalog hint.
        assert!(!missing.detail_state_line().contains("cost:"));
        assert!(!missing.detail_state_line().contains("(self-hosted)"));
        assert!(
            missing
                .messages
                .iter()
                .any(|message| message.contains("OLLAMA_API_KEY")),
            "missing Cloud key guidance: {:?}",
            missing.messages
        );

        config.providers.as_mut().expect("providers").ollama.api_key =
            Some("ollama-cloud-key".to_string());
        let configured = ProviderDashboardRow::from_config(
            ProviderKind::OllamaCloud,
            ProviderKind::OllamaCloud,
            &config,
        );
        assert_eq!(configured.auth_status, ProviderAuthStatus::Configured);
        assert_eq!(
            configured.readiness,
            ResolvedProviderReadiness::SavedUnchecked
        );
        assert!(!configured.detail_state_line().contains("(self-hosted)"));
    }

    #[test]
    fn deepseek_cn_row_uses_shared_readiness_and_strict_model_validation() {
        let _lock = crate::test_support::lock_test_env();
        let _key = crate::test_support::EnvVarGuard::remove("DEEPSEEK_API_KEY");
        let missing = {
            let __cw_config_init_11_0 = Some("deepseek-cn".to_string());
            let mut __cw_config_init_11_value: Config = Default::default();
            __cw_config_init_11_value.provider = __cw_config_init_11_0;
            __cw_config_init_11_value
        };
        let missing_row = ProviderDashboardRow::from_config_with_provider_id(
            ProviderKind::Deepseek,
            ProviderKind::Deepseek,
            &missing,
            Some("deepseek-cn"),
            Some("deepseek-cn"),
            None,
        );
        assert_eq!(missing_row.readiness, ResolvedProviderReadiness::MissingKey);
        assert_ne!(missing_row.auth_status, ProviderAuthStatus::Legacy);

        let configured = {
            let __cw_config_init_12_0 = Some("deepseek-cn".to_string());
            let __cw_config_init_12_1 = Some(codewhale_runtime::config::ProvidersConfig {
                deepseek_cn: codewhale_runtime::config::ProviderConfig {
                    api_key: Some("deepseek-cn-test-key".to_string()),
                    model: Some("deepseek-v4-pro".to_string()),
                    ..Default::default()
                },
                ..Default::default()
            });
            let mut __cw_config_init_12_value: Config = Default::default();
            __cw_config_init_12_value.provider = __cw_config_init_12_0;
            __cw_config_init_12_value.providers = __cw_config_init_12_1;
            __cw_config_init_12_value
        };
        let configured_row = ProviderDashboardRow::from_config_with_provider_id(
            ProviderKind::Deepseek,
            ProviderKind::Deepseek,
            &configured,
            Some("deepseek-cn"),
            Some("deepseek-cn"),
            None,
        );
        assert_eq!(
            configured_row.readiness,
            ResolvedProviderReadiness::SavedUnchecked
        );
        let mut inactive = configured_row.clone();
        inactive.is_active = false;
        assert_eq!(
            inactive.list_row_hint(Locale::En, ProviderListView::Catalog),
            "key saved"
        );

        let mut invalid = configured;
        invalid
            .providers
            .as_mut()
            .expect("providers")
            .deepseek_cn
            .model = Some("anthropic/claude-foreign".to_string());
        let invalid_row = ProviderDashboardRow::from_config_with_provider_id(
            ProviderKind::Deepseek,
            ProviderKind::Deepseek,
            &invalid,
            Some("deepseek-cn"),
            Some("deepseek-cn"),
            None,
        );
        assert_eq!(
            invalid_row.readiness,
            ResolvedProviderReadiness::InvalidRoute
        );
    }

    #[test]
    fn provider_health_requires_observed_success_and_keeps_failure_reason() {
        let config = Config::default().with_legacy_root(Some("saved-key".to_string()), None);
        let unchecked = ProviderPickerView::new(ProviderKind::Deepseek, &config);
        let row = unchecked
            .rows
            .iter()
            .find(|row| row.provider == ProviderKind::Deepseek)
            .expect("DeepSeek row");
        assert_eq!(row.readiness, ResolvedProviderReadiness::SavedUnchecked);
        // Readiness is per route identity (provider + endpoint + auth class +
        // model), so record the check against the row's own default-route
        // model. A hardcoded model literal goes stale whenever the provider's
        // default route moves — which is exactly what happened here.
        let row_model = row.default_route.logical_model.clone();

        let mut health = ProviderReadinessSnapshot::default();
        health.record_success(
            &config,
            &codewhale_engine::route_receipt::TurnRouteReceipt::for_test_fixture(
                &config,
                ProviderKind::Deepseek,
                &row_model,
            ),
            &row_model,
        );
        let ready =
            ProviderPickerView::new(ProviderKind::Deepseek, &config).with_provider_health(&health);
        assert_eq!(
            ready
                .rows
                .iter()
                .find(|row| row.provider == ProviderKind::Deepseek)
                .unwrap()
                .readiness,
            ResolvedProviderReadiness::Ready
        );

        health.record_failure_message(
            &config,
            &(config).test_identity_for_kind(ProviderKind::Deepseek),
            &row_model,
            codewhale_error_taxonomy::ErrorCategory::Authentication,
            "credential rejected",
        );
        let failed =
            ProviderPickerView::new(ProviderKind::Deepseek, &config).with_provider_health(&health);
        let row = failed
            .rows
            .iter()
            .find(|row| row.provider == ProviderKind::Deepseek)
            .unwrap();
        assert!(row.readiness.label().contains("last check failed"));
        assert!(
            row.messages
                .iter()
                .any(|message| message == "credential rejected")
        );
    }

    /// Release QA: a DeepSeek key from the environment that the provider
    /// refused stayed "key saved · not checked" (an ambient key has no
    /// read-only generation), and Enter re-applied the same key, looping
    /// send → setup → send. The rejection holds for every model on the route.
    #[test]
    fn rejected_env_key_is_marked_and_enter_asks_for_a_new_key() {
        let _lock = crate::test_support::lock_test_env();
        let _cli = EnvVarGuard::remove(codewhale_config::CLI_API_KEY_ENV);
        let _source = EnvVarGuard::remove("DEEPSEEK_API_KEY_SOURCE");
        let _key = EnvVarGuard::set("DEEPSEEK_API_KEY", "sk-env-rejected");
        let config = Config::default();
        let identity = config.test_identity_for_kind(ProviderKind::Deepseek);
        assert!(
            config
                .readonly_health_credential_generation(&identity)
                .is_none(),
            "fixture must exercise the opaque ambient-key path"
        );
        let mut health = ProviderReadinessSnapshot::default();
        health.record_failure(
            &config,
            &codewhale_engine::route_receipt::TurnRouteReceipt::for_test_fixture(
                &config,
                ProviderKind::Deepseek,
                "model-the-turn-ran",
            ),
            "model-the-turn-ran",
            &codewhale_error_taxonomy::ErrorEnvelope::fatal_auth(
                "Authentication failed: invalid API key",
            ),
        );

        let mut picker = ProviderPickerView::new_for_onboarding(
            ProviderKind::Deepseek,
            Some(ProviderKind::Deepseek.as_str().into()),
            &config,
            None,
        )
        .with_provider_health(&health);
        assert_eq!(picker.selected_provider(), ProviderKind::Deepseek);
        let readiness = picker.rows[picker.selected_idx].readiness.clone();
        assert!(
            matches!(
                readiness,
                ResolvedProviderReadiness::SavedLastCheckFailed {
                    category: codewhale_error_taxonomy::ErrorCategory::Authentication,
                    ..
                }
            ),
            "{readiness:?}"
        );
        assert!(!format!("{readiness:?}").contains("sk-env-rejected"));

        let action = picker.handle_key(key(KeyCode::Enter));
        assert!(
            matches!(action, ViewAction::None),
            "Enter must not re-apply the refused key"
        );
        assert_eq!(picker.stage, Stage::KeyEntry);
        assert!(picker.api_key_input.is_empty());
    }

    #[test]
    fn openai_codex_row_is_experimental_and_tagged_in_hint() {
        let config = Config::default();
        let row = ProviderDashboardRow::from_config(
            ProviderKind::OpenaiCodex,
            ProviderKind::Deepseek,
            &config,
        );

        // #2984: maturity is a separate axis from auth/readiness.
        assert_eq!(row.maturity, ProviderMaturity::Experimental);
        assert!(
            row.detail_state_line().contains("experimental"),
            "experimental maturity must surface in the hint, got {:?}",
            row.detail_state_line()
        );
    }

    #[test]
    fn mainstream_provider_is_supported_without_experimental_tag() {
        let config = Config::default();
        let row = ProviderDashboardRow::from_config(
            ProviderKind::Deepseek,
            ProviderKind::Deepseek,
            &config,
        );

        // #2984: supported integrations stay noise-free (no tag).
        assert_eq!(row.maturity, ProviderMaturity::Supported);
        assert!(
            !row.detail_state_line().contains("experimental"),
            "supported providers must omit the experimental tag, got {:?}",
            row.detail_state_line()
        );
    }

    #[test]
    fn provider_dashboard_row_surfaces_glm_reasoning_controls() {
        let config = {
            let __cw_config_init_14_0 = Some("max".to_string());
            let __cw_config_init_14_1 = Some(codewhale_runtime::config::ProvidersConfig {
                zai: codewhale_runtime::config::ProviderConfig {
                    api_key: Some("zai-key".to_string()),
                    model: Some("GLM-5.2".to_string()),
                    ..Default::default()
                },
                ..Default::default()
            });
            let mut __cw_config_init_14_value: Config = Config::default();
            __cw_config_init_14_value.reasoning_effort = __cw_config_init_14_0;
            __cw_config_init_14_value.providers = __cw_config_init_14_1;
            __cw_config_init_14_value
        };
        let row = ProviderDashboardRow::from_config(ProviderKind::Zai, ProviderKind::Zai, &config);

        assert_eq!(row.default_route.wire_model, "GLM-5.2");
        assert_eq!(row.reasoning.support, ProviderReasoningSupport::Supported);
        assert_eq!(
            row.reasoning.controls,
            vec!["high".to_string(), "max".to_string()]
        );
        assert_eq!(
            row.reasoning.stream_visibility,
            ProviderReasoningStreamVisibility::StructuredThinking
        );
        assert_eq!(row.reasoning.selected_control.as_deref(), Some("max"));
        assert!(row.detail_facts().contains("reasoning:high/max"));
        assert!(row.detail_facts().contains("stream:structured"));
    }

    #[test]
    fn provider_dashboard_row_surfaces_modelstudio_structured_thinking() {
        let config = {
            let __cw_config_init_15_0 = Some(codewhale_runtime::config::ProvidersConfig {
                modelstudio_token_plan: codewhale_runtime::config::ProviderConfig {
                    api_key: Some("modelstudio-key".to_string()),
                    model: Some("qwen3.8-max".to_string()),
                    ..Default::default()
                },
                ..Default::default()
            });
            let mut __cw_config_init_15_value: Config = Config::default();
            __cw_config_init_15_value.providers = __cw_config_init_15_0;
            __cw_config_init_15_value
        };
        let row = ProviderDashboardRow::from_config(
            ProviderKind::ModelstudioTokenPlan,
            ProviderKind::ModelstudioTokenPlan,
            &config,
        );

        assert_eq!(row.reasoning.support, ProviderReasoningSupport::Supported);
        assert_eq!(
            row.reasoning.stream_visibility,
            ProviderReasoningStreamVisibility::StructuredThinking
        );
        assert!(row.detail_facts().contains("stream:structured"));
    }

    #[test]
    fn provider_dashboard_row_surfaces_kimi_code_k3_reasoning_only_on_exact_route() {
        let config = {
            let __cw_config_init_16_0 = Some(codewhale_runtime::config::ProvidersConfig {
                moonshot: codewhale_runtime::config::ProviderConfig {
                    api_key: Some("kimi-code-key".to_string()),
                    base_url: Some(
                        codewhale_config::descriptors::defaults::DEFAULT_KIMI_CODE_BASE_URL
                            .to_string(),
                    ),
                    model: Some(
                        codewhale_config::catalog::reviewed::constants::KIMI_CODE_K3_MODEL
                            .to_string(),
                    ),
                    ..Default::default()
                },
                ..Default::default()
            });
            let mut __cw_config_init_16_value: Config = Config::default();
            __cw_config_init_16_value.providers = __cw_config_init_16_0;
            __cw_config_init_16_value
        };
        let row = ProviderDashboardRow::from_config(
            ProviderKind::Moonshot,
            ProviderKind::Moonshot,
            &config,
        );

        assert_eq!(
            row.default_route.wire_model,
            codewhale_config::catalog::reviewed::constants::KIMI_CODE_K3_MODEL
        );
        assert_eq!(row.reasoning.support, ProviderReasoningSupport::Supported);
        assert_eq!(
            row.reasoning.stream_visibility,
            ProviderReasoningStreamVisibility::StructuredThinking
        );
        assert_eq!(
            row.reasoning.controls,
            vec!["low".to_string(), "high".to_string(), "max".to_string()]
        );
        assert_eq!(
            row.capabilities.context_window,
            Some(262_144),
            "the picker must show the route-effective K3 baseline, not the generic fallback"
        );
        assert_eq!(
            row.capabilities.context_window_source.as_deref(),
            Some("static Kimi Code safe floor"),
            "the picker must name the provenance instead of presenting a bare limit as provider fact"
        );
        assert!(
            row.detail_facts()
                .contains("262K ctx (static Kimi Code safe floor)"),
            "the compact picker receipt must retain context provenance: {}",
            row.detail_facts()
        );

        let mut direct = config.clone();
        direct
            .providers
            .as_mut()
            .expect("providers")
            .moonshot
            .base_url =
            Some(codewhale_config::descriptors::defaults::DEFAULT_MOONSHOT_BASE_URL.to_string());
        let direct_row = ProviderDashboardRow::from_config(
            ProviderKind::Moonshot,
            ProviderKind::Moonshot,
            &direct,
        );
        assert_ne!(
            direct_row.reasoning.support,
            ProviderReasoningSupport::Supported,
            "generic Moonshot k3 must not inherit Kimi Code's route-owned capability"
        );
        // The generic model-facts table now carries the same conservative
        // number for bare `k3`, so the route-ownership distinction lives in
        // provenance: the direct Moonshot row must never claim the Kimi Code
        // route-owned floor as its source.
        assert_ne!(
            direct_row.capabilities.context_window_source.as_deref(),
            Some("static Kimi Code safe floor")
        );
    }

    #[test]
    fn provider_row_query_matches_the_start_of_its_default_model() {
        let mut config = Config::default();
        config.providers = Some(codewhale_runtime::config::ProvidersConfig {
            zai: codewhale_runtime::config::ProviderConfig {
                api_key: Some("zai-key".to_string()),
                model: Some("GLM-5.2".to_string()),
                ..Default::default()
            },
            ..Default::default()
        });
        let row = ProviderDashboardRow::from_config(ProviderKind::Zai, ProviderKind::Zai, &config);
        let view = ProviderListView::Catalog;
        assert!(row.matches_query("glm-5.2", Locale::En, view));
        assert!(row.matches_query("GLM", Locale::En, view));
        assert!(row.matches_query("zhipu", Locale::En, view));
        assert!(!row.matches_query("5.2", Locale::En, view));
        assert!(!row.matches_query("anthropic", Locale::En, view));
    }

    #[test]
    fn provider_filter_matches_only_what_the_row_names() {
        let config = Config::default();
        let mut picker = ProviderPickerView::new(ProviderKind::Deepseek, &config);
        picker.update_query("open".to_string());
        let shown: Vec<&ProviderDashboardRow> = (0..picker.rows.len())
            .filter(|idx| picker.row_visible(*idx))
            .map(|idx| &picker.rows[idx])
            .collect();
        assert!(shown.iter().any(|row| row.provider == ProviderKind::Openai));
        assert!(
            shown
                .iter()
                .any(|row| row.provider == ProviderKind::Openrouter)
        );
        assert!(shown.iter().all(|row| row.provider != ProviderKind::Google));
        for row in shown {
            assert!(
                [
                    row.display_name.clone(),
                    row.provider_id.clone(),
                    row.provider.as_str().to_string(),
                    row.list_row_hint(Locale::En, picker.view).into_owned(),
                ]
                .iter()
                .any(|field| field.to_ascii_lowercase().contains("open")),
                "{} ({}) matched `open` through a field its row does not show",
                row.display_name,
                row.provider_id
            );
        }
    }

    #[test]
    fn provider_dashboard_row_surfaces_zai_concurrency_cap() {
        let config = Config::default();
        let row =
            ProviderDashboardRow::from_config(ProviderKind::Zai, ProviderKind::Deepseek, &config);

        assert_eq!(
            row.request_concurrency.limit,
            Some(codewhale_runtime::config::DEFAULT_ZAI_PROVIDER_MAX_CONCURRENCY)
        );
        assert_eq!(row.request_concurrency.active, None);
        assert!(
            row.detail_facts().contains("req:cap 3"),
            "Z.ai's effective default cap must surface in /provider, got {:?}",
            row.detail_facts()
        );
    }

    #[test]
    fn provider_dashboard_row_surfaces_active_provider_requests() {
        let config = {
            let __cw_config_init_18_0 = Some("zai".into());
            let mut __cw_config_init_18_value: Config = Config::default();
            __cw_config_init_18_value.provider = __cw_config_init_18_0;
            __cw_config_init_18_value
        };
        let runtime_status = ProviderRuntimeStatus {
            provider: ProviderKind::Zai,
            request_concurrency_limit: Some(
                codewhale_runtime::config::DEFAULT_ZAI_PROVIDER_MAX_CONCURRENCY,
            ),
            active_provider_requests: 2,
        };
        let mut picker = ProviderPickerView::new_with_runtime_status(
            ProviderKind::Zai,
            &config,
            Some(runtime_status),
        );

        move_to_provider(&mut picker, ProviderKind::Zai);
        let row = &picker.rows[picker.selected_idx];

        assert_eq!(
            row.request_concurrency.limit,
            Some(codewhale_runtime::config::DEFAULT_ZAI_PROVIDER_MAX_CONCURRENCY)
        );
        assert_eq!(row.request_concurrency.active, Some(2));
        assert!(
            row.detail_facts().contains("req:2/3"),
            "active runtime concurrency must surface in /provider, got {:?}",
            row.detail_facts()
        );
    }

    #[test]
    fn provider_dashboard_row_surfaces_codex_reasoning_scale() {
        let config = {
            let __cw_config_init_19_0 = Some("max".to_string());
            let mut __cw_config_init_19_value: Config = Config::default();
            __cw_config_init_19_value.reasoning_effort = __cw_config_init_19_0;
            __cw_config_init_19_value
        };
        let row = ProviderDashboardRow::from_config(
            ProviderKind::OpenaiCodex,
            ProviderKind::OpenaiCodex,
            &config,
        );

        assert_eq!(row.reasoning.support, ProviderReasoningSupport::Supported);
        assert_eq!(
            row.reasoning.controls,
            vec![
                "low".to_string(),
                "medium".to_string(),
                "high".to_string(),
                "max".to_string(),
            ]
        );
        assert_eq!(
            row.reasoning.stream_visibility,
            ProviderReasoningStreamVisibility::StructuredThinking
        );
        assert_eq!(row.reasoning.selected_control.as_deref(), Some("max"));
        assert!(row.detail_facts().contains("reasoning:low/medium/high/max"));

        let controls = codex_reasoning_controls_from_efforts(&[
            "low".to_string(),
            "medium".to_string(),
            "high".to_string(),
            "xhigh".to_string(),
            "max".to_string(),
            "ultra".to_string(),
        ]);
        assert_eq!(
            controls,
            vec!["low", "medium", "high", "xhigh", "max", "ultra"]
        );
    }

    #[test]
    fn provider_dashboard_row_surfaces_capability_and_metadata_badges() {
        let config = {
            let __cw_config_init_20_0 = Some(codewhale_runtime::config::ProvidersConfig {
                deepseek: codewhale_runtime::config::ProviderConfig {
                    api_key: Some("deepseek-key".to_string()),
                    ..Default::default()
                },
                ..Default::default()
            });
            let mut __cw_config_init_20_value: Config = Config::default();
            __cw_config_init_20_value.providers = __cw_config_init_20_0;
            __cw_config_init_20_value
        };
        let row = ProviderDashboardRow::from_config(
            ProviderKind::Deepseek,
            ProviderKind::Deepseek,
            &config,
        );

        // Metadata badges are projected from the resolved capability profile,
        // never hardcoded per UI surface.
        assert!(row.capabilities.context_window.is_some());
        assert!(row.capabilities.max_output.is_some());
        let hint = row.detail_facts();
        assert!(hint.contains(" ctx"), "metadata badge missing: {hint}");
        assert!(hint.contains(" out"), "metadata badge missing: {hint}");
        assert!(hint.contains("tools"), "capability badge missing: {hint}");
        assert!(!hint.contains("tools:y"), "raw badge format leaked: {hint}");
    }

    #[test]
    fn provider_dashboard_row_classifies_model_origin() {
        // Default: no configured model override.
        let config = Config::default();
        let row = ProviderDashboardRow::from_config(
            ProviderKind::Deepseek,
            ProviderKind::Deepseek,
            &config,
        );
        assert_eq!(row.model_origin, ProviderModelOrigin::Default);
        assert_eq!(row.model_origin, ProviderModelOrigin::Default);

        // Saved: a configured model override for the provider.
        let config = {
            let __cw_config_init_21_0 = Some(codewhale_runtime::config::ProvidersConfig {
                deepseek: codewhale_runtime::config::ProviderConfig {
                    api_key: Some("k".to_string()),
                    model: Some("deepseek-v4-flash".to_string()),
                    ..Default::default()
                },
                ..Default::default()
            });
            let mut __cw_config_init_21_value: Config = Config::default();
            __cw_config_init_21_value.providers = __cw_config_init_21_0;
            __cw_config_init_21_value
        };
        let row = ProviderDashboardRow::from_config(
            ProviderKind::Deepseek,
            ProviderKind::Deepseek,
            &config,
        );
        assert_eq!(row.model_origin, ProviderModelOrigin::Saved);
        assert_eq!(row.model_origin, ProviderModelOrigin::Saved);
    }

    #[test]
    fn model_origin_classifier_covers_default_saved_custom() {
        assert_eq!(
            ProviderModelOrigin::for_provider(ProviderKind::Deepseek, false),
            ProviderModelOrigin::Default
        );
        assert_eq!(
            ProviderModelOrigin::for_provider(ProviderKind::Deepseek, true),
            ProviderModelOrigin::Saved
        );
        assert_eq!(
            ProviderModelOrigin::for_provider(ProviderKind::Custom, false),
            ProviderModelOrigin::Custom
        );
        // An explicit saved model still wins for a custom provider.
        assert_eq!(
            ProviderModelOrigin::for_provider(ProviderKind::Custom, true),
            ProviderModelOrigin::Saved
        );
    }

    #[test]
    fn self_hosted_provider_row_marks_self_hosted_in_hint() {
        let _env_lock = crate::test_support::lock_test_env();
        let _sglang_key = crate::test_support::EnvVarGuard::remove("SGLANG_API_KEY");
        let _sglang_base_url = crate::test_support::EnvVarGuard::remove("SGLANG_BASE_URL");
        let _vllm_key = crate::test_support::EnvVarGuard::remove("VLLM_API_KEY");
        let _vllm_base_url = crate::test_support::EnvVarGuard::remove("VLLM_BASE_URL");
        let _ollama_key = crate::test_support::EnvVarGuard::remove("OLLAMA_API_KEY");
        let _ollama_base_url = crate::test_support::EnvVarGuard::remove("OLLAMA_BASE_URL");

        let config = Config::default();
        let row =
            ProviderDashboardRow::from_config(ProviderKind::Ollama, ProviderKind::Ollama, &config);
        assert_eq!(row.auth_status, ProviderAuthStatus::Local);
        assert!(
            row.detail_facts().contains("(self-hosted)"),
            "self-hosted hint missing: {}",
            row.detail_facts()
        );

        let sglang =
            ProviderDashboardRow::from_config(ProviderKind::Sglang, ProviderKind::Sglang, &config);
        assert_eq!(sglang.auth_status, ProviderAuthStatus::Optional);
        assert!(
            sglang.detail_facts().contains("(self-hosted)"),
            "self-hosted hint missing for SGLang: {}",
            sglang.detail_facts()
        );
    }

    #[test]
    fn protected_self_hosted_row_requires_its_configured_auth_mode() {
        let _env_lock = crate::test_support::lock_test_env();
        let temp = tempfile::tempdir().expect("isolated credential home");
        let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", temp.path());
        let _backend = crate::test_support::EnvVarGuard::set("CODEWHALE_SECRET_BACKEND", "file");
        let _vllm_key = crate::test_support::EnvVarGuard::remove("VLLM_API_KEY");
        let _vllm_base_url = crate::test_support::EnvVarGuard::remove("VLLM_BASE_URL");
        let config = {
            let __cw_config_init_22_0 = Some("vllm".to_string());
            let __cw_config_init_22_1 = Some(codewhale_runtime::config::ProvidersConfig {
                vllm: codewhale_runtime::config::ProviderConfig {
                    auth_mode: Some("api_key".to_string()),
                    ..Default::default()
                },
                ..Default::default()
            });
            let mut __cw_config_init_22_value: Config = Config::default();
            __cw_config_init_22_value.provider = __cw_config_init_22_0;
            __cw_config_init_22_value.providers = __cw_config_init_22_1;
            __cw_config_init_22_value
        };

        let row =
            ProviderDashboardRow::from_config(ProviderKind::Vllm, ProviderKind::Vllm, &config);

        assert_eq!(row.auth_status, ProviderAuthStatus::Missing);
        assert_eq!(row.credential_state, CredentialState::MissingKey);
        assert_eq!(row.readiness, ResolvedProviderReadiness::MissingKey);
        assert!(row.detail_facts().contains("(self-hosted)"));
    }

    #[test]
    fn self_hosted_reasoning_visibility_covers_vllm() {
        assert_eq!(
            default_reasoning_stream_visibility(ProviderKind::Sglang),
            ProviderReasoningStreamVisibility::StructuredThinking
        );
        assert_eq!(
            default_reasoning_stream_visibility(ProviderKind::Vllm),
            ProviderReasoningStreamVisibility::StructuredThinking
        );
    }

    #[test]
    fn humanize_token_count_is_compact_and_marks_unknown() {
        assert_eq!(humanize_token_count(None), "?");
        assert_eq!(humanize_token_count(Some(1_000_000)), "1M");
        assert_eq!(humanize_token_count(Some(1_500_000)), "1.5M");
        assert_eq!(humanize_token_count(Some(131_072)), "131K");
        assert_eq!(humanize_token_count(Some(512)), "512");
    }

    #[test]
    fn provider_dashboard_row_uses_route_resolver_for_custom_openai_endpoint() {
        let config = {
            let __cw_config_init_23_0 = Some(codewhale_runtime::config::ProvidersConfig {
                openai: codewhale_runtime::config::ProviderConfig {
                    api_key: Some("openai-key".to_string()),
                    base_url: Some("http://localhost:9000/v1".to_string()),
                    model: Some("custom-model".to_string()),
                    ..Default::default()
                },
                ..Default::default()
            });
            let mut __cw_config_init_23_value: Config = Config::default();
            __cw_config_init_23_value.providers = __cw_config_init_23_0;
            __cw_config_init_23_value
        };
        let row =
            ProviderDashboardRow::from_config(ProviderKind::Openai, ProviderKind::Openai, &config);

        assert_eq!(row.provider_id, "openai");
        assert_eq!(row.auth_status, ProviderAuthStatus::Configured);
        assert_eq!(row.readiness, ResolvedProviderReadiness::SavedUnchecked);
        assert_eq!(row.base_url, "http://localhost:9000/v1");
        assert_eq!(row.default_route.logical_model, "custom-model");
        assert_eq!(row.default_route.wire_model, "custom-model");
        assert_eq!(row.supported_protocols, vec!["chat".to_string()]);
    }

    #[test]
    fn custom_endpoint_cannot_claim_official_xai_oauth_readiness() {
        let _lock = crate::test_support::lock_test_env();
        let temp = tempfile::tempdir().expect("isolated oauth home");
        let _xai_key = EnvVarGuard::remove("XAI_API_KEY");
        let missing_grok_auth = temp.path().join("missing.json");
        let _grok_auth = EnvVarGuard::set(
            "GROK_AUTH_PATH",
            missing_grok_auth.to_str().expect("utf8 test path"),
        );
        let config = {
            let __cw_config_init_24_0 = Some("xai".to_string());
            let __cw_config_init_24_1 = Some(codewhale_runtime::config::ProvidersConfig {
                xai: codewhale_runtime::config::ProviderConfig {
                    base_url: Some("https://gateway.example.test/v1".to_string()),
                    model: Some("private-grok".to_string()),
                    auth_mode: Some("oauth".to_string()),
                    ..Default::default()
                },
                ..Default::default()
            });
            let mut __cw_config_init_24_value: Config = Config::default();
            __cw_config_init_24_value.provider = __cw_config_init_24_0;
            __cw_config_init_24_value.providers = __cw_config_init_24_1;
            __cw_config_init_24_value
        };

        let row = ProviderDashboardRow::from_config(ProviderKind::Xai, ProviderKind::Xai, &config);

        assert_eq!(row.auth_status, ProviderAuthStatus::Missing);
        assert_eq!(row.credential_state, CredentialState::MissingKey);
        assert_eq!(row.readiness, ResolvedProviderReadiness::MissingKey);
        assert!(!row.detail_state_line().contains("oauth"));
    }

    #[test]
    fn provider_snapshot_honors_literal_auto_without_a_declared_model() {
        for saved in [None, Some("Auto".to_string())] {
            let mut config = Config::default();
            let gateway = config
                .providers
                .get_or_insert_with(Default::default)
                .custom
                .entry("gateway".to_string())
                .or_default();
            gateway.kind = Some("openai-compatible".to_string());
            gateway.base_url = Some("https://gateway.example.test/v1".to_string());
            gateway.model = saved;
            gateway.auth_mode = Some("no-auth".to_string());
            gateway.literal_auto = Some(true);
            config.provider = Some("gateway".to_string());
            config.default_text_model = Some("Auto".to_string());
            let picker = ProviderPickerView::new(ProviderKind::Custom, &config);
            let row = picker
                .rows
                .iter()
                .find(|row| row.provider_id == "gateway")
                .unwrap();
            assert_eq!(row.default_route.logical_model, "Auto");
            assert_eq!(row.default_route.wire_model, "Auto");
        }
    }

    #[test]
    fn explicit_no_auth_custom_row_is_distinct_and_usable() {
        let custom = std::collections::HashMap::from([(
            "no-auth-gateway".to_string(),
            codewhale_runtime::config::ProviderConfig {
                kind: Some("openai-compatible".to_string()),
                base_url: Some("https://gateway.example.test/v1".to_string()),
                model: Some("private-model".to_string()),
                auth_mode: Some("no-auth".to_string()),
                ..Default::default()
            },
        )]);
        let config = {
            let __cw_config_init_25_0 = Some("no-auth-gateway".to_string());
            let __cw_config_init_25_1 = Some(codewhale_runtime::config::ProvidersConfig {
                custom,
                ..Default::default()
            });
            let mut __cw_config_init_25_value: Config = Config::default();
            __cw_config_init_25_value.provider = __cw_config_init_25_0;
            __cw_config_init_25_value.providers = __cw_config_init_25_1;
            __cw_config_init_25_value
        };

        let picker = ProviderPickerView::new(ProviderKind::Custom, &config);
        let row = picker
            .rows
            .iter()
            .find(|row| row.provider_id == "no-auth-gateway")
            .expect("configured no-auth row");

        assert_eq!(row.auth_status, ProviderAuthStatus::NoAuth);
        assert_eq!(row.credential_state, CredentialState::NoAuth);
        assert_eq!(row.readiness, ResolvedProviderReadiness::NoAuthUnchecked);
        assert!(picker.selected_has_key());
        assert!(row.detail_state_line().contains("auth:none"));
    }

    #[test]
    fn unresolved_custom_auth_metadata_does_not_mark_picker_row_configured() {
        let custom = std::collections::HashMap::from([(
            "metadata-only".to_string(),
            codewhale_runtime::config::ProviderConfig {
                kind: Some("openai-compatible".to_string()),
                base_url: Some("https://gateway.example.test/v1".to_string()),
                model: Some("private-model".to_string()),
                auth: Some(codewhale_config::ProviderAuthSourceToml {
                    source: codewhale_config::AuthSourceKind::Command,
                    command: vec!["secret-tool".to_string(), "lookup".to_string()],
                    timeout_ms: Some(2_000),
                    secret_id: None,
                }),
                ..Default::default()
            },
        )]);
        let config = {
            let __cw_config_init_26_0 = Some("metadata-only".to_string());
            let __cw_config_init_26_1 = Some(codewhale_runtime::config::ProvidersConfig {
                custom,
                ..Default::default()
            });
            let mut __cw_config_init_26_value: Config = Config::default();
            __cw_config_init_26_value.provider = __cw_config_init_26_0;
            __cw_config_init_26_value.providers = __cw_config_init_26_1;
            __cw_config_init_26_value
        };

        let picker = ProviderPickerView::new(ProviderKind::Custom, &config);
        let row = picker
            .rows
            .iter()
            .find(|row| row.provider_id == "metadata-only")
            .expect("metadata-only row remains visible for repair");

        assert_eq!(row.auth_status, ProviderAuthStatus::Missing);
        assert_eq!(row.credential_state, CredentialState::MissingKey);
        assert_eq!(row.readiness, ResolvedProviderReadiness::MissingKey);
    }

    #[test]
    fn provider_picker_lists_configured_custom_provider_readiness() {
        let _lock = crate::test_support::lock_test_env();
        let _example_key = EnvVarGuard::remove("EXAMPLE_API_KEY");
        let mut custom = std::collections::HashMap::new();
        custom.insert(
            "my_thing".to_string(),
            codewhale_runtime::config::ProviderConfig {
                kind: Some("openai-compatible".to_string()),
                base_url: Some("https://api.example.com/v1".to_string()),
                model: Some("vendor/custom-model-v1".to_string()),
                api_key: Some(codewhale_config::API_KEYRING_SENTINEL.to_string()),
                api_key_env: Some("EXAMPLE_API_KEY".to_string()),
                ..Default::default()
            },
        );
        let config = {
            let __cw_config_init_27_0 = Some("my_thing".to_string());
            let __cw_config_init_27_1 = Some(codewhale_runtime::config::ProvidersConfig {
                custom,
                ..Default::default()
            });
            let mut __cw_config_init_27_value: Config = Config::default();
            __cw_config_init_27_value.provider = __cw_config_init_27_0;
            __cw_config_init_27_value.providers = __cw_config_init_27_1;
            __cw_config_init_27_value
        };

        let picker = ProviderPickerView::new(ProviderKind::Custom, &config);
        let row = picker
            .rows
            .iter()
            .find(|row| row.provider_id == "my_thing")
            .expect("configured custom provider row");

        assert_eq!(row.provider, ProviderKind::Custom);
        assert_eq!(row.display_name, "my_thing (custom)");
        assert_eq!(row.kind, "openai-compatible");
        assert!(row.is_active);
        assert_eq!(row.auth_status, ProviderAuthStatus::Missing);
        assert_eq!(row.readiness, ResolvedProviderReadiness::MissingKey);
        assert_eq!(row.base_url, "https://api.example.com/v1");
        assert_eq!(row.supported_protocols, vec!["chat".to_string()]);
        assert_eq!(row.default_route.logical_model, "vendor/custom-model-v1");
        assert_eq!(row.default_route.wire_model, "vendor/custom-model-v1");
        assert_eq!(row.model_origin, ProviderModelOrigin::Saved);
        assert!(
            row.messages
                .iter()
                .any(|message| message.contains("EXAMPLE_API_KEY")),
            "custom row should name the configured auth env var: {:?}",
            row.messages
        );
        assert_eq!(picker.rows[picker.selected_idx].provider_id, "my_thing");
    }

    #[test]
    fn provider_picker_marks_only_exact_active_custom_row() {
        let custom = std::collections::HashMap::from([
            (
                "custom-a".to_string(),
                codewhale_runtime::config::ProviderConfig {
                    kind: Some("openai-compatible".to_string()),
                    base_url: Some("http://127.0.0.1:18181/v1".to_string()),
                    model: Some("model-a".to_string()),
                    api_key: Some("test-key-a".to_string()),
                    ..Default::default()
                },
            ),
            (
                "custom-b".to_string(),
                codewhale_runtime::config::ProviderConfig {
                    kind: Some("openai-compatible".to_string()),
                    base_url: Some("http://127.0.0.1:18182/v1".to_string()),
                    model: Some("model-b".to_string()),
                    api_key: Some("test-key-b".to_string()),
                    ..Default::default()
                },
            ),
        ]);
        let config = {
            let __cw_config_init_28_0 = Some("custom-a".to_string());
            let __cw_config_init_28_1 = Some(codewhale_runtime::config::ProvidersConfig {
                custom,
                ..Default::default()
            });
            let mut __cw_config_init_28_value: Config = Config::default();
            __cw_config_init_28_value.provider = __cw_config_init_28_0;
            __cw_config_init_28_value.providers = __cw_config_init_28_1;
            __cw_config_init_28_value
        };

        let rows = custom_provider_dashboard_rows(ProviderKind::Custom, &config, None);
        let active_ids: Vec<_> = rows
            .iter()
            .filter(|row| row.is_active)
            .map(|row| row.provider_id.as_str())
            .collect();

        assert_eq!(active_ids, vec!["custom-a"]);
    }

    #[test]
    fn provider_picker_marks_custom_provider_ready_when_env_auth_is_set() {
        let _lock = crate::test_support::lock_test_env();
        let _example_key = EnvVarGuard::set("EXAMPLE_API_KEY", "sk-test");
        let mut custom = std::collections::HashMap::new();
        custom.insert(
            "my_thing".to_string(),
            codewhale_runtime::config::ProviderConfig {
                kind: Some("openai-compatible".to_string()),
                base_url: Some("https://api.example.com/v1".to_string()),
                model: Some("custom-model-v1".to_string()),
                api_key_env: Some("EXAMPLE_API_KEY".to_string()),
                ..Default::default()
            },
        );
        let config = {
            let __cw_config_init_29_0 = Some("my_thing".to_string());
            let __cw_config_init_29_1 = Some(codewhale_runtime::config::ProvidersConfig {
                custom,
                ..Default::default()
            });
            let mut __cw_config_init_29_value: Config = Config::default();
            __cw_config_init_29_value.provider = __cw_config_init_29_0;
            __cw_config_init_29_value.providers = __cw_config_init_29_1;
            __cw_config_init_29_value
        };

        let picker = ProviderPickerView::new(ProviderKind::Custom, &config);
        let row = picker
            .rows
            .iter()
            .find(|row| row.provider_id == "my_thing")
            .expect("configured custom provider row");

        assert_eq!(row.auth_status, ProviderAuthStatus::Configured);
        assert_eq!(row.readiness, ResolvedProviderReadiness::SavedUnchecked);
        assert!(row.has_key);
        assert!(
            !row.messages
                .iter()
                .any(|message| message.contains("EXAMPLE_API_KEY")),
            "configured custom auth should not report missing env var: {:?}",
            row.messages
        );
    }

    #[test]
    fn custom_provider_form_emits_named_provider_without_secret_value() {
        let config = Config::default();
        let mut picker = ProviderPickerView::new(ProviderKind::Deepseek, &config);

        assert!(matches!(
            picker.handle_key(key(KeyCode::Char('C'))),
            ViewAction::None
        ));
        assert_eq!(picker.stage, Stage::CustomForm);
        for ch in "acme_ai".chars() {
            picker.handle_key(key(KeyCode::Char(ch)));
        }
        picker.handle_key(key(KeyCode::Enter));
        for ch in "https://api.acme.example/v1".chars() {
            picker.handle_key(key(KeyCode::Char(ch)));
        }
        picker.handle_key(key(KeyCode::Enter));
        for ch in "acme/code-1".chars() {
            picker.handle_key(key(KeyCode::Char(ch)));
        }
        picker.handle_key(key(KeyCode::Enter));
        for ch in "ACME_API_KEY".chars() {
            picker.handle_key(key(KeyCode::Char(ch)));
        }

        let action = picker.handle_key(key(KeyCode::Enter));
        match action {
            ViewAction::EmitAndClose(ViewEvent::ProviderPickerCustomProviderSubmitted {
                provider_id,
                base_url,
                model,
                api_key_env,
            }) => {
                assert_eq!(provider_id, "acme_ai");
                assert_eq!(base_url, "https://api.acme.example/v1");
                assert_eq!(model.as_deref(), Some("acme/code-1"));
                assert_eq!(api_key_env.as_deref(), Some("ACME_API_KEY"));
            }
            other => panic!("expected custom provider submit event, got {other:?}"),
        }
    }

    #[test]
    fn model_prices_live_in_the_details_and_not_on_the_list() {
        let _catalog = codewhale_engine::provider_lake::lock_live_snapshot();
        let config = Config::default();
        let mut picker = ProviderPickerView::new(ProviderKind::Deepseek, &config);
        move_to_provider(&mut picker, ProviderKind::Ollama);
        for (width, height) in [(80, 52), (124, 24)] {
            let rendered = render_text(&picker, width, height);
            for moved in ["price in/out", "Credential:", "Endpoint:", "cost:"] {
                assert!(!rendered.contains(moved), "{moved}: {rendered}");
            }
        }
        let content = details(&picker);
        assert!(content.contains("Models · price in/out"), "{content}");
        assert!(content.contains("(default)"), "{content}");
        assert!(content.contains("local"), "{content}");
        assert!(content.contains("Endpoint: "), "{content}");
        assert!(content.contains("Credential: "), "{content}");
        assert!(!content.contains("cost:"), "{content}");
    }

    #[test]
    fn t_emits_test_connection_for_the_selected_row() {
        let config = Config::default();
        let mut picker = ProviderPickerView::new(ProviderKind::Deepseek, &config);
        let action = picker.handle_key(ctrl(KeyCode::Char('t')));
        match action {
            ViewAction::Emit(ViewEvent::ProviderPickerTestConnection { identity }) => {
                let provider = identity.provider;
                let provider_id = identity.persisted_id();
                assert_eq!(provider, picker.selected_provider());
                assert_eq!(provider_id, picker.selected_provider_id().as_deref());
            }
            other => panic!("expected test-connection event, got {other:?}"),
        }
    }

    #[test]
    fn t_on_configured_view_does_not_force_the_full_catalog() {
        let _lock = crate::test_support::lock_test_env();
        let _key = crate::test_support::EnvVarGuard::set("DEEPSEEK_API_KEY", "sk-test");
        let config = Config::default();
        let mut picker = ProviderPickerView::new(ProviderKind::Deepseek, &config);
        assert_eq!(picker.view, ProviderListView::Configured);
        assert!(matches!(
            picker.handle_key(ctrl(KeyCode::Char('t'))),
            ViewAction::Emit(ViewEvent::ProviderPickerTestConnection { .. })
        ));
        assert_eq!(picker.view, ProviderListView::Configured);
    }

    #[test]
    fn plain_t_stays_type_ahead_and_does_not_probe() {
        let config = Config::default();
        let mut picker = ProviderPickerView::new(ProviderKind::Deepseek, &config);
        picker.toggle_view();
        let action = picker.handle_key(key(KeyCode::Char('t')));
        assert!(matches!(action, ViewAction::None));
        assert_eq!(picker.query, "t");
        assert_eq!(picker.stage, Stage::List);
    }

    #[test]
    fn p_key_is_type_ahead_not_a_retired_template_list() {
        // #6289: the `p` template list is retired; `p` is ordinary
        // type-ahead like every other unbound letter.
        let config = Config::default();
        let mut picker = ProviderPickerView::new(ProviderKind::Deepseek, &config);
        picker.toggle_view();
        let action = picker.handle_key(key(KeyCode::Char('p')));
        assert!(matches!(action, ViewAction::None));
        assert_eq!(picker.query, "p");
        assert_eq!(picker.stage, Stage::List);
    }

    #[test]
    fn lm_studio_preset_is_loopback_keyless_and_requests_the_loaded_model() {
        let config = Config::default();
        let mut picker =
            ProviderPickerView::new_for_setup(ProviderKind::Deepseek, None, &config, None);

        // `I` is no longer advertised in the footer — it was one of five
        // provider-specific setup forms given top-level keys out of forty
        // providers. The key still works for anyone who learned it, which is
        // exactly what the rest of this test proves.
        let rendered = render_text(&picker, 100, 28);
        assert!(!rendered.contains("I LM Studio"), "{rendered}");
        assert!(matches!(
            picker.handle_key(key(KeyCode::Char('I'))),
            ViewAction::None
        ));
        assert_eq!(picker.stage, Stage::CustomForm);
        assert_eq!(picker.custom_provider_field, CustomProviderField::Model);
        assert_eq!(picker.custom_provider_id, "lm_studio");
        assert_eq!(picker.custom_provider_base_url, "http://127.0.0.1:1234/v1");
        assert!(picker.custom_provider_model.is_empty());
        assert!(picker.custom_provider_api_key_env.is_empty());

        for ch in "local-code-model".chars() {
            picker.handle_key(key(KeyCode::Char(ch)));
        }
        picker.handle_key(key(KeyCode::Enter));
        let action = picker.handle_key(key(KeyCode::Enter));
        match action {
            ViewAction::EmitAndClose(ViewEvent::ProviderPickerCustomProviderSubmitted {
                provider_id,
                base_url,
                model,
                api_key_env,
            }) => {
                assert_eq!(provider_id, "lm_studio");
                assert_eq!(base_url, "http://127.0.0.1:1234/v1");
                assert_eq!(model.as_deref(), Some("local-code-model"));
                assert_eq!(api_key_env, None);
            }
            other => panic!("expected LM Studio custom-provider submit event, got {other:?}"),
        }
    }

    #[test]
    fn ds4_preset_is_keyless_and_ready_to_save() {
        let mut picker =
            ProviderPickerView::new_for_ds4_setup(ProviderKind::Deepseek, &Config::default(), None);

        assert_eq!(picker.stage, Stage::CustomForm);
        assert_eq!(picker.custom_provider_id, "ds4");
        assert_eq!(picker.custom_provider_base_url, "http://127.0.0.1:8000/v1");
        assert_eq!(picker.custom_provider_model, "deepseek-v4-flash");
        assert!(picker.custom_provider_api_key_env.is_empty());

        match picker.handle_key(key(KeyCode::Enter)) {
            ViewAction::EmitAndClose(ViewEvent::ProviderPickerCustomProviderSubmitted {
                provider_id,
                base_url,
                model,
                api_key_env,
            }) => {
                assert_eq!(provider_id, "ds4");
                assert_eq!(base_url, "http://127.0.0.1:8000/v1");
                assert_eq!(model.as_deref(), Some("deepseek-v4-flash"));
                assert_eq!(api_key_env, None);
            }
            other => panic!("expected DS4 custom-provider submit event, got {other:?}"),
        }
    }

    #[test]
    fn named_custom_provider_selection_preserves_provider_id() {
        let mut custom = std::collections::HashMap::new();
        custom.insert(
            "local_acme".to_string(),
            codewhale_runtime::config::ProviderConfig {
                kind: Some("openai-compatible".to_string()),
                base_url: Some("http://localhost:9000/v1".to_string()),
                model: Some("acme/code-1".to_string()),
                ..Default::default()
            },
        );
        let config = {
            let __cw_config_init_30_0 = Some("local_acme".to_string());
            let __cw_config_init_30_1 = Some(codewhale_runtime::config::ProvidersConfig {
                custom,
                ..Default::default()
            });
            let mut __cw_config_init_30_value: Config = Config::default();
            __cw_config_init_30_value.provider = __cw_config_init_30_0;
            __cw_config_init_30_value.providers = __cw_config_init_30_1;
            __cw_config_init_30_value
        };
        let mut picker = ProviderPickerView::new(ProviderKind::Custom, &config);

        let action = picker.handle_key(key(KeyCode::Enter));

        match action {
            ViewAction::EmitAndClose(ViewEvent::ProviderPickerOpenModels { identity }) => {
                let provider = identity.provider;
                let provider_id = identity.persisted_id();
                assert_eq!(provider, ProviderKind::Custom);
                assert_eq!(provider_id, Some("local_acme"));
            }
            other => panic!("expected named custom provider models, got {other:?}"),
        }
    }

    #[test]
    fn named_custom_provider_model_shortcut_preserves_provider_id() {
        let mut custom = std::collections::HashMap::new();
        custom.insert(
            "local_acme".to_string(),
            codewhale_runtime::config::ProviderConfig {
                kind: Some("openai-compatible".to_string()),
                base_url: Some("http://localhost:9000/v1".to_string()),
                model: Some("acme/code-1".to_string()),
                ..Default::default()
            },
        );
        let config = {
            let __cw_config_init_31_0 = Some("local_acme".to_string());
            let __cw_config_init_31_1 = Some(codewhale_runtime::config::ProvidersConfig {
                custom,
                ..Default::default()
            });
            let mut __cw_config_init_31_value: Config = Config::default();
            __cw_config_init_31_value.provider = __cw_config_init_31_0;
            __cw_config_init_31_value.providers = __cw_config_init_31_1;
            __cw_config_init_31_value
        };
        let mut picker = ProviderPickerView::new(ProviderKind::Custom, &config);

        let action = picker.handle_key(key(KeyCode::Char('M')));

        match action {
            ViewAction::EmitAndClose(ViewEvent::ProviderPickerOpenModels { identity }) => {
                let provider = identity.provider;
                let provider_id = identity.persisted_id();
                assert_eq!(provider, ProviderKind::Custom);
                assert_eq!(provider_id, Some("local_acme"));
            }
            other => panic!("expected named custom provider model shortcut, got {other:?}"),
        }
    }

    #[test]
    fn provider_dashboard_row_surfaces_anthropic_wire_protocol() {
        let config = Config::default();
        let row = ProviderDashboardRow::from_config(
            ProviderKind::Anthropic,
            ProviderKind::Deepseek,
            &config,
        );

        assert_eq!(row.provider_id, "anthropic");
        assert_eq!(row.supported_protocols, vec!["anthropic".to_string()]);
        assert_eq!(row.catalog_status, ProviderCatalogStatus::Bundled);
        assert!(row.available_model_count >= 3);
    }

    #[test]
    fn provider_dashboard_row_surfaces_openmodel_messages_route() {
        let _lock = crate::test_support::lock_test_env();
        let _openmodel_key = EnvVarGuard::remove("OPENMODEL_API_KEY");
        let config = Config::default();
        let row = ProviderDashboardRow::from_config(
            ProviderKind::Openmodel,
            ProviderKind::Deepseek,
            &config,
        );

        assert_eq!(row.provider_id, "openmodel");
        assert_eq!(row.display_name, "OpenModel");
        assert_eq!(row.auth_status, ProviderAuthStatus::Missing);
        assert_eq!(row.readiness, ResolvedProviderReadiness::MissingKey);
        assert_eq!(row.supported_protocols, vec!["anthropic".to_string()]);
        assert_eq!(
            row.base_url,
            codewhale_config::descriptors::defaults::DEFAULT_OPENMODEL_BASE_URL
        );
        assert_eq!(row.default_route.logical_model, "deepseek-v4-flash");
        assert_eq!(row.default_route.wire_model, "deepseek-v4-flash");
        assert!(
            row.messages
                .iter()
                .any(|message| message.contains("missing OPENMODEL_API_KEY"))
        );
    }

    #[test]
    fn provider_dashboard_row_marks_missing_api_key_as_needs_key() {
        let _lock = crate::test_support::lock_test_env();
        let _openrouter_key = EnvVarGuard::remove("OPENROUTER_API_KEY");
        let config = Config::default();
        let row = ProviderDashboardRow::from_config(
            ProviderKind::Openrouter,
            ProviderKind::Deepseek,
            &config,
        );

        assert_eq!(row.auth_status, ProviderAuthStatus::Missing);
        assert_eq!(row.readiness, ResolvedProviderReadiness::MissingKey);
        assert_eq!(row.readiness.label(), "needs key");
        let hint = row.detail_state_line();
        assert!(hint.contains("needs key"));
        assert!(!hint.contains("key:not-set"));
        assert!(!hint.contains("needs-auth"));
        assert!(!hint.contains("auth:missing"));
        assert!(
            row.messages
                .iter()
                .any(|message| message.contains("missing OPENROUTER_API_KEY"))
        );
    }

    /// The visible payoff of the sourced resolver. Before this change the row
    /// said "missing OPENROUTER_API_KEY" and nothing else, so a user could not
    /// tell whether the durable slot had been read and found empty, skipped, or
    /// never consulted. The note must now name the places that were probed and
    /// the command that fixes the first of them.
    #[test]
    fn missing_key_note_names_the_places_that_were_checked() {
        let _lock = crate::test_support::lock_test_env();
        let _openrouter_key = EnvVarGuard::remove("OPENROUTER_API_KEY");
        let config = Config::default();
        let row = ProviderDashboardRow::from_config(
            ProviderKind::Openrouter,
            ProviderKind::Deepseek,
            &config,
        );

        let note = row
            .messages
            .iter()
            .find(|message| message.contains("missing OPENROUTER_API_KEY"))
            .expect("missing-key note");
        assert!(
            note.contains("checked "),
            "the note must say where it looked: {note}"
        );
        assert!(
            note.contains("secret store \"openrouter\""),
            "the durable slot must be named: {note}"
        );
        assert!(
            note.contains("fix: "),
            "the note must offer an action: {note}"
        );
        assert!(
            !note.contains("sk-"),
            "a credential note must never carry key material: {note}"
        );
    }

    /// Every row states which place its credential came from, so a
    /// "key:configured" row can be reconciled with a request that used a
    /// different source.
    #[test]
    fn every_row_states_its_credential_source() {
        let _lock = crate::test_support::lock_test_env();
        let _openrouter_key = EnvVarGuard::remove("OPENROUTER_API_KEY");
        let config = Config::default();
        let missing = ProviderDashboardRow::from_config(
            ProviderKind::Openrouter,
            ProviderKind::Deepseek,
            &config,
        );
        assert_eq!(missing.credential_source, "not found");

        let _key = EnvVarGuard::set("OPENROUTER_API_KEY", "test-value");
        let configured = ProviderDashboardRow::from_config(
            ProviderKind::Openrouter,
            ProviderKind::Deepseek,
            &config,
        );
        assert_eq!(configured.credential_source, "OPENROUTER_API_KEY");
        assert!(
            !configured.credential_source.contains("test-value"),
            "the source is a label, never the value"
        );
    }

    #[test]
    fn modelstudio_family_key_marks_all_variants_configured() {
        let _guard = crate::test_support::lock_test_env();
        let tmp = tempfile::TempDir::new().expect("tempdir");
        let _home = crate::test_support::EnvVarGuard::set("HOME", tmp.path());
        let _userprofile = crate::test_support::EnvVarGuard::set("USERPROFILE", tmp.path());
        let _codewhale_home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", tmp.path());
        let _backend = crate::test_support::EnvVarGuard::set("CODEWHALE_SECRET_BACKEND", "file");
        let _ms_key = crate::test_support::EnvVarGuard::remove("MODELSTUDIO_API_KEY");
        let _dashscope_key = crate::test_support::EnvVarGuard::remove("DASHSCOPE_API_KEY");
        let _cli_source = crate::test_support::EnvVarGuard::remove("DEEPSEEK_API_KEY_SOURCE");
        let _cli_key = crate::test_support::EnvVarGuard::remove("CODEWHALE_CLI_API_KEY");

        // One saved key on the Token Plan variant, marked by the save path.
        codewhale_secrets::Secrets::auto_detect()
            .set("modelstudio-token-plan", "ms-family-key")
            .expect("seed family slot");
        let config = {
            let __cw_config_init_32_0 = Some("deepseek".to_string());
            let __cw_config_init_32_1 = Some(codewhale_runtime::config::ProvidersConfig {
                modelstudio_token_plan: codewhale_runtime::config::ProviderConfig {
                    auth_mode: Some("api_key".to_string()),
                    ..Default::default()
                },
                ..Default::default()
            });
            let mut __cw_config_init_32_value: Config = Config::default();
            __cw_config_init_32_value.provider = __cw_config_init_32_0;
            __cw_config_init_32_value.providers = __cw_config_init_32_1;
            __cw_config_init_32_value
        };

        for variant in [
            ProviderKind::ModelstudioTokenPlan,
            ProviderKind::ModelstudioTokenPlanAnthropic,
            ProviderKind::ModelstudioCodingPlan,
            ProviderKind::ModelstudioCodingPlanAnthropic,
        ] {
            let row = ProviderDashboardRow::from_config(variant, ProviderKind::Deepseek, &config);
            assert_eq!(
                row.auth_status,
                ProviderAuthStatus::Configured,
                "{variant:?} must resolve the family's one saved key"
            );
        }
    }

    #[test]
    fn provider_dashboard_row_marks_route_resolver_errors_as_invalid() {
        let config = {
            let __cw_config_init_33_0 = Some(codewhale_runtime::config::ProvidersConfig {
                deepseek: codewhale_runtime::config::ProviderConfig {
                    model: Some("anthropic/claude-foreign".to_string()),
                    ..Default::default()
                },
                ..Default::default()
            });
            let mut __cw_config_init_33_value: Config = Config::default();
            __cw_config_init_33_value.providers = __cw_config_init_33_0;
            __cw_config_init_33_value
        }
        .with_legacy_root(Some("deepseek-key".to_string()), None);
        let row = ProviderDashboardRow::from_config(
            ProviderKind::Deepseek,
            ProviderKind::Deepseek,
            &config,
        );

        assert_eq!(row.auth_status, ProviderAuthStatus::Configured);
        assert_eq!(row.readiness, ResolvedProviderReadiness::InvalidRoute);
        assert_eq!(row.default_route.wire_model, "unresolved");
        assert!(
            row.messages
                .iter()
                .any(|message| message.contains("route validation failed"))
        );
    }

    #[test]
    fn provider_dashboard_keeps_route_and_prices_visible_with_protocol_in_details() {
        let config = {
            let __cw_config_init_34_0 = Some("openai".into());
            let __cw_config_init_34_1 = Some(codewhale_runtime::config::ProvidersConfig {
                openai: codewhale_runtime::config::ProviderConfig {
                    api_key: Some("openai-key".to_string()),
                    auth_mode: Some("api_key".into()),
                    base_url: Some("http://localhost:9000/v1".to_string()),
                    model: Some("custom-model".to_string()),
                    ..Default::default()
                },
                ..Default::default()
            });
            let mut __cw_config_init_34_value: Config = Config::default();
            __cw_config_init_34_value.provider = __cw_config_init_34_0;
            __cw_config_init_34_value.providers = __cw_config_init_34_1;
            __cw_config_init_34_value
        };
        let picker = ProviderPickerView::new(ProviderKind::Openai, &config);

        let rendered = render_text(&picker, 124, 24);

        assert!(rendered.contains("In use"), "{rendered}");
        assert!(
            rendered.contains("Your key is saved on this computer."),
            "{rendered}"
        );
        assert!(!rendered.contains("key:configured"));
        assert!(!rendered.contains("auth:configured"));
        let content = details(&picker);
        assert!(content.contains("Default model: custom-model"), "{content}");
        assert!(content.contains("Protocol: chat"));
        assert!(!rendered.contains("cost:"));
        assert!(!rendered.contains("Usage:"));
        assert!(content.contains("Models · price in/out"));
        assert!(content.contains("Endpoint: http://localhost:9000/v1"));
    }

    #[test]
    fn ollama_is_selectable_without_key() {
        let config = Config::default();
        let mut picker = ProviderPickerView::new(ProviderKind::Deepseek, &config);
        move_to_provider(&mut picker, ProviderKind::Ollama);
        assert_eq!(picker.selected_provider(), ProviderKind::Ollama);
        assert!(picker.selected_has_key());
        let action = picker.handle_key(key(KeyCode::Enter));
        match action {
            ViewAction::EmitAndClose(ViewEvent::ProviderPickerOpenModels { identity }) => {
                let provider = identity.provider;
                let provider_id = identity.persisted_id();
                assert_eq!(provider, ProviderKind::Ollama);
                assert_eq!(provider_id, Some(provider.as_str()));
            }
            other => panic!("expected ProviderPickerOpenModels, got {other:?}"),
        }
    }

    #[test]
    fn pressing_m_opens_models_for_selected_provider() {
        let config = Config::default();
        let mut picker = ProviderPickerView::new(ProviderKind::Deepseek, &config);
        move_to_provider(&mut picker, ProviderKind::Openrouter);

        let action = picker.handle_key(key(KeyCode::Char('M')));

        // #3083: `M` jumps to the model picker scoped to the highlighted
        // provider rather than acting as a type-ahead seek.
        match action {
            ViewAction::EmitAndClose(ViewEvent::ProviderPickerOpenModels { identity }) => {
                let provider = identity.provider;
                let provider_id = identity.persisted_id();
                assert_eq!(provider, ProviderKind::Openrouter);
                assert_eq!(provider_id, Some(provider.as_str()));
            }
            other => panic!("expected ProviderPickerOpenModels, got {other:?}"),
        }
    }

    #[test]
    fn pressing_uppercase_m_opens_models_on_current_provider() {
        let config = Config::default();
        let mut picker = ProviderPickerView::new(ProviderKind::Deepseek, &config);

        let action = picker.handle_key(key(KeyCode::Char('M')));

        match action {
            ViewAction::EmitAndClose(ViewEvent::ProviderPickerOpenModels { identity }) => {
                let provider = identity.provider;
                let provider_id = identity.persisted_id();
                assert_eq!(provider, ProviderKind::Deepseek);
                assert_eq!(provider_id, Some(provider.as_str()));
            }
            other => panic!("expected ProviderPickerOpenModels, got {other:?}"),
        }
    }

    #[test]
    fn picker_marks_active_provider_as_initial_selection() {
        let config = {
            let __cw_config_init_35_0 = Some("openrouter".into());
            let mut __cw_config_init_35_value: Config = Config::default();
            __cw_config_init_35_value.provider = __cw_config_init_35_0;
            __cw_config_init_35_value
        };
        let picker = ProviderPickerView::new(ProviderKind::Openrouter, &config);
        assert_eq!(picker.selected_provider(), ProviderKind::Openrouter);
        assert!(picker.rows[picker.selected_idx].is_active);
    }

    #[test]
    fn list_navigation_wraps_between_first_and_last_provider() {
        let config = Config::default();
        let mut picker = ProviderPickerView::new(ProviderKind::Deepseek, &config);
        // Wrap across the full catalog (#3830), not just the configured
        // subset, which would only contain the active provider here.
        picker.toggle_view();
        let first = picker.rows.first().expect("non-empty list").provider;
        let last = picker.rows.last().expect("non-empty list").provider;

        // Order-independent: jump to the first entry, wrap up to the last, back down.
        picker.selected_idx = 0;
        picker.handle_key(key(KeyCode::Up));
        assert_eq!(picker.selected_provider(), last);

        picker.handle_key(key(KeyCode::Down));
        assert_eq!(picker.selected_provider(), first);
    }

    #[test]
    fn page_and_edge_motions_clamp_and_never_land_on_hidden_rows() {
        let config = Config::default();
        let mut picker = ProviderPickerView::new(ProviderKind::Deepseek, &config);
        picker.toggle_view(); // full catalog (#3830)
        let last = picker.rows.len() - 1;

        picker.selected_idx = 0;
        picker.handle_key(key(KeyCode::PageDown));
        assert_eq!(
            picker.selected_idx,
            PROVIDER_PAGE.min(last),
            "PageDown travels one page and clamps at the end"
        );
        picker.handle_key(key(KeyCode::End));
        assert_eq!(picker.selected_idx, last, "End is the last visible row");
        picker.handle_key(key(KeyCode::PageDown));
        assert_eq!(
            picker.selected_idx, last,
            "paging at the end clamps, never wraps"
        );
        picker.handle_key(key(KeyCode::PageUp));
        assert_eq!(picker.selected_idx, last.saturating_sub(PROVIDER_PAGE));
        picker.handle_key(key(KeyCode::Home));
        assert_eq!(picker.selected_idx, 0, "Home is the first visible row");

        // With a live filter, motions land only on rows it shows.
        picker.update_query("deep".to_string());
        picker.handle_key(key(KeyCode::End));
        assert!(
            picker.row_visible(picker.selected_idx),
            "End must skip rows the filter hides"
        );
        let last_visible = *picker
            .visible_indices()
            .last()
            .expect("a filter matching something");
        assert_eq!(picker.selected_idx, last_visible);

        let mut collapsed =
            ProviderPickerView::new_for_setup(ProviderKind::Deepseek, None, &config, None);
        assert!(collapsed.hidden_catalog_provider_count() > 0);
        collapsed.handle_key(key(KeyCode::End));
        assert!(collapsed.toggle_row_selected);
        assert!(matches!(
            collapsed.handle_key(key(KeyCode::Char('R'))),
            ViewAction::None
        ));
        assert_eq!(collapsed.stage, Stage::List);
        assert!(matches!(
            collapsed.open_provider_details(),
            ViewAction::None
        ));
        picker.handle_key(key(KeyCode::Home));
        let first_visible = *picker
            .visible_indices()
            .first()
            .expect("a filter matching something");
        assert_eq!(picker.selected_idx, first_visible);
    }

    #[test]
    fn enter_with_no_key_transitions_to_key_entry_stage() {
        let config = Config::default();
        let mut picker = ProviderPickerView::new(ProviderKind::Deepseek, &config);
        // Move to OpenRouter, which has no key in default config.
        move_to_provider(&mut picker, ProviderKind::Openrouter);
        assert_eq!(picker.selected_provider(), ProviderKind::Openrouter);
        let action = picker.handle_key(key(KeyCode::Enter));
        assert!(matches!(action, ViewAction::None));
        assert_eq!(picker.stage, Stage::KeySourceChoice);
        picker.handle_key(key(KeyCode::Enter));
        assert_eq!(picker.stage, Stage::KeyEntry);
    }

    #[test]
    fn enter_with_existing_key_opens_models() {
        let config =
            Config::default().with_legacy_root(Some("existing-deepseek-key".to_string()), None);
        let mut picker = ProviderPickerView::new(ProviderKind::NvidiaNim, &config);
        // Navigate to DeepSeek, which has a key from the top-level config.
        move_to_provider(&mut picker, ProviderKind::Deepseek);
        let action = picker.handle_key(key(KeyCode::Enter));
        match action {
            ViewAction::EmitAndClose(ViewEvent::ProviderPickerOpenModels { identity }) => {
                let provider = identity.provider;
                let provider_id = identity.persisted_id();
                assert_eq!(provider, ProviderKind::Deepseek);
                assert_eq!(provider_id, Some(provider.as_str()));
            }
            other => panic!("expected ProviderPickerOpenModels, got {other:?}"),
        }
    }

    #[test]
    fn new_for_missing_auth_opens_key_entry_focused_on_target() {
        // #3830: the missing-auth handoff drops the user onto the target
        // provider's credential prompt, not a dead-end error.
        let config = Config::default();
        let picker = ProviderPickerView::new_for_missing_auth(
            ProviderKind::Deepseek,
            &(config).test_identity_for_kind(ProviderKind::Anthropic),
            &config,
            None,
        )
        .expect("Anthropic has a picker row");
        assert_eq!(picker.stage, Stage::KeyEntry);
        assert_eq!(picker.selected_provider(), ProviderKind::Anthropic);
    }

    #[test]
    fn setup_catalog_shows_all_providers_from_configured_view() {
        let config = Config::default();
        let mut picker =
            ProviderPickerView::new_for_setup(ProviderKind::Deepseek, None, &config, None);

        assert_eq!(picker.stage, Stage::List);
        assert_eq!(picker.view, ProviderListView::Catalog);
        assert!(picker.hidden_catalog_provider_count() > 0);
        picker.handle_key(key(KeyCode::Tab));
        assert_eq!(picker.visible_row_count(), picker.rows.len());
        let mut listed = picker
            .rows
            .iter()
            .map(|row| row.provider)
            .collect::<Vec<_>>();
        // With no configured custom providers, the catalog keeps the Custom
        // entry so a custom endpoint can still be created from setup. The
        // canonical universe is the user-facing catalog (one identity per
        // vendor): dual-wire dialects are `wire` config and plan variants are
        // `mode`/base_url, not picker rows. Setup templates are retired
        // (#6289), so every row is a first-class provider.
        let mut expected = ProviderKind::all().to_vec();
        // Plus one `Custom` row per bundled compatible-host descriptor
        // (#6289) — setup is where those hosts are found and configured.
        expected.extend(
            bundled_provider_descriptors()
                .iter()
                .map(|_| ProviderKind::Custom),
        );
        listed.sort_by_key(|provider| provider.as_str());
        expected.sort_by_key(|provider| provider.as_str());
        assert_eq!(
            listed, expected,
            "setup must use the canonical provider universe"
        );
    }

    #[test]
    fn setup_catalog_focuses_missing_provider_key_entry() {
        let _lock = crate::test_support::lock_test_env();
        let _anthropic_key = crate::test_support::EnvVarGuard::remove("ANTHROPIC_API_KEY");
        let config = Config::default();
        let picker = ProviderPickerView::new_for_setup(
            ProviderKind::Deepseek,
            Some(ProviderKind::Anthropic.as_str().into()),
            &config,
            None,
        );

        assert_eq!(picker.view, ProviderListView::Catalog);
        assert_eq!(picker.stage, Stage::KeyEntry);
        assert_eq!(picker.selected_provider(), ProviderKind::Anthropic);
        assert!(picker.api_key_input.is_empty());
    }

    /// #4763: onboarding focuses the persisted route but must still open on
    /// the navigable list. Jumping straight into key/OAuth entry hid the
    /// provider catalog from returning users with a missing key.
    #[test]
    fn onboarding_catalog_focuses_missing_provider_without_leaving_the_list() {
        let _lock = crate::test_support::lock_test_env();
        let _anthropic_key = crate::test_support::EnvVarGuard::remove("ANTHROPIC_API_KEY");
        let config = Config::default();
        let mut picker = ProviderPickerView::new_for_onboarding(
            ProviderKind::Deepseek,
            Some(ProviderKind::Anthropic.as_str().into()),
            &config,
            None,
        );

        assert_eq!(picker.stage, Stage::List);
        assert_eq!(picker.view, ProviderListView::Catalog);
        assert_eq!(picker.selected_provider(), ProviderKind::Anthropic);
        assert!(picker.hidden_catalog_provider_count() > 0);
        picker.handle_key(key(KeyCode::Tab));
        assert_eq!(
            picker.visible_row_count(),
            picker.rows.len(),
            "expanding the catalog toggle must reveal every provider"
        );
    }

    fn with_first_run_config(document: &str, check: impl FnOnce(crate::tui::app::App, Config)) {
        let _lock = crate::test_support::lock_test_env();
        let home = tempfile::tempdir().expect("fresh home");
        let _home = EnvVarGuard::set("CODEWHALE_HOME", home.path());
        let config_path = home.path().join("config.toml");
        let _config_path = EnvVarGuard::set("CODEWHALE_CONFIG_PATH", &config_path);
        let _env: Vec<_> = [
            "CODEWHALE_PROVIDER",
            "DEEPSEEK_PROVIDER",
            "CODEWHALE_MODEL",
            "DEEPSEEK_MODEL",
            "DEEPSEEK_API_KEY",
            "OPENAI_API_KEY",
            "OPENAI_BASE_URL",
            "DEEPSEEK_BASE_URL",
            "OLLAMA_API_KEY",
            "OLLAMA_BASE_URL",
            "VLLM_API_KEY",
            "VLLM_BASE_URL",
        ]
        .into_iter()
        .map(EnvVarGuard::remove)
        .collect();
        std::fs::write(&config_path, document).expect("config only");
        let config = codewhale_plugins::providers::load_config(Some(config_path.clone()), None)
            .expect("load route");
        let mut options = crate::tui::test_support::test_tui_options(home.path());
        options.config_path = Some(config_path);
        options.skip_onboarding = false;
        check(crate::tui::app::App::new(options, &config), config);
    }

    #[test]
    fn first_run_configured_route_skips_picker_and_records_configuration() {
        for key in ["api_key = \"fixture-not-a-key\"", ""] {
            let document = format!(
                "provider = \"openai\"\ndefault_text_model = \"fixture-model\"\n\
                 [providers.openai]\n{key}\nbase_url = \"http://127.0.0.1:4880/v1\"\n"
            );
            with_first_run_config(&document, |app, _config| {
                assert_eq!(app.api_provider, ProviderKind::Openai);
                assert_eq!(app.model, "fixture-model");
                assert_eq!(app.active_route_base_url, "http://127.0.0.1:4880/v1");
                assert_eq!(
                    app.onboarding,
                    crate::tui::app::OnboardingState::TrustDirectory
                );
                assert!(!app.onboarding_needs_api_key);

                let runtime = tokio::runtime::Runtime::new().unwrap();
                runtime
                    .block_on(crate::tui::setup::record_configured_route(&app))
                    .unwrap();
                let state = codewhale_config::SetupState::load().unwrap().unwrap();
                let entry = &state.steps[&codewhale_config::SetupStep::ProviderModel];
                assert_eq!(entry.status, codewhale_config::StepStatus::Configured);
                assert!(entry.status.is_settled());
                let result = entry.result.as_deref().unwrap();
                assert!(result.contains("provider=openai, model=fixture-model"));
                assert!(result.contains("not checked"));
                assert!(!result.contains("fixture-not-a-key"));
            });
        }
    }

    #[test]
    fn first_run_configured_provider_is_preselected_when_picker_is_needed() {
        with_first_run_config(
            "provider = \"openai\"\ndefault_text_model = \"fixture-model\"\n\
             [providers.openai]\nbase_url = \"https://fixture.invalid/v1\"\nauth_mode = \"api_key\"\n",
            |app, config| {
                assert_eq!(app.onboarding, crate::tui::app::OnboardingState::None);
                assert!(app.onboarding_recovers_configured_route());
                let picker = ProviderPickerView::new_for_onboarding(
                    app.api_provider,
                    app.onboarding_recovers_configured_route()
                        .then(|| app.onboarding_provider.as_str().into()),
                    &config,
                    None,
                );
                assert_eq!(picker.stage, Stage::List);
                assert_eq!(picker.selected_provider(), ProviderKind::Openai);
            },
        );
    }

    #[test]
    fn first_run_unconfigured_route_keeps_picker_with_local_providers() {
        with_first_run_config("", |app, config| {
            assert_eq!(app.onboarding, crate::tui::app::OnboardingState::None);
            assert!(!app.onboarding_recovers_configured_route());
            let mut picker =
                ProviderPickerView::new_for_onboarding(app.api_provider, None, &config, None);
            assert_eq!(picker.stage, Stage::List);
            assert_eq!(picker.selected_provider(), ProviderKind::Deepseek);
            for (query, provider) in [
                ("olla", ProviderKind::Ollama),
                ("local", ProviderKind::Ollama),
                ("vllm", ProviderKind::Vllm),
            ] {
                for ch in query.chars() {
                    picker.handle_key(key(KeyCode::Char(ch)));
                }
                assert_eq!(picker.query, query);
                assert!(
                    picker
                        .filtered_rows()
                        .iter()
                        .any(|(_, row)| row.provider == provider)
                );
                move_to_provider(&mut picker, provider);
                assert_eq!(
                    picker.rows[picker.selected_idx].readiness,
                    ResolvedProviderReadiness::LocalUnchecked
                );
                assert!(matches!(
                    picker.handle_key(key(KeyCode::Enter)),
                    ViewAction::EmitAndClose(ViewEvent::ProviderPickerApplied { identity })
                        if identity.provider == provider
                ));
                picker.handle_key(key(KeyCode::Esc));
            }
            let runtime = tokio::runtime::Runtime::new().unwrap();
            runtime
                .block_on(crate::tui::setup::record_configured_route(&app))
                .unwrap();
            assert!(codewhale_config::SetupState::load().unwrap().is_none());
        });
    }

    #[test]
    fn first_run_configured_receipt_preserves_decisions_and_rejects_corrupt_state() {
        use codewhale_config::{SetupState, SetupStep, StepEntry, StepStatus};
        with_first_run_config(
            "provider = \"openai\"\ndefault_text_model = \"fixture-model\"\n\
             [providers.openai]\nbase_url = \"http://127.0.0.1:4880/v1\"\n",
            |app, _config| {
                let runtime = tokio::runtime::Runtime::new().unwrap();
                let mut state = SetupState::default();
                state.record_telemetry_notice("4", false);
                state.save().unwrap();
                runtime
                    .block_on(crate::tui::setup::record_configured_route(&app))
                    .unwrap();
                let saved = SetupState::load().unwrap().unwrap();
                assert!(saved.telemetry_opted_out());
                assert_eq!(
                    saved.status(SetupStep::ProviderModel),
                    StepStatus::Configured
                );

                for status in [StepStatus::Verified, StepStatus::NeedsAction] {
                    state.set_step(
                        SetupStep::ProviderModel,
                        StepEntry::new(status, true, "test"),
                    );
                    state.save().unwrap();
                    runtime
                        .block_on(crate::tui::setup::record_configured_route(&app))
                        .unwrap();
                    assert_eq!(SetupState::load().unwrap().unwrap(), state);
                }
                let path = SetupState::path().unwrap();
                std::fs::write(&path, "not-json").unwrap();
                assert!(
                    runtime
                        .block_on(crate::tui::setup::record_configured_route(&app))
                        .is_err()
                );
                assert_eq!(std::fs::read_to_string(path).unwrap(), "not-json");
            },
        );
    }

    #[test]
    fn first_run_onboarding_shows_all_providers_including_hosted() {
        let _lock = crate::test_support::lock_test_env();
        let config = Config::default();
        let picker =
            ProviderPickerView::new_for_onboarding(ProviderKind::Deepseek, None, &config, None);

        // First-run setup opens on the full catalog with the active provider
        // (DeepSeek) selected — hosted APIs are visible immediately, not
        // hidden behind a keypress (#n3onr1ft feedback, 2026-08-23).
        assert_eq!(picker.stage, Stage::List);
        assert_eq!(picker.view, ProviderListView::Catalog);
        assert_eq!(picker.selected_provider(), ProviderKind::Deepseek);

        let visible = picker
            .filtered_rows()
            .into_iter()
            .map(|(_, row)| row.provider)
            .collect::<Vec<_>>();
        assert!(!visible.is_empty());
        // Hosted providers AND local runtimes are both present up front.
        assert!(visible.contains(&ProviderKind::Deepseek));
        assert!(visible.contains(&ProviderKind::Ollama));
        assert!(
            visible
                .iter()
                .any(|provider| provider.provider().credential_help().acquisition
                    != codewhale_config::provider::CredentialAcquisition::LocalOptional),
            "hosted providers must be visible on first run: {visible:?}"
        );

        let rendered = render_text(&picker, 40, 12);
        assert!(rendered.contains('▌'), "{rendered}");
        for (idx, line) in rendered.lines().enumerate() {
            assert!(
                codewhale_tui_kit::ui_text::text_display_width(line) <= 40,
                "40x12 line {idx} clips: {line:?}\n{rendered}"
            );
        }
    }

    #[test]
    fn local_shortcut_filters_cloud_rows_from_the_catalog() {
        let config = Config::default();
        let mut picker =
            ProviderPickerView::new_for_setup(ProviderKind::Deepseek, None, &config, None);
        assert_eq!(picker.view, ProviderListView::Catalog);

        assert!(matches!(
            picker.handle_key(key(KeyCode::Char('L'))),
            ViewAction::None
        ));
        assert_eq!(picker.view, ProviderListView::Local);
        assert_eq!(picker.selected_provider(), ProviderKind::Ollama);
        assert!(picker.filtered_rows().into_iter().all(|(_, row)| {
            row.provider.provider().credential_help().acquisition
                == codewhale_config::provider::CredentialAcquisition::LocalOptional
        }));
    }

    #[test]
    fn go_setup_does_not_allow_switching_to_an_unverified_route() {
        let _lock = crate::test_support::lock_test_env();
        let mut picker = ProviderPickerView::new(ProviderKind::Deepseek, &Config::default());
        move_to_provider(&mut picker, ProviderKind::OpencodeGo);
        let row = &mut picker.rows[picker.selected_idx];
        row.credential_state = CredentialState::Saved;
        row.route_ok = true;
        assert!(picker.can_apply_directly());
        picker.rows[picker.selected_idx].route_ok = false;
        assert!(!picker.can_apply_directly());
        assert!(!picker.selected_route_allows_setup());
        assert!(matches!(
            picker.handle_key(key(KeyCode::Enter)),
            ViewAction::None
        ));
        assert_eq!(picker.stage, Stage::List);
        picker.rows[picker.selected_idx].credential_state = CredentialState::MissingKey;
        assert!(picker.selected_route_allows_setup());
        assert!(!picker.can_apply_directly());
        picker.handle_key(key(KeyCode::Enter));
        assert_eq!(picker.stage, Stage::KeyEntry);
    }

    #[test]
    fn onboarding_catalog_honors_typed_credentials_for_every_builtin_provider() {
        use codewhale_config::provider::CredentialAcquisition;

        let _global_env = crate::test_support::lock_test_env();
        let home = tempfile::tempdir().expect("isolated provider catalog home");
        let _home = EnvVarGuard::set("HOME", home.path().to_string_lossy().as_ref());
        let _codewhale_home =
            EnvVarGuard::set("CODEWHALE_HOME", home.path().to_string_lossy().as_ref());
        let _codex_home = EnvVarGuard::set("CODEX_HOME", home.path().to_string_lossy().as_ref());
        let _secret_backend = EnvVarGuard::set("CODEWHALE_SECRET_BACKEND", "file");
        let mut key_envs = ProviderKind::all()
            .iter()
            .flat_map(|provider| provider.provider().env_vars().iter().copied())
            .collect::<Vec<_>>();
        key_envs.sort_unstable();
        key_envs.dedup();
        let _missing_keys = key_envs
            .into_iter()
            .map(EnvVarGuard::remove)
            .collect::<Vec<_>>();
        let config = Config::default();

        let go = config
            .resolve_provider_selection_identity(ProviderKind::OpencodeGo.as_str())
            .unwrap();
        codewhale_engine::provider_catalog_live::inventory_scope(&config, &go).unwrap();

        // Every provider the catalog actually lists. Hidden dual-wire/plan
        // variants share their vendor primary's row and credential metadata,
        // so `ProviderKind::all()` cannot be driven through the visible list.
        for provider in ProviderKind::all()
            .iter()
            .copied()
            .filter(|provider| *provider != ProviderKind::Custom)
        {
            let mut picker = ProviderPickerView::new_for_onboarding(
                ProviderKind::Deepseek,
                Some(provider.as_str().into()),
                &config,
                None,
            );
            assert_eq!(picker.selected_provider(), provider, "{provider:?}");
            assert_eq!(picker.stage, Stage::List, "{provider:?}");

            if provider == ProviderKind::OpencodeGo {
                assert!(!picker.can_apply_directly());
                assert!(picker.selected_route_allows_setup());
            }
            let action = picker.handle_key(key(KeyCode::Enter));
            match provider.provider().credential_help().acquisition {
                CredentialAcquisition::ApiKey if provider == ProviderKind::Mistral => {
                    assert!(matches!(action, ViewAction::None));
                    assert_eq!(picker.stage, Stage::SubscriptionAuthChoice);
                    picker.handle_key(key(KeyCode::Enter));
                    assert_eq!(picker.stage, Stage::KeyEntry);
                }
                CredentialAcquisition::ApiKey => {
                    assert!(matches!(action, ViewAction::None), "{provider:?}");
                    assert!(
                        matches!(picker.stage, Stage::KeyEntry | Stage::StepfunBillingRoute),
                        "{provider:?} entered {:?}",
                        picker.stage
                    );
                }
                CredentialAcquisition::ApiKeyOrOAuth => {
                    let shared = codewhale_runtime::oauth::key_sign_in_spec(provider).is_some();
                    assert_ne!(shared, provider == ProviderKind::Xai, "{provider:?}");
                    assert!(matches!(action, ViewAction::None), "{provider:?}");
                    let choices = render_text(&picker, 80, 24);
                    assert!(choices.contains("API key"), "{choices}");
                    let oauth_label = if shared {
                        "Sign in with your browser"
                    } else {
                        "device OAuth"
                    };
                    assert!(choices.contains(oauth_label), "{choices}");

                    // Choice 1 is an ordinary API-key path. Text remains a key;
                    // it is never reinterpreted as an OAuth bearer token.
                    assert!(matches!(
                        picker.handle_key(key(KeyCode::Char('1'))),
                        ViewAction::None
                    ));
                    assert!(matches!(
                        picker.handle_key(key(KeyCode::Enter)),
                        ViewAction::None
                    ));
                    assert_eq!(picker.stage, Stage::KeyEntry);
                    for ch in "violet-".chars() {
                        picker.handle_key(key(KeyCode::Char(ch)));
                    }
                    assert!(picker.handle_paste("otter-key"));
                    let key_text = "violet-otter-key";
                    assert_eq!(picker.api_key_input, key_text);
                    for (width, height) in [(80, 24), (120, 32)] {
                        let rendered = render_text(&picker, width, height);
                        assert!(!rendered.contains(key_text), "{width}x{height}: {rendered}");
                        assert!(rendered.contains('*'), "{width}x{height}: {rendered}");
                    }
                    assert!(matches!(
                        picker.handle_key(key(KeyCode::Enter)),
                        ViewAction::Emit(ViewEvent::ProviderPickerApiKeySubmitted {
                            identity,
                            api_key,
                            base_url: None,
                        }) if identity.provider == provider && identity.persisted_id() == Some(provider.as_str()) && api_key == key_text
                    ));

                    // Choice 2 is the provider-native OAuth flow and emits only
                    // the request event; the picker never manufactures a token.
                    let mut oauth = ProviderPickerView::new_for_onboarding(
                        ProviderKind::Deepseek,
                        Some(provider.as_str().into()),
                        &config,
                        None,
                    );
                    assert!(matches!(
                        oauth.handle_key(key(KeyCode::Enter)),
                        ViewAction::None
                    ));
                    assert!(matches!(
                        oauth.handle_key(key(KeyCode::Char('2'))),
                        ViewAction::None
                    ));
                    let action = oauth.handle_key(key(KeyCode::Enter));
                    if shared {
                        assert!(matches!(
                            action,
                            ViewAction::Emit(
                                ViewEvent::ProviderPickerBrowserSignInRequested { .. }
                            )
                        ));
                        assert_eq!(oauth.stage, Stage::BrowserSignIn);
                    } else {
                        assert!(matches!(
                            action,
                            ViewAction::EmitAndClose(ViewEvent::ProviderPickerXaiOAuthRequested)
                        ));
                    }
                }
                CredentialAcquisition::LocalOptional => assert!(matches!(
                    action,
                    ViewAction::EmitAndClose(ViewEvent::ProviderPickerApplied {
                        identity: applied,
                    }) if applied.provider == provider && applied.persisted_id() == Some(provider.as_str())
                )),
                CredentialAcquisition::OAuth => {
                    assert!(matches!(action, ViewAction::None), "{provider:?}");
                    if provider == ProviderKind::OpenaiCodex {
                        assert_eq!(picker.stage, Stage::ChatgptAuthChoice, "{provider:?}");
                        assert!(!picker.handle_paste("fixture-oauth-paste"));
                        assert!(
                            picker.api_key_input.is_empty(),
                            "{provider:?} must reject key paste"
                        );
                        assert!(matches!(
                            picker.handle_key(key(KeyCode::Enter)),
                            ViewAction::EmitAndClose(
                                ViewEvent::ProviderPickerChatgptOAuthRequested
                            )
                        ));
                    } else {
                        assert_eq!(picker.stage, Stage::KeyEntry, "{provider:?}");
                        assert!(picker.handle_paste("fixture-oauth-paste"));
                        assert!(
                            picker.api_key_input.is_empty(),
                            "{provider:?} must reject key paste"
                        );
                    }
                }
                CredentialAcquisition::Configuration => {
                    assert_eq!(provider, ProviderKind::Custom);
                    assert!(matches!(action, ViewAction::None));
                    assert_eq!(picker.stage, Stage::CustomForm);
                    assert!(picker.api_key_input.is_empty());
                }
            }
        }
    }

    #[test]
    fn credential_draft_is_masked_and_escape_drops_it_without_persistence() {
        let _global_env = crate::test_support::lock_test_env();
        let home = tempfile::tempdir().expect("isolated credential draft home");
        let _home = EnvVarGuard::set("HOME", home.path().to_string_lossy().as_ref());
        let _codewhale_home =
            EnvVarGuard::set("CODEWHALE_HOME", home.path().to_string_lossy().as_ref());
        let _secret_backend = EnvVarGuard::set("CODEWHALE_SECRET_BACKEND", "file");
        let _openrouter_key = EnvVarGuard::remove("OPENROUTER_API_KEY");
        let config = Config::default();
        let draft = ["violet", "otter", "draft", "7361"].join("-");
        let mut picker = ProviderPickerView::new_for_missing_auth(
            ProviderKind::Deepseek,
            &(config).test_identity_for_kind(ProviderKind::Openrouter),
            &config,
            None,
        )
        .expect("OpenRouter key editor");
        picker.handle_key(key(KeyCode::Enter));

        let ctrl_v = KeyEvent::new(KeyCode::Char('v'), KeyModifiers::CONTROL);
        assert!(matches!(picker.handle_key(ctrl_v), ViewAction::None));
        assert!(
            picker.api_key_input.is_empty(),
            "shortcut must not type `v`"
        );
        let shifted_v = KeyEvent::new(KeyCode::Char('V'), KeyModifiers::SHIFT);
        assert!(matches!(picker.handle_key(shifted_v), ViewAction::None));
        assert_eq!(
            picker.api_key_input, "V",
            "shifted credential text is valid"
        );
        assert!(matches!(
            picker.handle_key(key(KeyCode::Backspace)),
            ViewAction::None
        ));
        assert!(picker.handle_paste(&draft));
        assert_eq!(picker.api_key_input, draft);
        for (width, height) in [(80, 24), (120, 32)] {
            let rendered = render_text(&picker, width, height);
            assert!(!rendered.contains(&draft), "{width}x{height}: {rendered}");
            assert!(rendered.contains('*'), "{width}x{height}: {rendered}");
        }

        assert!(matches!(
            picker.handle_key(key(KeyCode::Esc)),
            ViewAction::None
        ));
        assert_eq!(picker.stage, Stage::KeySourceChoice);
        picker.handle_key(key(KeyCode::Esc));
        assert_eq!(picker.stage, Stage::List);
        assert!(picker.api_key_input.is_empty());
        assert_eq!(
            std::fs::read_dir(home.path())
                .expect("isolated home remains readable")
                .count(),
            0,
            "Esc must not create config or credential-backend files"
        );
    }

    /// #4763: Escape backs out one stage at a time; only the list dismisses.
    #[test]
    fn onboarding_escape_walks_key_entry_back_to_the_list_then_dismisses() {
        let _lock = crate::test_support::lock_test_env();
        let _anthropic_key = crate::test_support::EnvVarGuard::remove("ANTHROPIC_API_KEY");
        let config = Config::default();
        let mut picker = ProviderPickerView::new_for_onboarding(
            ProviderKind::Deepseek,
            Some(ProviderKind::Anthropic.as_str().into()),
            &config,
            None,
        );
        assert_eq!(picker.stage, Stage::List);

        picker.enter_key_entry();
        assert_eq!(picker.stage, Stage::KeyEntry);

        assert!(matches!(
            picker.handle_key(key(KeyCode::Esc)),
            ViewAction::None
        ));
        assert_eq!(
            picker.stage,
            Stage::List,
            "Escape from key entry returns to the provider list"
        );

        assert!(
            matches!(
                picker.handle_key(key(KeyCode::Esc)),
                ViewAction::EmitAndClose(ViewEvent::ProviderPickerDismissed { .. })
            ),
            "Escape from the list dismisses the picker"
        );
    }

    #[test]
    fn setup_opens_the_full_list_with_suggestions() {
        let config = Config::default();
        let picker = ProviderPickerView::new_for_setup(ProviderKind::Deepseek, None, &config, None);

        let rendered = render_text(&picker, 96, 20);

        assert!(rendered.contains("Connect a provider"), "{rendered}");
        assert!(rendered.contains("Suggested"), "{rendered}");
    }

    #[test]
    fn setup_catalog_key_entry_uses_connect_reopen_hint() {
        let config = Config::default();
        let mut picker = ProviderPickerView::new_for_setup(
            ProviderKind::Deepseek,
            Some(ProviderKind::Anthropic.as_str().into()),
            &config,
            None,
        );

        picker.handle_key(key(KeyCode::F(1)));
        let rendered = words(&picker, 96, 20);

        assert!(rendered.contains("API key"));
        assert!(rendered.contains("open /connect again."));
        assert!(!rendered.contains("/setup provider"));
    }

    #[test]
    fn default_provider_picker_keeps_provider_reopen_hint() {
        let config = Config::default();
        let mut picker = ProviderPickerView::new(ProviderKind::Deepseek, &config);
        move_to_provider(&mut picker, ProviderKind::Anthropic);
        picker.handle_key(key(KeyCode::Enter));

        picker.handle_key(key(KeyCode::F(1)));
        let rendered = words(&picker, 96, 20);

        assert!(rendered.contains("API key"));
        assert!(rendered.contains("open /connect again."));
        assert!(!rendered.contains("/setup provider"));
    }

    #[test]
    fn setup_catalog_focuses_configured_provider_without_rekeying() {
        let config = {
            let __cw_config_init_37_0 = Some(codewhale_runtime::config::ProvidersConfig {
                openai: codewhale_runtime::config::ProviderConfig {
                    api_key: Some("openai-key".to_string()),
                    ..Default::default()
                },
                ..Default::default()
            });
            let mut __cw_config_init_37_value: Config = Config::default();
            __cw_config_init_37_value.providers = __cw_config_init_37_0;
            __cw_config_init_37_value
        };
        let picker = ProviderPickerView::new_for_setup(
            ProviderKind::Deepseek,
            Some(ProviderKind::Openai.as_str().into()),
            &config,
            None,
        );

        assert_eq!(picker.view, ProviderListView::Catalog);
        assert_eq!(picker.stage, Stage::List);
        assert_eq!(picker.selected_provider(), ProviderKind::Openai);
    }

    #[test]
    fn new_for_key_entry_with_error_opens_prompt_and_renders_reason() {
        let config = Config::default();
        let picker = ProviderPickerView::new_for_key_entry_with_error(
            ProviderKind::Deepseek,
            &(config).test_identity_for_kind(ProviderKind::Openrouter),
            &config,
            None,
            "HTTP 401: unauthorized".to_string(),
        )
        .expect("OpenRouter has a picker row");

        assert_eq!(picker.stage, Stage::KeyEntry);
        assert_eq!(picker.selected_provider(), ProviderKind::Openrouter);
        let rendered = render_text(&picker, 90, 14);
        // The caller supplies the plain sentence; the picker shows it as is.
        assert!(rendered.contains("HTTP 401: unauthorized"), "{rendered}");
        assert!(!rendered.contains("Verification failed"), "{rendered}");
    }

    #[test]
    fn new_for_model_pick_after_validation_opens_model_stage() {
        let config = Config::default();
        let picker = ProviderPickerView::new_for_model_pick_after_validation(
            ProviderKind::Deepseek,
            &(config).test_identity_for_kind(ProviderKind::Openrouter),
            &config,
            None,
            "sk-validated".to_string(),
            None,
        )
        .expect("OpenRouter has a picker row");

        assert_eq!(picker.stage, Stage::ModelPick);
        assert_eq!(picker.selected_provider(), ProviderKind::Openrouter);
        assert_eq!(picker.pending_api_key.as_deref(), Some("sk-validated"));
        assert!(!picker.model_options.is_empty());
        assert!(picker.selected_model.is_some());
    }

    #[test]
    fn verified_roster_restores_requested_id_and_empty_roster_offers_only_back() {
        let config = Config::from_saved_document(
            "provider = 'openrouter'\n[providers.openrouter]\nbase_url = 'http://127.0.0.1:9/v1'\n[[custom_models]]\nprovider = 'openrouter'\nbase_url = 'http://127.0.0.1:9/v1'\nid = 'requested'\n[[custom_models]]\nprovider = 'openrouter'\nbase_url = 'http://127.0.0.1:9/v1'\nid = 'first'\n",
            None,
        ).unwrap();
        let identity = config.test_identity_for_kind(ProviderKind::Openrouter);
        let mut picker = ProviderPickerView::new_for_model_pick_after_validation(
            ProviderKind::Openrouter,
            &identity,
            &config,
            None,
            "fixture".into(),
            None,
        )
        .unwrap();
        assert!(
            picker
                .model_options
                .iter()
                .any(|model| model == "requested")
        );
        assert!(picker.model_options.iter().any(|model| model == "first"));
        picker.select_verified_model(Some("requested"), None, false);
        assert!(!render_text(&picker, 90, 16).contains("OpenRouter accepted your key"));
        assert_eq!(picker.selected_model.as_deref(), Some("requested"));
        let live = std::collections::BTreeSet::from(["first".to_owned()]);
        picker.select_verified_model(Some("requested"), Some(&live), true);
        assert!(render_text(&picker, 90, 16).contains("OpenRouter accepted your key"));
        assert_eq!(picker.model_options, ["first"]);
        assert_eq!(picker.selected_model.as_deref(), Some("first"));
        picker.select_verified_model(Some("requested"), Some(&Default::default()), true);
        assert!(matches!(picker.advance_from_model_pick(), ViewAction::None));
        let screen = words(&picker, 80, 20);
        assert!(
            screen.contains("No models are available") && screen.contains("Esc"),
            "{screen}"
        );
        assert!(!screen.contains("save & switch"), "{screen}");
        picker.handle_key(key(KeyCode::Esc));
        assert_eq!(picker.stage, Stage::KeyEntry);
    }

    #[test]
    fn model_pick_enter_emits_setup_directly_without_confirm_step() {
        let config = Config::default();
        let mut picker = ProviderPickerView::new_for_model_pick_after_validation(
            ProviderKind::Deepseek,
            &(config).test_identity_for_kind(ProviderKind::Openrouter),
            &config,
            None,
            "sk-validated".to_string(),
            None,
        )
        .expect("OpenRouter has a picker row");

        assert_eq!(picker.stage, Stage::ModelPick);
        let selected_model = picker
            .selected_model
            .clone()
            .expect("model selected on model pick");
        match picker.handle_key(key(KeyCode::Enter)) {
            ViewAction::EmitAndClose(ViewEvent::ProviderPickerSetupConfirmed {
                identity,
                api_key,
                model,
                ..
            }) => {
                let provider = identity.provider;
                let provider_id = identity.persisted_id();
                assert_eq!(provider, ProviderKind::Openrouter);
                assert_eq!(provider_id, Some(provider.as_str()));
                assert_eq!(api_key, "sk-validated");
                assert_eq!(model, selected_model);
            }
            other => panic!("expected ProviderPickerSetupConfirmed, got {other:?}"),
        }
    }

    #[test]
    fn exact_kimi_code_setup_asks_for_plan_and_emits_selected_context_window() {
        let config = {
            let __cw_config_init_38_0 = Some(codewhale_runtime::config::ProvidersConfig {
                moonshot: codewhale_runtime::config::ProviderConfig {
                    base_url: Some(
                        codewhale_config::descriptors::defaults::DEFAULT_KIMI_CODE_BASE_URL
                            .to_string(),
                    ),
                    model: Some(
                        codewhale_config::catalog::reviewed::constants::KIMI_CODE_K3_MODEL
                            .to_string(),
                    ),
                    ..Default::default()
                },
                ..Default::default()
            });
            let mut __cw_config_init_38_value: Config = Default::default();
            __cw_config_init_38_value.providers = __cw_config_init_38_0;
            __cw_config_init_38_value
        };
        let mut picker = ProviderPickerView::new_for_model_pick_after_validation(
            ProviderKind::Deepseek,
            &(config).test_identity_for_kind(ProviderKind::Moonshot),
            &config,
            None,
            "sk-kimi-plan".to_string(),
            None,
        )
        .expect("Moonshot has a picker row");

        assert_eq!(picker.stage, Stage::ModelPick);
        assert!(matches!(
            picker.handle_key(key(KeyCode::Enter)),
            ViewAction::None
        ));
        assert_eq!(picker.stage, Stage::PlanTier);
        assert!(matches!(
            picker.handle_key(key(KeyCode::Char('2'))),
            ViewAction::None
        ));
        match picker.handle_key(key(KeyCode::Enter)) {
            ViewAction::EmitAndClose(ViewEvent::ProviderPickerSetupConfirmed {
                context_window,
                model,
                ..
            }) => {
                assert_eq!(
                    model,
                    codewhale_config::catalog::reviewed::constants::KIMI_CODE_K3_MODEL
                );
                assert_eq!(context_window, Some(1_048_576));
            }
            other => panic!("expected Kimi Code setup confirmation, got {other:?}"),
        }
    }

    #[test]
    fn model_pick_esc_backs_out_to_key_entry_without_emitting() {
        let config = Config::default();
        let mut picker = ProviderPickerView::new_for_model_pick_after_validation(
            ProviderKind::Deepseek,
            &(config).test_identity_for_kind(ProviderKind::Openrouter),
            &config,
            None,
            "sk-validated".to_string(),
            None,
        )
        .expect("OpenRouter has a picker row");

        assert!(matches!(
            picker.handle_key(key(KeyCode::Esc)),
            ViewAction::None
        ));
        assert_eq!(picker.stage, Stage::KeyEntry);
        assert_eq!(picker.api_key_input, "sk-validated");
        assert!(picker.pending_api_key.is_some());
    }

    fn stepfun_config(base_url: Option<&str>) -> Config {
        {
            let __cw_config_init_39_0 = Some(codewhale_runtime::config::ProvidersConfig {
                stepfun: codewhale_runtime::config::ProviderConfig {
                    base_url: base_url.map(str::to_string),
                    ..Default::default()
                },
                ..Default::default()
            });
            let mut __cw_config_init_39_value: Config = Default::default();
            __cw_config_init_39_value.providers = __cw_config_init_39_0;
            __cw_config_init_39_value
        }
    }

    /// #4526: StepFun's two billing tracks are two endpoints. Setup asks which
    /// one the key belongs to, and the choice reaches key entry as a pending —
    /// not yet persisted — endpoint.
    #[test]
    fn stepfun_setup_asks_for_billing_route_before_key_entry() {
        let config = stepfun_config(None);
        let mut picker = ProviderPickerView::new(ProviderKind::Deepseek, &config);
        move_to_provider(&mut picker, ProviderKind::Stepfun);

        assert!(matches!(
            picker.handle_key(key(KeyCode::Char('R'))),
            ViewAction::None
        ));
        assert_eq!(picker.stage, Stage::StepfunBillingRoute);
        assert_eq!(
            picker.stepfun_billing_route,
            StepfunBillingRoute::PayAsYouGo
        );

        // The endpoints are the whole difference between the two tracks, so
        // both have to be legible at the narrow terminal size too.
        for (w, h) in [(80u16, 24u16), (120u16, 32u16)] {
            let rendered = render_text(&picker, w, h);
            assert!(
                rendered
                    .contains(codewhale_config::descriptors::defaults::DEFAULT_STEPFUN_BASE_URL)
                    && rendered.contains(
                        codewhale_config::descriptors::defaults::DEFAULT_STEPFUN_PLAN_BASE_URL
                    ),
                "{w}x{h} must show both StepFun endpoints:\n{rendered}"
            );
            for (idx, line) in rendered.lines().enumerate() {
                assert!(
                    codewhale_tui_kit::ui_text::text_display_width(line) <= w as usize,
                    "{w}x{h} billing-route line {idx} overflows: {line:?}"
                );
            }
        }

        assert!(matches!(
            picker.handle_key(key(KeyCode::Char('2'))),
            ViewAction::None
        ));
        assert!(matches!(
            picker.handle_key(key(KeyCode::Enter)),
            ViewAction::None
        ));
        assert_eq!(picker.stage, Stage::KeyEntry);
        assert_eq!(
            picker.pending_base_url.as_deref(),
            Some(codewhale_config::descriptors::defaults::DEFAULT_STEPFUN_PLAN_BASE_URL)
        );
    }

    /// The chosen endpoint rides on the key-submit event so the live check in
    /// `ui.rs` probes the Step Plan route, not the pay-as-you-go default.
    #[test]
    fn stepfun_plan_choice_travels_with_the_key_for_validation() {
        let config = stepfun_config(None);
        let mut picker = ProviderPickerView::new(ProviderKind::Deepseek, &config);
        move_to_provider(&mut picker, ProviderKind::Stepfun);
        picker.handle_key(key(KeyCode::Char('R')));
        picker.handle_key(key(KeyCode::Char('2')));
        picker.handle_key(key(KeyCode::Enter));
        for c in "step-plan-key".chars() {
            picker.handle_key(key(KeyCode::Char(c)));
        }

        match picker.handle_key(key(KeyCode::Enter)) {
            ViewAction::Emit(ViewEvent::ProviderPickerApiKeySubmitted {
                identity,
                api_key,
                base_url,
                ..
            }) => {
                let provider = identity.provider;
                assert_eq!(provider, ProviderKind::Stepfun);
                assert_eq!(api_key, "step-plan-key");
                assert_eq!(
                    base_url.as_deref(),
                    Some(codewhale_config::descriptors::defaults::DEFAULT_STEPFUN_PLAN_BASE_URL)
                );
            }
            other => panic!("expected ProviderPickerApiKeySubmitted, got {other:?}"),
        }
    }

    /// Confirm carries exactly the validated endpoint, and nothing else about
    /// the route, so the handler writes only `[providers.stepfun] base_url`.
    #[test]
    fn stepfun_confirm_emits_only_the_validated_endpoint() {
        let config = stepfun_config(None);
        let mut picker = ProviderPickerView::new_for_model_pick_after_validation(
            ProviderKind::Deepseek,
            &(config).test_identity_for_kind(ProviderKind::Stepfun),
            &config,
            None,
            "step-plan-key".to_string(),
            Some(
                codewhale_config::descriptors::defaults::DEFAULT_STEPFUN_PLAN_BASE_URL.to_string(),
            ),
        )
        .expect("StepFun has a picker row");

        assert_eq!(picker.stage, Stage::ModelPick);
        match picker.handle_key(key(KeyCode::Enter)) {
            ViewAction::EmitAndClose(ViewEvent::ProviderPickerSetupConfirmed {
                identity,
                base_url,
                context_window,
                ..
            }) => {
                let provider = identity.provider;
                assert_eq!(provider, ProviderKind::Stepfun);
                assert_eq!(
                    base_url.as_deref(),
                    Some(codewhale_config::descriptors::defaults::DEFAULT_STEPFUN_PLAN_BASE_URL)
                );
                assert_eq!(context_window, None);
            }
            other => panic!("expected ProviderPickerSetupConfirmed, got {other:?}"),
        }
    }

    /// A hand-configured StepFun endpoint is a deliberate choice. The wizard
    /// skips the billing-route stage entirely and emits no endpoint, so the
    /// custom value is never silently rewritten (#4526).
    #[test]
    fn stepfun_custom_base_url_survives_the_wizard_untouched() {
        let custom = "https://stepfun.internal.example/v1";
        let config = stepfun_config(Some(custom));
        let mut picker = ProviderPickerView::new(ProviderKind::Deepseek, &config);
        move_to_provider(&mut picker, ProviderKind::Stepfun);
        assert_eq!(picker.rows[picker.selected_idx].base_url, custom);

        picker.handle_key(key(KeyCode::Char('R')));
        assert_eq!(picker.stage, Stage::KeyEntry);
        assert_eq!(picker.pending_base_url, None);
        assert_eq!(picker.rows[picker.selected_idx].base_url, custom);

        for c in "custom-key".chars() {
            picker.handle_key(key(KeyCode::Char(c)));
        }
        match picker.handle_key(key(KeyCode::Enter)) {
            ViewAction::Emit(ViewEvent::ProviderPickerApiKeySubmitted { base_url, .. }) => {
                assert_eq!(base_url, None, "custom endpoint must not be rewritten")
            }
            other => panic!("expected ProviderPickerApiKeySubmitted, got {other:?}"),
        }
    }

    /// A StepFun route already on Step Plan re-opens preselected there rather
    /// than defaulting the user back onto pay-as-you-go.
    #[test]
    fn stepfun_plan_route_reopens_preselected() {
        let config = stepfun_config(Some(
            codewhale_config::descriptors::defaults::DEFAULT_STEPFUN_PLAN_BASE_URL,
        ));
        let mut picker = ProviderPickerView::new(ProviderKind::Deepseek, &config);
        move_to_provider(&mut picker, ProviderKind::Stepfun);
        picker.handle_key(key(KeyCode::Char('R')));

        assert_eq!(picker.stage, Stage::StepfunBillingRoute);
        assert_eq!(picker.stepfun_billing_route, StepfunBillingRoute::StepPlan);
    }

    /// #4526: OpenCode Go (subscription allowance) and OpenCode Zen
    /// (pay-as-you-go) are separate billing tracks and must not present as the
    /// same generic meter. Slice D: the distinction now lives on the
    /// per-model cost label, not on a provider row.
    #[test]
    fn opencode_go_and_zen_read_as_distinct_billing_tracks() {
        let token = PricingSku::Token {
            input_per_mtok: Some(1.0),
            output_per_mtok: Some(2.0),
        };
        let go = model_cost_label_for_pricing(ProviderKind::OpencodeGo, Some(&token));
        let zen = model_cost_label_for_pricing(ProviderKind::OpencodeZen, Some(&token));
        assert_ne!(go, zen);
        assert_eq!(go, "plan", "Go label was {go:?}");
        assert_eq!(zen, "$1.00/$2.00 per 1M", "Zen label was {zen:?}");
        assert_ne!(
            go,
            model_cost_label_for_pricing(ProviderKind::Openrouter, None)
        );

        // Go never reports catalog token prices: its allowance is not spend.
        assert_eq!(model_cost_label(ProviderKind::OpencodeGo, "some-model"), go);
    }

    /// Slice D: per-model $/mtok in/out from the catalog, with honest
    /// non-token fallbacks and never a fabricated rate.
    #[test]
    fn model_cost_label_spells_out_mtok_in_and_out() {
        let token = PricingSku::Token {
            input_per_mtok: Some(1.5),
            output_per_mtok: Some(6.0),
        };
        assert_eq!(
            model_cost_label_for_pricing(ProviderKind::Deepseek, Some(&token)),
            "$1.50/$6.00 per 1M"
        );
        // Partial token pricing never fabricates the missing leg.
        let partial = PricingSku::Token {
            input_per_mtok: Some(1.5),
            output_per_mtok: None,
        };
        assert_eq!(
            model_cost_label_for_pricing(ProviderKind::Deepseek, Some(&partial)),
            "token-priced"
        );
        assert_eq!(
            model_cost_label_for_pricing(
                ProviderKind::Deepseek,
                Some(&PricingSku::SubscriptionQuota {
                    used_pct: None,
                    resets_at: None,
                }),
            ),
            "plan"
        );
        assert_eq!(
            model_cost_label_for_pricing(
                ProviderKind::Deepseek,
                Some(&PricingSku::AccountCredits { balance: None }),
            ),
            "credits"
        );
        assert_eq!(
            model_cost_label_for_pricing(
                ProviderKind::Deepseek,
                Some(&PricingSku::LocalOrNotApplicable),
            ),
            "local"
        );
        // Unknown pricing falls back honestly per provider posture.
        assert_eq!(
            model_cost_label_for_pricing(ProviderKind::Ollama, None),
            "local"
        );
        assert_eq!(
            model_cost_label_for_pricing(ProviderKind::OpenaiCodex, None),
            "oauth quota"
        );
        assert_eq!(
            model_cost_label_for_pricing(ProviderKind::Deepseek, None),
            "price unknown"
        );
    }

    /// Slice D two-pane picker: the models pane leads with the default route
    /// and every row carries a non-empty cost label.
    #[test]
    fn provider_pane_models_lead_with_default_route() {
        let config = Config::default();
        let picker = ProviderPickerView::new(ProviderKind::Deepseek, &config);
        let row = picker
            .rows
            .iter()
            .find(|row| row.provider == ProviderKind::Deepseek)
            .expect("DeepSeek has a picker row");
        let models = provider_pane_models(&config, row, 8);
        assert!(!models.is_empty(), "models pane must never render empty");
        assert!(models.len() <= 8);
        let (first, _, first_default) = &models[0];
        assert!(
            *first_default,
            "default route model must sort first, got {first:?}"
        );
        assert!(
            first.eq_ignore_ascii_case(&row.default_route.logical_model)
                || first.eq_ignore_ascii_case(&row.default_route.wire_model),
            "first pane model {first:?} is not the default route"
        );
        for (model, price, _) in &models {
            assert!(!price.trim().is_empty(), "model {model:?} needs a price");
        }
    }

    /// Slice D: provider-strip rows are clickable and hover visibly without
    /// disturbing the keyboard selection.
    #[test]
    fn provider_strip_rows_are_clickable_and_hoverable() {
        let config = Config::default();
        let mut picker = ProviderPickerView::new(ProviderKind::Deepseek, &config);
        move_to_provider(&mut picker, ProviderKind::Ollama);
        // Render first so this frame's hitboxes exist.
        let _ = render_text(&picker, 120, 24);
        assert!(
            !picker.list_row_hitboxes.borrow().is_empty(),
            "list rows must record hitboxes"
        );
        let ollama_idx = picker
            .rows
            .iter()
            .position(|row| row.provider == ProviderKind::Ollama)
            .expect("Ollama has a picker row");
        let ollama_hit = picker
            .list_row_hitboxes
            .borrow()
            .iter()
            .find(|(_, idx)| *idx == ollama_idx)
            .map(|(rect, _)| *rect)
            .expect("Ollama row must be visible");
        let other_hit = picker
            .list_row_hitboxes
            .borrow()
            .iter()
            .find(|(_, idx)| *idx != ollama_idx)
            .map(|(rect, idx)| (*rect, *idx))
            .expect("a second visible row is needed");
        // Hover tracks the pointer and leaves the selection alone.
        let selected_before = picker.selected_idx;
        picker.handle_mouse(MouseEvent {
            kind: MouseEventKind::Moved,
            column: other_hit.0.x,
            row: other_hit.0.y,
            modifiers: KeyModifiers::NONE,
        });
        assert_eq!(picker.hovered_list_idx, Some(other_hit.1));
        assert_eq!(picker.selected_idx, selected_before);
        // Moving off every row clears the hover.
        picker.handle_mouse(MouseEvent {
            kind: MouseEventKind::Moved,
            column: 0,
            row: 0,
            modifiers: KeyModifiers::NONE,
        });
        // Single click selects; a second click activates like Enter.
        let click = MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: ollama_hit.x,
            row: ollama_hit.y,
            modifiers: KeyModifiers::NONE,
        };
        assert!(matches!(picker.handle_mouse(click), ViewAction::None));
        assert_eq!(picker.selected_idx, ollama_idx);
        match picker.handle_mouse(click) {
            ViewAction::EmitAndClose(ViewEvent::ProviderPickerOpenModels { identity, .. }) => {
                let provider = identity.provider;
                assert_eq!(provider, ProviderKind::Ollama);
            }
            other => panic!("double-click must apply Ollama, got {other:?}"),
        }
    }

    /// Slice D: model-pick rows carry per-model cost and are clickable.
    #[test]
    fn model_pick_rows_show_per_model_cost_and_click_selects() {
        let _env = crate::test_support::lock_test_env();
        let home = tempfile::tempdir().unwrap();
        // Select the physical test home. The credential store deliberately
        // refuses linked ancestors, including macOS's /var temporary alias.
        let home_path = home.path().canonicalize().unwrap();
        let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", &home_path);
        let mut config = Config::default();
        codewhale_runtime::oauth::install_test_chatgpt_registration(&mut config).unwrap();
        codewhale_runtime::codex_model_roster::install_test_chatgpt_roster(
            &config,
            &["official-model"],
        )
        .unwrap();
        // ChatGPT plan billing comes from the validated selected route.
        let mut picker = ProviderPickerView::new_for_model_pick_after_validation(
            ProviderKind::Deepseek,
            &(config).test_identity_for_kind(ProviderKind::OpenaiCodex),
            &config,
            None,
            "[REDACTED]".to_string(),
            None,
        )
        .expect("Codex has a picker row");
        assert_eq!(picker.stage, Stage::ModelPick);
        let rendered = render_text(&picker, 100, 24);
        assert!(rendered.contains("ChatGPT plan allowance"), "{rendered}");
        assert!(
            !picker.model_row_hitboxes.borrow().is_empty(),
            "model rows must record hitboxes"
        );
        let target = picker.model_row_hitboxes.borrow()[0];
        picker.handle_mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: target.0.x,
            row: target.0.y,
            modifiers: KeyModifiers::NONE,
        });
        assert_eq!(picker.model_selected_idx, target.1);
    }

    /// Slice D explicit-consent gate: Gate 1 chooses (clickable), Gate 2
    /// discloses, and a click alone never grants anything.
    #[test]
    fn external_consent_gate_chooses_then_discloses() {
        let config = Config::default();
        let mut picker = ProviderPickerView::new(ProviderKind::Deepseek, &config);
        move_to_provider(&mut picker, ProviderKind::Xai);
        picker.handle_key(key(KeyCode::Char('E')));
        assert_eq!(picker.stage, Stage::ExternalConsentChoice);
        let rendered = render_text(&picker, 100, 24);
        assert!(rendered.contains("Gate 1 of 2"), "{rendered}");
        assert_eq!(picker.consent_row_hitboxes.borrow().len(), 3);
        // Click the read-only option: chosen, not granted.
        let readonly_hit = picker.consent_row_hitboxes.borrow()[1];
        picker.handle_mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: readonly_hit.0.x,
            row: readonly_hit.0.y,
            modifiers: KeyModifiers::NONE,
        });
        assert_eq!(
            picker.external_consent_choice,
            ExternalConsentChoice::ReadOnly
        );
        assert_eq!(picker.stage, Stage::ExternalConsentChoice);
        // Enter advances to the Gate 2 disclosure.
        picker.handle_key(key(KeyCode::Enter));
        assert_eq!(picker.stage, Stage::ExternalConsentConfirm);
        let confirm = render_text(&picker, 100, 24);
        assert!(confirm.contains("Gate 2 of 2"), "{confirm}");
    }

    #[test]
    fn guided_flow_stages_render_at_80x24_and_120x32() {
        let config = Config::default();
        let mut key_entry = ProviderPickerView::new_for_missing_auth(
            ProviderKind::Deepseek,
            &(config).test_identity_for_kind(ProviderKind::Openrouter),
            &config,
            None,
        )
        .expect("OpenRouter has a picker row");
        key_entry.enter_key_entry();
        key_entry.api_key_input = "sk-validated-key".to_string();
        key_entry.key_check = Some(key_entry::RunningKeyCheck::begin());
        let model_pick = ProviderPickerView::new_for_model_pick_after_validation(
            ProviderKind::Deepseek,
            &(config).test_identity_for_kind(ProviderKind::Openrouter),
            &config,
            None,
            "sk-validated-key".to_string(),
            None,
        )
        .expect("OpenRouter has a picker row");

        for (w, h) in [(80u16, 24u16), (120u16, 32u16)] {
            let key_text = render_text(&key_entry, w, h);
            assert!(
                key_text.contains("Step 1 of 2"),
                "{w}x{h} key entry missing 2-step badge:\n{key_text}"
            );
            assert!(
                key_text.contains("will be stored on this computer"),
                "{w}x{h} key entry missing storage destination:\n{key_text}"
            );
            assert!(
                key_text.contains("Checking your key with OpenRouter"),
                "{w}x{h} key entry missing the running check:\n{key_text}"
            );
            assert!(
                !key_text.contains("sk-validated-key"),
                "{w}x{h} key entry leaked raw key:\n{key_text}"
            );
            for (idx, line) in key_text.lines().enumerate() {
                assert!(
                    codewhale_tui_kit::ui_text::text_display_width(line) <= w as usize,
                    "{w}x{h} key entry line {idx} overflows: {line:?}"
                );
            }

            let model_text = render_text(&model_pick, w, h);
            assert!(
                model_text.contains("Pick a model"),
                "{w}x{h} model pick missing title:\n{model_text}"
            );
            assert!(
                model_text.contains("Step 2 of 2"),
                "{w}x{h} model pick missing 2-step badge:\n{model_text}"
            );
            assert!(
                model_text.contains("Enter use this model"),
                "{w}x{h} model pick missing its Enter action:\n{model_text}"
            );
            assert!(
                !model_text.contains("sk-validated-key"),
                "{w}x{h} model pick leaked raw key:\n{model_text}"
            );
            for (idx, line) in model_text.lines().enumerate() {
                assert!(
                    codewhale_tui_kit::ui_text::text_display_width(line) <= w as usize,
                    "{w}x{h} model pick line {idx} overflows: {line:?}"
                );
            }
        }
    }

    #[test]
    fn onboarding_typing_filters_instead_of_hijacking_single_letter_shortcuts() {
        let config = Config::default();
        let mut picker =
            ProviderPickerView::new_for_onboarding(ProviderKind::Deepseek, None, &config, None);
        for ch in "deepseek".chars() {
            let action = picker.handle_key(key(KeyCode::Char(ch)));
            assert!(matches!(action, ViewAction::None));
            assert_eq!(
                picker.stage,
                Stage::List,
                "typing '{ch}' in onboarding must filter, never hijack into another form"
            );
        }
        assert_eq!(picker.query, "deepseek");
        assert_eq!(picker.selected_provider(), ProviderKind::Deepseek);

        let rendered = render_text(&picker, 80, 24);
        assert!(
            rendered.contains("deepseek"),
            "onboarding search bar must show active query:\n{rendered}"
        );

        assert!(matches!(
            picker.handle_key(key(KeyCode::Esc)),
            ViewAction::None
        ));
        assert!(picker.query.is_empty());
        assert_eq!(picker.stage, Stage::List);

        picker.handle_key(key(KeyCode::Char('I')));
        assert_eq!(picker.stage, Stage::List);
        assert_eq!(picker.query, "I");
        let uppercase = picker.visible_indices();
        assert!(!uppercase.is_empty());
        picker.handle_key(key(KeyCode::Backspace));
        picker.handle_key(key(KeyCode::Char('i')));
        assert_eq!(picker.visible_indices(), uppercase);
    }

    #[test]
    fn suggested_providers_lead_and_collapsible_toggle_expands_catalog() {
        let _lock = crate::test_support::lock_test_env();
        let config = Config::default();
        let mut picker =
            ProviderPickerView::new_for_onboarding(ProviderKind::Deepseek, None, &config, None);
        let initial_visible = picker.visible_row_count();
        let hidden = picker.hidden_catalog_provider_count();
        assert!(hidden > 0, "non-suggested providers should start collapsed");
        assert!(initial_visible < picker.rows.len());

        let unconfigured_visible: Vec<&str> = picker
            .filtered_rows()
            .into_iter()
            .filter(|(_, row)| !row.is_configured)
            .map(|(_, row)| row.provider_id.as_str())
            .collect();
        assert!(
            unconfigured_visible
                .iter()
                .all(|id| suggested_provider_rank(id).is_some()),
            "collapsed catalog should show only connected + suggested providers: {unconfigured_visible:?}"
        );

        let collapsed_render = render_text(&picker, 80, 24);
        for words in ["Show all providers".to_string(), format!("{hidden} more")] {
            assert!(
                collapsed_render.contains(&words),
                "collapsed catalog must show its toggle:\n{collapsed_render}"
            );
        }

        picker.handle_key(key(KeyCode::End));
        assert!(picker.toggle_row_selected);
        picker.handle_key(key(KeyCode::Enter));
        assert!(!picker.toggle_row_selected);
        assert!(picker.show_all_providers);
        assert_eq!(picker.visible_row_count(), picker.rows.len());
    }

    #[test]
    fn humanized_capability_badges_render_scannable_prose_and_ascii() {
        let badges = ProviderCapabilityBadges {
            context_window: Some(128_000),
            context_window_source: Some("catalog".to_string()),
            max_output: Some(8_000),
            tools: SupportState::Supported,
            structured: SupportState::Unsupported,
            streaming: SupportState::Unsupported,
            cache: SupportState::Unknown,
            vision: SupportState::Supported,
        };
        let label = badges.label();
        assert_eq!(label, "128K ctx · 8K out · tools · vision");
        assert!(!label.contains("tools:y"));
        assert!(!label.contains("vision:n"));
    }

    #[test]
    fn configured_provider_can_reenter_key_entry_with_r() {
        let config = {
            let __cw_config_init_40_0 = Some(codewhale_runtime::config::ProvidersConfig {
                xiaomi_mimo: codewhale_runtime::config::ProviderConfig {
                    api_key: Some("mimo-key".to_string()),
                    ..Default::default()
                },
                ..Default::default()
            });
            let mut __cw_config_init_40_value: Config = Config::default();
            __cw_config_init_40_value.providers = __cw_config_init_40_0;
            __cw_config_init_40_value
        };
        let mut picker = ProviderPickerView::new(ProviderKind::Deepseek, &config);
        move_to_provider(&mut picker, ProviderKind::XiaomiMimo);

        let action = picker.handle_key(key(KeyCode::Char('R')));

        assert!(matches!(action, ViewAction::None));
        assert_eq!(picker.stage, Stage::KeyEntry);
        assert!(picker.api_key_input.is_empty());
    }

    #[test]
    fn configured_api_key_editors_acknowledge_saved_credentials_across_providers() {
        for (provider, config, secret) in [
            (
                ProviderKind::Zai,
                {
                    let __cw_config_init_41_0 = Some(codewhale_runtime::config::ProvidersConfig {
                        zai: codewhale_runtime::config::ProviderConfig {
                            api_key: Some("stored-zai-key".to_string()),
                            ..Default::default()
                        },
                        ..Default::default()
                    });
                    let mut __cw_config_init_41_value: Config = Config::default();
                    __cw_config_init_41_value.providers = __cw_config_init_41_0;
                    __cw_config_init_41_value
                },
                "stored-zai-key",
            ),
            (
                ProviderKind::Openrouter,
                {
                    let __cw_config_init_42_0 = Some(codewhale_runtime::config::ProvidersConfig {
                        openrouter: codewhale_runtime::config::ProviderConfig {
                            api_key: Some("stored-openrouter-key".to_string()),
                            ..Default::default()
                        },
                        ..Default::default()
                    });
                    let mut __cw_config_init_42_value: Config = Config::default();
                    __cw_config_init_42_value.providers = __cw_config_init_42_0;
                    __cw_config_init_42_value
                },
                "stored-openrouter-key",
            ),
        ] {
            let mut picker = ProviderPickerView::new(provider, &config);
            move_to_provider(&mut picker, provider);
            picker.handle_key(key(KeyCode::Char('R')));
            if picker.stage == Stage::KeySourceChoice {
                picker.handle_key(key(KeyCode::Enter));
            }

            let rendered = render_text(&picker, 100, 20);

            assert!(
                rendered.contains("A key is already set up"),
                "{provider:?}:\n{rendered}"
            );
            assert!(
                rendered.contains("Paste a new key to replace it"),
                "{rendered}"
            );
            assert!(rendered.contains("keep the current key"), "{rendered}");
            assert!(!rendered.contains("Paste your key here"), "{rendered}");
            assert!(!rendered.contains(secret), "{rendered}");
        }
    }

    #[test]
    fn ctrl_r_does_not_trigger_key_entry() {
        let config = Config::default();
        let mut picker = ProviderPickerView::new(ProviderKind::Deepseek, &config);

        let action = picker.handle_key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::CONTROL));

        assert!(matches!(action, ViewAction::None));
        assert_eq!(picker.stage, Stage::List);
    }

    #[test]
    fn the_hint_line_offers_to_change_a_saved_key() {
        let config =
            Config::default().with_legacy_root(Some("existing-deepseek-key".to_string()), None);
        let picker = ProviderPickerView::new(ProviderKind::Deepseek, &config);

        let rendered = render_text(&picker, 80, 14);

        assert!(rendered.contains("Enter"), "rendered: {rendered}");
        assert!(rendered.contains("Enter models"), "{rendered}");
        assert!(rendered.contains("Ctrl+U use"), "{rendered}");
        assert!(
            rendered.contains(
                crate::tui::shell_key_routing::display_chord("Alt+R change key").as_ref()
            ),
            "{rendered}"
        );
    }

    #[test]
    fn key_entry_enter_submits_after_typing() {
        let config = Config::default();
        let mut picker = ProviderPickerView::new(ProviderKind::Deepseek, &config);
        // Navigate to Novita and trigger key entry.
        move_to_provider(&mut picker, ProviderKind::Novita);
        picker.handle_key(key(KeyCode::Enter));
        assert_eq!(picker.stage, Stage::KeyEntry);
        for c in "novita-key".chars() {
            picker.handle_key(key(KeyCode::Char(c)));
        }
        let action = picker.handle_key(key(KeyCode::Enter));
        match action {
            ViewAction::Emit(ViewEvent::ProviderPickerApiKeySubmitted {
                identity,
                api_key,
                base_url,
            }) => {
                let provider = identity.provider;
                let provider_id = identity.persisted_id();
                assert_eq!(provider, ProviderKind::Novita);
                assert_eq!(provider_id, Some(provider.as_str()));
                assert_eq!(api_key, "novita-key");
                assert_eq!(base_url, None);
            }
            other => panic!("expected ProviderPickerApiKeySubmitted, got {other:?}"),
        }
    }

    #[test]
    fn openai_codex_key_entry_is_oauth_only() {
        let _environment = crate::test_support::lock_test_env();
        // This is a disclosure fixture, independent of the developer's home
        // path length or actual Codex credentials. No file is read here.
        let _path = crate::test_support::EnvVarGuard::set(
            "OPENAI_CODEX_AUTH_FILE",
            "/fixture/codex-auth.json",
        );
        let config = Config::default();
        let mut picker = ProviderPickerView::new_for_missing_auth(
            ProviderKind::Deepseek,
            &(config).test_identity_for_kind(ProviderKind::OpenaiCodex),
            &config,
            None,
        )
        .expect("OpenAI Codex has a picker row");
        assert_eq!(picker.stage, Stage::ChatgptAuthChoice);

        let rendered = render_text(&picker, 96, 20);
        assert!(rendered.contains("Sign in with ChatGPT"), "{rendered}");
        assert!(rendered.contains("subscription"), "{rendered}");
        assert!(rendered.contains("billing"), "{rendered}");
        assert!(!rendered.contains("Import Codex CLI"), "{rendered}");
        assert!(!rendered.contains("save & switch"));
        assert!(!rendered.contains("Paste your key here"));
        assert!(!rendered.contains("Credentials:"));

        assert!(!picker.handle_paste("codex-token"));
        assert!(picker.api_key_input.is_empty());
        assert!(matches!(
            picker.handle_key(key(KeyCode::Enter)),
            ViewAction::EmitAndClose(ViewEvent::ProviderPickerChatgptOAuthRequested)
        ));

        let mut picker = ProviderPickerView::new_for_missing_auth(
            ProviderKind::Deepseek,
            &(config).test_identity_for_kind(ProviderKind::OpenaiCodex),
            &config,
            None,
        )
        .expect("OpenAI Codex has a picker row");
        // The old numeric import choice cannot open external credential setup.
        picker.handle_key(key(KeyCode::Char('2')));
        assert_eq!(picker.stage, Stage::ChatgptAuthChoice);
        assert!(matches!(
            picker.handle_key(key(KeyCode::Enter)),
            ViewAction::EmitAndClose(ViewEvent::ProviderPickerChatgptOAuthRequested)
        ));
        // Exercise the legacy disclosure adapter explicitly as a diagnostic.
        picker.enter_external_consent_choice();
        assert_eq!(picker.stage, Stage::ExternalConsentChoice);
        let choices = render_text(&picker, 100, 20);
        assert!(choices.contains("Disabled (default)"), "{choices}");
        assert!(
            choices.contains("Use external CLI credentials (read-only)"),
            "{choices}"
        );
        assert!(choices.contains("Managed (unavailable)"), "{choices}");
        // #5772: the choice stage must not disclose the candidate path; only
        // the confirmation step may.
        assert!(!choices.contains("Exact resolved path:"), "{choices}");

        picker.handle_key(key(KeyCode::Char('2')));
        picker.handle_key(key(KeyCode::Enter));
        assert_eq!(picker.stage, Stage::ExternalConsentConfirm);
        let confirm = render_text(&picker, 120, 22);
        assert!(confirm.contains("Owning CLI: Codex CLI"), "{confirm}");
        assert!(confirm.contains("Exact resolved path:"), "{confirm}");
        assert!(confirm.contains("Route:"), "{confirm}");
        assert!(confirm.contains("local device only"), "{confirm}");
        assert!(confirm.contains("billing owner"), "{confirm}");
        assert!(confirm.contains("no refresh, identity-provider or discovery requests"));
        assert!(confirm.contains("normal requests to the selected provider"));
        assert!(
            confirm.contains("clears only Codewhale's consent record"),
            "{confirm}"
        );
        assert!(confirm.contains("external-revoke --provider openai-codex"));
        // Confirmation is escapable without any event being emitted.
        assert!(matches!(
            picker.handle_key(key(KeyCode::Esc)),
            ViewAction::None
        ));
        assert_eq!(picker.stage, Stage::ExternalConsentChoice);
        picker.handle_key(key(KeyCode::Char('2')));
        picker.handle_key(key(KeyCode::Enter));
        assert_eq!(picker.stage, Stage::ExternalConsentConfirm);
        assert!(matches!(
            picker.handle_key(key(KeyCode::Enter)),
            ViewAction::EmitAndClose(ViewEvent::ProviderPickerExternalConsentConfirmed {
                provider: ProviderKind::OpenaiCodex,
                consent_provider: codewhale_config::ProviderKind::OpenaiCodex,
                source: codewhale_config::ExternalCredentialSource::CodexCli,
                ..
            })
        ));
    }

    #[test]
    fn chatgpt_list_and_locked_key_entry_request_only_owned_sign_in() {
        let _env = crate::test_support::lock_test_env();
        let home = tempfile::tempdir().unwrap();
        let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", home.path());
        let _token = crate::test_support::EnvVarGuard::set("CODEX_ACCESS_TOKEN", "legacy-token");
        let config = Config::default();
        let mut picker = ProviderPickerView::new(ProviderKind::Deepseek, &config);
        move_to_provider(&mut picker, ProviderKind::OpenaiCodex);
        // An old consent projection or missing model catalog cannot bypass
        // the new grant or prevent the user from reaching browser sign-in.
        picker.rows[picker.selected_idx].credential_state = CredentialState::ExternalConsent;
        picker.rows[picker.selected_idx].route_ok = false;
        assert!(!picker.selected_has_key());
        picker.handle_key(key(KeyCode::Char('E')));
        assert_eq!(picker.stage, Stage::ChatgptAuthChoice);
        let rendered = render_text(&picker, 100, 24);
        assert_eq!(picker.choice_row_hitboxes.borrow().len(), 1);
        assert!(!rendered.contains("Import Codex"));
        assert!(!rendered.contains("external Codex reuse"));
        picker.handle_key(key(KeyCode::Char('2')));
        assert_eq!(picker.stage, Stage::ChatgptAuthChoice);
        assert!(matches!(
            picker.handle_key(key(KeyCode::Enter)),
            ViewAction::EmitAndClose(ViewEvent::ProviderPickerChatgptOAuthRequested)
        ));
        picker.handle_key(key(KeyCode::Esc));
        picker.handle_key(key(KeyCode::Enter));
        assert_eq!(picker.stage, Stage::ChatgptAuthChoice);
        picker.enter_key_entry();
        let rendered = render_text(&picker, 100, 24);
        assert!(rendered.contains("Sign in with ChatGPT"));
        assert!(!rendered.contains("CODEX_ACCESS_TOKEN"));
        assert!(!rendered.contains("codex login"));
        assert!(!rendered.contains("external-consent"));
        assert!(matches!(
            picker.handle_key(key(KeyCode::Enter)),
            ViewAction::EmitAndClose(ViewEvent::ProviderPickerChatgptOAuthRequested)
        ));
    }

    #[test]
    fn chatgpt_provider_models_require_own_roster_and_keep_provider_order() {
        let _env = crate::test_support::lock_test_env();
        let home = tempfile::tempdir().unwrap();
        let home_path = home.path().canonicalize().unwrap();
        let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", &home_path);
        let mut config = Config::default();
        let picker = ProviderPickerView::new(ProviderKind::Deepseek, &config);
        let row = picker
            .rows
            .iter()
            .find(|row| row.provider == ProviderKind::OpenaiCodex)
            .unwrap();
        assert!(provider_pane_models(&config, row, 8).is_empty());
        codewhale_runtime::oauth::install_test_chatgpt_registration(&mut config).unwrap();
        codewhale_runtime::codex_model_roster::install_test_chatgpt_roster(
            &config,
            &["z-first", "a-second"],
        )
        .unwrap();
        let picker = ProviderPickerView::new(ProviderKind::Deepseek, &config);
        let row = picker
            .rows
            .iter()
            .find(|row| row.provider == ProviderKind::OpenaiCodex)
            .unwrap();
        assert_eq!(
            provider_pane_models(&config, row, 8)
                .into_iter()
                .map(|(id, _, _)| id)
                .collect::<Vec<_>>(),
            ["z-first", "a-second"]
        );
        let picker = ProviderPickerView::new_for_model_pick_after_validation(
            ProviderKind::Deepseek,
            &(config).test_identity_for_kind(ProviderKind::OpenaiCodex),
            &config,
            None,
            String::new(),
            None,
        )
        .unwrap();
        assert_eq!(picker.model_options, ["z-first", "a-second"]);
    }

    #[test]
    fn external_consent_surface_uses_the_selected_locale() {
        let config = Config::default();
        let mut picker = ProviderPickerView::new_for_missing_auth(
            ProviderKind::Deepseek,
            &(config).test_identity_for_kind(ProviderKind::OpenaiCodex),
            &config,
            None,
        )
        .expect("OpenAI Codex has a picker row")
        .with_locale(codewhale_localization::Locale::ZhHans);

        picker.enter_external_consent_choice();
        let choices = render_text(&picker, 100, 20);
        let compact = choices
            .chars()
            .filter(|ch| !ch.is_whitespace())
            .collect::<String>();
        assert!(compact.contains("外部凭据访问"), "{choices}");
        assert!(compact.contains("禁用（默认）"), "{choices}");
        assert!(compact.contains("托管（不可用）"), "{choices}");
    }

    #[test]
    fn onboarding_vibe_search_shows_both_options_before_enter() {
        let mut picker = ProviderPickerView::new_for_onboarding(
            ProviderKind::Deepseek,
            None,
            &Config::default(),
            None,
        );
        for ch in "vibe".chars() {
            picker.handle_key(key(KeyCode::Char(ch)));
        }
        let rendered = render_text(&picker, 74, 22);
        assert!(rendered.contains("Mistral Vibe / add a key"), "{rendered}");
        assert!(rendered.contains("Enter choose"), "{rendered}");
        picker.handle_key(key(KeyCode::Enter));
        assert_eq!(picker.stage, Stage::SubscriptionAuthChoice);
    }

    #[test]
    fn mistral_account_uses_vibe_without_starting_xai_oauth_or_saving_a_key() {
        let _env = crate::test_support::lock_test_env();
        let _key = crate::test_support::EnvVarGuard::remove("MISTRAL_API_KEY");
        let mut picker = ProviderPickerView::new_for_setup(
            ProviderKind::Deepseek,
            Some("mistral".into()),
            &Config::default(),
            None,
        );
        let rendered = words(&picker, 96, 20);
        assert!(rendered.contains("Mistral API key"), "{rendered}");
        assert!(
            rendered.contains("Mistral Vibe · New session"),
            "{rendered}"
        );
        picker.handle_key(key(KeyCode::Enter));
        assert_eq!(picker.stage, Stage::KeyEntry);
        picker.handle_key(key(KeyCode::Esc));
        assert_eq!(picker.stage, Stage::SubscriptionAuthChoice);
        picker.handle_key(key(KeyCode::Char('2')));
        assert!(matches!(
            picker.handle_key(key(KeyCode::Enter)),
            ViewAction::EmitAndClose(ViewEvent::ExternalAgentSelected {
                agent_id,
                new_session: true,
                ..
            }) if agent_id == "mistral-vibe"
        ));
    }

    #[test]
    fn subscription_auth_choice_keeps_api_key_device_oauth_and_external_reuse_distinct() {
        let config = Config::default();
        let mut picker = ProviderPickerView::new_for_missing_auth(
            ProviderKind::Deepseek,
            &(config).test_identity_for_kind(ProviderKind::Xai),
            &config,
            None,
        )
        .expect("xAI has a picker row");
        assert_eq!(picker.stage, Stage::SubscriptionAuthChoice);

        let rendered = words(&picker, 96, 20);
        assert!(rendered.contains("xAI API key"));
        assert!(rendered.contains("Native device OAuth"));
        assert!(rendered.contains("Codewhale-owned storage"));
        picker.handle_key(key(KeyCode::Char('2')));
        assert!(matches!(
            picker.handle_key(key(KeyCode::Enter)),
            ViewAction::EmitAndClose(ViewEvent::ProviderPickerXaiOAuthRequested)
        ));

        let mut external = ProviderPickerView::new_for_missing_auth(
            ProviderKind::Deepseek,
            &(config).test_identity_for_kind(ProviderKind::Xai),
            &config,
            None,
        )
        .expect("xAI has a picker row");
        assert!(matches!(
            external.handle_key(key(KeyCode::Char('E'))),
            ViewAction::None
        ));
        assert_eq!(external.stage, Stage::ExternalConsentChoice);
        let rendered = render_text(&external, 100, 20);
        assert!(rendered.contains("Managed (unavailable)"), "{rendered}");
    }

    #[test]
    fn subscription_auth_choice_uses_the_selected_locale() {
        let config = Config::default();
        let picker = ProviderPickerView::new_for_missing_auth(
            ProviderKind::Deepseek,
            &(config).test_identity_for_kind(ProviderKind::Xai),
            &config,
            None,
        )
        .expect("xAI has a picker row")
        .with_locale(codewhale_localization::Locale::ZhHans);

        let rendered = render_text(&picker, 100, 24);
        let compact = rendered
            .chars()
            .filter(|ch| !ch.is_whitespace())
            .collect::<String>();
        for translated in [
            "xAI身份验证",
            "请选择一个明确的凭据来源",
            "xAIAPI密钥",
            "原生设备OAuth",
        ] {
            assert!(compact.contains(translated), "{translated}: {rendered}");
        }
        assert!(!rendered.contains("Choose one explicit credential source"));
        assert!(!rendered.contains("Native device OAuth"));
    }

    #[test]
    fn xai_auth_status_distinguishes_oauth_from_api_key_auth() {
        let oauth_config = codewhale_runtime::config::ProviderConfig {
            auth_mode: Some("oauth".to_string()),
            ..Default::default()
        };
        assert_eq!(
            xai_oauth_status(Some(&oauth_config), false),
            Some(ProviderAuthStatus::OAuthMissing)
        );
        assert_eq!(
            xai_oauth_status(Some(&oauth_config), true),
            Some(ProviderAuthStatus::OAuthReady)
        );
        assert_eq!(xai_oauth_status(None, true), None);
        assert_eq!(xai_oauth_status(None, false), None);

        let fallback_key = codewhale_runtime::config::ProviderConfig {
            auth_mode: Some("oauth".to_string()),
            api_key: Some("xai-api-key".to_string()),
            ..Default::default()
        };
        assert_eq!(
            xai_oauth_status(Some(&fallback_key), false),
            Some(ProviderAuthStatus::Configured)
        );
        for sentinel in [codewhale_config::API_KEYRING_SENTINEL, "  __KEYRING__  "] {
            let placeholder = codewhale_runtime::config::ProviderConfig {
                auth_mode: Some("oauth".to_string()),
                api_key: Some(sentinel.to_string()),
                ..Default::default()
            };
            assert_eq!(
                xai_oauth_status(Some(&placeholder), false),
                Some(ProviderAuthStatus::OAuthMissing)
            );
        }
    }

    #[test]
    fn inactive_external_consents_are_visible_without_io_and_never_enter_routing_inventory() {
        let _env = crate::test_support::lock_test_env();
        let temp = tempfile::tempdir().expect("external consent fixtures");
        let codex_path = temp.path().join("codex-auth.json");
        let grok_path = temp.path().join("grok-auth.json");
        let codex_raw = "codex-external-file-must-not-be-read";
        let grok_raw = "grok-external-file-must-not-be-read";
        std::fs::write(&codex_path, codex_raw).expect("write Codex trap");
        std::fs::write(&grok_path, grok_raw).expect("write Grok trap");
        let owned_home = temp.path().join("codewhale-owned");

        let _codewhale_home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", &owned_home);
        let _codex_path =
            crate::test_support::EnvVarGuard::set("OPENAI_CODEX_AUTH_FILE", &codex_path);
        let _grok_path = crate::test_support::EnvVarGuard::set("GROK_AUTH_PATH", &grok_path);
        let _codex_access = crate::test_support::EnvVarGuard::remove("OPENAI_CODEX_ACCESS_TOKEN");
        let _legacy_codex_access = crate::test_support::EnvVarGuard::remove("CODEX_ACCESS_TOKEN");
        let _xai_key = crate::test_support::EnvVarGuard::remove("XAI_API_KEY");
        let _cli_key = crate::test_support::EnvVarGuard::remove("CODEWHALE_CLI_API_KEY");
        let _cli_source = crate::test_support::EnvVarGuard::remove("DEEPSEEK_API_KEY_SOURCE");

        let config = {
            let __cw_config_init_44_0 = Some(ProviderKind::Deepseek.as_str().to_string());
            let __cw_config_init_44_1 = Some(codewhale_runtime::config::ProvidersConfig {
                openai_codex: codewhale_runtime::config::ProviderConfig {
                    auth_mode: Some("oauth".to_string()),
                    external_credentials: Some(
                        codewhale_config::ExternalCredentialConsentToml::read_only(
                            codewhale_config::ProviderKind::OpenaiCodex,
                            codewhale_config::ExternalCredentialSource::CodexCli,
                            codex_path.clone(),
                        ),
                    ),
                    ..Default::default()
                },
                xai: codewhale_runtime::config::ProviderConfig {
                    auth_mode: Some("oauth".to_string()),
                    external_credentials: Some(
                        codewhale_config::ExternalCredentialConsentToml::read_only(
                            codewhale_config::ProviderKind::Xai,
                            codewhale_config::ExternalCredentialSource::GrokCli,
                            grok_path.clone(),
                        ),
                    ),
                    ..Default::default()
                },
                ..Default::default()
            });
            let mut __cw_config_init_44_value: Config = Default::default();
            __cw_config_init_44_value.provider = __cw_config_init_44_0;
            __cw_config_init_44_value.providers = __cw_config_init_44_1;
            __cw_config_init_44_value
        };

        codewhale_runtime::external_credentials::reset_side_effect_trap();
        assert!(!has_api_key_for(
            &config,
            &(config).test_identity_for_kind(ProviderKind::OpenaiCodex)
        ));
        assert!(!has_api_key_for(
            &config,
            &(config).test_identity_for_kind(ProviderKind::Xai)
        ));

        let xai = config.test_identity_for_kind(ProviderKind::Xai);
        let shown =
            ProviderPickerView::new_showing(ProviderKind::Deepseek, &xai, &config, None).unwrap();
        assert_eq!(shown.stage, Stage::List);
        assert_eq!(shown.selected_provider(), ProviderKind::Xai);
        assert!(shown.row_visible(shown.selected_idx));
        let screen = render_text(&shown, 80, 24);
        assert!(
            screen.contains("Uses a sign-in from another app."),
            "{screen}"
        );
        assert!(screen.contains("Enter models"), "{screen}");

        let mut picker = ProviderPickerView::new(ProviderKind::Deepseek, &config);
        for provider in [ProviderKind::OpenaiCodex, ProviderKind::Xai] {
            let index = picker
                .rows
                .iter()
                .position(|row| row.provider == provider)
                .expect("consented provider row");
            let row = &picker.rows[index];
            assert_eq!(row.credential_state, CredentialState::ExternalConsent);
            assert_eq!(row.auth_status, ProviderAuthStatus::OAuthConsented);
            let structural = row
                .external_credential_status
                .as_ref()
                .expect("external status");
            assert_eq!(structural.access.as_str(), "read_only");
            assert_eq!(structural.route_state, "dormant");
            assert!(structural.revoke_command.contains(provider.as_str()));
            assert_eq!(
                row.readiness,
                ResolvedProviderReadiness::ExternalConsentPendingSelection
            );
            assert!(!row.readiness.can_attempt());
            picker.selected_idx = index;
            let visible = format!("{}\n{}", render_text(&picker, 140, 32), details(&picker));
            let (hint, said) = if provider == ProviderKind::OpenaiCodex {
                ("sign in", "needs")
            } else {
                ("another app's sign-in", "Uses a sign-in from another app.")
            };
            assert_eq!(
                row.list_row_hint(Locale::En, ProviderListView::Configured),
                hint
            );
            assert!(visible.contains(said), "{visible}");
            assert!(visible.contains("External: access=read_only"), "{visible}");
            // #5772: the row names the owning CLI but never the file path —
            // the exact path is disclosed only inside the explicit reuse
            // confirmation.
            assert!(visible.contains("Owner:"), "{visible}");
            assert!(!visible.contains("Owner/path:"), "{visible}");
            let pinned = codewhale_config::quote_os_path(match provider {
                ProviderKind::OpenaiCodex => &codex_path,
                _ => &grok_path,
            });
            assert!(
                !visible.contains(&pinned),
                "ordinary browsing must not disclose {pinned}: {visible}"
            );
            assert!(
                visible.contains("revoke: codewhale auth external-revoke"),
                "{visible}"
            );
            if provider == ProviderKind::OpenaiCodex {
                assert!(!picker.selected_has_key());
                assert!(matches!(
                    picker.handle_key(key(KeyCode::Enter)),
                    ViewAction::None
                ));
                assert_eq!(picker.stage, Stage::ChatgptAuthChoice);
                picker.stage = Stage::List;
            } else {
                assert!(
                    picker.selected_has_key(),
                    "selecting {provider:?} should activate the consented route before checking it"
                );
                assert!(
                    matches!(picker.handle_key(key(KeyCode::Enter)), ViewAction::EmitAndClose(ViewEvent::ProviderPickerOpenModels { identity: selected, .. }) if selected.provider == provider)
                );
            }
        }
        // #5772: revocation requires its own confirmation and clears only
        // Codewhale-owned consent state.
        assert!(matches!(
            picker.handle_key(key(KeyCode::Char('X'))),
            ViewAction::None
        ));
        assert_eq!(picker.stage, Stage::ExternalConsentRevokeConfirm);
        let revoke_render = render_text(&picker, 120, 16);
        assert!(
            revoke_render.contains("clears only Codewhale's consent record"),
            "{revoke_render}"
        );
        assert!(
            !revoke_render.contains(&codewhale_config::quote_os_path(&grok_path)),
            "revocation never inspects or names the external file: {revoke_render}"
        );
        assert!(matches!(
            picker.handle_key(key(KeyCode::Esc)),
            ViewAction::None
        ));
        // `x` was pressed from the list, so Esc returns to the list — "back"
        // means the step the user actually came from (#5772).
        assert_eq!(picker.stage, Stage::List);
        assert!(matches!(
            picker.handle_key(key(KeyCode::Char('X'))),
            ViewAction::None
        ));
        assert!(matches!(
            picker.handle_key(key(KeyCode::Enter)),
            ViewAction::EmitAndClose(ViewEvent::ProviderPickerExternalConsentRevoked {
                provider: ProviderKind::Xai
            })
        ));

        let inventory =
            codewhale_engine::model_inventory::ModelInventory::from_config(&config).unwrap();
        assert!(
            inventory.candidates.iter().all(|candidate| !matches!(
                candidate.provider,
                ProviderKind::OpenaiCodex | ProviderKind::Xai
            )),
            "dormant external-only routes must not reach auto-routing inventory"
        );
        assert_eq!(
            codewhale_engine::route_billing::for_route(
                &config,
                &(config).test_identity_for_kind(ProviderKind::Xai)
            ),
            codewhale_engine::route_billing::BillingPresentation::Metered
        );
        assert_eq!(
            codewhale_runtime::external_credentials::side_effect_trap_counts(),
            (0, 0),
            "picker, readiness, billing, and model inventory must not inspect inactive external files"
        );
        assert_eq!(
            std::fs::read_to_string(&codex_path).expect("Codex trap unchanged"),
            codex_raw
        );
        assert_eq!(
            std::fs::read_to_string(&grok_path).expect("Grok trap unchanged"),
            grok_raw
        );
        assert!(!owned_home.join("credentials/xai-auth.json").exists());
    }

    /// Modal body text with layout removed: ratatui word-wraps a long path
    /// across rows and pads each row to the modal edge, so a `contains` check
    /// against a full path is a check on the terminal width, not on what was
    /// disclosed. Strip whitespace and box-drawing glyphs so the assertion is
    /// about the content.
    fn unwrapped_modal_text(rendered: &str) -> String {
        rendered
            .chars()
            .filter(|ch| !ch.is_whitespace() && !('\u{2500}'..='\u{257f}').contains(ch))
            .collect()
    }

    /// #5772: with reuse off, ordinary browsing and plain Enter perform zero
    /// external I/O and never mint, persist, or reveal an external credential
    /// grant. The legacy adapter is exercised directly for diagnostics;
    /// ordinary ChatGPT setup offers the official browser sign-in only.
    #[test]
    fn unconsented_external_row_performs_no_io_and_grants_only_after_confirmation() {
        // Constructing and rendering the full provider picker is intentionally
        // broad: the regression has to prove that ordinary catalog browsing,
        // key entry, and both consent modals all preserve the same no-I/O
        // boundary. That state is larger than libtest's default thread stack,
        // while the product TUI runs on a deliberately larger stack. Mirror
        // the product/test precedent instead of requiring RUST_MIN_STACK in CI.
        std::thread::Builder::new()
            .name("provider-consent-no-io".to_string())
            .stack_size(16 * 1024 * 1024)
            .spawn(unconsented_external_row_performs_no_io_on_sized_stack)
            .expect("spawn provider-consent regression thread")
            .join()
            .expect("provider-consent regression thread");
    }

    fn unconsented_external_row_performs_no_io_on_sized_stack() {
        let _env = crate::test_support::lock_test_env();
        let temp = tempfile::tempdir().expect("external reuse fixtures");
        let codex_path = temp
            .path()
            .canonicalize()
            .expect("canonical temp root")
            .join("auth.json");
        // A fresh-looking token file exists on disk; nothing may look at it.
        let codex_raw = "{\"tokens\":{\"access_token\":\"header.eyJleHAiOjk5OTk5OTk5OTl9.sig\"}}";
        std::fs::write(&codex_path, codex_raw).expect("write Codex trap");

        let _codex_home =
            crate::test_support::EnvVarGuard::set("OPENAI_CODEX_AUTH_FILE", &codex_path);
        let _codex_access = crate::test_support::EnvVarGuard::remove("OPENAI_CODEX_ACCESS_TOKEN");
        let _legacy_access = crate::test_support::EnvVarGuard::remove("CODEX_ACCESS_TOKEN");
        let _cli_key = crate::test_support::EnvVarGuard::remove("CODEWHALE_CLI_API_KEY");

        let config = {
            let __cw_config_init_45_0 = Some(ProviderKind::Deepseek.as_str().to_string());
            let mut __cw_config_init_45_value: Config = Default::default();
            __cw_config_init_45_value.provider = __cw_config_init_45_0;
            __cw_config_init_45_value
        };

        codewhale_runtime::external_credentials::reset_side_effect_trap();
        let mut picker = ProviderPickerView::new(ProviderKind::Deepseek, &config);
        move_to_provider(&mut picker, ProviderKind::OpenaiCodex);
        let quoted = codewhale_config::quote_os_path(&codex_path);
        let quoted_unwrapped = unwrapped_modal_text(&quoted);

        // Ordinary browsing reveals neither the path nor the file's existence.
        let visible = render_text(&picker, 140, 32);
        assert!(
            !unwrapped_modal_text(&visible).contains(&quoted_unwrapped),
            "ordinary browsing must not disclose {quoted}: {visible}"
        );

        // Plain Enter begins ordinary setup; it must not read the external
        // file, mint a grant, or emit the consent-confirmed event. #5778 puts
        // openai-codex behind the ChatGPT auth choice first; entering that
        // stage stays inside the no-I/O boundary.
        assert!(matches!(
            picker.handle_key(key(KeyCode::Enter)),
            ViewAction::None
        ));
        assert_eq!(picker.stage, Stage::ChatgptAuthChoice);
        assert_eq!(
            codewhale_runtime::external_credentials::complete_side_effect_trap_counts(),
            (0, 0, 0, 0, 0),
            "ordinary selection must not touch external credential state"
        );

        // Enter the legacy adapter directly; its choice stage still hides
        // the path and performs no I/O.
        picker.enter_external_consent_choice();
        assert_eq!(picker.stage, Stage::ExternalConsentChoice);
        let choices = render_text(&picker, 100, 20);
        assert!(
            choices.contains("Use external CLI credentials (read-only)"),
            "{choices}"
        );
        assert!(
            !unwrapped_modal_text(&choices).contains(&quoted_unwrapped),
            "the choice stage must not disclose {quoted}: {choices}"
        );

        // …the confirmation stage discloses the exact candidate path…
        picker.handle_key(key(KeyCode::Char('2')));
        picker.handle_key(key(KeyCode::Enter));
        assert_eq!(picker.stage, Stage::ExternalConsentConfirm);
        let confirm = render_text(&picker, 120, 30);
        assert!(
            unwrapped_modal_text(&confirm).contains(&quoted_unwrapped),
            "confirmation must name the exact path: {confirm}"
        );
        // …and even rendering the confirmation performed no external I/O.
        assert_eq!(
            codewhale_runtime::external_credentials::complete_side_effect_trap_counts(),
            (0, 0, 0, 0, 0),
            "disclosure must not validate or read before affirmative confirmation"
        );

        // Only the affirmative Enter on the confirmation emits the grant event.
        assert!(matches!(
            picker.handle_key(key(KeyCode::Enter)),
            ViewAction::EmitAndClose(ViewEvent::ProviderPickerExternalConsentConfirmed {
                provider: ProviderKind::OpenaiCodex,
                ..
            })
        ));
        assert_eq!(
            std::fs::read_to_string(&codex_path).expect("Codex trap unchanged"),
            codex_raw
        );
    }

    /// #5772: revoking external access requires its own confirmation; a bare
    /// `x` chord only opens the disclosure.
    #[test]
    fn revoke_requires_confirmation() {
        let _env = crate::test_support::lock_test_env();
        let temp = tempfile::tempdir().expect("revoke fixtures");
        let codex_path = temp
            .path()
            .canonicalize()
            .expect("canonical temp root")
            .join("auth.json");
        std::fs::write(&codex_path, "codex-external-file-must-not-be-read").expect("trap");
        let _codex_home =
            crate::test_support::EnvVarGuard::set("OPENAI_CODEX_AUTH_FILE", &codex_path);
        let _codex_access = crate::test_support::EnvVarGuard::remove("OPENAI_CODEX_ACCESS_TOKEN");
        let _legacy_access = crate::test_support::EnvVarGuard::remove("CODEX_ACCESS_TOKEN");
        let _cli_key = crate::test_support::EnvVarGuard::remove("CODEWHALE_CLI_API_KEY");

        let config = {
            let __cw_config_init_46_0 = Some(ProviderKind::Deepseek.as_str().to_string());
            let __cw_config_init_46_1 = Some(codewhale_runtime::config::ProvidersConfig {
                openai_codex: codewhale_runtime::config::ProviderConfig {
                    auth_mode: Some("oauth".to_string()),
                    external_credentials: Some(
                        codewhale_config::ExternalCredentialConsentToml::read_only(
                            codewhale_config::ProviderKind::OpenaiCodex,
                            codewhale_config::ExternalCredentialSource::CodexCli,
                            codex_path.clone(),
                        ),
                    ),
                    ..Default::default()
                },
                ..Default::default()
            });
            let mut __cw_config_init_46_value: Config = Default::default();
            __cw_config_init_46_value.provider = __cw_config_init_46_0;
            __cw_config_init_46_value.providers = __cw_config_init_46_1;
            __cw_config_init_46_value
        };

        codewhale_runtime::external_credentials::reset_side_effect_trap();
        let mut picker = ProviderPickerView::new(ProviderKind::Deepseek, &config);
        move_to_provider(&mut picker, ProviderKind::OpenaiCodex);

        assert!(matches!(
            picker.handle_key(key(KeyCode::Char('X'))),
            ViewAction::None
        ));
        assert_eq!(picker.stage, Stage::ExternalConsentRevokeConfirm);
        assert_eq!(
            codewhale_runtime::external_credentials::complete_side_effect_trap_counts(),
            (0, 0, 0, 0, 0),
            "revocation disclosure must not inspect the external file"
        );
        assert!(matches!(
            picker.handle_key(key(KeyCode::Enter)),
            ViewAction::EmitAndClose(ViewEvent::ProviderPickerExternalConsentRevoked {
                provider: ProviderKind::OpenaiCodex
            })
        ));
    }

    #[test]
    fn kimi_cli_token_is_never_auto_enabled_without_explicit_legacy_auth_mode() {
        let _env = crate::test_support::lock_test_env();
        let temp = tempfile::tempdir().expect("Kimi import fixture root");
        let kimi_home = temp.path().join("kimi-code");
        std::fs::create_dir_all(kimi_home.join("credentials"))
            .expect("Kimi import credential directory");
        let expires_at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock after epoch")
            .as_secs_f64()
            + 3600.0;
        std::fs::write(
            kimi_home.join("credentials/kimi-code.json"),
            serde_json::json!({
                "access_token": "unexpired-user-owned-token",
                "refresh_token": "must-not-be-used",
                "expires_at": expires_at,
            })
            .to_string(),
        )
        .expect("write Kimi import fixture");
        let _kimi_home = crate::test_support::EnvVarGuard::set(
            "KIMI_CODE_HOME",
            kimi_home.to_str().expect("utf8 path"),
        );
        let _moonshot_key = crate::test_support::EnvVarGuard::remove("MOONSHOT_API_KEY");
        let _kimi_key = crate::test_support::EnvVarGuard::remove("KIMI_API_KEY");

        let mut picker = ProviderPickerView::new(ProviderKind::Deepseek, &Config::default());
        move_to_provider(&mut picker, ProviderKind::Moonshot);
        let row = &picker.rows[picker.selected_idx];
        assert_eq!(row.auth_status, ProviderAuthStatus::Missing);
        assert_eq!(row.credential_state, CredentialState::MissingKey);

        assert!(matches!(
            picker.handle_key(key(KeyCode::Enter)),
            ViewAction::None
        ));
        assert_eq!(
            picker.stage,
            Stage::KeyEntry,
            "a stray Kimi CLI credential must lead to API-key setup, not import activation"
        );
    }

    #[test]
    fn explicit_legacy_kimi_import_is_unavailable_and_routes_to_api_key_setup() {
        let _env = crate::test_support::lock_test_env();
        let temp = tempfile::tempdir().expect("Kimi import fixture root");
        let kimi_home = temp.path().join("kimi-code");
        std::fs::create_dir_all(kimi_home.join("credentials"))
            .expect("Kimi import credential directory");
        let expires_at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock after epoch")
            .as_secs_f64()
            + 3600.0;
        std::fs::write(
            kimi_home.join("credentials/kimi-code.json"),
            serde_json::json!({
                "access_token": "unexpired-user-owned-token",
                "refresh_token": "must-not-be-used",
                "expires_at": expires_at,
            })
            .to_string(),
        )
        .expect("write Kimi import fixture");
        let _kimi_home = crate::test_support::EnvVarGuard::set(
            "KIMI_CODE_HOME",
            kimi_home.to_str().expect("utf8 path"),
        );
        let config = {
            let __cw_config_init_47_0 = Some(codewhale_runtime::config::ProvidersConfig {
                moonshot: codewhale_runtime::config::ProviderConfig {
                    auth_mode: Some("kimi_oauth".to_string()),
                    ..Default::default()
                },
                ..Default::default()
            });
            let mut __cw_config_init_47_value: Config = Default::default();
            __cw_config_init_47_value.providers = __cw_config_init_47_0;
            __cw_config_init_47_value
        };

        let mut picker = ProviderPickerView::new(ProviderKind::Deepseek, &config);
        move_to_provider(&mut picker, ProviderKind::Moonshot);
        let row = &picker.rows[picker.selected_idx];
        assert_eq!(
            row.auth_status,
            ProviderAuthStatus::ImportedTokenUnavailable
        );
        assert_eq!(row.credential_state, CredentialState::MissingKey);
        assert_eq!(
            row.base_url,
            codewhale_config::descriptors::defaults::DEFAULT_KIMI_CODE_BASE_URL
        );
        assert_eq!(
            row.default_route.logical_model,
            codewhale_config::descriptors::defaults::DEFAULT_KIMI_CODE_MODEL
        );
        // Slice D: the Kimi key guidance travels on messages, not on a
        // provider-level meter.
        assert!(
            row.messages
                .iter()
                .any(|message| message.contains("Kimi API key")),
            "missing Kimi key guidance: {:?}",
            row.messages
        );
        assert_eq!(row.readiness, ResolvedProviderReadiness::MissingKey);
        assert!(matches!(
            picker.handle_key(key(KeyCode::Enter)),
            ViewAction::None
        ));
        assert_eq!(picker.stage, Stage::KeyEntry);
    }

    #[test]
    fn key_entry_esc_returns_to_list_without_emitting() {
        let config = Config::default();
        let mut picker = ProviderPickerView::new(ProviderKind::Deepseek, &config);
        move_to_provider(&mut picker, ProviderKind::Novita);
        picker.handle_key(key(KeyCode::Enter));
        assert_eq!(picker.stage, Stage::KeyEntry);
        picker.handle_key(key(KeyCode::Char('a')));
        let action = picker.handle_key(key(KeyCode::Esc));
        assert!(matches!(action, ViewAction::None));
        assert_eq!(picker.stage, Stage::List);
        assert!(picker.api_key_input.is_empty());
    }

    #[test]
    fn list_esc_emits_dismiss_memory() {
        let config = Config::default();
        let mut picker = ProviderPickerView::new(ProviderKind::Deepseek, &config);
        let action = picker.handle_key(key(KeyCode::Esc));
        assert!(matches!(
            action,
            ViewAction::EmitAndClose(ViewEvent::ProviderPickerDismissed { .. })
        ));
    }

    #[test]
    fn key_entry_strips_whitespace_chars() {
        let config = Config::default();
        let mut picker = ProviderPickerView::new(ProviderKind::Deepseek, &config);
        move_to_provider(&mut picker, ProviderKind::Novita);
        picker.handle_key(key(KeyCode::Enter));
        assert_eq!(picker.stage, Stage::KeyEntry);
        for c in "abc def".chars() {
            picker.handle_key(key(KeyCode::Char(c)));
        }
        assert_eq!(picker.api_key_input, "abcdef");
    }

    #[test]
    fn small_list_render_keeps_selected_provider_visible_after_down_navigation() {
        let config = Config::default();
        let mut picker = ProviderPickerView::new(ProviderKind::Deepseek, &config);
        move_to_provider(&mut picker, ProviderKind::Ollama);

        let rendered = render_text(&picker, 80, 12);

        assert!(
            rendered
                .lines()
                .any(|line| line.contains('▌') && line.contains("Ollama")),
            "{rendered}"
        );
    }

    #[test]
    fn small_list_render_keeps_initial_active_provider_visible() {
        let config = {
            let __cw_config_init_48_0 = Some("ollama".into());
            let mut __cw_config_init_48_value: Config = Config::default();
            __cw_config_init_48_value.provider = __cw_config_init_48_0;
            __cw_config_init_48_value
        };
        let picker = ProviderPickerView::new(ProviderKind::Ollama, &config);

        let rendered = render_text(&picker, 80, 12);

        assert!(
            rendered
                .lines()
                .any(|line| line.contains('▌') && line.contains("Ollama")),
            "{rendered}"
        );
    }

    #[test]
    fn list_state_and_details_use_the_selected_locale() {
        let config = Config::default();
        let mut picker =
            ProviderPickerView::new(ProviderKind::Deepseek, &config).with_locale(Locale::ZhHans);
        picker.toggle_view();

        let compact = |text: String| text.split_whitespace().collect::<String>();
        let rendered = compact(render_text(&picker, 140, 26));
        let state = compact(picker.tr(MessageId::ProviderRowAddKey).into_owned());
        assert!(rendered.contains(&state), "{rendered}");
        let content = compact(details(&picker));
        assert!(content.contains("直连"), "{content}");
    }

    #[test]
    fn the_full_catalog_says_what_the_highlighted_provider_needs() {
        let _lock = crate::test_support::lock_test_env();
        let _key = crate::test_support::EnvVarGuard::remove("DEEPSEEK_API_KEY");
        let config = Config::default();
        let mut picker = ProviderPickerView::new(ProviderKind::Deepseek, &config);
        // "All providers" means the full catalog (#3830), not just configured.
        picker.toggle_view();

        let rendered = render_text(&picker, 80, 23);

        assert!(rendered.contains("DeepSeek needs a key."), "{rendered}");
        assert!(rendered.contains("Connect a provider"), "{rendered}");
        assert!(details(&picker).contains("Default model:"));
    }

    /// The four terminal sizes the v0.8.66 modal blocker (#3732) requires every
    /// overlay to remain readable and fully operable at.
    const BLOCKER_SIZES: [(u16, u16); 4] = [(80, 24), (100, 30), (120, 32), (160, 40)];

    #[test]
    fn provider_picker_is_usable_and_opaque_at_blocker_sizes() {
        use crate::tui::views::ViewStack;
        // Provider display names contain capital X/Q (Xiaomi MiMo, Qianfan), so
        // use a glyph that can never appear in the modal content as the
        // bleed-through sentinel.
        const SENTINEL: &str = "\u{2592}"; // ▒
        let config = Config::default();
        // Make the first provider in the sorted list active so its highlighted
        // row sits at the top of the list, never on the vertical center cell
        // that must read as the opaque modal ink.
        let active = ProviderPickerView::new(ProviderKind::Deepseek, &config).rows[0].provider;

        for (w, h) in BLOCKER_SIZES {
            let area = Rect::new(0, 0, w, h);
            let mut buf = Buffer::empty(area);
            for y in 0..h {
                for x in 0..w {
                    buf[(x, y)].set_symbol(SENTINEL);
                }
            }
            // Render through the ViewStack so the shared opaque backdrop is
            // painted exactly as it is in production.
            let mut stack = ViewStack::new();
            stack.push(ProviderPickerView::new(active, &config));
            stack.render(area, &mut buf);

            let rows: Vec<String> = (0..h)
                .map(|y| {
                    (0..w)
                        .map(|x| buf[(x, y)].symbol().to_string())
                        .collect::<String>()
                })
                .collect();
            let text = rows.join("\n");

            // Footer keeps every action (it wraps instead of clipping).
            for label in ["Enter", "models", "? more keys", "Esc back"] {
                assert!(text.contains(label), "{w}x{h}: missing '{label}' hint");
            }
            let window = stack.top_occupied_region(area).expect("open window");
            assert!(
                window
                    .positions()
                    .all(|position| buf[position].symbol() != SENTINEL),
                "{w}x{h}: background bleed-through into modal surface"
            );
            // No row exceeds the frame width (no horizontal overflow).
            for (y, row) in rows.iter().enumerate() {
                assert!(
                    unicode_width::UnicodeWidthStr::width(row.trim_end()) <= w as usize,
                    "{w}x{h}: row {y} overflows width: {row:?}"
                );
            }
        }
    }

    #[test]
    fn the_selected_provider_has_a_marker_and_a_continuous_band() {
        let config = Config::default();
        let picker = ProviderPickerView::new(ProviderKind::Deepseek, &config);
        let area = Rect::new(0, 0, 80, 20);
        let mut buf = Buffer::empty(area);

        picker.render(area, &mut buf);

        let selected = picker
            .list_row_hitboxes
            .borrow()
            .iter()
            .find_map(|(rect, idx)| (*idx == picker.selected_idx).then_some(*rect))
            .expect("selected row");
        assert_eq!(buf[(selected.x, selected.y)].symbol(), "▌");
        let ground = buf[(selected.x - 1, selected.y)].bg;
        let band = (selected.x..selected.right())
            .filter(|x| buf[(*x, selected.y)].bg != ground)
            .count();
        assert!(band >= 32, "{band} highlighted cells");
    }

    #[test]
    fn escape_clears_a_search_before_it_leaves() {
        let config = Config::default();
        let mut picker = ProviderPickerView::new(ProviderKind::Deepseek, &config);
        picker.query = "deep".to_string();
        let area = Rect::new(0, 0, 100, 24);
        let mut buf = Buffer::empty(area);

        picker.render(area, &mut buf);

        let text = area
            .positions()
            .map(|position| buf[position].symbol())
            .collect::<String>();
        assert_eq!(
            text.matches(" Esc ").count(),
            1,
            "search footer must not duplicate the Esc key: {text}"
        );
        assert!(text.contains("Esc clear search"), "{text}");
        assert!(matches!(
            picker.handle_key(key(KeyCode::Esc)),
            ViewAction::None
        ));
        assert!(picker.query.is_empty());
        assert!(render_text(&picker, 100, 24).contains("Esc back"));
    }

    #[test]
    fn esc_reports_browsing_context_and_reopen_restores_it() {
        let config = Config::default();
        let mut picker = ProviderPickerView::new(ProviderKind::Deepseek, &config);
        // Browse full catalog and move highlight.
        picker.handle_key(key(KeyCode::Char('A')));
        picker.handle_key(key(KeyCode::Down));
        let remembered_id = picker.rows[picker.selected_idx].provider_id.clone();
        let action = picker.handle_key(key(KeyCode::Esc));
        let ViewAction::EmitAndClose(ViewEvent::ProviderPickerDismissed {
            catalog_view,
            selected_provider_id,
        }) = action
        else {
            panic!("expected ProviderPickerDismissed");
        };
        assert!(catalog_view);
        assert_eq!(
            selected_provider_id.as_deref(),
            Some(remembered_id.as_str())
        );

        let memory = crate::tui::app::ProviderPickerMemory {
            catalog_view,
            selected_provider_id,
        };
        let reopened = ProviderPickerView::new_with_runtime_status_and_memory(
            ProviderKind::Deepseek,
            &config,
            None,
            Some(&memory),
        );
        assert_eq!(reopened.view, ProviderListView::Catalog);
        assert_eq!(
            reopened.rows[reopened.selected_idx].provider_id,
            remembered_id
        );
    }

    #[test]
    fn provider_search_aliases_multi_token_and_empty_neutrality() {
        let config = Config::default();
        let picker = ProviderPickerView::new(ProviderKind::Deepseek, &config);
        let view = ProviderListView::Catalog;

        for row in &picker.rows {
            assert_eq!(row.query_match_rank("", Locale::En, view), Some(0));
        }

        let cases: &[(&str, ProviderKind)] = &[
            ("claude", ProviderKind::Anthropic),
            ("gpt", ProviderKind::Openai),
            ("chatgpt", ProviderKind::OpenaiCodex),
            ("codex", ProviderKind::OpenaiCodex),
            ("gemini", ProviderKind::Google),
            ("grok", ProviderKind::Xai),
            ("kimi", ProviderKind::Moonshot),
            ("vibe", ProviderKind::Mistral),
            ("mistral vibe", ProviderKind::Mistral),
            ("glm", ProviderKind::Zai),
            ("zai", ProviderKind::Zai),
            ("qwen", ProviderKind::ModelstudioTokenPlan),
            ("dashscope", ProviderKind::ModelstudioTokenPlan),
        ];
        for &(query, expected_provider) in cases {
            let matched = picker
                .rows
                .iter()
                .find(|row| row.provider == expected_provider)
                .expect("expected provider row");
            assert!(
                matched.matches_query(query, Locale::En, view),
                "query `{query}` must match {expected_provider:?}"
            );
        }

        let modelstudio = picker
            .rows
            .iter()
            .find(|row| row.provider == ProviderKind::ModelstudioTokenPlan)
            .expect("modelstudio row");
        assert!(modelstudio.matches_query("qwen studio", Locale::En, view));
        assert!(!modelstudio.matches_query("qwen nonexistent", Locale::En, view));

        let anthropic = picker
            .rows
            .iter()
            .find(|row| row.provider == ProviderKind::Anthropic)
            .expect("anthropic row");
        assert!(anthropic.matches_query("claude anthropic", Locale::En, view));
        assert!(!anthropic.matches_query("claude grok", Locale::En, view));
    }

    #[test]
    fn provider_search_header_shows_live_match_count() {
        let config = Config::default();
        let mut picker = ProviderPickerView::new(ProviderKind::Deepseek, &config);
        picker.update_query("grok".to_string());
        let matched = picker.filtered_rows().len();
        assert!(matched >= 1);

        let area = Rect::new(0, 0, 100, 24);
        let mut buf = Buffer::empty(area);
        picker.render(area, &mut buf);
        let text = area
            .positions()
            .map(|position| buf[position].symbol())
            .collect::<String>();
        let expected_count = if picker.list_screen.shelf.borrow().is_some() {
            format!("Available providers {matched}")
        } else {
            format!("{matched} found")
        };
        assert!(
            text.contains(&expected_count),
            "expected `{expected_count}` in rendered search header: {text}"
        );
    }

    #[test]
    fn list_paste_strips_trailing_newlines_and_control_chars() {
        let config = Config::default();
        let mut picker = ProviderPickerView::new(ProviderKind::Deepseek, &config);
        picker.search_mode = true;
        assert!(picker.handle_paste("anthropic\x07\r\n"));
        assert_eq!(picker.query, "anthropic ");
        picker.update_query(String::new());
        picker.search_mode = true;
        assert!(picker.handle_paste("anthropic\r\n"));
        assert_eq!(picker.query, "anthropic");
    }

    fn everyday_picker_with_saved_key() -> ProviderPickerView {
        let config =
            Config::default().with_legacy_root(Some("existing-deepseek-key".to_string()), None);
        ProviderPickerView::new(ProviderKind::Deepseek, &config)
    }

    #[test]
    fn letter_shortcuts_work_with_shift_in_every_view() {
        for view in [ProviderListView::Configured, ProviderListView::Catalog] {
            for modifiers in [KeyModifiers::NONE, KeyModifiers::SHIFT] {
                let mut picker = everyday_picker_with_saved_key();
                if view == ProviderListView::Catalog {
                    picker.toggle_view();
                }
                let code = 'M';
                let action = picker.handle_key(KeyEvent::new(KeyCode::Char(code), modifiers));
                assert!(
                    !matches!(action, ViewAction::None) || picker.stage == Stage::ModelPick,
                    "M must open the models in {view:?}: {action:?}"
                );
                assert!(picker.query.is_empty(), "{}", picker.query);

                let mut picker = everyday_picker_with_saved_key();
                if view == ProviderListView::Catalog {
                    picker.toggle_view();
                }
                let code = 'R';
                picker.handle_key(KeyEvent::new(KeyCode::Char(code), modifiers));
                assert_eq!(picker.stage, Stage::KeyEntry, "R in {view:?}");
            }
        }
    }

    #[test]
    fn alt_shift_letters_match_alt_letters_while_filtering_and_in_the_key_list() {
        for open_keys in [false, true] {
            for (code, modifiers) in [
                ('r', KeyModifiers::ALT),
                ('R', KeyModifiers::ALT),
                ('R', KeyModifiers::ALT | KeyModifiers::SHIFT),
            ] {
                let mut picker = everyday_picker_with_saved_key();
                picker.handle_key(key(KeyCode::Char('/')));
                for letter in "deep".chars() {
                    picker.handle_key(key(KeyCode::Char(letter)));
                }
                if open_keys {
                    picker.handle_key(key(KeyCode::Char('?')));
                }
                picker.handle_key(KeyEvent::new(KeyCode::Char(code), modifiers));
                assert_eq!(
                    picker.stage,
                    Stage::KeyEntry,
                    "{code} {modifiers:?} open_keys={open_keys}"
                );
                assert_eq!(picker.query, "deep");
            }
        }
    }

    #[test]
    fn every_listed_provider_key_does_what_pressing_it_in_the_list_does() {
        let _lock = crate::test_support::lock_test_env();
        let state = |picker: &ProviderPickerView, action: ViewAction| {
            format!(
                "{action:?} {:?} {:?} {:?} {} {}",
                picker.stage,
                picker.view,
                picker.selected_idx,
                picker.search_mode,
                picker.show_all_providers
            )
        };
        let fresh = |view| {
            let mut picker = everyday_picker_with_saved_key();
            if view == ProviderListView::Catalog {
                picker.toggle_view();
            }
            picker
        };
        for view in [ProviderListView::Configured, ProviderListView::Catalog] {
            let count = fresh(view).list_key_rows().len();
            assert!(count >= 9, "{count}");
            for index in 0..count {
                let mut direct = fresh(view);
                let pressed = direct.list_key_rows()[index].key;
                let action = direct.handle_key(pressed);
                let expected = state(&direct, action);
                let untouched = fresh(view);
                assert_ne!(
                    expected,
                    state(&untouched, ViewAction::None),
                    "{pressed:?} is listed in {view:?} and does nothing"
                );
                let mut listed = fresh(view);
                listed.handle_key(key(KeyCode::Char('?')));
                for _ in 0..index {
                    listed.handle_key(key(KeyCode::Down));
                }
                let action = listed.handle_key(key(KeyCode::Enter));
                assert_eq!(state(&listed, action), expected, "{pressed:?} in {view:?}");
            }
        }
    }

    #[test]
    fn listed_provider_keys_work_while_search_text_is_present() {
        let _lock = crate::test_support::lock_test_env();
        let state = |picker: &ProviderPickerView, action: ViewAction| {
            format!(
                "{action:?} {:?} {:?} {:?} {}",
                picker.stage, picker.view, picker.selected_idx, picker.show_all_providers
            )
        };
        let fresh = |view, searching: bool| {
            let mut picker = everyday_picker_with_saved_key();
            if view == ProviderListView::Catalog {
                picker.toggle_view();
            }
            if searching {
                picker.handle_key(key(KeyCode::Char('/')));
                for ch in "deep".chars() {
                    picker.handle_key(key(KeyCode::Char(ch)));
                }
            }
            picker
        };
        for view in [ProviderListView::Configured, ProviderListView::Catalog] {
            let keys: Vec<_> = fresh(view, false)
                .list_key_rows()
                .into_iter()
                .map(|row| row.key)
                .collect();
            assert!(keys.len() >= 9, "{keys:?}");
            assert!(keys.iter().any(|key| key.code == KeyCode::Char('/')));
            let filtered: Vec<_> = fresh(view, true)
                .list_key_rows()
                .into_iter()
                .map(|row| row.key)
                .collect();
            assert_eq!(
                filtered,
                keys.into_iter()
                    .filter(|key| !matches!(key.code, KeyCode::Char('/') | KeyCode::Tab))
                    .collect::<Vec<_>>(),
                "{view:?}"
            );
            for pressed in filtered {
                let mut direct = fresh(view, false);
                let action = direct.handle_key(pressed);
                let expected = state(&direct, action);
                let mut searching = fresh(view, true);
                assert_eq!(searching.query, "deep");
                let action = searching.handle_key(pressed);
                assert_eq!(
                    state(&searching, action),
                    expected,
                    "{pressed:?} in {view:?} while searching"
                );
                if pressed == KeyEvent::new(KeyCode::Char('l'), KeyModifiers::ALT) {
                    assert_eq!(searching.view, ProviderListView::Local);
                    assert!(searching.query.is_empty());
                    assert!(!searching.search_mode);
                    assert!(searching.search_origin.is_none());
                    assert!(searching.row_visible(searching.selected_idx));
                } else {
                    assert!(searching.search_mode, "{pressed:?} ended the search");
                    assert_eq!(searching.query, "deep", "{pressed:?} edited the query");
                }
            }
        }
    }

    #[test]
    fn provider_search_returns_to_a_visible_route_after_a_refresh_or_view_change() {
        let _lock = crate::test_support::lock_test_env();
        let mut picker = everyday_picker_with_saved_key();
        picker.toggle_view();
        move_to_provider(&mut picker, ProviderKind::Anthropic);
        picker.update_query("deep".into());
        let mut fresh = everyday_picker_with_saved_key();
        for row in &mut fresh.rows {
            row.is_configured = row.provider == ProviderKind::Deepseek;
        }
        fresh.rows.reverse();
        picker.finish_connection_check(fresh);
        picker.handle_key(key(KeyCode::Esc));
        assert_eq!(picker.selected_provider(), ProviderKind::Anthropic);
        picker.update_query("deep".into());
        picker.handle_key(alt(KeyCode::Char('a')));
        assert_eq!(picker.view, ProviderListView::Configured);
        picker.handle_key(key(KeyCode::Esc));
        assert!(picker.row_visible(picker.selected_idx));
        assert_eq!(picker.selected_provider(), ProviderKind::Deepseek);
    }

    #[test]
    fn every_tab_fits_at_60_columns_in_every_language() {
        for &locale in Locale::shipped() {
            let mut picker = everyday_picker_with_saved_key();
            picker.locale = locale;
            let screen = render_text(&picker, 60, 20).replace(' ', "");
            for id in [
                MessageId::ProviderTabConnected,
                MessageId::ProviderTabAll,
                MessageId::ProviderTabLocal,
            ] {
                let tab = tr(locale, id).replace(' ', "");
                assert!(screen.contains(&tab), "{locale:?} {tab}: {screen}");
            }
        }
    }

    #[test]
    fn pasting_into_a_search_closes_the_key_list() {
        let mut picker = everyday_picker_with_saved_key();
        picker.handle_key(key(KeyCode::Char('/')));
        picker.handle_key(key(KeyCode::Char('d')));
        picker.handle_key(key(KeyCode::Char('？')));
        let open = render_text(&picker, 80, 24);
        assert!(open.contains("Ctrl+T"), "{open}");
        assert!(picker.handle_paste("eep"));
        let closed = render_text(&picker, 80, 24);
        assert!(!closed.contains("Ctrl+T"), "{closed}");
        assert_eq!(picker.query, "deep");
    }

    #[test]
    fn the_key_list_is_clickable_and_escape_returns_to_the_providers() {
        let mut picker = everyday_picker_with_saved_key();
        render_text(&picker, 80, 24);
        picker.handle_key(key(KeyCode::Char('?')));
        let screen = render_text(&picker, 80, 24);
        for shown in [
            "Alt+V", "Ctrl+T", "Alt+M", "Alt+R", "Alt+A", "Alt+L", "Alt+C",
        ] {
            let shown = crate::tui::shell_key_routing::display_chord(shown);
            assert!(screen.contains(shown.as_ref()), "{shown}: {screen}");
        }
        let models = picker
            .list_key_rows()
            .iter()
            .position(|row| row.key.code == KeyCode::Char('m'))
            .unwrap();
        let hit = picker.list_screen.hit_for_key(models).expect("models key");
        picker.handle_mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: hit.x,
            row: hit.y,
            modifiers: KeyModifiers::NONE,
        });
        assert!(!render_text(&picker, 80, 24).contains("Ctrl+T"));

        let mut picker = everyday_picker_with_saved_key();
        picker.handle_key(key(KeyCode::Char('?')));
        assert!(matches!(
            picker.handle_key(key(KeyCode::Esc)),
            ViewAction::None
        ));
        assert!(render_text(&picker, 80, 24).contains("? more keys"));
    }

    #[test]
    fn connect_another_provider_opens_the_full_list_by_key_and_by_mouse() {
        let mut picker = everyday_picker_with_saved_key();
        let screen = render_text(&picker, 80, 24);
        assert!(screen.contains("Connect another provider"), "{screen}");
        picker.handle_key(key(KeyCode::End));
        assert!(picker.on_last_row());
        picker.handle_key(key(KeyCode::Enter));
        assert_eq!(picker.view, ProviderListView::Catalog);
        assert_eq!(picker.stage, Stage::List);

        let mut picker = everyday_picker_with_saved_key();
        render_text(&picker, 80, 24);
        let hit = (*picker.toggle_row_hitbox.borrow()).expect("clickable row");
        for _ in 0..2 {
            picker.handle_mouse(MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                column: hit.x,
                row: hit.y,
                modifiers: KeyModifiers::NONE,
            });
            if picker.view == ProviderListView::Catalog {
                break;
            }
        }
        assert_eq!(picker.view, ProviderListView::Catalog);
    }

    #[test]
    fn an_unchecked_key_is_never_called_ready_or_accepted() {
        let mut picker = everyday_picker_with_saved_key();
        let idx = picker.selected_idx;
        for (readiness, said) in [
            (
                ResolvedProviderReadiness::SavedUnchecked,
                "The connection has not been checked yet.",
            ),
            (
                ResolvedProviderReadiness::LocalUnchecked,
                "The connection has not been checked yet.",
            ),
            (
                ResolvedProviderReadiness::ConnectionCheckedModelUnchecked,
                "the model has not been tried yet",
            ),
        ] {
            picker.rows[idx].readiness = readiness.clone();
            let screen = words(&picker, 100, 30);
            assert!(screen.contains(said), "{readiness:?}: {screen}");
            for claim in ["ready", "accepted", "works", "worked"] {
                assert!(
                    !screen.to_lowercase().contains(claim),
                    "{claim} for {readiness:?}: {screen}"
                );
            }
        }
    }

    #[test]
    fn the_catalog_keeps_whole_cards_and_every_provider_reachable() {
        let mut picker = everyday_picker_with_saved_key();
        picker.toggle_view();
        for (width, height) in [(60, 20), (80, 24), (120, 36)] {
            render_text(&picker, width, height);
            picker.handle_key(key(KeyCode::Home));
            for idx in picker.navigation_indices() {
                assert_eq!(picker.selected_idx, idx);
                let rendered = render_text(&picker, width, height);
                {
                    let hits = picker.list_row_hitboxes.borrow();
                    assert!(hits.len() >= 2, "{width}x{height}: {rendered}");
                    assert!(hits.iter().all(|(rect, _)| rect.height == 3
                        && rect.right() <= width
                        && rect.bottom() <= height));
                    assert!(
                        hits.iter().any(|(_, hit)| *hit == idx),
                        "{idx} at {width}x{height}: {rendered}"
                    );
                }
                picker.handle_key(key(KeyCode::Right));
            }
            assert_eq!(picker.selected_idx, picker.navigation_indices()[0]);
        }
    }

    #[test]
    fn preferred_model_selection_distinguishes_exact_unique_and_ambiguous_case_matches() {
        let models = vec![
            "Acme-Model".to_string(),
            "acme-model".to_string(),
            "Unique-Model".to_string(),
        ];

        assert_eq!(
            select_preferred_model_option(&models, "acme-model", "acme-model"),
            (1, Some("acme-model".to_string()))
        );
        assert_eq!(
            select_preferred_model_option(&models, "Acme-Model", "Acme-Model"),
            (0, Some("Acme-Model".to_string()))
        );
        assert_eq!(
            select_preferred_model_option(&models, "unique-model", "unique-model"),
            (2, Some("Unique-Model".to_string()))
        );
        assert_eq!(
            select_preferred_model_option(&models, "ACME-MODEL", "ACME-MODEL"),
            (0, None)
        );
    }

    #[test]
    fn custom_provider_form_aligns_field_values_under_zh_hans_labels() {
        let config = Config::default();
        let mut picker =
            ProviderPickerView::new(ProviderKind::Deepseek, &config).with_locale(Locale::ZhHans);
        picker.custom_provider_id = "VAL_NAME".to_string();
        picker.custom_provider_base_url = "VAL_URL".to_string();
        picker.custom_provider_model = "VAL_MODEL".to_string();
        picker.custom_provider_api_key_env = "VAL_ENV".to_string();

        let area = Rect::new(0, 0, 60, 12);
        let mut buf = Buffer::empty(area);
        picker.render_custom_form(area, &mut buf);

        let find_value_x = |needle: &str| -> u16 {
            for y in area.y..area.y + area.height {
                for x in area.x..area.x + area.width {
                    let end = (x + needle.len() as u16).min(area.x + area.width);
                    let slice: String = (x..end).map(|cx| buf[(cx, y)].symbol()).collect();
                    if slice == needle {
                        return x;
                    }
                }
            }
            panic!("could not find {needle:?} in rendered custom provider form");
        };

        let cols = [
            find_value_x("VAL_NAME"),
            find_value_x("VAL_URL"),
            find_value_x("VAL_MODEL"),
            find_value_x("VAL_ENV"),
        ];
        assert!(
            cols.iter().all(|&col| col == cols[0]),
            "custom provider form values drifted under zh-Hans labels: {cols:?}"
        );
    }
    #[test]
    fn provider_names_filter_without_triggering_shortcuts() {
        for word in [
            "claude",
            "deepseek",
            "anthropic",
            "mistral",
            "local",
            "codex",
            "xai",
            "xAI",
            "replicate",
            "individual",
        ] {
            let mut picker = everyday_picker_with_saved_key();
            for ch in word.chars() {
                assert!(matches!(
                    picker.handle_key(key(KeyCode::Char(ch))),
                    ViewAction::None
                ));
            }
            assert_eq!(picker.stage, Stage::List);
            assert_eq!(picker.query, word);
        }
        let mut picker = everyday_picker_with_saved_key();
        picker.handle_key(key(KeyCode::Char('/')));
        for ch in "MISTRAL".chars() {
            picker.handle_key(key(KeyCode::Char(ch)));
        }
        assert_eq!(picker.query, "MISTRAL");
    }

    #[test]
    fn filtered_provider_opens_models_or_switches_directly() {
        let mut picker = everyday_picker_with_saved_key();
        let original = picker.selected_idx;
        picker.handle_paste("OPEN");
        assert_eq!(picker.visible_indices().first(), Some(&picker.selected_idx));
        picker.handle_key(key(KeyCode::End));
        assert_eq!(picker.visible_indices().last(), Some(&picker.selected_idx));
        picker.handle_key(key(KeyCode::Esc));
        assert_eq!(picker.selected_idx, original);
        picker.handle_paste("DeepSeek");
        assert!(
            matches!(picker.handle_key(key(KeyCode::Enter)),ViewAction::EmitAndClose(ViewEvent::ProviderPickerOpenModels {identity}) if identity.provider==ProviderKind::Deepseek)
        );
        let mut picker = everyday_picker_with_saved_key();
        picker.handle_paste("DeepSeek");
        assert!(
            matches!(picker.handle_key(ctrl(KeyCode::Char('u'))),ViewAction::EmitAndClose(ViewEvent::ProviderPickerApplied {identity}) if identity.provider==ProviderKind::Deepseek)
        );
    }

    #[test]
    fn model_search_preserves_pending_credentials_and_confirms_only_visible_models() {
        let mut picker = everyday_picker_with_saved_key();
        picker.stage = Stage::ModelPick;
        picker.pending_api_key = Some("unsaved-test-key".into());
        picker.model_options = vec!["alpha".into(), "coder-large".into(), "CODER-small".into()];
        picker.select_verified_model(Some("alpha"), None, true);
        picker.handle_paste("coder");
        assert_eq!(picker.selected_model.as_deref(), Some("coder-large"));
        picker.handle_key(key(KeyCode::End));
        assert_eq!(picker.selected_model.as_deref(), Some("CODER-small"));
        picker.handle_key(key(KeyCode::Char('z')));
        assert!(picker.selected_model.is_none());
        assert!(matches!(
            picker.handle_key(key(KeyCode::Enter)),
            ViewAction::None
        ));
        assert!(!render_text(&picker, 100, 24).contains("unsaved-test-key"));
        picker.handle_key(key(KeyCode::Esc));
        assert_eq!(picker.stage, Stage::ModelPick);
        assert_eq!(picker.selected_model.as_deref(), Some("alpha"));
        assert_eq!(picker.pending_api_key.as_deref(), Some("unsaved-test-key"));
        picker.handle_paste("small coder");
        assert!(
            matches!(picker.handle_key(key(KeyCode::Enter)),ViewAction::EmitAndClose(ViewEvent::ProviderPickerSetupConfirmed {api_key,model,..}) if api_key=="unsaved-test-key" && model=="CODER-small")
        );
    }
}
