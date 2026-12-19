//! `/model` picker modal: pick a model and thinking-effort tier (#39, #2026).
//!
//! The picker intentionally presents model and thinking as independent choices
//! instead of collapsing them into preset route names. The "auto" option is
//! always available; custom (unrecognized) model ids appear as a separate row.
//! Pass-through providers fall back to only "auto" plus the current custom row.
//!
//! On apply we emit a [`ViewEvent::ModelPickerApplied`] with the resolved
//! model id and effort tier.

use std::cell::{Ref, RefCell};
use std::collections::BTreeMap;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Paragraph, Widget},
};

use codewhale_config::catalog::{CatalogSource, CatalogStatus};
use codewhale_config::model_reference::ModelReferenceCard;
use codewhale_config::pricing::OfferingPricing;

use crate::tui::app::{App, StatusToastLevel};
use crate::tui::provider_picker::{
    model_connection_name, provider_search_aliases, suggested_provider_rank,
};
use crate::tui::views::fleet_detail::{FleetRouteSelection, FleetRouteTarget};
use crate::tui::views::{
    ActionHint, ListDetailLayout, ModalKind, ModalView, SurfaceFrame, ViewAction, ViewEvent,
    active_modal_accent_color, active_modal_border_color, render_modal_footer, render_modal_rule,
    render_panel_scroll_rail, render_surface_frame,
};
use codewhale_config::ProviderKind;
use codewhale_config::catalog::reviewed::constants::DEEPSEEK_ALIAS_REPLACEMENT;
use codewhale_engine::codex_model_cache::{self};
use codewhale_engine::model_profile::{
    CapabilityOverride, SupportState, resolved_capability_profile_for_route_with_overrides,
    resolved_capability_profile_with_overrides,
};
use codewhale_engine::models_dev_live::{self, ModelsDevFreshness};
use codewhale_engine::provider_lake::{catalog_offering_for_model_identity, configured_providers};
use codewhale_engine::reasoning_preference::ReasoningEffort;
use codewhale_localization::{Locale, MessageId, tr};
use codewhale_palette as palette;
use codewhale_runtime::codex_model_roster::{
    CodexModelCacheFreshness, CodexModelMetadata, CodexModelRoster,
};
use codewhale_runtime::config::Config;
use codewhale_runtime::settings::PinnedModel;
use codewhale_tui_kit::menu_style;
use codewhale_util::utils::format_context_window;

/// Thinking-effort rows shown for DeepSeek-style providers, in the order
/// DeepSeek behaviorally distinguishes them.
const DEFAULT_PICKER_EFFORTS: &[ReasoningEffort] = &[
    ReasoningEffort::Auto,
    ReasoningEffort::Off,
    ReasoningEffort::High,
    ReasoningEffort::Max,
];
/// First-party DeepSeek routes document a real `low` wire tier alongside
/// `high`/`max` (#52), so their picker exposes the cheaper tier the generic
/// default list cannot claim for routes where low collapses onto high.
const DEEPSEEK_PICKER_EFFORTS: &[ReasoningEffort] = &[
    ReasoningEffort::Auto,
    ReasoningEffort::Off,
    ReasoningEffort::Low,
    ReasoningEffort::High,
    ReasoningEffort::Max,
];
/// Kimi Code K3 accepts route-specific low and medium controls at the
/// official membership endpoint. Medium becomes K3's nested high wire effort,
/// but keeping the selected intent visible is important for recovery and
/// route receipts. K3 is always-thinking, so `off` would only land on `low`
/// and is not offered.
const KIMI_CODE_K3_PICKER_EFFORTS: &[ReasoningEffort] = &[
    ReasoningEffort::Auto,
    ReasoningEffort::Low,
    ReasoningEffort::Medium,
    ReasoningEffort::High,
    ReasoningEffort::Max,
];
const CODEX_PICKER_EFFORTS: &[ReasoningEffort] = &[
    ReasoningEffort::Low,
    ReasoningEffort::Medium,
    ReasoningEffort::High,
    ReasoningEffort::Max,
];
const OLLAMA_CLOUD_PICKER_EFFORTS: &[ReasoningEffort] = &[
    ReasoningEffort::Auto,
    ReasoningEffort::Off,
    ReasoningEffort::Low,
    ReasoningEffort::Medium,
    ReasoningEffort::High,
    ReasoningEffort::Max,
];
/// Auto model routing has no concrete provider dialect yet, so retain the
/// complete preference vocabulary and defer normalization to dispatch.
const AUTO_MODEL_PICKER_EFFORTS: &[ReasoningEffort] = &[
    ReasoningEffort::Auto,
    ReasoningEffort::Off,
    ReasoningEffort::Low,
    ReasoningEffort::Medium,
    ReasoningEffort::High,
    ReasoningEffort::Max,
];

/// `/model` catalog views (#4115).
///
/// Configured stays the calm default: the current route, pins and Fleet
/// models, recently used routes, and one default per credentialed provider
/// (#6533). Typing searches every provider and a cross-provider selection
/// switches its route transactionally, so `/provider` is never a
/// prerequisite. Discoverability views (New / Coding / Cheap / Long context)
/// never auto-select a surprising route — the active model remains the
/// selection until the operator moves. "New" sorts by catalog refresh time;
/// recency of *use* lives in the default view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ModelListView {
    Configured,
    Catalog,
    New,
    Coding,
    Cheap,
    LongContext,
}

impl ModelListView {
    const ALL: [Self; 6] = [
        Self::Configured,
        Self::Catalog,
        Self::New,
        Self::Coding,
        Self::Cheap,
        Self::LongContext,
    ];

    fn next(self) -> Self {
        let idx = Self::ALL.iter().position(|view| *view == self).unwrap_or(0);
        Self::ALL[(idx + 1) % Self::ALL.len()]
    }

    fn from_memory_name(name: &str) -> Option<Self> {
        match name {
            "configured" => Some(Self::Configured),
            "catalog" => Some(Self::Catalog),
            // `recent` is the pre-#6533 name of the same view.
            "new" | "recent" => Some(Self::New),
            "coding" => Some(Self::Coding),
            "cheap" => Some(Self::Cheap),
            "long_context" => Some(Self::LongContext),
            _ => None,
        }
    }

    fn memory_name(self) -> &'static str {
        match self {
            Self::Configured => "configured",
            Self::Catalog => "catalog",
            Self::New => "new",
            Self::Coding => "coding",
            Self::Cheap => "cheap",
            Self::LongContext => "long_context",
        }
    }

    /// Short chrome / action label for this view.
    fn title_label(self) -> &'static str {
        match self {
            Self::Configured => "configured",
            Self::Catalog => "catalog",
            Self::New => "new",
            Self::Coding => "coding",
            Self::Cheap => "cheap",
            Self::LongContext => "long ctx",
        }
    }

    /// Views that browse beyond the conservative configured-provider set.
    fn is_discoverability(self) -> bool {
        !matches!(self, Self::Configured)
    }

    fn browses_all_providers(self) -> bool {
        self.is_discoverability()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pane {
    Model,
    Effort,
    Context,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ContextChoice {
    Auto,
    Tokens(u32),
    Custom,
}

const CONTEXT_CHOICES: &[ContextChoice] = &[
    ContextChoice::Auto,
    ContextChoice::Tokens(128_000),
    ContextChoice::Tokens(200_000),
    ContextChoice::Tokens(256_000),
    ContextChoice::Tokens(500_000),
    ContextChoice::Tokens(1_000_000),
    ContextChoice::Tokens(2_000_000),
    ContextChoice::Custom,
];

const CONTEXT_WARNING_LINE: &str = "Saved per model (model_context_windows). Too high can cause API errors or truncated replies; too low compacts early.";

/// What applying a row means: the session's own route (`/model`), or a pin
/// on one Fleet editor row, where Enter hands the absolute route back to the
/// editor instead of switching the session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ModelPickerPurpose {
    Session,
    FleetProfileRoute {
        editor_id: uuid::Uuid,
        initial_reasoning: Option<ReasoningEffort>,
    },
    FleetRoute {
        target: FleetRouteTarget,
        editor_id: uuid::Uuid,
        initial_reasoning: Option<ReasoningEffort>,
        allow_inherit: bool,
    },
}

#[derive(Debug, Clone, Copy)]
struct PaneRenderState {
    pane: Pane,
    selected: usize,
    focused: bool,
}

pub struct ModelPickerView {
    initial_model: String,
    /// Exact runtime value before the picker opened. Keep this raw so choosing
    /// the canonical replacement for a retired alias performs a real migration
    /// instead of being misclassified as "unchanged".
    previous_model: String,
    initial_provider: ProviderKind,
    initial_provider_identity: String,
    initial_identity: Option<codewhale_runtime::config::ProviderIdentity>,
    initial_external_agent_id: Option<String>,
    /// Raw preference before the picker opened. An absent explicit preference
    /// is represented by Auto so applying a visible fixed-route tier is still
    /// recognized as an intentional picker choice.
    initial_effort: ReasoningEffort,
    /// Working raw preference. Model-row navigation only changes how this is
    /// projected into the visible route-specific effort rows.
    selected_effort_request: ReasoningEffort,
    active_accepts_custom_model_ids: bool,
    query: String,
    provider_filter: Option<String>,
    /// Working selection (separate from the initial values so we can offer a
    /// clean Esc-to-cancel without mutating App state).
    selected_model_idx: usize,
    selected_effort_idx: usize,
    selected_context_idx: usize,
    initial_context_override: Option<u32>,
    custom_context_input: String,
    custom_context_error: Option<String>,
    focus: Pane,
    /// True when the active model is one we don't list — we still show it
    /// so the picker doesn't quietly forget the user's chosen IDs.
    show_custom_model_row: bool,
    model_rows: Vec<ModelPickerRow>,
    /// Static route facts used to validate custom/current rows at apply time.
    route_config: Config,
    /// Session-local provider checks used by custom/current rows. Catalog rows
    /// resolve the same snapshot during construction.
    provider_health: codewhale_engine::provider_readiness::ProviderReadinessSnapshot,
    view: ModelListView,
    /// Other providers considered "configured" (#3830), shown by default
    /// alongside `initial_provider`'s own rows without requiring the user to
    /// type a search query first. Uses the same definition as the
    /// `/provider` manager's default view
    /// (`codewhale_engine::provider_readiness::provider_is_configured_for_active`): active
    /// provider, working credentials/OAuth, or an explicit
    /// `[providers.<name>]` entry. Self-hosted providers (Ollama/Sglang/
    /// Vllm) don't qualify just because routing to them doesn't require a
    /// key.
    configured_providers: Vec<codewhale_runtime::config::ProviderIdentity>,
    row_hitboxes: RefCell<Vec<(Rect, Pane, usize)>>,
    last_mouse_selected: Option<(Pane, usize)>,
    hovered_row: Option<(Pane, usize)>,
    /// UI locale captured from the app at construction (#4057 wave 2).
    locale: Locale,
    pinned_models: Vec<PinnedModel>,
    personal_pins: Vec<PinnedModel>,
    startup_route: Option<(String, String)>,
    model_action_hits: RefCell<Vec<(Rect, ModelRowAction)>>,
    hovered_action: Option<ModelRowAction>,
    // Navigation only changes selection. Catalog projections are rebuilt when
    // the query, view, sort, pins or readiness/catalog snapshot changes.
    projection: RefCell<Option<ModelPickerProjection>>,
    sort: Option<ModelSort>,
    column_hitboxes: RefCell<Vec<(Rect, ModelSortColumn)>>,
    pane_hitboxes: RefCell<Vec<(Rect, Pane)>>,
    catalog_action_hitbox: RefCell<Option<Rect>>,
    catalog_action_hovered: bool,
    purpose: ModelPickerPurpose,
    assignment_context: Option<(String, String)>,
    /// Receipt of the last ⇧P / ⇧F / refresh with its typed toast level. The
    /// picker covers the status line, so this line is the only place those
    /// actions can confirm or refuse (#6500). Cleared by the next key.
    notice: Option<(String, StatusToastLevel)>,
    /// Theme the notice resolves its semantic ink through.
    theme: codewhale_palette::UiTheme,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ModelRowAction {
    Pin,
    Startup,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ModelSortColumn {
    Model,
    Provider,
    Context,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ModelSort {
    column: ModelSortColumn,
    descending: bool,
}

struct ModelPickerProjection {
    query: String,
    provider_filter: Option<String>,
    view: ModelListView,
    sort: Option<ModelSort>,
    indices: Vec<usize>,
    rows: Vec<PaneRow>,
    custom: Option<(String, codewhale_runtime::config::ProviderIdentity)>,
}

struct VisibleModelRows<'a> {
    catalog: &'a [ModelPickerRow],
    indices: Ref<'a, [usize]>,
}

impl<'a> VisibleModelRows<'a> {
    fn len(&self) -> usize {
        self.indices.len()
    }
    fn get(&self, index: usize) -> Option<&'a ModelPickerRow> {
        self.indices.get(index).map(|index| &self.catalog[*index])
    }
    fn iter(&self) -> impl ExactSizeIterator<Item = &'a ModelPickerRow> + '_ {
        self.indices.iter().map(|index| &self.catalog[*index])
    }
}

impl std::ops::Index<usize> for VisibleModelRows<'_> {
    type Output = ModelPickerRow;
    fn index(&self, index: usize) -> &Self::Output {
        &self.catalog[self.indices[index]]
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ExternalAgentRowInfo {
    agent_id: String,
    agent_name: String,
    transport: Option<String>,
    state: String,
    runnable: bool,
    needs_update: bool,
    version: Option<String>,
    reason_code: Option<String>,
    reason: Option<String>,
    login: Option<String>,
    upgrade: Option<String>,
    website: String,
    cached_model_count: Option<usize>,
    thinking_levels: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ModelPickerRow {
    id: String,
    provider: Option<ProviderKind>,
    /// Concrete persistence identity. `Custom` alone cannot identify a named
    /// custom route, so pins must carry this exact key when present.
    provider_identity: Option<String>,
    admitted_identity: Option<codewhale_runtime::config::ProviderIdentity>,
    route_selection: Option<codewhale_engine::model_inventory::RouteSelection>,
    hint: String,
    metadata: EffectivePickerMetadata,
    selectable: bool,
    /// Why this route cannot be attempted, kept structured so the scannable
    /// row can show the reason without re-parsing the prose `hint`. `None`
    /// whenever the route is attemptable.
    blocked_reason: Option<String>,
    /// Where this row sits in the default view (#6533); `None` keeps it
    /// behind search and the catalog views.
    default_rank: Option<(DefaultSection, usize)>,
    /// The route holds a credential (saved key, imported token, or an
    /// observed success), as opposed to merely being routable.
    credentialed: bool,
    /// The route's fresh live roster does not list this id.
    not_listed: Option<NotListed>,
    external_agent: Option<ExternalAgentRowInfo>,
}

/// Sections of the default view, in display order (#6533).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum DefaultSection {
    Current,
    Pinned,
    Recent,
    ProviderDefault,
    ExternalAgent,
    Roster,
}

/// Most rows the default view's recent section shows.
const RECENT_ROW_LIMIT: usize = 8;

/// Most rows the current route's roster, or one custom relay's roster,
/// contributes to the default view.
///
/// Hiding all of a route's roster but the configured default is what made
/// `/model` show one row for a route the provider panel had just listed a
/// dozen for. The bound keeps a gateway fronting a thousand models from taking
/// the view over.
const ROUTE_ROSTER_ROWS_IN_DEFAULT_VIEW: usize = 20;

/// A fresh live roster for the row's exact route omits its id. Only a fresh
/// roster may say so: a stale one lags the provider (and would condemn ids it
/// simply never saw). The row stays selectable and nothing is rewritten.
#[derive(Debug, Clone, PartialEq, Eq)]
struct NotListed {
    provider: String,
    /// `YYYY-MM-DD` of the roster fetch.
    checked: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct EffectivePickerMetadata {
    display_name: Option<String>,
    declared_usd_input_price: Option<String>,
    context_window: Option<u32>,
    context_window_override: bool,
    /// The context window came through the legacy provider fallback rather
    /// than an offering, catalog row, roster, or operator override — shown,
    /// but never as a verified capability (#5239, #5441).
    context_window_unverified: bool,
    max_output: Option<u32>,
    /// The output ceiling is an assumed floor for a route that publishes no
    /// ceiling we can stand behind (unknown Anthropic-family models),
    /// clamped but never labeled "documented" (#5440).
    max_output_unverified: bool,
    tool_calls: Option<bool>,
    reasoning: bool,
    reasoning_unknown: bool,
    vision: SupportState,
    pricing: PickerPricing,
    price_basis: Option<PriceBasis>,
    wire_model_id: Option<String>,
    canonical_model: Option<String>,
    source: Option<CatalogSource>,
    model_type: Option<String>,
    codex_efforts: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PriceBasis {
    short: &'static str,
    detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
enum PickerPricing {
    /// The route explicitly does not expose authoritative token pricing.
    Unavailable,
    Known(String),
    Status(&'static str),
    #[default]
    Unknown,
}

impl ModelPickerView {
    #[must_use]
    /// The same picker, opened by the Fleet editor for one of its rows: Enter
    /// hands the absolute route to the editor (`FleetRoutePicked`) instead of
    /// switching the session.
    pub fn new_for_fleet_route(
        app: &App,
        config: &Config,
        target: FleetRouteTarget,
        editor_id: uuid::Uuid,
        selection: FleetRouteSelection,
    ) -> Self {
        Self::new_for_assignment(
            app,
            config,
            ModelPickerPurpose::FleetRoute {
                target,
                editor_id,
                initial_reasoning: selection.reasoning,
                allow_inherit: selection.allow_inherit,
            },
            selection,
        )
    }

    pub fn new_for_fleet_profile(
        app: &App,
        config: &Config,
        editor_id: uuid::Uuid,
        selection: FleetRouteSelection,
    ) -> Self {
        Self::new_for_assignment(
            app,
            config,
            ModelPickerPurpose::FleetProfileRoute {
                editor_id,
                initial_reasoning: selection.reasoning,
            },
            selection,
        )
    }

    pub fn with_assignment_context(
        mut self,
        title: impl Into<String>,
        scope: impl Into<String>,
    ) -> Self {
        self.assignment_context = Some((title.into(), scope.into()));
        self
    }

    fn new_for_assignment(
        app: &App,
        config: &Config,
        purpose: ModelPickerPurpose,
        selection: FleetRouteSelection,
    ) -> Self {
        let mut picker = Self::new(app, config);
        picker.purpose = purpose;
        // Session browsing memory is unrelated to the row being edited.
        picker.query.clear();
        picker.view = ModelListView::Configured;
        picker.sort = None;
        picker.initial_provider_identity = selection
            .provider
            .unwrap_or_else(|| app.provider_identity_for_persistence().to_string());
        picker.initial_identity = config
            .legacy_selection_identity(&picker.initial_provider_identity)
            .ok();
        picker.initial_provider = picker
            .initial_identity
            .as_ref()
            .map_or(ProviderKind::Custom, |identity| identity.provider);
        picker.initial_model = selection.model.unwrap_or_else(|| "auto".to_string());
        picker.previous_model = picker.initial_model.clone();
        picker.initial_effort = selection.reasoning.unwrap_or(ReasoningEffort::Auto);
        picker.selected_effort_request = picker.initial_effort;
        picker.apply_fleet_route_rows(app, config);
        *picker.projection.borrow_mut() = None;
        picker.selected_model_idx = {
            let rows = picker.visible_model_rows();
            rows.iter()
                .position(|row| {
                    row.id == picker.initial_model
                        && model_row_matches_route(
                            row,
                            picker.initial_provider,
                            &picker.initial_provider_identity,
                        )
                })
                .unwrap_or(rows.len())
        };
        let visible_len = picker.visible_model_rows().len();
        picker.show_custom_model_row = picker.selected_model_idx >= visible_len;
        *picker.projection.borrow_mut() = None;
        picker.select_effort_for_current_model();
        picker
    }

    fn apply_fleet_route_rows(&mut self, app: &App, config: &Config) {
        let allow_inherit = match self.purpose {
            ModelPickerPurpose::Session => return,
            ModelPickerPurpose::FleetRoute { allow_inherit, .. } => allow_inherit,
            ModelPickerPurpose::FleetProfileRoute { .. } => true,
        };
        if let Some(identity) = self.initial_identity.as_ref()
            && self
                .route_config
                .scope_to_provider_identity(identity)
                .is_err()
        {
            self.initial_identity = None;
        }
        self.configured_providers = configured_providers(config)
            .into_iter()
            .filter(|identity| Some(identity) != self.initial_identity.as_ref())
            .collect();
        self.active_accepts_custom_model_ids = self
            .initial_identity
            .as_ref()
            .is_some_and(|identity| config.model_ids_pass_through_for_provider(identity));
        if self.initial_model != "auto"
            && let Some(identity) = self.initial_identity.as_ref()
        {
            push_provider_model_rows(
                &mut self.model_rows,
                identity,
                vec![self.initial_model.clone()],
                self.initial_provider,
                config,
                &codex_model_cache::model_roster_for(config),
                &app.provider_health,
            );
        }
        self.model_rows
            .retain(|row| row.external_agent.is_none() && (allow_inherit || row.id != "auto"));
        for row in &mut self.model_rows {
            if row.id == "auto" && row.provider.is_none() {
                row.hint = format!("{}/{}", app.provider_identity_for_persistence(), app.model);
                row.selectable = true;
                row.blocked_reason = None;
            }
        }
        // Same sections as the session picker, anchored on the row being
        // edited rather than on the session's own route.
        let current = (self.initial_model != "auto").then_some((
            self.initial_provider_identity.as_str(),
            self.initial_model.as_str(),
        ));
        assign_default_sections(
            &mut self.model_rows,
            app,
            config,
            current,
            &self.pinned_models,
        );
    }

    pub fn new(app: &App, config: &Config) -> Self {
        let initial_model = if app.auto_model {
            "auto".to_string()
        } else {
            picker_visible_model_id(app.api_provider, &app.model, app.accepts_custom_model_ids())
                .to_string()
        };
        let previous_model = if app.auto_model {
            "auto".to_string()
        } else {
            app.model.clone()
        };
        let model_rows = picker_model_rows_for_app(app, config);
        let configured_providers: Vec<_> = configured_providers(config)
            .into_iter()
            .filter(|identity| app.admitted_provider_identity().ok() != Some(identity))
            .collect();
        let mut default_visible_rows: Vec<_> = model_rows
            .iter()
            .filter(|row| model_row_visible_in_view(row, ModelListView::Configured))
            .collect();
        // Selection indices must be calculated in the same order that the
        // configured view renders. Pinned rows are sorted to the top by
        // `visible_model_rows`; using the unsorted construction order here
        // made the cursor land on a different row (or look unselected) after
        // a pin reordered the list.
        let pins = picker_pins_for_app(app);
        sort_model_rows_for_view(
            &mut default_visible_rows,
            |row| *row,
            ModelListView::Configured,
            &pins,
        );
        let initial_external_agent_id = app
            .external_agent
            .as_ref()
            .map(|session| session.agent_id.clone());
        let mut selected_model_idx =
            if let Some(active_agent) = initial_external_agent_id.as_deref() {
                default_visible_rows.iter().position(|row| {
                    row.external_agent
                        .as_ref()
                        .is_some_and(|agent| agent.agent_id == active_agent)
                })
            } else {
                default_visible_rows.iter().position(|row| {
                    row.external_agent.is_none()
                        && row.id == initial_model
                        && model_row_matches_route(
                            row,
                            app.api_provider,
                            app.provider_identity_for_persistence(),
                        )
                })
            };
        let show_custom_model_row =
            initial_external_agent_id.is_none() && selected_model_idx.is_none();
        if show_custom_model_row {
            selected_model_idx = Some(default_visible_rows.len());
        }
        let selected_model_idx = selected_model_idx.unwrap_or(0);

        let initial_effort = app
            .reasoning_effort_preference
            .unwrap_or(ReasoningEffort::Auto);
        let selected_effort_request = app
            .reasoning_effort_preference
            .unwrap_or(app.reasoning_effort);
        let effort_rows = picker_efforts_for_route(
            app.api_provider,
            &config.active_route_base_url(),
            &initial_model,
            app.auto_model,
        );
        let normalized = normalize_picker_effort(
            selected_effort_request,
            app.api_provider,
            &config.active_route_base_url(),
            &initial_model,
            app.auto_model,
        );
        let selected_effort_idx = effort_rows
            .iter()
            .position(|e| *e == normalized)
            .unwrap_or_else(|| {
                default_picker_effort_idx(
                    app.api_provider,
                    &config.active_route_base_url(),
                    &initial_model,
                    app.auto_model,
                )
            });

        let mut view = Self {
            initial_model,
            previous_model,
            initial_provider: app.api_provider,
            initial_provider_identity: app.provider_identity_for_persistence().to_string(),
            initial_identity: app.admitted_provider_identity().ok().cloned(),
            initial_external_agent_id,
            initial_effort,
            selected_effort_request,
            active_accepts_custom_model_ids: app.accepts_custom_model_ids(),
            query: String::new(),
            provider_filter: None,
            selected_model_idx,
            selected_effort_idx,
            selected_context_idx: 0,
            initial_context_override: None,
            custom_context_input: String::new(),
            custom_context_error: None,
            focus: Pane::Model,
            show_custom_model_row,
            model_rows,
            route_config: config.clone(),
            provider_health: app.provider_health.clone(),
            view: ModelListView::Configured,
            configured_providers,
            row_hitboxes: RefCell::new(Vec::new()),
            last_mouse_selected: None,
            hovered_row: None,
            locale: app.ui_locale,
            pinned_models: pins,
            personal_pins: app.pinned_models.clone(),
            startup_route: codewhale_runtime::config::home_config_path().and_then(|path| {
                match codewhale_engine::route_preferences::selected_route(&path) {
                    Ok((provider, model, _)) => Some((provider, model)),
                    Err(error) => {
                        tracing::debug!(%error, "could not read the saved model picker startup route");
                        None
                    }
                }
            }),
            model_action_hits: RefCell::default(),
            hovered_action: None,
            projection: RefCell::new(None),
            sort: None,
            column_hitboxes: RefCell::new(Vec::new()),
            pane_hitboxes: RefCell::new(Vec::new()),
            catalog_action_hitbox: RefCell::new(None),
            catalog_action_hovered: false,
            purpose: ModelPickerPurpose::Session,
            assignment_context: None,
            notice: None,
            theme: app.ui_theme,
        };
        view.restore_memory(app.model_picker_memory.as_ref());
        view.select_context_for_current_model();
        view
    }

    /// Restore the browsing context from the last dismissed picker (#4109):
    /// the named catalog view and, when the remembered row still exists in
    /// that view, the highlighted row. The active model remains the selection
    /// when nothing was remembered or the row is gone.
    fn restore_memory(&mut self, memory: Option<&crate::tui::app::ModelPickerMemory>) {
        let Some(memory) = memory else {
            return;
        };
        if let Some(view_name) = memory.view.as_deref() {
            if let Some(view) = ModelListView::from_memory_name(view_name) {
                self.view = view;
            }
        } else if memory.catalog_view {
            self.view = ModelListView::Catalog;
        }
        // Older picker memory stores only a model id. An ambiguous id must
        // not move the selection onto a different configured route. Resolve
        // the active row again because a restored view can change row order.
        let position = {
            let rows = self.visible_model_rows();
            let remembered = memory.selected_row_id.as_deref().and_then(|remembered_id| {
                let mut matches = rows
                    .iter()
                    .enumerate()
                    .filter(|(_, row)| row.id == remembered_id);
                let first = matches.next().map(|(index, _)| index);
                first.filter(|_| matches.next().is_none())
            });
            remembered.or_else(|| {
                rows.iter().position(|row| {
                    row.id == self.initial_model
                        && model_row_matches_route(
                            row,
                            self.initial_provider,
                            &self.initial_provider_identity,
                        )
                })
            })
        };
        if let Some(position) = position {
            self.selected_model_idx = position;
            self.select_effort_for_current_model();
        }
        self.clamp_model_selection();
    }

    fn ensure_projection(&self) {
        if self.projection.borrow().as_ref().is_some_and(|cached| {
            cached.query == self.query
                && cached.provider_filter == self.provider_filter
                && cached.view == self.view
                && cached.sort == self.sort
        }) {
            return;
        }
        let query = self.query.trim();
        let mut indices: Vec<usize> =
            self.model_rows
                .iter()
                .enumerate()
                .filter_map(|(index, row)| {
                    let visible = if query.is_empty() {
                        model_row_visible_in_view(row, self.effective_view())
                    } else {
                        model_row_matches_query(row, query, self.initial_provider)
                    };
                    let provider_matches = self.provider_filter.as_deref().is_none_or(|filter| {
                        row_provider_filter_key(row).as_deref() == Some(filter)
                    });
                    (visible && provider_matches).then_some(index)
                })
                .collect();
        if let Some(sort) = self.sort {
            sort_model_indices(&mut indices, &self.model_rows, sort);
        } else if query.is_empty() {
            sort_model_rows_for_view(
                &mut indices,
                |index| &self.model_rows[*index],
                self.view,
                &self.pinned_models,
            );
        } else {
            let query_lower = query.to_ascii_lowercase();
            let query_tokens: Vec<&str> = query_lower.split_whitespace().collect();
            let agents_first = indices.iter().any(|index| {
                self.model_rows[*index]
                    .external_agent
                    .as_ref()
                    .is_some_and(|agent| {
                        agent.agent_id.eq_ignore_ascii_case(query)
                            || agent.agent_name.eq_ignore_ascii_case(query)
                    })
            });
            indices.sort_by_cached_key(|index| {
                let row = &self.model_rows[*index];
                let provider_matches = provider_matches_query_token(row, &query_lower)
                    || (query_tokens.len() > 1
                        && query_tokens
                            .iter()
                            .any(|token| provider_matches_query_token(row, token)));
                let id = row.id.to_ascii_lowercase();
                let id_rank = if id == query_lower {
                    0
                } else if id.starts_with(&query_lower) {
                    1
                } else {
                    2
                };
                (
                    row.external_agent.is_some() != agents_first,
                    !provider_matches,
                    id_rank,
                    !row.selectable,
                    row.not_listed.is_some(),
                    row.provider.is_some() && row.provider != Some(self.initial_provider),
                    row.external_agent.as_ref().map(external_agent_order),
                    id,
                )
            });
        }
        let visible: Vec<_> = indices
            .iter()
            .map(|index| &self.model_rows[*index])
            .collect();
        let route_labels = route_labels_for_rows(&visible);
        let mut route_base_counts: BTreeMap<(String, String), usize> = BTreeMap::new();
        for row in &self.model_rows {
            if row.external_agent.is_some() || row.provider.is_none() {
                continue;
            }
            let route_key = row_provider_identity(row)
                .unwrap_or_default()
                .to_ascii_lowercase();
            let base = parse_trailing_release_date(&row.id)
                .map(|(base, _)| base)
                .unwrap_or(row.id.as_str())
                .to_ascii_lowercase();
            *route_base_counts.entry((route_key, base)).or_insert(0) += 1;
        }
        let grouped =
            self.sort.is_none() && query.is_empty() && self.view == ModelListView::Catalog;
        let provider_groups = self
            .sort
            .is_some_and(|sort| sort.column == ModelSortColumn::Provider);
        let configured_sections =
            if self.sort.is_none() && query.is_empty() && self.view == ModelListView::Configured {
                let mut distinct: Vec<DefaultSection> = Vec::new();
                for row in &visible {
                    if let Some((section, _)) = row.default_rank
                        && !distinct.contains(&section)
                    {
                        distinct.push(section);
                    }
                }
                distinct.len() >= 2
            } else {
                false
            };
        let mut rows: Vec<_> = visible
            .iter()
            .map(|row| (row, pin_for_row(&self.pinned_models, row)))
            .map(|(row, pin)| {
                let route = if let Some(agent) = &row.external_agent {
                    match agent.transport.as_deref() {
                        Some("acp") => {
                            tr(self.locale, MessageId::ModelPickerExternalAgentRoute).into_owned()
                        }
                        Some("cli") => "CLI".to_string(),
                        _ => tr(self.locale, MessageId::ApprovalCategoryAgent).into_owned(),
                    }
                } else {
                    row.provider
                        .map(|provider| {
                            route_labels
                                .get(row_provider_identity(row).unwrap_or(provider.as_str()))
                                .cloned()
                                .unwrap_or_else(|| row_provider_label(row).to_string())
                        })
                        .unwrap_or_default()
                };
                let (group, group_scoped_by_route) = if provider_groups {
                    (Some(route.clone()), true)
                } else if configured_sections {
                    let label = row.default_rank.map(|(section, _)| match section {
                        DefaultSection::Current => MessageId::ModelPickerSectionCurrent,
                        DefaultSection::Pinned => MessageId::ModelPickerSectionPinned,
                        DefaultSection::Recent => MessageId::ModelPickerSectionRecent,
                        DefaultSection::ProviderDefault => MessageId::ModelPickerSectionProviders,
                        DefaultSection::Roster => MessageId::ModelPickerSectionMore,
                        DefaultSection::ExternalAgent => {
                            MessageId::ModelPickerSectionExternalAgents
                        }
                    });
                    let label = label.map(|id| tr(self.locale, id).into_owned());
                    (label, false)
                } else if self.sort.is_none() && !query.is_empty() && row.external_agent.is_some() {
                    (
                        Some(
                            tr(self.locale, MessageId::ModelPickerSectionExternalAgents)
                                .into_owned(),
                        ),
                        false,
                    )
                } else {
                    (
                        (grouped && pin.is_none())
                            .then(|| {
                                if row.external_agent.is_some() {
                                    Some(
                                        tr(
                                            self.locale,
                                            MessageId::ModelPickerSectionExternalAgents,
                                        )
                                        .into_owned(),
                                    )
                                } else {
                                    row.provider.and_then(|provider| {
                                        catalog_family_for_identity(
                                            provider,
                                            row.provider_identity.as_deref(),
                                            &row.id,
                                        )
                                    })
                                }
                            })
                            .flatten(),
                        row.external_agent.is_none(),
                    )
                };
                let humanized_release = if row.external_agent.is_none() && row.provider.is_some() {
                    parse_trailing_release_date(&row.id).filter(|(base, _)| {
                        let route_key = row_provider_identity(row)
                            .unwrap_or_default()
                            .to_ascii_lowercase();
                        route_base_counts
                            .get(&(route_key, base.to_ascii_lowercase()))
                            .copied()
                            .unwrap_or(0)
                            <= 1
                    })
                } else {
                    None
                };
                PaneRow {
                    primary: if self.purpose != ModelPickerPurpose::Session
                        && row.id == "auto"
                        && row.provider.is_none()
                    {
                        tr(self.locale, MessageId::FleetRouteInherited).into_owned()
                    } else {
                        let display_id = humanized_release
                            .as_ref()
                            .map(|(base, _)| *base)
                            .unwrap_or(row.id.as_str());
                        row.metadata
                            .display_name
                            .as_ref()
                            .map(|label| format!("{label} ({display_id})"))
                            .unwrap_or_else(|| display_id.to_string())
                    },
                    route,
                    meta: if let Some(agent) = row.external_agent.as_ref() {
                        external_agent_meta_chips(row, agent)
                    } else if row.provider.is_none() {
                        vec![row.hint.clone()]
                    } else {
                        let mut chips = model_row_meta_chips(row);
                        if let Some((_, updated)) = humanized_release {
                            chips.push(updated);
                        }
                        if let Some(not_listed) = &row.not_listed {
                            chips.insert(
                                0,
                                tr(self.locale, MessageId::ModelPickerNotListed)
                                    .replace("{provider}", &not_listed.provider)
                                    .replace("{date}", &not_listed.checked),
                            );
                        }
                        if let Some(pin) = pin {
                            chips.insert(
                                0,
                                pin.label.clone().unwrap_or_else(|| {
                                    tr(self.locale, MessageId::ModelPickerPinnedChip).into_owned()
                                }),
                            );
                        }
                        chips
                    },
                    group,
                    group_scoped_by_route,
                    active: if let Some(agent) = row.external_agent.as_ref() {
                        self.initial_external_agent_id.as_deref() == Some(agent.agent_id.as_str())
                    } else {
                        self.initial_external_agent_id.is_none()
                            && row.id == self.initial_model
                            && model_row_matches_route(
                                row,
                                self.initial_provider,
                                &self.initial_provider_identity,
                            )
                    },
                    locked: !row.selectable,
                    dim: row.not_listed.is_some(),
                }
            })
            .collect();
        let custom = self
            .custom_model_row_for_visible(&visible)
            .filter(|(_, identity)| {
                self.provider_filter
                    .as_deref()
                    .is_none_or(|key| key == identity.key.as_str())
            });
        if let Some((model, provider)) = custom.as_ref() {
            rows.push(PaneRow {
                primary: model.clone(),
                route: provider
                    .compatibility()
                    .map(|row| row.label)
                    .unwrap_or(provider.key.as_str())
                    .to_string(),
                meta: vec![
                    if query.is_empty() {
                        "current (custom)"
                    } else {
                        "custom route"
                    }
                    .to_string(),
                ],
                ..PaneRow::default()
            });
        }
        *self.projection.borrow_mut() = Some(ModelPickerProjection {
            query: self.query.clone(),
            provider_filter: self.provider_filter.clone(),
            view: self.view,
            sort: self.sort,
            indices,
            rows,
            custom,
        });
    }

    fn visible_model_rows(&self) -> VisibleModelRows<'_> {
        self.ensure_projection();
        VisibleModelRows {
            catalog: &self.model_rows,
            indices: Ref::map(self.projection.borrow(), |projection| {
                projection.as_ref().unwrap().indices.as_slice()
            }),
        }
    }

    fn model_row_count(&self) -> usize {
        self.ensure_projection();
        self.projection.borrow().as_ref().unwrap().rows.len()
    }

    /// Resolve the currently highlighted row to a model id.
    fn resolved_model(&self) -> String {
        let rows = self.visible_model_rows();
        if self.selected_model_idx < rows.len() {
            return rows[self.selected_model_idx].id.clone();
        }
        self.custom_model_row()
            .map(|(model, _)| model)
            .unwrap_or_else(|| self.initial_model.clone())
    }

    fn selected_model_is_selectable(&self) -> bool {
        if matches!(
            self.purpose,
            ModelPickerPurpose::FleetRoute {
                allow_inherit: false,
                ..
            }
        ) && self.resolved_model() == "auto"
        {
            return false;
        }
        let rows = self.visible_model_rows();
        if let Some(row) = rows.get(self.selected_model_idx) {
            if let Some(agent) = row.external_agent.as_ref() {
                return agent.runnable;
            }
            return row.selectable
                && row.admitted_identity.as_ref().is_some_and(|identity| {
                    self.route_config.verify_provider_identity(identity).is_ok()
                });
        }
        self.custom_model_row().is_some_and(|(model, provider)| {
            codewhale_engine::provider_readiness::resolve_for_model(
                &self.route_config,
                &provider,
                &model,
                &self.provider_health,
            )
            .can_attempt()
        })
    }

    /// Feedback when Enter/apply is pressed on a locked (unauthenticated) model.
    /// Surfaces the readiness reason instead of a silent no-op, and routes the
    /// user toward provider authentication/setup when possible.
    fn explain_unselectable_selection(&mut self) -> ViewAction {
        let rows = self.visible_model_rows();
        let Some(row) = rows.get(self.selected_model_idx) else {
            return ViewAction::None;
        };
        if let Some(agent) = row.external_agent.as_ref() {
            let not_ready = tr(self.locale, MessageId::ModelPickerExternalAgentNotReady);
            let mut detail = agent
                .reason
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(not_ready.as_ref())
                .to_string();
            if agent.needs_update
                && let Some(upgrade) = agent
                    .upgrade
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                && !detail.contains(upgrade)
            {
                detail.push_str(&format!(" · {upgrade}"));
            } else if agent.state == "not_installed"
                && !agent.website.trim().is_empty()
                && !detail.contains(agent.website.trim())
            {
                detail.push_str(&format!(" · {}", agent.website.trim()));
            } else if agent.state == "installed"
                && !agent.needs_update
                && agent.reason_code.as_deref() != Some("adapter_missing")
                && let Some(login) = agent
                    .login
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                && !detail.contains(login)
            {
                let sign_in = tr(self.locale, MessageId::ModelPickerExternalAgentSignInHint)
                    .replace("{command}", login);
                detail.push_str(&format!(" · {sign_in}"));
            }
            let message = tr(
                self.locale,
                MessageId::ModelPickerExternalAgentBlockedNotice,
            )
            .replace("{agent}", &agent.agent_name)
            .replace("{reason}", &detail);
            drop(rows);
            self.notice = Some((message.clone(), StatusToastLevel::Warning));
            return ViewAction::Emit(ViewEvent::StatusToast {
                message,
                level: StatusToastLevel::Warning,
            });
        }
        let reason = if row.hint.trim().is_empty() {
            "This model is not available with the current provider credentials.".to_string()
        } else {
            row.hint.clone()
        };
        let route = row.provider_identity.as_deref().unwrap_or(
            row.provider
                .map(ProviderKind::as_str)
                .unwrap_or("unknown route"),
        );
        let message = format!(
            "! {route}/{} is locked — {reason}. Open /provider and select {route} to authenticate, then refresh.",
            row.id
        );
        // The ordinary setup wizard switches the session after auth. A
        // Fleet edit must keep that session route intact.
        if self.purpose != ModelPickerPurpose::Session {
            return ViewAction::Emit(ViewEvent::StatusToast {
                message,
                level: crate::tui::app::StatusToastLevel::Error,
            });
        }
        // Prefer opening provider setup so the user can remediate in one step.
        if let Some(identity) = row
            .admitted_identity
            .as_ref()
            .filter(|identity| self.route_config.verify_provider_identity(identity).is_ok())
        {
            return ViewAction::Emit(ViewEvent::ModelPickerNeedsAuth {
                identity: identity.clone(),
                model: row.id.clone(),
                reason: message,
            });
        }
        ViewAction::Emit(ViewEvent::StatusToast {
            message,
            level: crate::tui::app::StatusToastLevel::Error,
        })
    }

    /// Exact route identity of the highlighted row, when it names one.
    #[cfg(test)]
    fn resolved_provider_identity(&self) -> Option<String> {
        self.resolved_admitted_identity()
            .map(|identity| identity.key.to_string())
    }

    fn resolved_admitted_identity(&self) -> Option<codewhale_runtime::config::ProviderIdentity> {
        let rows = self.visible_model_rows();
        let identity = if let Some(row) = rows.get(self.selected_model_idx) {
            row.admitted_identity.clone()
        } else {
            self.custom_model_row().map(|(_, identity)| identity)
        }?;
        self.route_config.verify_provider_identity(&identity).ok()?;
        Some(identity)
    }

    fn resolved_provider(&self) -> Option<ProviderKind> {
        let rows = self.visible_model_rows();
        if self.selected_model_idx < rows.len() {
            return rows[self.selected_model_idx].provider;
        }
        self.custom_model_row()
            .map(|(_, identity)| identity.provider)
            .or(Some(self.initial_provider))
    }

    fn resolved_effort(&self) -> ReasoningEffort {
        let efforts = self.current_efforts();
        efforts[self
            .selected_effort_idx
            .min(efforts.len().saturating_sub(1))]
    }

    fn current_efforts(&self) -> Vec<ReasoningEffort> {
        if matches!(
            self.purpose,
            ModelPickerPurpose::FleetRoute {
                allow_inherit: false,
                ..
            }
        ) {
            return vec![ReasoningEffort::Auto];
        }
        if let ModelPickerPurpose::FleetRoute {
            initial_reasoning, ..
        }
        | ModelPickerPurpose::FleetProfileRoute {
            initial_reasoning, ..
        } = self.purpose
            && self.resolved_model() == "auto"
        {
            return vec![initial_reasoning.unwrap_or(ReasoningEffort::Auto)];
        }
        let provider = self.resolved_provider().unwrap_or(self.initial_provider);
        let model = self.resolved_model();
        let base_url = self.resolved_base_url_for_provider(provider, &model);
        let model_is_auto = model.trim().eq_ignore_ascii_case("auto");
        if !model_is_auto
            && provider == ProviderKind::OpenaiCodex
            && let Some(row) = self.visible_model_rows().get(self.selected_model_idx)
            && !row.metadata.codex_efforts.is_empty()
        {
            let mut efforts = vec![ReasoningEffort::Auto];
            for token in &row.metadata.codex_efforts {
                if let Some(effort) = ReasoningEffort::from_catalog_token(token)
                    && !efforts.contains(&effort)
                {
                    efforts.push(effort);
                }
            }
            if efforts.len() > 1 {
                return distinct_effective_efforts(efforts, provider, &base_url, &model);
            }
        }
        picker_efforts_for_route(provider, &base_url, &model, model_is_auto)
    }

    fn resolved_base_url_for_provider(&self, _provider: ProviderKind, model: &str) -> String {
        let Some(identity) = self.resolved_admitted_identity() else {
            return String::new();
        };
        codewhale_engine::route_runtime::resolve_runtime_route_for_identity(
            &self.route_config,
            &identity,
            Some(model),
        )
        .map(|route| route.candidate.endpoint().base_url.clone())
        .unwrap_or_else(|_| self.route_config.base_url_for_route(&identity))
    }

    fn custom_model_row(&self) -> Option<(String, codewhale_runtime::config::ProviderIdentity)> {
        self.ensure_projection();
        self.projection.borrow().as_ref().unwrap().custom.clone()
    }

    fn custom_model_row_for_visible(
        &self,
        visible_rows: &[&ModelPickerRow],
    ) -> Option<(String, codewhale_runtime::config::ProviderIdentity)> {
        let query = self.query.trim();
        if query.is_empty() {
            return self
                .show_custom_model_row
                .then(|| self.initial_identity.clone())
                .flatten()
                .map(|identity| (self.initial_model.clone(), identity));
        }
        if let Some((provider, model)) = self.provider_qualified_custom_query(query) {
            if visible_rows.iter().any(|row| {
                row.admitted_identity.as_ref() == Some(&provider) && row.id == model.trim()
            }) {
                return None;
            }
            if self.provider_accepts_custom_model(&provider, &model) {
                return Some((model, provider));
            }
            return None;
        }
        if !self.active_accepts_custom_model_ids {
            return None;
        }
        if visible_rows.iter().any(|row| {
            row.admitted_identity.as_ref() == self.initial_identity.as_ref() && row.id == query
        }) {
            return None;
        }
        self.initial_identity
            .clone()
            .map(|identity| (query.to_string(), identity))
    }

    fn provider_qualified_custom_query(
        &self,
        query: &str,
    ) -> Option<(codewhale_runtime::config::ProviderIdentity, String)> {
        for (provider_key, model) in provider_query_splits(query) {
            let Ok(provider) = self.route_config.legacy_selection_identity(provider_key) else {
                continue;
            };
            if Some(&provider) != self.initial_identity.as_ref()
                && !self.view.browses_all_providers()
                && !self.configured_providers.contains(&provider)
            {
                continue;
            }
            let model = model.trim();
            if model.is_empty() {
                continue;
            }
            return Some((provider, model.to_string()));
        }
        None
    }

    fn provider_accepts_custom_model(
        &self,
        identity: &codewhale_runtime::config::ProviderIdentity,
        model: &str,
    ) -> bool {
        (Some(identity) == self.initial_identity.as_ref() && self.active_accepts_custom_model_ids)
            || (Some(identity) != self.initial_identity.as_ref()
                && self
                    .route_config
                    .model_ids_pass_through_for_provider(identity))
            || codewhale_config::route::resolve_model(identity.provider, model, None).is_ok()
    }

    fn clamp_model_selection(&mut self) {
        let count = self.model_row_count();
        if count == 0 {
            self.selected_model_idx = 0;
        } else if self.selected_model_idx >= count {
            self.selected_model_idx = count - 1;
        }
    }

    fn update_query(&mut self, next: String) {
        self.query = next;
        self.selected_model_idx = 0;
        self.clamp_model_selection();
        self.select_effort_for_current_model();
    }

    fn select_effort_for_current_model(&mut self) {
        let provider = self.resolved_provider().unwrap_or(self.initial_provider);
        let model = self.resolved_model();
        let model_is_auto = model.trim().eq_ignore_ascii_case("auto");
        let base_url = self.resolved_base_url_for_provider(provider, &model);
        let normalized = normalize_picker_effort(
            self.selected_effort_request,
            provider,
            &base_url,
            &model,
            model_is_auto,
        );
        self.selected_effort_idx = self
            .current_efforts()
            .iter()
            .position(|candidate| *candidate == normalized)
            .unwrap_or_else(|| {
                default_picker_effort_idx(provider, &base_url, &model, model_is_auto)
            });
        self.select_context_for_current_model();
    }

    fn select_context_for_current_model(&mut self) {
        let model = self.resolved_model();
        let per_model = self.resolved_admitted_identity().and_then(|identity| {
            self.route_config
                .model_context_windows_for(&identity)
                .and_then(|windows| windows.get(model.trim()).copied())
        });
        self.initial_context_override = per_model;
        self.custom_context_error = None;
        match per_model {
            None => {
                self.selected_context_idx = 0;
                self.custom_context_input.clear();
            }
            Some(tokens) => {
                if let Some(pos) = CONTEXT_CHOICES
                    .iter()
                    .position(|choice| *choice == ContextChoice::Tokens(tokens))
                {
                    self.selected_context_idx = pos;
                    self.custom_context_input.clear();
                } else {
                    self.selected_context_idx = CONTEXT_CHOICES.len() - 1;
                    self.custom_context_input = tokens.to_string();
                }
            }
        }
    }

    fn can_edit_context(&self) -> bool {
        if self.purpose != ModelPickerPurpose::Session {
            return false;
        }
        if self
            .visible_model_rows()
            .get(self.selected_model_idx)
            .is_some_and(|row| row.external_agent.is_some())
        {
            return false;
        }
        let model = self.resolved_model();
        !model.trim().is_empty() && !model.trim().eq_ignore_ascii_case("auto")
    }

    fn editing_custom_context(&self) -> bool {
        self.focus == Pane::Context
            && CONTEXT_CHOICES.get(self.selected_context_idx) == Some(&ContextChoice::Custom)
    }

    fn selected_context_override(&self) -> Result<Option<u32>, String> {
        match CONTEXT_CHOICES
            .get(self.selected_context_idx)
            .copied()
            .unwrap_or(ContextChoice::Auto)
        {
            ContextChoice::Auto => Ok(None),
            ContextChoice::Tokens(tokens) => Ok(Some(tokens)),
            ContextChoice::Custom
                if self.initial_context_override.is_some_and(|tokens| {
                    self.custom_context_input.trim() == tokens.to_string()
                }) =>
            {
                Ok(self.initial_context_override)
            }
            ContextChoice::Custom => {
                codewhale_command_contract::outcome::parse_context_window_limit(
                    &self.custom_context_input,
                )
                .map(Some)
            }
        }
    }

    fn resolved_context_override_change(&mut self) -> Result<Option<Option<u32>>, ()> {
        if !self.can_edit_context() {
            return Ok(None);
        }
        let choice = CONTEXT_CHOICES
            .get(self.selected_context_idx)
            .copied()
            .unwrap_or(ContextChoice::Auto);
        if choice == ContextChoice::Custom && self.custom_context_input.trim().is_empty() {
            self.custom_context_error =
                Some("Enter a token count (e.g. 1000000, 1m, 272k) or choose auto.".to_string());
            return Err(());
        }
        match self.selected_context_override() {
            Ok(next) => {
                self.custom_context_error = None;
                Ok((next != self.initial_context_override).then_some(next))
            }
            Err(err) => {
                self.custom_context_error = Some(err);
                Err(())
            }
        }
    }

    /// Both panes rotate rather than stop at the ends. Thinking is four to six
    /// rows, so a hard stop at the bottom reads as a dead key rather than as a
    /// boundary; the model list wraps for the same reason.
    fn move_up(&mut self) -> bool {
        match self.focus {
            Pane::Model => {
                let count = self.model_row_count();
                if count == 0 {
                    return false;
                }
                self.selected_model_idx = wrapping_prev(self.selected_model_idx, count);
                self.select_effort_for_current_model();
                true
            }
            Pane::Effort => {
                let count = self.current_efforts().len();
                if count == 0 {
                    return false;
                }
                self.selected_effort_idx = wrapping_prev(self.selected_effort_idx, count);
                self.selected_effort_request = self.resolved_effort();
                true
            }
            Pane::Context => {
                let count = CONTEXT_CHOICES.len();
                self.selected_context_idx = wrapping_prev(self.selected_context_idx, count);
                self.custom_context_error = None;
                true
            }
        }
    }

    fn move_down(&mut self) -> bool {
        match self.focus {
            Pane::Model => {
                let count = self.model_row_count();
                if count == 0 {
                    return false;
                }
                self.selected_model_idx = wrapping_next(self.selected_model_idx, count);
                self.select_effort_for_current_model();
                true
            }
            Pane::Effort => {
                let count = self.current_efforts().len();
                if count == 0 {
                    return false;
                }
                self.selected_effort_idx = wrapping_next(self.selected_effort_idx, count);
                self.selected_effort_request = self.resolved_effort();
                true
            }
            Pane::Context => {
                let count = CONTEXT_CHOICES.len();
                self.selected_context_idx = wrapping_next(self.selected_context_idx, count);
                self.custom_context_error = None;
                true
            }
        }
    }

    /// Apply one [`list_nav`](codewhale_tui_kit::list_nav) motion (#6290), returning
    /// whether it was consumed. Steps wrap; pages travel [`MODEL_PAGE`] rows
    /// and clamp. The region axis toggles between the model and effort panes.
    fn apply_motion(&mut self, motion: codewhale_tui_kit::list_nav::Motion) -> bool {
        use codewhale_tui_kit::list_nav::Motion;
        if matches!(motion, Motion::RegionPrev | Motion::RegionNext) {
            if self.can_edit_effort() || self.can_edit_context() {
                if motion == Motion::RegionPrev {
                    self.toggle_focus_reverse();
                } else {
                    self.toggle_focus();
                }
            }
            return true;
        }
        let (current, len) = match self.focus {
            Pane::Model => (self.selected_model_idx, self.model_row_count()),
            Pane::Effort => (self.selected_effort_idx, self.current_efforts().len()),
            Pane::Context => (self.selected_context_idx, CONTEXT_CHOICES.len()),
        };
        if len == 0 {
            return false;
        }
        let Some(next) = codewhale_tui_kit::list_nav::apply(current, len, MODEL_PAGE, motion)
        else {
            return false;
        };
        match self.focus {
            Pane::Model => {
                self.selected_model_idx = next;
                self.select_effort_for_current_model();
            }
            Pane::Effort => {
                self.selected_effort_idx = next;
                self.selected_effort_request = self.resolved_effort();
            }
            Pane::Context => {
                self.selected_context_idx = next;
                self.custom_context_error = None;
            }
        }
        true
    }

    fn toggle_focus(&mut self) {
        self.focus = match self.focus {
            Pane::Model if self.can_edit_effort() => Pane::Effort,
            Pane::Model if self.can_edit_context() => Pane::Context,
            Pane::Effort if self.can_edit_context() => Pane::Context,
            Pane::Effort | Pane::Context | Pane::Model => Pane::Model,
        };
    }

    fn toggle_focus_reverse(&mut self) {
        self.focus = match self.focus {
            Pane::Model if self.can_edit_context() => Pane::Context,
            Pane::Model if self.can_edit_effort() => Pane::Effort,
            Pane::Context if self.can_edit_effort() => Pane::Effort,
            Pane::Effort | Pane::Context | Pane::Model => Pane::Model,
        };
    }

    fn broaden_search(&self) -> bool {
        self.provider_filter.is_some()
            && !self.query.trim().is_empty()
            && self.model_row_count() == 0
    }

    fn toggle_view(&mut self) {
        if self.broaden_search() {
            self.set_provider_filter(None);
            return;
        }
        self.view = self.view.next();
        self.selected_model_idx = 0;
        self.clamp_model_selection();
        self.select_effort_for_current_model();
    }

    fn build_event_with_startup_default(
        &self,
        save_as_startup_default: bool,
        context_window_override: Option<Option<u32>>,
    ) -> ViewEvent {
        ViewEvent::ModelPickerApplied {
            model: self.resolved_model(),
            identity: self.resolved_admitted_identity(),
            route_selection: self
                .visible_model_rows()
                .get(self.selected_model_idx)
                .and_then(|row| row.route_selection.clone()),
            effort: self.selected_effort_request,
            previous_model: self.previous_model.clone(),
            previous_effort: self.initial_effort,
            context_window_override,
            save_as_startup_default,
        }
    }

    /// The event Enter (or the startup-default chord) emits, by purpose. A
    /// Fleet row gets its absolute route — provider resolved, `Custom` named
    /// by its exact identity — and has no startup default to save.
    fn build_apply_event(&self, save_as_startup_default: bool) -> ViewEvent {
        let context_window_override = if self.can_edit_context() {
            self.selected_context_override()
                .ok()
                .and_then(|next| (next != self.initial_context_override).then_some(next))
        } else {
            None
        };
        let (initial_reasoning, allow_inherit) = match self.purpose {
            ModelPickerPurpose::Session => {
                if let Some(agent) = self
                    .visible_model_rows()
                    .get(self.selected_model_idx)
                    .and_then(|row| row.external_agent.as_ref())
                {
                    return ViewEvent::ExternalAgentSelected {
                        agent_id: agent.agent_id.clone(),
                        agent_name: agent.agent_name.clone(),
                    };
                }
                return self.build_event_with_startup_default(
                    save_as_startup_default,
                    context_window_override,
                );
            }
            ModelPickerPurpose::FleetRoute {
                initial_reasoning,
                allow_inherit,
                ..
            } => (initial_reasoning, allow_inherit),
            ModelPickerPurpose::FleetProfileRoute {
                initial_reasoning, ..
            } => (initial_reasoning, true),
        };
        let captured = self.resolved_admitted_identity();
        let provider = captured
            .as_ref()
            .map_or(self.initial_provider, |identity| identity.provider);
        let provider_id = captured.as_ref().map(|identity| identity.key.to_string());
        let model = self.resolved_model();
        let reasoning = if !allow_inherit {
            None
        } else if model == "auto" || self.selected_effort_request == self.initial_effort {
            initial_reasoning
        } else {
            Some(self.selected_effort_request)
        };
        match self.purpose {
            ModelPickerPurpose::FleetRoute {
                target, editor_id, ..
            } => ViewEvent::FleetRoutePicked {
                target,
                editor_id,
                provider,
                provider_id,
                model,
                reasoning,
            },
            ModelPickerPurpose::FleetProfileRoute { editor_id, .. } => {
                ViewEvent::FleetProfileRoutePicked {
                    editor_id,
                    provider,
                    provider_id,
                    model,
                    reasoning,
                }
            }
            ModelPickerPurpose::Session => unreachable!("session handled above"),
        }
    }

    /// Footer label for Enter: apply to the session, or assign to a Fleet row.
    fn apply_action_id(&self) -> MessageId {
        match self.purpose {
            ModelPickerPurpose::Session => MessageId::PickerActionApply,
            ModelPickerPurpose::FleetRoute { .. }
            | ModelPickerPurpose::FleetProfileRoute { .. } => MessageId::PickerActionAssignRoute,
        }
    }

    fn can_edit_effort(&self) -> bool {
        if self
            .visible_model_rows()
            .get(self.selected_model_idx)
            .is_some_and(|row| row.external_agent.is_some())
        {
            return false;
        }
        match self.purpose {
            ModelPickerPurpose::Session => true,
            ModelPickerPurpose::FleetProfileRoute { .. } => self.resolved_model() != "auto",
            // Shortlisted rows pin a model only; inherited routes retain
            // their existing reasoning until a concrete model is selected.
            ModelPickerPurpose::FleetRoute { allow_inherit, .. } => {
                allow_inherit && self.resolved_model() != "auto"
            }
        }
    }

    fn set_sort(&mut self, sort: Option<ModelSort>) {
        let selected = self
            .visible_model_rows()
            .indices
            .get(self.selected_model_idx)
            .copied();
        let was_custom = selected.is_none() && self.custom_model_row().is_some();
        self.sort = sort;
        self.last_mouse_selected = None;
        self.ensure_projection();
        if let Some(selected) = selected {
            let position = self
                .visible_model_rows()
                .indices
                .iter()
                .position(|index| *index == selected);
            if let Some(position) = position {
                self.selected_model_idx = position;
            }
        } else if was_custom {
            let visible_len = self.visible_model_rows().len();
            self.selected_model_idx = visible_len;
        }
        self.clamp_model_selection();
        self.select_effort_for_current_model();
    }

    fn sort_column(&mut self, column: ModelSortColumn) {
        let descending = self
            .sort
            .is_some_and(|sort| sort.column == column && !sort.descending);
        self.set_sort(Some(ModelSort { column, descending }));
    }

    fn cycle_sort(&mut self) {
        use ModelSortColumn::{Context, Model, Provider};
        let next = match self.sort {
            None => Some(ModelSort {
                column: Model,
                descending: false,
            }),
            Some(ModelSort {
                column,
                descending: false,
            }) => Some(ModelSort {
                column,
                descending: true,
            }),
            Some(ModelSort {
                column: Model,
                descending: true,
            }) => Some(ModelSort {
                column: Provider,
                descending: false,
            }),
            Some(ModelSort {
                column: Provider,
                descending: true,
            }) => Some(ModelSort {
                column: Context,
                descending: false,
            }),
            Some(ModelSort {
                column: Context,
                descending: true,
            }) => None,
        };
        self.set_sort(next);
    }

    fn effective_view(&self) -> ModelListView {
        if self.view == ModelListView::Configured
            && self
                .sort
                .is_some_and(|sort| sort.column == ModelSortColumn::Provider)
        {
            ModelListView::Catalog
        } else {
            self.view
        }
    }

    pub(crate) fn intended_model(
        &self,
        identity: &codewhale_runtime::config::ProviderIdentity,
    ) -> Option<String> {
        let rows = self.visible_model_rows();
        let row = rows.get(self.selected_model_idx)?;
        (self.purpose == ModelPickerPurpose::Session
            && row.admitted_identity.as_ref() == Some(identity))
        .then(|| row.id.clone())
    }

    pub(crate) fn browse_provider(
        &mut self,
        identity: &codewhale_runtime::config::ProviderIdentity,
        preferred: Option<&str>,
    ) {
        self.view = ModelListView::Catalog;
        self.query.clear();
        self.set_provider_filter(Some(identity.key.to_string()));
        let preferred = preferred.or_else(|| {
            (self.initial_identity.as_ref() == Some(identity))
                .then_some(self.initial_model.as_str())
        });
        let index = {
            let rows = self.visible_model_rows();
            rows.iter()
                .position(|row| row.selectable && Some(row.id.as_str()) == preferred)
                .or_else(|| rows.iter().position(|row| row.selectable))
        };
        self.selected_model_idx = index.unwrap_or(0);
        self.select_effort_for_current_model();
    }

    fn cycle_provider_filter(&mut self) {
        let choices = self.provider_filter_choices();
        let next = match self.provider_filter.as_deref() {
            None => choices.first().cloned(),
            Some(current) => choices
                .iter()
                .position(|key| key == current)
                .and_then(|index| choices.get(index + 1).cloned()),
        };
        self.set_provider_filter(next);
    }

    fn provider_filter_choices(&self) -> Vec<String> {
        let mut keys: Vec<String> = self
            .model_rows
            .iter()
            .filter(|row| model_row_visible_in_view(row, self.effective_view()))
            .filter_map(row_provider_filter_key)
            .collect();
        keys.sort();
        keys.dedup();
        keys.sort_by_cached_key(|key| (provider_filter_label(key).to_lowercase(), key.clone()));
        keys
    }

    fn set_provider_filter(&mut self, next: Option<String>) {
        if self.provider_filter == next {
            return;
        }
        self.provider_filter = next;
        self.selected_model_idx = 0;
        self.clamp_model_selection();
        self.select_effort_for_current_model();
    }

    fn render_sort_columns(&self, area: Rect, buf: &mut Buffer, columns: ModelRowColumns) {
        let label = |name: &str, column| match self.sort.filter(|sort| sort.column == column) {
            Some(sort) => format!("{name} {}", if sort.descending { "↓" } else { "↑" }),
            None => name.to_string(),
        };
        let row = PaneRow {
            primary: label("Model", ModelSortColumn::Model),
            route: label("Provider", ModelSortColumn::Provider),
            meta: vec![label("Context", ModelSortColumn::Context)],
            ..PaneRow::default()
        };
        let style = Style::default().fg(palette::TEXT_MUTED).bold();
        Paragraph::new(Line::from(picker_row_spans(
            &row,
            " ",
            " ",
            usize::from(area.width),
            columns,
            style,
            style,
            style,
        )))
        .render(area, buf);
        let fitted = columns.resolve(usize::from(area.width));
        let mut x = usize::from(area.x) + ROW_PREFIX_WIDTH;
        let right = usize::from(area.right());
        for (width, column) in [
            (fitted.primary, ModelSortColumn::Model),
            (fitted.route, ModelSortColumn::Provider),
            (fitted.meta, ModelSortColumn::Context),
        ] {
            if width > 0 {
                if x < right {
                    self.column_hitboxes.borrow_mut().push((
                        Rect::new(x as u16, area.y, width.min(right - x) as u16, 1),
                        column,
                    ));
                }
                x += width + COLUMN_GAP;
            }
        }
    }

    fn render_pane(
        &self,
        area: Rect,
        buf: &mut Buffer,
        title: &str,
        rows: &[PaneRow],
        state: PaneRenderState,
    ) {
        self.pane_hitboxes.borrow_mut().push((area, state.pane));
        if area.height == 1 && !state.focused {
            let summary = rows.get(state.selected).map_or_else(
                || title.to_string(),
                |row| format!("{title}: {}", row.primary),
            );
            Paragraph::new(codewhale_tui_kit::ui_text::semantic_truncate(
                &summary,
                usize::from(area.width),
            ))
            .style(Style::default().fg(palette::TEXT_MUTED))
            .render(area, buf);
            if !rows.is_empty() {
                self.row_hitboxes
                    .borrow_mut()
                    .push((area, state.pane, state.selected));
            }
            return;
        }
        let header_height = if state.pane == Pane::Model && area.height >= 5 {
            2
        } else {
            1
        };
        let mut controls = Vec::new();
        let mut status = Vec::new();
        let mut right = 2u16;
        let mut control_row = 0u16;
        if state.pane == Pane::Model
            && area.height >= header_height + 3
            && state.selected < rows.len()
        {
            let highlighted = self.visible_model_rows();
            let model = highlighted.get(state.selected);
            if rows[state.selected].active {
                status.push(tr(self.locale, MessageId::ModelPickerSectionCurrent));
            }
            let pinned = model.is_some_and(|row| pin_for_row(&self.personal_pins, row).is_some());
            if pinned {
                status.push(tr(self.locale, MessageId::ModelPickerPinnedChip));
            }
            let startup = self
                .startup_route
                .as_ref()
                .is_some_and(|(provider, model)| {
                    self.resolved_admitted_identity()
                        .is_some_and(|identity| identity.key.as_str() == provider)
                        && self.resolved_model() == *model
                });
            if startup && self.purpose == ModelPickerPurpose::Session {
                status.push(tr(self.locale, MessageId::ConfigFactStartup));
            }
            let mut button = |action, key, label| {
                let text = format!(" {key} {} ", tr(self.locale, label));
                let width = u16::try_from(unicode_width::UnicodeWidthStr::width(text.as_str()))
                    .unwrap_or(u16::MAX);
                if right > 2 && right.saturating_add(width) > area.width.saturating_sub(1) {
                    control_row += 1;
                    right = 2;
                }
                let width = width.min(area.width.saturating_sub(right + 1));
                if width > 0 {
                    controls.push((action, right, control_row, width, text));
                    right = right.saturating_add(width + 1);
                }
            };
            if self.highlighted_route().is_some() {
                button(
                    ModelRowAction::Pin,
                    if self.query.is_empty() {
                        "⇧P"
                    } else {
                        "Ctrl+P"
                    },
                    if pinned {
                        MessageId::PickerActionUnpin
                    } else {
                        MessageId::PickerActionPin
                    },
                );
            }
            if self.purpose == ModelPickerPurpose::Session
                && model.is_none_or(|row| row.external_agent.is_none())
                && self.selected_model_is_selectable()
            {
                button(
                    ModelRowAction::Startup,
                    if self.query.is_empty() {
                        "⇧D"
                    } else {
                        "Alt+D"
                    },
                    MessageId::PickerActionSetStartup,
                );
            }
        }
        let controls_height = controls.last().map_or(0, |(_, _, row, _, _)| row + 1);
        let status_height =
            u16::from(!status.is_empty() && area.height >= header_height + controls_height + 2);
        let visible_height = usize::from(
            area.height
                .saturating_sub(header_height + controls_height + status_height),
        );
        let (start, end) = pane_row_window(state.selected, rows, visible_height);
        let title_badge = if rows.len() > visible_height && visible_height > 0 {
            if start + 1 == end {
                format!("{}/{}", end, rows.len())
            } else {
                format!("{}-{}/{}", start + 1, end, rows.len())
            }
        } else {
            String::new()
        };
        let accent = active_modal_accent_color();
        let title_area = Rect { height: 1, ..area };
        let mut title_spans = vec![
            Span::styled(
                if state.focused {
                    format!(" {} ", codewhale_tui_kit::glyphs::SELECTION)
                } else {
                    "   ".to_string()
                },
                Style::default().fg(accent),
            ),
            Span::styled(
                title.to_string(),
                Style::default()
                    .fg(if state.focused {
                        accent
                    } else {
                        palette::TEXT_MUTED
                    })
                    .bold(),
            ),
        ];
        if !title_badge.is_empty() {
            title_spans.push(Span::styled(
                format!("  {title_badge}"),
                Style::default().fg(palette::TEXT_DIM),
            ));
        }
        Paragraph::new(Line::from(title_spans)).render(title_area, buf);
        let raw_inner = Rect {
            y: area.y.saturating_add(header_height),
            height: area.height.saturating_sub(header_height),
            ..area
        };
        let inner = render_panel_scroll_rail(
            raw_inner,
            buf,
            rows.len(),
            start,
            visible_height,
            state.focused,
        );

        let mut columns = ModelRowColumns::for_rows(rows);
        if header_height == 2 {
            columns.primary = columns.primary.max(7);
            columns.route = columns.route.max(10);
            columns.meta = columns.meta.max(9);
            self.render_sort_columns(Rect::new(inner.x, area.y + 1, inner.width, 1), buf, columns);
        }

        let mut lines = Vec::with_capacity(end.saturating_sub(start));
        let pane_height = usize::from(inner.height);
        for (idx, row) in rows.iter().enumerate().skip(start).take(end - start) {
            if lines.len() >= pane_height {
                break;
            }
            let is_selected = idx == state.selected;
            let locked = row.locked;
            let focused = is_selected && state.focused;
            let pointer = codewhale_tui_kit::glyphs::selection_marker(focused);
            let status_glyph = if locked {
                codewhale_tui_kit::glyphs::ATTENTION
            } else if row.active {
                codewhale_tui_kit::glyphs::CURRENT
            } else {
                " "
            };
            let hovered = self.hovered_row == Some((state.pane, idx)) && !focused;
            let label_style = if focused {
                menu_style::selected_row_style().bold().underlined()
            } else if hovered {
                menu_style::hovered_row_style().fg(if locked {
                    palette::TEXT_MUTED
                } else {
                    palette::TEXT_PRIMARY
                })
            } else if is_selected {
                Style::default()
                    .fg(palette::TEXT_PRIMARY)
                    .bg(palette::SURFACE_ELEVATED)
            } else if locked || row.dim {
                Style::default()
                    .fg(palette::TEXT_MUTED)
                    .add_modifier(Modifier::DIM)
            } else {
                Style::default().fg(palette::TEXT_PRIMARY)
            };
            let route_style = if focused {
                menu_style::selected_row_bg_style().fg(palette::SELECTION_TEXT)
            } else if locked || row.dim {
                label_style.fg(palette::TEXT_MUTED)
            } else if hovered {
                menu_style::hovered_row_style().fg(accent)
            } else if is_selected {
                Style::default().fg(accent).bg(palette::SURFACE_ELEVATED)
            } else {
                Style::default().fg(palette::TEXT_SOFT)
            };
            let hint_style = if focused {
                menu_style::selected_row_bg_style().fg(palette::SELECTION_TEXT)
            } else if locked || row.dim {
                label_style.fg(palette::TEXT_MUTED)
            } else if hovered {
                menu_style::hovered_row_style().fg(palette::TEXT_MUTED)
            } else if is_selected {
                Style::default()
                    .fg(palette::TEXT_MUTED)
                    .bg(palette::SURFACE_ELEVATED)
            } else {
                Style::default().fg(palette::TEXT_MUTED)
            };
            if group_header_before(rows, idx) && visible_height > 1 {
                lines.push(Line::from(Span::styled(
                    format!("  {}", row.group.as_deref().unwrap_or_default()),
                    Style::default().fg(palette::TEXT_MUTED).bold(),
                )));
                if lines.len() >= pane_height {
                    break;
                }
            }
            let row_y = inner.y.saturating_add(lines.len() as u16);
            self.row_hitboxes.borrow_mut().push((
                Rect::new(inner.x, row_y, inner.width, 1),
                state.pane,
                idx,
            ));
            if focused || hovered || is_selected {
                buf.set_style(Rect::new(inner.x, row_y, inner.width, 1), label_style);
            }
            let spans = picker_row_spans(
                row,
                pointer,
                status_glyph,
                usize::from(inner.width),
                columns,
                label_style,
                route_style,
                hint_style,
            );
            lines.push(
                Line::from(spans).style(if focused || hovered || is_selected {
                    label_style
                } else {
                    Style::default()
                }),
            );
            if is_selected {
                if status_height > 0 {
                    lines.push(Line::styled(
                        format!(
                            "  {}",
                            status
                                .iter()
                                .map(|label| label.as_ref())
                                .collect::<Vec<_>>()
                                .join(" · ")
                        ),
                        Style::default().fg(palette::TEXT_SOFT),
                    ));
                }
                let first = lines.len();
                for _ in 0..controls_height {
                    lines.push(Line::default());
                }
                for (action, x, row, width, text) in &controls {
                    let line = &mut lines[first + usize::from(*row)];
                    let gap = usize::from(*x).saturating_sub(line.width());
                    line.spans.push(Span::raw(" ".repeat(gap)));
                    let style = if self.hovered_action == Some(*action) {
                        menu_style::hovered_row_style().fg(accent).underlined()
                    } else {
                        Style::default().fg(accent).bg(palette::SURFACE_ELEVATED)
                    };
                    line.spans.push(Span::styled(text.clone(), style.bold()));
                    self.model_action_hits.borrow_mut().push((
                        Rect::new(inner.x + x, inner.y + first as u16 + row, *width, 1),
                        *action,
                    ));
                }
            }
        }
        if rows.is_empty() {
            let message = if self.query.is_empty() {
                tr(self.locale, MessageId::RouteNoModels).into_owned()
            } else {
                tr(self.locale, MessageId::ExtensionsNoMatches).replace("{query}", &self.query)
            };
            lines.push(Line::from(Span::styled(
                format!("  {message}"),
                Style::default().fg(palette::TEXT_PRIMARY).bold(),
            )));
            if !self.query.is_empty() && pane_height >= 3 {
                lines.push(Line::from(Span::styled(
                    if state.pane == Pane::Model && self.broaden_search() {
                        format!(
                            "  Esc · {}",
                            tr(self.locale, MessageId::RouteActionSearchAnyModel)
                        )
                    } else {
                        format!("  {}", tr(self.locale, MessageId::ModelPickerFilterHint))
                    },
                    Style::default().fg(palette::TEXT_MUTED),
                )));
            }
        }
        if lines.len() > usize::from(inner.height) {
            lines.truncate(usize::from(inner.height));
        }
        Paragraph::new(lines).render(inner, buf);
    }
}

fn group_header_before(rows: &[PaneRow], index: usize) -> bool {
    let row = &rows[index];
    row.group.as_deref().is_some_and(|group| {
        !group.trim().is_empty()
            && rows.get(index.wrapping_sub(1)).is_none_or(|previous| {
                previous.group.as_deref() != Some(group)
                    || (row.group_scoped_by_route && previous.route != row.route)
            })
    })
}

fn pane_row_window(selected: usize, rows: &[PaneRow], height: usize) -> (usize, usize) {
    if rows.is_empty() || height == 0 {
        return (0, 0);
    }
    let selected = selected.min(rows.len() - 1);
    let cost = |index| 1 + usize::from(height > 1 && group_header_before(rows, index));
    // Keep the selection near the middle, counting actual painted lines.
    let mut start = selected;
    let mut above = 0;
    while start > 0 && above + cost(start - 1) <= height.saturating_sub(cost(selected)) / 2 {
        start -= 1;
        above += cost(start);
    }
    let mut end = start;
    let mut used = 0;
    while end < rows.len() && used + cost(end) <= height {
        used += cost(end);
        end += 1;
    }
    // Fill the space above when we reach the end of the list.
    while start > 0 && used + cost(start - 1) <= height {
        start -= 1;
        used += cost(start);
    }
    (start, end)
}

/// Widest Thinking row plus its marker: `max  (extra-high reasoning)`.
const EFFORT_PANE_WIDTH: u16 = 30;

/// Give the model list the width the Thinking pane cannot use.
///
/// The generic list/detail split caps the list at 52 columns and hands the
/// remainder to the detail pane. Thinking rows are a fixed, short vocabulary,
/// so on a wide terminal most of the row went to a pane with nothing to put
/// there while the model rows — which carry the id, route and metadata that
/// tell near-identical routes apart — were squeezed into half a screen.
fn widen_model_pane(layout: ListDetailLayout) -> ListDetailLayout {
    if layout.stacked {
        return layout;
    }
    let gap = layout
        .detail
        .x
        .saturating_sub(layout.list.x.saturating_add(layout.list.width));
    let total = layout.list.width + gap + layout.detail.width;
    let detail_width = layout.detail.width.min(EFFORT_PANE_WIDTH);
    let list_width = total.saturating_sub(gap + detail_width);
    ListDetailLayout {
        list: Rect {
            width: list_width,
            ..layout.list
        },
        detail: Rect {
            x: layout.list.x + list_width + gap,
            width: detail_width,
            ..layout.detail
        },
        stacked: false,
    }
}

/// One rendered row in either picker pane, split into the columns the row is
/// laid out from.
///
/// Model rows fill all three: the wire id (`primary`), the route identity that
/// separates same-named models on different endpoints (`route`), and the facts
/// that actually vary between neighbouring rows (`meta`). Thinking-effort rows
/// leave `route` empty and keep their descriptive `meta`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct PaneRow {
    primary: String,
    route: String,
    meta: Vec<String>,
    group: Option<String>,
    group_scoped_by_route: bool,
    active: bool,
    locked: bool,
    dim: bool,
}

impl PaneRow {
    fn effort(primary: String, meta: String) -> Self {
        Self {
            primary,
            route: String::new(),
            meta: if meta.is_empty() {
                Vec::new()
            } else {
                vec![meta]
            },
            group: None,
            group_scoped_by_route: true,
            active: false,
            locked: false,
            dim: false,
        }
    }

    fn meta_width(&self) -> usize {
        self.meta
            .iter()
            .map(|chip| unicode_width::UnicodeWidthStr::width(chip.as_str()))
            .sum::<usize>()
            + self.meta.len().saturating_sub(1) * 3
    }
}

/// Per-page column offsets for a picker pane.
///
/// Rows used to render as `label  (one long parenthesised hint)`, which meant
/// the hint was dropped whole whenever it did not fit — and at every real
/// terminal width it never fit, so a dozen DeepSeek routes all rendered as
/// nothing but their near-identical ids. Fixed columns fix that: each field
/// gets a measured share of the row and is truncated on its own, so the
/// distinguishing token is always on screen at a predictable offset.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct ModelRowColumns {
    primary: usize,
    route: usize,
    meta: usize,
}

const ROW_PREFIX_WIDTH: usize = 5;
/// Blank cells between two columns.
const COLUMN_GAP: usize = 2;
/// Below this a route column tells the user nothing, so the space goes to the
/// id instead.
const MIN_ROUTE_WIDTH: usize = 6;
/// Below this the metadata column cannot hold even a context-window token.
const MIN_META_WIDTH: usize = 4;

impl ModelRowColumns {
    /// Measure the natural width each column wants, over the supplied rows.
    fn for_rows(rows: &[PaneRow]) -> Self {
        let widest = |pick: fn(&PaneRow) -> usize| rows.iter().map(pick).max().unwrap_or(0);
        Self {
            primary: widest(|row| unicode_width::UnicodeWidthStr::width(row.primary.as_str())),
            route: widest(|row| unicode_width::UnicodeWidthStr::width(row.route.as_str())),
            meta: widest(PaneRow::meta_width),
        }
    }

    /// Fit the measured widths into the width actually available.
    ///
    /// When everything fits, every column keeps its natural width. When it does
    /// not, the scarce space is divided rather than handed to whichever column
    /// comes first: the id used to take everything and the metadata was dropped
    /// whole, which is precisely how a dozen near-identical routes ended up
    /// rendering as nothing but their shared prefix.
    fn resolve(self, width: usize) -> Self {
        let available = width.saturating_sub(ROW_PREFIX_WIDTH);
        if available == 0 {
            return Self::default();
        }
        let gaps = COLUMN_GAP * (usize::from(self.route > 0) + usize::from(self.meta > 0));
        let content = available.saturating_sub(gaps);
        if content == 0 {
            return Self {
                primary: available,
                route: 0,
                meta: 0,
            };
        }
        if self.primary + self.route + self.meta <= content {
            return self;
        }
        // With no route column there is nothing to protect from a long id, so
        // the id keeps its natural width and the trailing metadata yields — a
        // clipped model id is worse than a hidden hint.
        if self.route == 0 {
            let primary = self.primary.min(content);
            let meta = self.meta.min(content.saturating_sub(primary));
            return Self {
                primary,
                route: 0,
                meta: if meta < MIN_META_WIDTH { 0 } else { meta },
            };
        }

        // Floors first, so no column that has something to say disappears
        // entirely; then each takes the smaller of its natural width and its
        // share. Metadata is the densest per column and gets the tightest cap.
        let mut meta = if self.meta == 0 {
            0
        } else {
            self.meta
                .min((content / 4).max(MIN_META_WIDTH.min(content)))
        };
        let after_meta = content.saturating_sub(meta);
        let mut route = if self.route == 0 {
            0
        } else {
            self.route
                .min((after_meta / 3).max(MIN_ROUTE_WIDTH.min(after_meta)))
        };
        let mut primary = after_meta.saturating_sub(route);

        // The id's share is whatever the other two did not take, which can
        // exceed the longest id on the page. Hand that surplus back rather than
        // padding blank space next to a metadata column that is shedding facts.
        if primary > self.primary {
            let mut slack = primary - self.primary;
            primary = self.primary;
            for (column, natural) in [(&mut meta, self.meta), (&mut route, self.route)] {
                let gain = slack.min(natural.saturating_sub(*column));
                *column += gain;
                slack -= gain;
            }
            primary += slack;
        }

        Self {
            primary,
            route,
            meta,
        }
    }
}

/// Truncate an identifier from the middle, keeping both ends.
///
/// Model ids and route names share their heads and differ in their tails:
/// `deepseek-ai/DeepSeek-V4-Pro` and `deepseek-ai/DeepSeek-V4-Flash` are
/// identical for twenty characters and only separate at the very end. Clipping
/// the tail therefore deletes the one token that tells them apart — both rows
/// render as `deepseek-ai/DeepSee...`. Keeping a slice of each end costs one
/// column for the ellipsis and preserves the variant.
fn fit_identifier(text: &str, width: usize) -> String {
    use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

    if UnicodeWidthStr::width(text) <= width {
        return text.to_string();
    }
    // Too narrow to seat a head, an ellipsis and a meaningful tail; fall back
    // to the plain head-first form rather than emit punctuation soup.
    if width < 8 {
        return fit_text(text, width);
    }

    let budget = width - 1;
    // The tail is the discriminating end, so it gets the larger share.
    let tail_budget = (budget * 3) / 5;
    let head_budget = budget - tail_budget;

    let mut head = String::new();
    let mut used = 0usize;
    for ch in text.chars() {
        let ch_width = UnicodeWidthChar::width(ch).unwrap_or(0);
        if used + ch_width > head_budget {
            break;
        }
        used += ch_width;
        head.push(ch);
    }

    let mut tail: Vec<char> = Vec::new();
    let mut used = 0usize;
    for ch in text.chars().rev() {
        let ch_width = UnicodeWidthChar::width(ch).unwrap_or(0);
        if used + ch_width > tail_budget {
            break;
        }
        used += ch_width;
        tail.push(ch);
    }
    tail.reverse();

    let mut out = head;
    out.push('…');
    out.extend(tail);
    out
}

fn picker_row_spans<'a>(
    row: &'a PaneRow,
    pointer: &'static str,
    status_glyph: &'static str,
    width: usize,
    columns: ModelRowColumns,
    label_style: Style,
    route_style: Style,
    hint_style: Style,
) -> Vec<Span<'a>> {
    use unicode_width::UnicodeWidthStr;

    let columns = columns.resolve(width);
    let accent = active_modal_accent_color();
    let pointer_style = if pointer == codewhale_tui_kit::glyphs::SELECTION {
        label_style.fg(accent)
    } else {
        label_style
    };
    let status_style = if row.locked {
        label_style.fg(palette::STATUS_WARNING)
    } else if row.active {
        label_style.fg(palette::STATUS_SUCCESS)
    } else {
        label_style
    };
    let mut spans = vec![
        Span::styled(" ", label_style),
        Span::styled(pointer, pointer_style),
        Span::styled(" ", label_style),
        Span::styled(status_glyph, status_style),
        Span::styled(" ", label_style),
    ];
    let mut used = ROW_PREFIX_WIDTH;

    let primary = fit_identifier(&row.primary, columns.primary.max(1));
    used += UnicodeWidthStr::width(primary.as_str());
    spans.push(Span::styled(primary, label_style));

    let pad_to = |spans: &mut Vec<Span<'a>>, used: &mut usize, target: usize| {
        if *used < target {
            spans.push(Span::styled(" ".repeat(target - *used), label_style));
            *used = target;
        }
    };

    if columns.route > 0 && !row.route.is_empty() {
        pad_to(&mut spans, &mut used, ROW_PREFIX_WIDTH + columns.primary);
        spans.push(Span::styled(" ".repeat(COLUMN_GAP), label_style));
        used += COLUMN_GAP;
        let route = fit_identifier(&row.route, columns.route);
        used += UnicodeWidthStr::width(route.as_str());
        spans.push(Span::styled(route, route_style));
    }

    if !row.meta.is_empty() {
        let column_edge = if columns.route > 0 && !row.route.is_empty() {
            ROW_PREFIX_WIDTH + columns.primary + COLUMN_GAP + columns.route
        } else {
            ROW_PREFIX_WIDTH + columns.primary
        };
        let remaining = width
            .saturating_sub(column_edge)
            .saturating_sub(COLUMN_GAP)
            .min(columns.meta.max(MIN_META_WIDTH));
        let chips = if pointer.trim().is_empty() && !row.locked && !row.dim && !row.active {
            &row.meta[..row.meta.len().min(2)]
        } else {
            row.meta.as_slice()
        };
        let meta = fit_meta_chips(chips, remaining);
        if !meta.is_empty() {
            pad_to(&mut spans, &mut used, column_edge);
            spans.push(Span::styled(" ".repeat(COLUMN_GAP), label_style));
            spans.push(Span::styled(meta, hint_style));
        }
    }

    spans
}

fn fit_text(text: &str, width: usize) -> String {
    use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

    if UnicodeWidthStr::width(text) <= width {
        return text.to_string();
    }
    if width == 0 {
        return String::new();
    }
    if width <= 3 {
        return ".".repeat(width);
    }

    let mut out = String::new();
    let target = width - 3;
    let mut used = 0usize;
    for ch in text.chars() {
        let ch_width = UnicodeWidthChar::width(ch).unwrap_or(0);
        if used + ch_width > target {
            break;
        }
        used += ch_width;
        out.push(ch);
    }
    out.push_str("...");
    out
}

pub(crate) fn provider_scoped_model_completion_ids(app: &App) -> Vec<String> {
    // Slash completions inline the current custom model so `/model <current>`
    // stays visible even when it is outside the provider catalog.
    provider_scoped_model_ids_for_app(app, true)
}

/// The pin (Fleet model or the person's own) naming this exact row, if any.
fn pin_for_row<'a>(pins: &'a [PinnedModel], row: &ModelPickerRow) -> Option<&'a PinnedModel> {
    pins.iter().find(|pin| pin_names_row(pin, row))
}

/// One route match for sorting, marking and labelling alike. Built-in
/// provider slugs are case-insensitive aliases; a named custom provider's
/// identity is its exact config key, so `TeamA` and `teama` stay two routes.
/// Model ids are exact.
fn pin_names_row(pin: &PinnedModel, row: &ModelPickerRow) -> bool {
    let named_custom = row.provider == Some(ProviderKind::Custom);
    row_provider_identity(row).is_some_and(|provider| {
        if named_custom {
            provider == pin.provider
        } else {
            provider.eq_ignore_ascii_case(&pin.provider)
        }
    }) && row.id == pin.model
}

/// The pins the picker sorts and labels by: the fleet's models first (the
/// selected Fleet's operator and every pinned member, labelled with the roles
/// each fills — design §10 F1), then the person's own pins.
fn picker_pins_for_app(app: &App) -> Vec<PinnedModel> {
    // A selected fleet that cannot be read contributes no pins; ⇧F on any
    // row then surfaces that store error instead of writing past it.
    codewhale_engine::fleet::members::fleet_models(&app.workspace)
        .unwrap_or_default()
        .into_iter()
        .map(|member| PinnedModel {
            provider: member.provider.clone(),
            model: member.model.clone(),
            label: Some(format!("fleet · {}", member.roles_label())),
        })
        .chain(app.pinned_models.iter().cloned())
        .collect()
}

fn picker_model_rows_for_app(app: &App, config: &Config) -> Vec<ModelPickerRow> {
    let mut rows = Vec::new();
    if !app.uses_literal_auto() {
        let auto_hint = auto_picker_hint(app, config);
        push_auto_model_row(&mut rows, app, config, &auto_hint);
    }
    // One snapshot supplies both IDs, capabilities, and freshness so a cache
    // replacement cannot produce mixed-generation picker rows.
    let codex_roster = codex_model_cache::model_roster_for(config);
    let mut active_model_ids = if app.api_provider == ProviderKind::OpenaiCodex {
        let mut models = vec!["auto".to_string()];
        for id in codex_roster.model_ids() {
            push_model_id(&mut models, &id);
        }
        if let Some(model) = app
            .provider_models
            .get(app.provider_identity_for_persistence())
            .map(|model| model.trim())
            .filter(|model| !model.is_empty())
        {
            push_model_id(
                &mut models,
                picker_visible_model_id(app.api_provider, model, app.accepts_custom_model_ids()),
            );
        }
        models
    } else {
        provider_scoped_model_ids_for_app(app, false)
    };
    push_recent_model_ids(
        &mut active_model_ids,
        app,
        app.provider_identity_for_persistence(),
    );
    push_configured_provider_model(
        &mut active_model_ids,
        config,
        app.api_provider,
        app.provider_identity_for_persistence(),
    );
    if let Ok(identity) = app.admitted_provider_identity() {
        push_provider_model_rows(
            &mut rows,
            identity,
            active_model_ids,
            app.api_provider,
            config,
            &codex_roster,
            &app.provider_health,
        );
    }

    for identity in config.provider_identities() {
        if app.admitted_provider_identity().ok() == Some(&identity) {
            continue;
        }
        push_inactive_route_rows(&mut rows, app, config, &identity, &codex_roster);
    }

    // The fleet comes first (design §10 F1): every model the person added
    // to the selected Fleet rides the pin machinery ahead of their own pins,
    // labelled with the roles it fills, so the list leads with what they
    // chose rather than with a provider's alphabet.
    let pins = picker_pins_for_app(app);
    for row in &mut rows {
        if let Some(pin) = pin_for_row(&pins, row) {
            let pinned = tr(app.ui_locale, MessageId::ModelPickerPinnedChip);
            let label = pin.label.as_deref().unwrap_or(&pinned);
            row.hint = format!(
                "{label} · exact {} / {} · {}",
                pin.provider, pin.model, row.hint
            );
        }
    }

    for pin in &pins {
        let provider = ProviderKind::parse(&pin.provider).unwrap_or(ProviderKind::Custom);
        if rows.iter().any(|row| {
            row_provider_identity(row).is_some_and(|identity| identity == pin.provider)
                && row.id == pin.model
        }) {
            continue;
        }
        let metadata = effective_picker_metadata_for_identity(
            config,
            Some(provider),
            Some(&pin.provider),
            &pin.model,
        );
        // Bypass the ordinary `(enum provider, model)` de-duplication here:
        // two named Custom routes may intentionally expose the same model id.
        rows.push(ModelPickerRow {
            id: pin.model.clone(),
            provider: Some(provider),
            provider_identity: Some(pin.provider.clone()),
            admitted_identity: None,
            route_selection: None,
            hint: format!(
                "stale pinned · exact {} / {} · unavailable; repair or remove",
                pin.provider, pin.model
            ),
            metadata,
            selectable: false,
            blocked_reason: Some("stale pin".to_string()),
            default_rank: None,
            credentialed: false,
            not_listed: None,
            external_agent: None,
        });
    }

    let current = (!app.auto_model).then(|| {
        (
            app.provider_identity_for_persistence(),
            picker_visible_model_id(app.api_provider, &app.model, app.accepts_custom_model_ids()),
        )
    });
    assign_default_sections(&mut rows, app, config, current, &pins);
    push_external_agent_rows(&mut rows, app, &codex_roster);
    rows
}

fn push_external_agent_rows(
    rows: &mut Vec<ModelPickerRow>,
    app: &App,
    codex_roster: &CodexModelRoster,
) {
    let active_agent_id = app
        .external_agent
        .as_ref()
        .map(|session| session.agent_id.as_str());
    if active_agent_id.is_some() {
        for row in rows.iter_mut() {
            if matches!(row.default_rank, Some((DefaultSection::Current, _))) {
                row.default_rank = Some((DefaultSection::ProviderDefault, 0));
            }
        }
    }
    for (idx, agent) in app.external_agents.iter().enumerate() {
        let is_active = active_agent_id == Some(agent.id.as_str());
        let is_installed = agent.state == "installed" || agent.runnable || agent.custom;
        let (cached_model_count, thinking_levels) =
            external_agent_cached_capabilities(&agent.id, codex_roster);
        let mut hint_parts = Vec::new();
        if let Some(version) = agent
            .version
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            hint_parts.push(format!("v{version}"));
        }
        if let Some(count) = cached_model_count.filter(|&count| count > 0) {
            hint_parts.push(format!(
                "{count} cached model{}",
                if count == 1 { "" } else { "s" }
            ));
        }
        if !thinking_levels.is_empty() {
            hint_parts.push(format!("thinking: {}", thinking_levels.join("/")));
        }
        let not_ready = tr(app.ui_locale, MessageId::ModelPickerExternalAgentNotReady);
        if agent.runnable {
            hint_parts.push(
                tr(
                    app.ui_locale,
                    MessageId::ModelPickerExternalAgentRunnableHint,
                )
                .into_owned(),
            );
            if let Some(login) = agent
                .login
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                && !hint_parts.iter().any(|part| part.contains(login))
            {
                hint_parts.push(
                    tr(app.ui_locale, MessageId::ModelPickerExternalAgentSignInHint)
                        .replace("{command}", login),
                );
            }
        } else {
            if let Some(reason) = agent
                .reason
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                hint_parts.push(reason.to_string());
            } else {
                hint_parts.push(not_ready.to_string());
            }
            if agent.needs_update
                && let Some(upgrade) = agent
                    .upgrade
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                && !hint_parts.iter().any(|part| part.contains(upgrade))
            {
                hint_parts.push(upgrade.to_string());
            } else if agent.state == "not_installed"
                && !agent.website.trim().is_empty()
                && !hint_parts
                    .iter()
                    .any(|part| part.contains(agent.website.trim()))
            {
                hint_parts.push(agent.website.trim().to_string());
            } else if agent.state == "installed"
                && !agent.needs_update
                && agent.reason_code.as_deref() != Some("adapter_missing")
                && let Some(login) = agent
                    .login
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                && !hint_parts.iter().any(|part| part.contains(login))
            {
                hint_parts.push(
                    tr(app.ui_locale, MessageId::ModelPickerExternalAgentSignInHint)
                        .replace("{command}", login),
                );
            }
        }
        let default_rank = if is_active {
            Some((DefaultSection::Current, 0))
        } else if is_installed {
            Some((DefaultSection::ExternalAgent, idx))
        } else {
            None
        };
        let blocked_reason = if agent.runnable {
            None
        } else {
            agent
                .reason
                .clone()
                .or_else(|| Some(not_ready.into_owned()))
        };
        rows.push(ModelPickerRow {
            id: agent.id.clone(),
            provider: None,
            provider_identity: None,
            admitted_identity: None,
            route_selection: None,
            hint: hint_parts.join(" · "),
            metadata: EffectivePickerMetadata {
                display_name: Some(agent.name.clone()),
                ..EffectivePickerMetadata::default()
            },
            selectable: agent.runnable,
            blocked_reason,
            default_rank,
            credentialed: agent.runnable,
            not_listed: None,
            external_agent: Some(ExternalAgentRowInfo {
                agent_id: agent.id.clone(),
                agent_name: agent.name.clone(),
                transport: agent.transport.clone(),
                state: agent.state.clone(),
                runnable: agent.runnable,
                needs_update: agent.needs_update,
                version: agent.version.clone(),
                reason_code: agent.reason_code.clone(),
                reason: agent.reason.clone(),
                login: agent.login.clone(),
                upgrade: agent.upgrade.clone(),
                website: agent.website.clone(),
                cached_model_count,
                thinking_levels,
            }),
        });
    }
}

fn external_agent_cached_capabilities(
    agent_id: &str,
    codex_roster: &CodexModelRoster,
) -> (Option<usize>, Vec<String>) {
    if agent_id.eq_ignore_ascii_case("codex") && !codex_roster.models.is_empty() {
        let mut thinking_levels = Vec::new();
        for model in &codex_roster.models {
            for effort in &model.efforts {
                let normalized = effort.trim();
                if !normalized.is_empty()
                    && !thinking_levels
                        .iter()
                        .any(|existing: &String| existing.eq_ignore_ascii_case(normalized))
                {
                    thinking_levels.push(normalized.to_string());
                }
            }
        }
        return (Some(codex_roster.models.len()), thinking_levels);
    }
    (None, Vec::new())
}

fn external_agent_meta_chips(row: &ModelPickerRow, agent: &ExternalAgentRowInfo) -> Vec<String> {
    let mut chips = Vec::new();
    if let Some(version) = agent
        .version
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        chips.push(format!("v{version}"));
    }
    if let Some(count) = agent.cached_model_count.filter(|&count| count > 0) {
        chips.push(format!(
            "{count} cached model{}",
            if count == 1 { "" } else { "s" }
        ));
    }
    if !agent.thinking_levels.is_empty() {
        chips.push(format!("thinking: {}", agent.thinking_levels.join("/")));
    }
    for part in row
        .hint
        .split(" · ")
        .map(str::trim)
        .filter(|part| !part.is_empty())
    {
        if !chips
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(part))
        {
            chips.push(part.to_string());
        }
    }
    if chips.is_empty() {
        chips.push(row.hint.clone());
    }
    chips
}

/// Place rows into the default view's sections (#6533): the current route,
/// then pins and Fleet models, then up to [`RECENT_ROW_LIMIT`] recently used
/// routes by decayed use, then one default per credentialed route. A leftover
/// `[providers.X].model` is that default only when the route is current or
/// recently used; an unused route offers its built-in default instead, so a
/// test model saved months ago no longer rides along. User-declared
/// `[[models]]` rows keep their place. Everything else stays behind search.
fn assign_default_sections(
    rows: &mut [ModelPickerRow],
    app: &App,
    config: &Config,
    current: Option<(&str, &str)>,
    pins: &[PinnedModel],
) {
    let now = chrono::Utc::now();
    let guard = app.route_usage.read().ok();
    let empty = codewhale_engine::model_relevance::RouteUsageIndex::default();
    let usage = guard.as_deref().unwrap_or(&empty);
    let find = |rows: &[ModelPickerRow], identity: &str, model: &str| {
        rows.iter()
            .position(|row| row_provider_identity(row) == Some(identity) && row.id == model)
    };
    for row in rows.iter_mut() {
        row.default_rank = None;
        // `auto` is the current route when auto routing is on; otherwise it
        // follows the pins, ahead of recent use.
        if row.provider.is_none() {
            row.default_rank = Some(if current.is_none() {
                (DefaultSection::Current, 0)
            } else {
                (DefaultSection::Pinned, usize::MAX)
            });
        }
    }
    if let Some((identity, model)) = current
        && let Some(index) = find(rows, identity, model)
    {
        rows[index].default_rank = Some((DefaultSection::Current, 0));
    }
    for (rank, pin) in pins.iter().enumerate() {
        // Exact, as the pin labels match: a pin names one wire spelling.
        if let Some(row) = rows.iter_mut().find(|row| {
            row_provider_identity(row) == Some(pin.provider.as_str()) && row.id == pin.model
        }) {
            row.default_rank
                .get_or_insert((DefaultSection::Pinned, rank));
        }
    }
    let mut recent = 0;
    for route in usage.ranked(now) {
        if recent >= RECENT_ROW_LIMIT {
            break;
        }
        if let Some(index) = find(rows, &route.identity, &route.model)
            && rows[index].default_rank.is_none()
        {
            rows[index].default_rank = Some((DefaultSection::Recent, recent));
            recent += 1;
        }
    }
    let mut routes: Vec<(String, ProviderKind)> = Vec::new();
    for row in rows.iter() {
        if let (Some(provider), Some(identity)) = (row.provider, row_provider_identity(row))
            && !routes.iter().any(|(seen, _)| seen == identity)
        {
            routes.push((identity.to_string(), provider));
        }
    }
    for (order, (identity, provider)) in routes.iter().enumerate() {
        let Ok(admitted) = config.legacy_selection_identity(identity) else {
            continue;
        };
        if admitted.provider != *provider {
            continue;
        }
        let in_use = current.is_some_and(|(current, _)| current == identity)
            || usage.identity_used(identity, now);
        let configured = || {
            app.provider_models
                .get(identity)
                .map(String::as_str)
                .or_else(|| {
                    route_provider_config(config, *provider, identity)
                        .and_then(|entry| entry.model.as_deref())
                })
                .map(str::to_string)
        };
        let default = if in_use || *provider == ProviderKind::Custom {
            configured()
        } else {
            codewhale_config::descriptors::compatibility_for_id(identity)
                .filter(|row| row.kind == *provider)
                .map(|row| row.default_model.to_string())
        };
        let Some(default) = default
            .as_deref()
            .map(str::trim)
            .filter(|model| {
                !model.is_empty()
                    && (config.literal_auto_for(&admitted) || !model.eq_ignore_ascii_case("auto"))
            })
            .map(|model| {
                picker_visible_model_id(
                    *provider,
                    model,
                    config.model_ids_pass_through_for_provider(&admitted),
                )
                .to_string()
            })
        else {
            continue;
        };
        if let Some(index) = find(rows, identity, &default)
            && rows[index].default_rank.is_none()
            && rows[index].credentialed
        {
            rows[index].default_rank = Some((DefaultSection::ProviderDefault, order));
        }
    }
    for row in rows.iter_mut() {
        if row.default_rank.is_none()
            && matches!(row.metadata.source, Some(CatalogSource::ConfigOverride))
        {
            row.default_rank = Some((DefaultSection::ProviderDefault, usize::MAX));
        }
    }
    // The current route's roster and a custom relay's roster are what the
    // user came to choose from, and the default view used to hide every row
    // but the provider default -- the panel listed a dozen models and `/model`
    // showed one. Surface each such route's own rows, bounded per route so a
    // large gateway cannot take the view over: newest first for a built-in
    // provider, the relay's own listing order for a custom relay.
    let current_identity = current.map(|(identity, _)| identity);
    let mut roster: Vec<usize> = rows
        .iter()
        .enumerate()
        .filter(|(_, row)| {
            row.default_rank.is_none()
                && row.not_listed.is_none()
                && !model_is_non_language(row)
                && row_provider_identity(row).is_some_and(|identity| {
                    current_identity == Some(identity)
                        || (row.provider == Some(ProviderKind::Custom)
                            && matches!(row.metadata.source, Some(CatalogSource::Live { .. })))
                })
        })
        .map(|(index, _)| index)
        .collect();
    roster.sort_by_cached_key(|&index| {
        let row = &rows[index];
        (row.provider != Some(ProviderKind::Custom))
            .then(|| std::cmp::Reverse(model_version_key(&row.id)))
    });
    let mut shown_per_route: BTreeMap<String, usize> = BTreeMap::new();
    for index in roster {
        let Some(identity) = row_provider_identity(&rows[index]).map(str::to_string) else {
            continue;
        };
        let shown = shown_per_route.entry(identity).or_default();
        if *shown >= ROUTE_ROSTER_ROWS_IN_DEFAULT_VIEW {
            continue;
        }
        *shown += 1;
        rows[index].default_rank = Some((DefaultSection::Roster, usize::MAX));
    }
}

/// Model ids this exact route was used with recently, so a model picked
/// through `--model` or another client still has a row to rank.
fn push_recent_model_ids(models: &mut Vec<String>, app: &App, identity: &str) {
    if let Ok(usage) = app.route_usage.read() {
        for model in usage.models_for_identity(identity, chrono::Utc::now()) {
            push_model_id(models, &model);
        }
    }
}

/// Rows for one route that is not the session's active route.
///
/// `identity` is the exact persistence key — the `[providers.<name>]` table
/// for a named custom route, the provider slug otherwise — and every lookup
/// here is made against it, so two routes that expose the same model id keep
/// separate rows, separate remembered choices, and separate enablement.
fn push_inactive_route_rows(
    rows: &mut Vec<ModelPickerRow>,
    app: &App,
    config: &Config,
    admitted: &codewhale_runtime::config::ProviderIdentity,
    codex_roster: &CodexModelRoster,
) {
    if config.verify_provider_identity(admitted).is_err() {
        return;
    }
    let provider = admitted.provider;
    let identity = admitted.key.as_str();
    let mut model_ids = if provider == ProviderKind::OpenaiCodex {
        codex_roster.model_ids()
    } else {
        provider_catalog_model_ids(provider, identity, &config.base_url_for_route(admitted))
    };
    if let Some(model) = app
        .provider_models
        .get(identity)
        .map(|model| model.trim())
        .filter(|model| !model.is_empty())
    {
        push_model_id(
            &mut model_ids,
            picker_visible_model_id(
                provider,
                model,
                config.model_ids_pass_through_for_provider(admitted),
            ),
        );
    }
    push_recent_model_ids(&mut model_ids, app, identity);
    push_configured_provider_model(&mut model_ids, config, provider, identity);
    push_provider_model_rows(
        rows,
        admitted,
        model_ids,
        app.api_provider,
        config,
        codex_roster,
        &app.provider_health,
    );
}

/// The `[providers.…]` table that owns this exact route.
///
/// [`Config::provider_config_for`] resolves `Custom` through the *selected*
/// `provider = "<name>"`, which cannot describe a custom route the session is
/// not on — and must never answer for one (#6016).
fn route_provider_config<'a>(
    config: &'a Config,
    provider: ProviderKind,
    key: &str,
) -> Option<&'a codewhale_runtime::config::ProviderConfig> {
    let identity = config.legacy_selection_identity(key).ok()?;
    (identity.provider == provider).then_some(())?;
    config.provider_config_for(&identity)
}

fn push_provider_model_rows(
    rows: &mut Vec<ModelPickerRow>,
    admitted: &codewhale_runtime::config::ProviderIdentity,
    model_ids: Vec<String>,
    active_provider: ProviderKind,
    config: &Config,
    codex_roster: &CodexModelRoster,
    provider_health: &codewhale_engine::provider_readiness::ProviderReadinessSnapshot,
) {
    if config.verify_provider_identity(admitted).is_err() {
        return;
    }
    let provider = admitted.provider;
    let identity = admitted.key.to_string();
    let inventory = match codewhale_engine::model_inventory::exact_route_inventory(
        config,
        admitted,
        provider_health,
        &model_ids,
    ) {
        Ok(inventory) => inventory,
        Err(reason) => {
            for id in model_ids.into_iter().filter(|id| id != "auto") {
                let metadata = effective_picker_metadata_for_identity(
                    config,
                    Some(provider),
                    Some(&identity),
                    &id,
                );
                push_model_row(
                    rows,
                    id,
                    Some(provider),
                    Some(identity.clone()),
                    reason.clone(),
                    metadata,
                    false,
                    Some(reason.clone()),
                );
            }
            return;
        }
    };
    let base_url = config.base_url_for_route(admitted);
    let live_catalog_fingerprint =
        codewhale_engine::provider_catalog_live::provider_owns_live_catalog(provider, &base_url)
            .then(|| codewhale_config::catalog::base_url_fingerprint(&base_url));
    let checked = inventory
        .fetched_at
        .and_then(|time| i64::try_from(time).ok())
        .and_then(|time| chrono::DateTime::from_timestamp(time, 0))
        .map(|time| time.format("%Y-%m-%d").to_string());
    for route in inventory.models {
        let id = route.model;
        let readiness = route.readiness;
        let selectable = readiness.can_attempt();
        let readiness_label = readiness.label();
        let roster_entry = if provider == ProviderKind::OpenaiCodex {
            codex_roster.metadata_for(&id)
        } else {
            None
        };
        let codex_metadata = if codex_roster.freshness == CodexModelCacheFreshness::Fresh {
            roster_entry
        } else {
            None
        };
        let codex_freshness = roster_entry.map(|_| codex_roster.freshness);
        let metadata = effective_picker_metadata_with_codex(
            config,
            Some(provider),
            Some(identity.as_str()),
            &id,
            codex_metadata,
        );
        let provider_catalog_receipt = live_catalog_fingerprint.as_ref().map(|fingerprint| {
            let endpoint_matches = match metadata.source.as_ref() {
                Some(CatalogSource::Live {
                    base_url_fingerprint,
                    ..
                }) => base_url_fingerprint == fingerprint,
                _ => true,
            };
            (inventory.status.clone(), endpoint_matches)
        });
        let mut hint = render_picker_model_hint(
            &id,
            Some(provider),
            &metadata,
            codex_freshness,
            provider_catalog_receipt.as_ref(),
        );
        if metadata.display_name.is_some() {
            hint = format!("{id} · {hint}");
        }
        hint = format!("{readiness_label} · {hint}");
        if provider != active_provider {
            hint = format!("switch route · {hint}");
        }
        let blocked_reason = (!selectable).then(|| readiness_label.to_string());
        let credentialed = matches!(
            readiness,
            codewhale_engine::provider_readiness::ResolvedProviderReadiness::SavedUnchecked
                | codewhale_engine::provider_readiness::ResolvedProviderReadiness::ImportedTokenUnchecked
                | codewhale_engine::provider_readiness::ResolvedProviderReadiness::Ready
                | codewhale_engine::provider_readiness::ResolvedProviderReadiness::ConnectionCheckedModelUnchecked
                | codewhale_engine::provider_readiness::ResolvedProviderReadiness::SavedLastCheckFailed { .. }
        );
        let not_listed = checked
            .as_ref()
            .filter(|_| {
                route.evidence == codewhale_engine::model_inventory::InventoryEvidence::Absent
            })
            .map(|checked| NotListed {
                provider: if provider == ProviderKind::Custom {
                    identity.clone()
                } else {
                    provider.provider().display_name().to_string()
                },
                checked: checked.clone(),
            });
        let before = rows.len();
        push_model_row(
            rows,
            id.clone(),
            Some(provider),
            Some(identity.clone()),
            hint,
            metadata,
            selectable,
            blocked_reason,
        );
        if rows.len() > before
            && let Some(row) = rows.last_mut()
        {
            row.admitted_identity = Some(admitted.clone());
            row.route_selection = Some(route.selection);
            row.credentialed = credentialed;
            row.not_listed = not_listed;
        }
    }
}

fn push_auto_model_row(rows: &mut Vec<ModelPickerRow>, app: &App, config: &Config, hint: &str) {
    let captured = app.admitted_provider_identity().ok();
    let readiness = captured.map_or(
        codewhale_engine::provider_readiness::ResolvedProviderReadiness::Legacy,
        |identity| {
            codewhale_engine::provider_readiness::resolve_for_model(
                config,
                identity,
                "auto",
                &app.provider_health,
            )
        },
    );
    let metadata = effective_picker_metadata(config, None, "auto");
    let selectable = captured.is_some() && readiness.can_attempt();
    let blocked_reason = (!selectable).then(|| readiness.label().to_string());
    push_model_row(
        rows,
        "auto".to_string(),
        None,
        None,
        format!("{} · {hint}", readiness.label()),
        metadata,
        selectable,
        blocked_reason,
    );
    if let Some(row) = rows.last_mut() {
        row.admitted_identity = captured.cloned();
    }
}

fn auto_picker_hint(app: &App, config: &Config) -> String {
    let inventory =
        match codewhale_engine::model_inventory::ModelInventory::auto_router_only(config) {
            Ok(inventory) => inventory,
            Err(reason) => {
                return format!("{} · {reason}", app.tr(MessageId::ModelPickerAutoLocalHint));
            }
        };
    // #4411: the classifier only sees other providers under the persisted
    // `[auto] cross_provider` opt-in, so the default hint says active provider
    // only and names the classifier route it will actually call.
    let hint_id = match (inventory.router_available, inventory.cross_provider_auto) {
        (true, true) => MessageId::ModelPickerAutoNetworkHint,
        (true, false) => MessageId::ModelPickerAutoNetworkActiveProviderHint,
        (false, _) => MessageId::ModelPickerAutoLocalHint,
    };
    let mut hint = app
        .tr(hint_id)
        .into_owned()
        .replace(
            "{provider}",
            inventory.router_provider.provider().display_name(),
        )
        .replace("{model}", &inventory.router_model);
    if let (Some(provider), Some(model)) = (
        app.last_effective_provider,
        app.last_effective_model.as_deref(),
    ) {
        let provider_label = if provider == ProviderKind::Custom {
            app.last_effective_provider_identity
                .as_deref()
                .unwrap_or_else(|| app.provider_identity_for_persistence())
        } else {
            provider.provider().display_name()
        };
        let last = app
            .tr(MessageId::ModelPickerAutoLastRoute)
            .replace("{provider}", provider_label)
            .replace("{model}", model);
        hint.push_str(" · ");
        hint.push_str(&last);
    }
    hint
}

fn push_configured_provider_model(
    models: &mut Vec<String>,
    config: &Config,
    provider: ProviderKind,
    identity: &str,
) {
    let Ok(admitted) = config.legacy_selection_identity(identity) else {
        return;
    };
    if admitted.provider != provider {
        return;
    }
    if let Some(model) = route_provider_config(config, provider, identity)
        .and_then(|entry| entry.model.as_deref())
        .map(str::trim)
        .filter(|model| !model.is_empty())
    {
        push_model_id(
            models,
            picker_visible_model_id(
                provider,
                model,
                config.model_ids_pass_through_for_provider(&admitted),
            ),
        );
    }
}

fn provider_catalog_model_ids(
    provider: ProviderKind,
    identity: &str,
    base_url: &str,
) -> Vec<String> {
    let mut models = Vec::new();
    for id in
        codewhale_engine::provider_lake::catalog_models_for_route(provider, identity, base_url)
    {
        // Cached IDs belong to this exact endpoint. The configured/current
        // model is appended separately so users can still select saved IDs.
        push_model_id(&mut models, picker_visible_model_id(provider, &id, false));
    }
    models
}

fn provider_scoped_model_ids_for_app(app: &App, include_current_model: bool) -> Vec<String> {
    // `include_current_model` is for completion surfaces that do not have a
    // separate custom/current-model row.
    let mut models = Vec::new();
    if !app.uses_literal_auto() {
        push_model_id(&mut models, "auto");
    }
    for id in provider_catalog_model_ids(
        app.api_provider,
        app.provider_identity_for_persistence(),
        &app.active_route_base_url,
    ) {
        push_model_id(&mut models, &id);
    }

    if app.api_provider != ProviderKind::OpenaiCodex
        && codewhale_config::catalog::configured::validate_configured_models(&app.configured_models)
            .is_ok()
    {
        for declaration in app.configured_models.iter().filter(|declaration| {
            declaration.matches_route(
                app.provider_identity_for_persistence(),
                &app.active_route_base_url,
            )
        }) {
            if !models.contains(&declaration.id) {
                models.push(declaration.id.clone());
            }
        }
    }

    if let Some(model) = app
        .provider_models
        .get(app.provider_identity_for_persistence())
        .map(|model| model.trim())
        .filter(|model| !model.is_empty())
    {
        push_model_id(
            &mut models,
            picker_visible_model_id(app.api_provider, model, app.accepts_custom_model_ids()),
        );
    }

    if include_current_model && !app.auto_model {
        push_model_id(
            &mut models,
            picker_visible_model_id(
                app.api_provider,
                app.model.trim(),
                app.accepts_custom_model_ids(),
            ),
        );
    }

    models
}

fn push_model_id(models: &mut Vec<String>, model: &str) {
    let model = model.trim();
    if model.is_empty() {
        return;
    }
    let reserved = model.eq_ignore_ascii_case("auto");
    if !models
        .iter()
        .any(|existing| existing == model || (reserved && existing.eq_ignore_ascii_case("auto")))
    {
        models.push(model.to_string());
    }
}

/// Migrate retired aliases out of first-party DeepSeek model choices. Custom
/// endpoints and aggregators own their namespaces, where `deepseek-reasoner`
/// can remain a native wire id.
fn picker_visible_model_id(
    provider: ProviderKind,
    model: &str,
    preserve_endpoint_model_ids: bool,
) -> &str {
    if !preserve_endpoint_model_ids
        && matches!(
            provider,
            ProviderKind::Deepseek | ProviderKind::DeepseekAnthropic
        )
        && (model.eq_ignore_ascii_case("deepseek-chat")
            || model.eq_ignore_ascii_case("deepseek-reasoner"))
    {
        DEEPSEEK_ALIAS_REPLACEMENT
    } else {
        model
    }
}

fn provider_query_splits(query: &str) -> Vec<(&str, &str)> {
    let trimmed = query.trim();
    let mut splits = Vec::new();
    if let Some((provider, model)) = trimmed.split_once(':') {
        splits.push((provider.trim(), model.trim()));
    }
    if let Some(idx) = trimmed.find(char::is_whitespace) {
        let (provider, model) = trimmed.split_at(idx);
        splits.push((provider.trim(), model.trim()));
    }
    splits
}

fn push_model_row(
    rows: &mut Vec<ModelPickerRow>,
    id: String,
    provider: Option<ProviderKind>,
    provider_identity: Option<String>,
    hint: String,
    metadata: EffectivePickerMetadata,
    selectable: bool,
    blocked_reason: Option<String>,
) {
    if rows.iter().any(|row| {
        row.id == id
            && row.provider == provider
            && match (
                row.provider_identity.as_deref(),
                provider_identity.as_deref(),
            ) {
                (Some(left), Some(right)) => left == right,
                (None, None) => true,
                _ => false,
            }
    }) {
        return;
    }
    rows.push(ModelPickerRow {
        id,
        provider,
        provider_identity,
        admitted_identity: None,
        route_selection: None,
        hint,
        metadata,
        selectable,
        blocked_reason,
        default_rank: None,
        credentialed: false,
        not_listed: None,
        external_agent: None,
    });
}

/// Compact Models.dev freshness chip for the picker chrome (#4139).
///
/// Fresh/live rows stay unmarked; stale and failed caches get an explicit
/// suffix so users know the live layer is still visible but not current.
fn catalog_freshness_title_suffix() -> &'static str {
    catalog_freshness_title_suffix_for(models_dev_live::status().freshness)
}

fn catalog_freshness_title_suffix_for(freshness: ModelsDevFreshness) -> &'static str {
    match freshness {
        ModelsDevFreshness::Stale => " · cached catalog",
        ModelsDevFreshness::Failed => " · refresh failed; catalog available",
        ModelsDevFreshness::Bundled | ModelsDevFreshness::Live => "",
    }
}

/// Cross-field search (#4141): match a query against the provider name
/// (provider key + display name), the display model name, and the wire model
/// id, mirroring `ProviderDashboardRow::matches_query` so the two pickers behave
/// consistently. `row.id` is both the model's display name and the id it is
/// sent to the provider as, so matching it covers the display model name and
/// the wire model id. The compact hint is only searched for the active
/// provider / `auto` rows, preserving the existing cross-provider behavior.
fn parse_trailing_release_date(model_id: &str) -> Option<(&str, String)> {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let max_day = |month: u32| -> u32 {
        match month {
            2 => 29,
            4 | 6 | 9 | 11 => 30,
            _ => 31,
        }
    };
    let bytes = model_id.as_bytes();
    let len = bytes.len();
    if len > 11 && bytes[len - 11] == b'-' && bytes[len - 6] == b'-' && bytes[len - 3] == b'-' {
        let base = &model_id[..len - 11];
        let y_str = &model_id[len - 10..len - 6];
        let m_str = &model_id[len - 5..len - 3];
        let d_str = &model_id[len - 2..];
        if !base.is_empty()
            && !base.ends_with("-expires-on")
            && y_str.bytes().all(|b| b.is_ascii_digit())
            && m_str.bytes().all(|b| b.is_ascii_digit())
            && d_str.bytes().all(|b| b.is_ascii_digit())
        {
            let year: u32 = y_str.parse().ok()?;
            let month: u32 = m_str.parse().ok()?;
            let day: u32 = d_str.parse().ok()?;
            if (2020..=2099).contains(&year)
                && (1..=12).contains(&month)
                && (1..=max_day(month)).contains(&day)
            {
                return Some((
                    base,
                    format!("Updated {} {}, {}", MONTHS[(month - 1) as usize], day, year),
                ));
            }
        }
    }
    if len > 9 && bytes[len - 9] == b'-' {
        let base = &model_id[..len - 9];
        let digits = &model_id[len - 8..];
        if !base.is_empty()
            && !base.ends_with("-expires-on")
            && digits.bytes().all(|b| b.is_ascii_digit())
        {
            let year: u32 = digits[0..4].parse().ok()?;
            let month: u32 = digits[4..6].parse().ok()?;
            let day: u32 = digits[6..8].parse().ok()?;
            if (2020..=2099).contains(&year)
                && (1..=12).contains(&month)
                && (1..=max_day(month)).contains(&day)
            {
                return Some((
                    base,
                    format!("Updated {} {}, {}", MONTHS[(month - 1) as usize], day, year),
                ));
            }
        }
    }
    if len > 5 && bytes[len - 5] == b'-' {
        let base = &model_id[..len - 5];
        let digits = &model_id[len - 4..];
        if !base.is_empty()
            && !base.ends_with("-expires-on")
            && digits.bytes().all(|b| b.is_ascii_digit())
        {
            let month: u32 = digits[0..2].parse().ok()?;
            let day: u32 = digits[2..4].parse().ok()?;
            if (1..=12).contains(&month) && (1..=max_day(month)).contains(&day) {
                return Some((
                    base,
                    format!("Updated {} {}", MONTHS[(month - 1) as usize], day),
                ));
            }
        }
    }
    None
}

fn provider_matches_query_token(row: &ModelPickerRow, token_lower: &str) -> bool {
    let Some(provider) = row.provider else {
        return false;
    };
    let check = |needle: &str| {
        row.provider_identity
            .as_deref()
            .is_some_and(|identity| identity.to_ascii_lowercase().contains(needle))
            || provider.as_str().to_ascii_lowercase().contains(needle)
            || row_provider_label(row)
                .to_ascii_lowercase()
                .contains(needle)
    };
    check(token_lower)
        || provider_search_aliases(token_lower)
            .iter()
            .any(|alias| check(alias))
}

fn model_row_matches_single_term(
    row: &ModelPickerRow,
    term: &str,
    initial_provider: ProviderKind,
) -> bool {
    let normalized_query = normalize_picker_search_text(term);
    let compact = |text: &str| {
        text.chars()
            .filter(char::is_ascii_alphanumeric)
            .collect::<String>()
    };
    let compact_query = compact(term);
    let matches = |candidate: &str| {
        let candidate = candidate.to_ascii_lowercase();
        candidate.contains(term)
            || normalize_picker_search_text(&candidate).contains(&normalized_query)
            || (!compact_query.is_empty() && compact(&candidate).contains(&compact_query))
    };
    if let Some(agent) = row.external_agent.as_ref() {
        let brand = match agent.agent_id.as_str() {
            "codex" => Some("OpenAI"),
            "antigravity" => Some("Google Gemini"),
            _ => None,
        };
        return matches(&agent.agent_id)
            || matches(&agent.agent_name)
            || brand.is_some_and(matches)
            || agent.transport.as_deref().is_some_and(matches)
            || matches("external agents")
            || agent.reason.as_deref().is_some_and(matches)
            || agent.login.as_deref().is_some_and(matches)
            || agent.thinking_levels.iter().any(|level| matches(level))
            || matches(&row.hint);
    }
    let provider_matches = row.provider.is_some_and(|provider| {
        row.provider_identity.as_deref().is_some_and(matches)
            || matches(provider.as_str())
            || matches(row_provider_label(row))
            || provider_search_aliases(term).iter().any(|alias| {
                row.provider_identity
                    .as_deref()
                    .is_some_and(|identity| identity.to_ascii_lowercase().contains(alias))
                    || provider.as_str().to_ascii_lowercase().contains(alias)
                    || row_provider_label(row).to_ascii_lowercase().contains(alias)
            })
    });
    provider_matches
        || row.metadata.display_name.as_deref().is_some_and(matches)
        || matches(&row.id)
        || ((row.provider.is_none() || row.provider == Some(initial_provider))
            && matches(&row.hint))
}

fn model_row_matches_query(
    row: &ModelPickerRow,
    query: &str,
    initial_provider: ProviderKind,
) -> bool {
    let query = query.trim().to_ascii_lowercase();
    if query.is_empty() {
        return true;
    }
    if model_row_matches_single_term(row, &query, initial_provider) {
        return true;
    }
    let tokens: Vec<&str> = query.split_whitespace().collect();
    tokens.len() > 1
        && tokens
            .iter()
            .all(|token| model_row_matches_single_term(row, token, initial_provider))
}

fn normalize_picker_search_text(text: &str) -> String {
    text.chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() {
                ch.to_ascii_lowercase()
            } else {
                ' '
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Route-identity labels for a set of rows, disambiguated where two providers
/// answer to the same display name.
///
/// `Deepseek` and `DeepseekAnthropic` are both spelled "DeepSeek", so a picker
/// listing both showed two rows of literally identical text for two genuinely
/// different endpoints. When a display name is not unique among the rows on
/// offer, the provider's own id — the `[providers.<id>]` key the user would
/// edit — supplies the discriminator, with the leading run it already shares
/// with the display name removed so the suffix is the part that differs.
fn route_labels_for_rows(rows: &[&ModelPickerRow]) -> BTreeMap<String, String> {
    let mut by_display: BTreeMap<&'static str, Vec<ProviderKind>> = BTreeMap::new();
    for provider in rows
        .iter()
        .filter_map(|row| row.provider)
        .filter(|provider| *provider != ProviderKind::Custom)
    {
        let label = model_connection_name(provider, provider.as_str())
            .unwrap_or_else(|| provider.provider().display_name());
        let bucket = by_display.entry(label).or_default();
        if !bucket.contains(&provider) {
            bucket.push(provider);
        }
    }
    let mut labels = BTreeMap::new();
    for (display, providers) in by_display {
        let ambiguous = providers.len() > 1;
        for provider in providers {
            let label = match ambiguous.then(|| route_discriminator(display, provider.as_str())) {
                Some(Some(suffix)) => format!("{display} {suffix}"),
                // The canonical route — the one whose id is just the display
                // name — keeps the bare name; provider ids are unique, so at
                // most one member of a group can land here and the labels stay
                // distinct.
                Some(None) | None => display.to_string(),
            };
            labels.insert(provider.as_str().to_string(), label);
        }
    }
    for row in rows
        .iter()
        .filter(|row| row.provider == Some(ProviderKind::Custom))
    {
        let Some(identity) = row_provider_identity(row) else {
            continue;
        };
        // Custom tables are labeled by their `[providers.<id>]` key: there
        // are no compiled display names anymore (#6289).
        labels
            .entry(identity.to_string())
            .or_insert_with(|| identity.to_string());
    }
    labels
}

/// The part of a provider id that is not already carried by its display name.
fn route_discriminator(display: &str, provider_id: &str) -> Option<String> {
    let squash = |text: &str| -> String {
        text.chars()
            .filter(|c| c.is_alphanumeric())
            .collect::<String>()
    };
    let display_key = squash(display).to_ascii_lowercase();
    let id_key = squash(provider_id).to_ascii_lowercase();
    if display_key.is_empty() || !id_key.starts_with(&display_key) {
        return None;
    }
    // Walk the raw id until the display name's alphanumerics are consumed; what
    // remains is the endpoint-specific tail (`-anthropic`, `-CN`, …).
    // Count CHARACTERS, not bytes: `display_key.len()` is a byte length, and
    // for a non-ASCII display name it exceeds the alphanumeric char count, so
    // the loop would over-consume and the discriminator would be wrong or
    // empty (2026-08-04 review).
    let display_key_chars = display_key.chars().count();
    let mut consumed = 0usize;
    let mut tail = provider_id;
    for (offset, ch) in provider_id.char_indices() {
        if consumed == display_key_chars {
            tail = &provider_id[offset..];
            break;
        }
        if ch.is_alphanumeric() {
            consumed += 1;
        }
        tail = &provider_id[offset + ch.len_utf8()..];
    }
    let tail = tail.trim_matches(|c: char| !c.is_alphanumeric());
    (!tail.is_empty()).then(|| tail.to_string())
}

/// The handful of facts that actually differ between neighbouring model rows,
/// in the order they earn their space.
///
/// Everything the old prose hint carried but that reads the same on nearly
/// every row — `tools`, `no vision`, `price unknown`, `bundled` — is dropped
/// here: a token repeated on forty rows cannot tell them apart, and it is what
/// pushed the differentiating tokens off the end of the line. Facts the
/// registry does not know are omitted rather than guessed.
/// The picker section label for a provider/model row.
///
/// Catalog families are useful grouping metadata, but they are not model names.
/// DeepSeek has published both `deepseek` and `deepseek-thinking` as family
/// values for its current V4 models, so keep its picker heading stable and
/// provider-facing rather than exposing either implementation detail.
fn catalog_family_for_identity(
    provider: ProviderKind,
    provider_identity: Option<&str>,
    model_id: &str,
) -> Option<String> {
    if provider == ProviderKind::Deepseek {
        return Some(provider.provider().display_name().to_string());
    }
    catalog_offering_for_model_identity(provider, provider_identity, model_id)
        .and_then(|offering| offering.family)
}

fn model_row_meta_chips(row: &ModelPickerRow) -> Vec<String> {
    if row.metadata.source == Some(CatalogSource::ConfigOverride) {
        // The qualifier comes first so compact rows cannot shed it while
        // keeping an unverified declaration visible as a provider fact.
        return vec![
            "user declared (unverified)".to_string(),
            row.metadata
                .context_window
                .map(|value| format_context_window(u64::from(value)))
                .unwrap_or_else(|| "context unknown".into()),
            row.metadata
                .max_output
                .map(|value| format!("{} out", format_context_window(u64::from(value))))
                .unwrap_or_else(|| "output unknown".into()),
            match &row.metadata.pricing {
                PickerPricing::Known(price) => match row.metadata.price_basis.as_ref() {
                    Some(basis) => format!("estimate {price} ({})", basis.short),
                    None => format!("estimate {price}"),
                },
                _ => "price unknown".into(),
            },
            if row.metadata.reasoning_unknown {
                "reasoning unknown"
            } else if row.metadata.reasoning {
                "reasoning"
            } else {
                "no reasoning"
            }
            .into(),
            match row.metadata.tool_calls {
                Some(true) => "tools declared",
                Some(false) => "no tools",
                None => "tools unknown",
            }
            .into(),
            match row.metadata.vision {
                SupportState::Supported => "vision declared",
                SupportState::Unsupported => "text only",
                SupportState::Unknown => "vision unknown",
            }
            .into(),
        ];
    }
    let mut chips = Vec::new();
    if let Some(context_window) = row.metadata.context_window {
        let label = format_context_window(u64::from(context_window));
        if row.metadata.context_window_override {
            chips.push(format!("{label} · set"));
        } else if row.metadata.context_window_unverified {
            chips.push(format!("{label} · fallback"));
        } else {
            chips.push(label);
        }
    }
    // The reasoning stance is the most decision-relevant fact for a coding
    // harness, so it sits before the limits/modality chips — the chip budget
    // sheds from the tail, and a squeezed row must never lose the stance.
    chips.push(
        if row.metadata.reasoning_unknown {
            "reasoning unknown"
        } else if row.metadata.reasoning {
            "reasoning"
        } else {
            "no reasoning"
        }
        .to_string(),
    );
    if let PickerPricing::Status(status) = row.metadata.pricing {
        chips.push(format!("price {status}"));
    } else if let PickerPricing::Known(price) = &row.metadata.pricing {
        if price != "priced" {
            let chip = match row.metadata.price_basis.as_ref() {
                Some(basis) if basis.short != "live" => format!("{price} ({})", basis.short),
                _ => price.clone(),
            };
            chips.push(chip);
        } else if let Some(basis) = row.metadata.price_basis.as_ref()
            && basis.short != "live"
        {
            chips.push(format!("price {}", basis.short));
        }
    } else if matches!(
        row.provider,
        Some(ProviderKind::Ollama | ProviderKind::Sglang | ProviderKind::Vllm)
    ) {
        chips.push("local".to_string());
    }
    // #5239/#5441: an unverified window still drives budgets, but the chip
    // must not lend it a verified reading. Honesty rides as its own chip
    // *after* the stance so a squeezed row sheds the marker before it ever
    // sheds the stance; the full "(unverified)" prose lives in the hint
    // line, which always renders it.
    if row.metadata.context_window_unverified && row.metadata.context_window.is_none() {
        chips.push("unverified ctx".to_string());
    }
    if let Some(max_output) = row.metadata.max_output {
        // #5440: an assumed floor is shown as such, never as a documented
        // ceiling.
        let suffix = if row.metadata.max_output_unverified {
            " (assumed floor)"
        } else {
            ""
        };
        chips.push(format!(
            "{} out{suffix}",
            format_context_window(u64::from(max_output))
        ));
    }
    // Modality and tool facts are shown only when the catalog genuinely knows
    // them — an unknown is never rendered as a claim.
    match row.metadata.vision {
        SupportState::Supported => chips.push("vision".to_string()),
        SupportState::Unsupported => chips.push("text only".to_string()),
        SupportState::Unknown => {}
    }
    if let Some(tool_calls) = row.metadata.tool_calls {
        chips.push(if tool_calls {
            "tools".to_string()
        } else {
            "no tools".to_string()
        });
    }
    if let Some(reason) = row.blocked_reason.as_deref() {
        chips.push(reason.to_string());
    }
    chips
}

/// Join metadata chips, dropping the lowest-priority ones until the result
/// fits. Truncating mid-chip would render a half-word fact, so whole chips are
/// shed instead.
fn fit_meta_chips(chips: &[String], width: usize) -> String {
    for take in (1..=chips.len()).rev() {
        let joined = chips[..take].join(" · ");
        if unicode_width::UnicodeWidthStr::width(joined.as_str()) <= width {
            return joined;
        }
    }
    // A single chip that still does not fit is prose (an `auto` explanation or
    // an effort description) rather than a fact token, so it is truncated
    // instead of dropped — but only when the column can hold something worth
    // reading.
    match chips.first() {
        Some(first) if width >= MIN_META_WIDTH => fit_text(first, width),
        _ => String::new(),
    }
}

/// Whether a model row shows in the active catalog view (#3830 / #4115).
fn model_row_visible_in_view(row: &ModelPickerRow, view: ModelListView) -> bool {
    match view {
        ModelListView::Configured => model_row_visible_by_default(row),
        ModelListView::Catalog if model_is_non_language(row) => false,
        ModelListView::Catalog => true,
        ModelListView::New
        | ModelListView::Coding
        | ModelListView::Cheap
        | ModelListView::LongContext => {
            row.external_agent.is_none()
                && (row.provider.is_some() || row.id != "auto")
                && !model_is_non_language(row)
        }
    }
}

fn model_is_non_language(row: &ModelPickerRow) -> bool {
    matches!(
        row.metadata.model_type.as_deref(),
        Some(
            "image" | "embedding" | "video" | "speech" | "transcription" | "reranking" | "realtime"
        )
    )
}

fn model_row_visible_by_default(row: &ModelPickerRow) -> bool {
    if row.external_agent.is_some() {
        return row.default_rank.is_some();
    }
    row.provider.is_none() || row.default_rank.is_some()
}

fn model_row_matches_route(row: &ModelPickerRow, provider: ProviderKind, identity: &str) -> bool {
    row.provider.is_none()
        || (row.provider == Some(provider) && row_provider_identity(row) == Some(identity))
}

fn sort_model_rows_for_view<'a, T>(
    rows: &mut [T],
    model_row: impl Fn(&T) -> &'a ModelPickerRow,
    view: ModelListView,
    pins: &[PinnedModel],
) {
    use std::cmp::Reverse;
    // Same route match as marking and labelling (`pin_names_row`), so a row
    // never sorts into the pinned block without carrying its pin.
    let pin_rank = |row: &ModelPickerRow| {
        pins.iter()
            .position(|pin| pin_names_row(pin, row))
            .unwrap_or(usize::MAX)
    };
    match view {
        // Sections in order; within one, a row a fresh roster no longer lists
        // goes last, then the section's own rank.
        ModelListView::Configured => rows.sort_by_cached_key(|item| {
            let row = model_row(item);
            (
                row.default_rank.map(|(section, _)| section),
                row.not_listed.is_some(),
                row.external_agent.as_ref().map(external_agent_order),
                row.default_rank.map(|(_, rank)| rank),
                row_group_key(row),
                Reverse(model_version_key(&row.id)),
                row.id.clone(),
            )
        }),
        ModelListView::Catalog => rows.sort_by_cached_key(|item| {
            let row = model_row(item);
            (
                pin_rank(row),
                catalog_connection_order(row),
                row_group_key(row),
                Reverse(model_version_key(&row.id)),
                row.id.clone(),
            )
        }),
        ModelListView::New => rows.sort_by_cached_key(|item| {
            let row = model_row(item);
            (Reverse(offering_fetched_at(row)), row.id.clone())
        }),
        ModelListView::Coding => rows.sort_by_cached_key(|item| {
            let row = model_row(item);
            (Reverse(coding_score(row)), row.id.clone())
        }),
        ModelListView::Cheap => {
            // Catalog lookup/pricing parsing happens once per row. Unknown
            // prices stay last; f64 retains its existing partial-order behavior.
            let prices: BTreeMap<_, _> = rows
                .iter()
                .map(|item| {
                    let row = model_row(item);
                    (
                        (
                            row_provider_identity(row).unwrap_or_default().to_string(),
                            row.id.clone(),
                        ),
                        input_price_per_million(row),
                    )
                })
                .collect();
            rows.sort_by(|left, right| {
                let left = model_row(left);
                let right = model_row(right);
                let price = |row: &ModelPickerRow| {
                    prices[&(
                        row_provider_identity(row).unwrap_or_default().to_string(),
                        row.id.clone(),
                    )]
                };
                match (price(left), price(right)) {
                    (Some(l), Some(r)) => l.partial_cmp(&r).unwrap_or(std::cmp::Ordering::Equal),
                    (Some(_), None) => std::cmp::Ordering::Less,
                    (None, Some(_)) => std::cmp::Ordering::Greater,
                    (None, None) => std::cmp::Ordering::Equal,
                }
                .then_with(|| left.id.cmp(&right.id))
            });
        }
        ModelListView::LongContext => rows.sort_by_cached_key(|item| {
            let row = model_row(item);
            (Reverse(context_tokens(row)), row.id.clone())
        }),
    }
}

fn external_agent_order(agent: &ExternalAgentRowInfo) -> (u8, usize) {
    let readiness = if agent.runnable {
        0
    } else if agent.state == "installed" {
        1
    } else {
        2
    };
    let registry_rank = codewhale_engine::fleet::agents::AGENTS
        .iter()
        .position(|entry| entry.id == agent.agent_id)
        .unwrap_or(usize::MAX);
    (readiness, registry_rank)
}

fn catalog_connection_order(row: &ModelPickerRow) -> (u8, u8, usize) {
    if let Some(agent) = row.external_agent.as_ref() {
        let (readiness, rank) = external_agent_order(agent);
        return (1, readiness, rank);
    }
    if row.provider.is_none() {
        return (0, 0, 0);
    }
    let rank = row_provider_identity(row)
        .and_then(suggested_provider_rank)
        .unwrap_or(usize::MAX);
    (2, 0, rank)
}

fn sort_model_indices(indices: &mut [usize], rows: &[ModelPickerRow], sort: ModelSort) {
    // Precompute owned text once, keeping navigation independent of catalog size.
    let keys: BTreeMap<_, _> = indices
        .iter()
        .map(|index| {
            let row = &rows[*index];
            (
                *index,
                (
                    row.id.to_ascii_lowercase(),
                    row_provider_identity(row)
                        .unwrap_or_default()
                        .to_ascii_lowercase(),
                ),
            )
        })
        .collect();
    indices.sort_by(|left, right| {
        let a = &rows[*left];
        let b = &rows[*right];
        let order = match sort.column {
            ModelSortColumn::Model => keys[left].0.cmp(&keys[right].0),
            ModelSortColumn::Provider => keys[left].1.cmp(&keys[right].1),
            ModelSortColumn::Context => a.metadata.context_window.cmp(&b.metadata.context_window),
        };
        let order = if sort.descending {
            order.reverse()
        } else {
            order
        };
        // Auto remains reachable at the top; missing context stays last in
        // either direction rather than pretending to be a zero-sized model.
        a.provider
            .is_some()
            .cmp(&b.provider.is_some())
            .then_with(|| {
                if sort.column == ModelSortColumn::Context {
                    a.metadata
                        .context_window
                        .is_none()
                        .cmp(&b.metadata.context_window.is_none())
                } else {
                    std::cmp::Ordering::Equal
                }
            })
            .then(order)
            .then_with(|| keys[left].cmp(&keys[right]))
    });
}

/// Stable grouping key so a provider's families render as one contiguous
/// block each, which is what the family-header logic already assumes when it
/// only compares against the previous row.
fn row_group_key(row: &ModelPickerRow) -> (String, String) {
    let provider = row_provider_identity(row)
        .map(str::to_ascii_lowercase)
        .or_else(|| {
            row.provider
                .map(|provider| provider.as_str().to_ascii_lowercase())
        })
        .unwrap_or_default();
    let family = row
        .provider
        .and_then(|provider| {
            catalog_family_for_identity(provider, row.provider_identity.as_deref(), &row.id)
        })
        .unwrap_or_default()
        .to_ascii_lowercase();
    (provider, family)
}

/// Version ordinal for "newest first" inside a family.
///
/// Model ids carry their version as dotted or dashed numbers (`GLM-5.3`,
/// `deepseek-v4-pro`, `gpt-5.6-terra`), so the comparison is on the numeric
/// components in order, not on the string — otherwise `GLM-5.10` would sort
/// below `GLM-5.2`. Ids with no digits compare equal and fall through to the
/// alphabetical tiebreak.
fn model_version_key(id: &str) -> Vec<u32> {
    let mut parts = Vec::new();
    let mut current: Option<u32> = None;
    for ch in id.chars() {
        if let Some(digit) = ch.to_digit(10) {
            current = Some(
                current
                    .unwrap_or(0)
                    .saturating_mul(10)
                    .saturating_add(digit),
            );
        } else if let Some(value) = current.take() {
            parts.push(value);
        }
    }
    if let Some(value) = current {
        parts.push(value);
    }
    parts
}

fn row_provider_label(row: &ModelPickerRow) -> &str {
    let Some(key) = row_provider_identity(row) else {
        return "unavailable";
    };
    if row.provider == Some(ProviderKind::Custom) {
        return key;
    }
    if let Some(label) = row
        .provider
        .and_then(|provider| model_connection_name(provider, key))
    {
        return label;
    }
    codewhale_config::descriptors::compatibility_for_id(key)
        .filter(|metadata| Some(metadata.kind) == row.provider)
        .map_or(key, |metadata| metadata.label)
}

fn row_provider_filter_key(row: &ModelPickerRow) -> Option<String> {
    row.provider?;
    row_provider_identity(row).map(str::to_string)
}

fn provider_filter_label(key: &str) -> String {
    codewhale_config::descriptors::compatibility_for_id(key).map_or_else(
        || key.to_string(),
        |metadata| {
            model_connection_name(metadata.kind, key)
                .unwrap_or(metadata.label)
                .to_string()
        },
    )
}

fn row_provider_identity(row: &ModelPickerRow) -> Option<&str> {
    row.provider_identity.as_deref().or_else(|| {
        row.provider
            .filter(|provider| *provider != ProviderKind::Custom)
            .map(ProviderKind::as_str)
    })
}

fn offering_for_row(row: &ModelPickerRow) -> Option<codewhale_config::catalog::CatalogOffering> {
    let provider = row.provider?;
    catalog_offering_for_model_identity(provider, row.provider_identity.as_deref(), &row.id)
}

fn offering_fetched_at(row: &ModelPickerRow) -> u64 {
    match offering_for_row(row).map(|o| o.source) {
        Some(
            CatalogSource::Live { fetched_at, .. } | CatalogSource::CloudFacts { fetched_at, .. },
        ) => fetched_at,
        _ => 0,
    }
}

fn context_tokens(row: &ModelPickerRow) -> u64 {
    row.metadata.context_window.map(u64::from).unwrap_or(0)
}

fn input_price_per_million(row: &ModelPickerRow) -> Option<f64> {
    if matches!(row.metadata.source, Some(CatalogSource::ConfigOverride)) {
        return row
            .metadata
            .declared_usd_input_price
            .as_ref()
            .and_then(|price| price.parse().ok());
    }
    if matches!(
        row.metadata.pricing,
        PickerPricing::Unavailable | PickerPricing::Status(_)
    ) {
        return None;
    }
    offering_for_row(row)
        .and_then(|offering| OfferingPricing::from_catalog_offering(&offering))
        .and_then(|pricing| pricing.input_per_million)
}

fn coding_score(row: &ModelPickerRow) -> u32 {
    let mut score = 0_u32;
    if let Some(offering) = offering_for_row(row) {
        let text_ok = offering.modalities.as_ref().is_none_or(|modalities| {
            modalities.output.is_empty()
                || modalities
                    .output
                    .iter()
                    .any(|m| m.eq_ignore_ascii_case("text"))
        });
        if text_ok {
            score += 40;
        }
    }
    if row.metadata.tool_calls == Some(true) {
        score += 40;
    }
    if row.metadata.reasoning {
        score += 10;
    }
    if row.metadata.context_window.unwrap_or(0) >= 100_000 {
        score += 10;
    }
    score
}

fn effective_picker_metadata(
    config: &Config,
    provider: Option<ProviderKind>,
    id: &str,
) -> EffectivePickerMetadata {
    effective_picker_metadata_for_identity(config, provider, None, id)
}

fn effective_picker_metadata_for_identity(
    config: &Config,
    provider: Option<ProviderKind>,
    provider_identity: Option<&str>,
    id: &str,
) -> EffectivePickerMetadata {
    effective_picker_metadata_with_codex(config, provider, provider_identity, id, None)
}

fn effective_picker_metadata_with_codex(
    config: &Config,
    provider: Option<ProviderKind>,
    provider_identity: Option<&str>,
    id: &str,
    codex_metadata: Option<&CodexModelMetadata>,
) -> EffectivePickerMetadata {
    let captured = provider.and_then(|kind| {
        let identity = match provider_identity {
            Some(key) => config.legacy_selection_identity(key),
            None => config.builtin_provider_identity(kind),
        }
        .ok()?;
        (identity.provider == kind).then_some(identity)
    });
    if provider.is_some() && captured.is_none() {
        return EffectivePickerMetadata {
            reasoning_unknown: true,
            ..EffectivePickerMetadata::default()
        };
    }
    let offering = captured.as_ref().and_then(|identity| {
        let base_url = config.base_url_for_route(identity);
        codewhale_engine::provider_lake::configured_catalog_offering_for_route(
            config,
            identity.provider,
            identity.key.as_str(),
            &base_url,
            id,
        )
    });
    let card = offering.as_ref().map(ModelReferenceCard::from_offering);
    let registry = codewhale_config::catalog::reviewed::intrinsic_model(id);

    let Some(provider) = provider else {
        return EffectivePickerMetadata {
            context_window: registry.as_ref().and_then(|meta| meta.context_window),
            context_window_unverified: false,
            max_output: registry
                .as_ref()
                .and_then(|meta| meta.generation_default.or(meta.max_output)),
            max_output_unverified: false,
            tool_calls: None,
            reasoning: registry
                .as_ref()
                .is_some_and(|meta| meta.reasoning == Some(true)),
            vision: SupportState::Unknown,
            pricing: if codewhale_engine::pricing::has_pricing_for_model(id) {
                PickerPricing::Known("priced".to_string())
            } else {
                PickerPricing::Unknown
            },
            display_name: None,
            reasoning_unknown: registry
                .as_ref()
                .is_none_or(|meta| meta.reasoning.is_none()),
            declared_usd_input_price: None,
            price_basis: None,
            wire_model_id: None,
            canonical_model: None,
            source: None,
            model_type: None,
            ..EffectivePickerMetadata::default()
        };
    };

    let admitted = captured
        .as_ref()
        .expect("provider metadata admission checked");
    let identity = admitted.key.as_str();
    let context_override = config
        .model_context_windows_for(admitted)
        .and_then(|windows| windows.get(id).copied())
        .or_else(|| config.context_window_for_provider_config(admitted));
    let base_url = config.base_url_for_route(admitted);
    if let Some(declared) = codewhale_runtime::config::configured_model_for_route(
        config, provider, identity, &base_url, id,
    ) {
        let (wire_model_id, canonical_model) = picker_offering_identity(offering.as_ref(), id);
        return EffectivePickerMetadata {
            display_name: declared.display_name.clone(),
            declared_usd_input_price: declared
                .to_catalog_offering()
                .cost
                .as_ref()
                .and_then(|cost| cost.input)
                .map(|price| price.to_string()),
            context_window: context_override.or_else(|| {
                declared
                    .limit
                    .as_ref()
                    .and_then(|limit| limit.context)
                    .and_then(|value| u32::try_from(value).ok())
            }),
            context_window_override: context_override.is_some(),
            max_output: declared
                .limit
                .as_ref()
                .and_then(|limit| limit.output)
                .and_then(|value| u32::try_from(value).ok()),
            tool_calls: declared.tool_call,
            reasoning: declared.reasoning.unwrap_or(false),
            reasoning_unknown: declared.reasoning.is_none(),
            vision: codewhale_config::models_dev::image_input_support(declared.modalities.as_ref()),
            pricing: card
                .as_ref()
                .filter(|card| card.price_label() != "unknown")
                .map_or(PickerPricing::Unknown, |card| {
                    PickerPricing::Known(card.price_label())
                }),
            price_basis: picker_price_basis(card.as_ref().and_then(|card| card.pricing.as_ref())),
            wire_model_id,
            canonical_model,
            source: Some(CatalogSource::ConfigOverride),
            ..EffectivePickerMetadata::default()
        };
    }
    if offering.is_none()
        && provider != ProviderKind::OpenaiCodex
        && codewhale_config::provider_preserves_custom_base_url_model(provider, &base_url)
    {
        return EffectivePickerMetadata {
            context_window: context_override,
            context_window_override: context_override.is_some(),
            reasoning_unknown: true,
            ..EffectivePickerMetadata::default()
        };
    }
    let overrides = CapabilityOverride {
        context_window: context_override,
        ..CapabilityOverride::default()
    };
    let profile = offering.as_ref().map_or_else(
        || resolved_capability_profile_with_overrides(provider, id, overrides.clone()),
        |offering| {
            let route_offering = offering.to_offering();
            resolved_capability_profile_for_route_with_overrides(
                provider,
                id,
                route_offering.capabilities,
                route_offering.limits,
                overrides.clone(),
            )
        },
    );
    let card_context = card
        .as_ref()
        .and_then(|card| card.context_window)
        .map(|tokens| tokens.min(u64::from(u32::MAX)) as u32);
    let preserves_unknown_limits = offering.is_some()
        || (provider == ProviderKind::Together
            && id.eq_ignore_ascii_case(
                codewhale_config::catalog::reviewed::constants::TOGETHER_INKLING_MODEL,
            ));
    let context_window = if context_override.is_some() {
        profile.context_window
    } else if provider == ProviderKind::OpenaiCodex {
        codex_metadata.and_then(|metadata| metadata.context_window)
    } else if preserves_unknown_limits {
        card_context
    } else {
        profile.context_window
    };
    let card_output = card
        .as_ref()
        .and_then(|card| card.max_output)
        .map(|tokens| tokens.min(u64::from(u32::MAX)) as u32);
    // The Codex cache does not publish a route-owned output ceiling. The
    // profile's current value is inherited from the same-id OpenAI API model,
    // so omitting it is more truthful than claiming that API limit for OAuth.
    let max_output = if provider == ProviderKind::OpenaiCodex {
        None
    } else if preserves_unknown_limits {
        card_output
    } else {
        profile.max_output
    };
    let profile_tool_calls = match profile.native_tool_calls {
        SupportState::Supported => Some(true),
        SupportState::Unsupported => Some(false),
        SupportState::Unknown => None,
    };
    let tool_calls = if provider == ProviderKind::OpenaiCodex {
        codex_metadata.and(profile_tool_calls)
    } else {
        offering
            .as_ref()
            .and_then(|offering| offering.tool_call)
            .or(profile_tool_calls)
    };
    let reasoning = if provider == ProviderKind::OpenaiCodex {
        codex_metadata
            .map(|metadata| {
                metadata
                    .reasoning
                    .unwrap_or_else(|| profile.supports_reasoning())
            })
            .unwrap_or(false)
    } else {
        offering
            .as_ref()
            .and_then(|offering| offering.reasoning)
            .unwrap_or_else(|| profile.supports_reasoning())
    };
    let vision = profile.image_input;
    let card_price = card.as_ref().and_then(|card| {
        let label = card.price_label();
        (label != "unknown").then_some(label)
    });
    let pricing_status = card
        .as_ref()
        .and_then(|card| card.pricing.as_ref())
        .map(|pricing| pricing.status_label_at(codewhale_config::catalog::now_unix()));
    let pricing = if provider == ProviderKind::OpenaiCodex {
        PickerPricing::Unavailable
    } else if let Some(status @ ("stale" | "unverified" | "unavailable")) = pricing_status {
        PickerPricing::Status(status)
    } else if let Some(label) = card_price {
        PickerPricing::Known(label)
    } else if codewhale_engine::pricing::has_pricing_for_provider(provider, id) {
        PickerPricing::Known("priced".to_string())
    } else {
        PickerPricing::Unknown
    };
    let price_basis = picker_price_basis(card.as_ref().and_then(|card| card.pricing.as_ref()))
        .or_else(|| {
            matches!(pricing, PickerPricing::Known(_)).then(|| PriceBasis {
                short: "cached",
                detail: "bundled estimate, no fetch clock".to_string(),
            })
        });
    let (wire_model_id, canonical_model) = picker_offering_identity(offering.as_ref(), id);

    // Honesty rungs (#5239, #5440, #5441). A window that reached the picker
    // only through the legacy provider fallback — no offering, no catalog
    // row, no Codex roster, no operator override — is a guess (possibly an
    // `_Nk` name-suffix parse), and an unknown Anthropic-family model's
    // output ceiling is an assumed floor. Both still drive budgets; both
    // must say what they are instead of borrowing a verified label.
    let context_window_unverified = context_window.is_some()
        && context_override.is_none()
        && provider != ProviderKind::OpenaiCodex
        && !preserves_unknown_limits
        && codewhale_config::catalog::reviewed::intrinsic_model(id)
            .and_then(|row| row.context_window)
            .is_none();
    let max_output_unverified = max_output.is_some()
        && matches!(
            provider,
            ProviderKind::Anthropic | ProviderKind::MinimaxAnthropic | ProviderKind::Openmodel
        )
        && !preserves_unknown_limits
        && codewhale_models::max_output_tokens_for_model(id).is_none();

    EffectivePickerMetadata {
        context_window,
        context_window_override: context_override.is_some(),
        context_window_unverified,
        max_output,
        max_output_unverified,
        tool_calls,
        reasoning,
        vision,
        pricing,
        display_name: codex_metadata.and_then(|model| model.display_name.clone()),
        codex_efforts: codex_metadata
            .map(|model| model.efforts.clone())
            .unwrap_or_default(),
        reasoning_unknown: if provider == ProviderKind::OpenaiCodex {
            codex_metadata.is_none_or(|metadata| metadata.reasoning.is_none())
        } else {
            offering
                .as_ref()
                .map_or(profile.reasoning == SupportState::Unknown, |offering| {
                    offering.reasoning.is_none()
                })
        },
        declared_usd_input_price: None,
        price_basis,
        wire_model_id,
        canonical_model,
        source: card.map(|card| card.source),
        model_type: offering
            .as_ref()
            .and_then(|offering| offering.model_type.clone()),
    }
}

fn picker_price_basis(pricing: Option<&OfferingPricing>) -> Option<PriceBasis> {
    let pricing = pricing?;
    let now = codewhale_config::catalog::now_unix();
    let (short, noun) = match pricing.status_label_at(now) {
        "live_estimate" => ("live", "live estimate"),
        "bundled_estimate" => ("cached", "cached estimate"),
        "documented_estimate" => ("documented", "documented estimate"),
        "operator_estimate" => ("operator", "operator estimate"),
        "verified_cloud_estimate" => ("cloud", "verified cloud estimate"),
        "stale" => ("stale", "stale estimate"),
        "unverified" => ("unverified", "unverified estimate"),
        _ => return None,
    };
    let clock = match pricing.expires_at {
        Some(expires_at) if expires_at > now => {
            format!("expires in {}", format_price_span(expires_at - now))
        }
        _ => match pricing.fetched_at.or(pricing.effective_at) {
            Some(fetched_at) => format!(
                "fetched {} ago",
                format_price_span(now.saturating_sub(fetched_at))
            ),
            None => "no fetch clock".to_string(),
        },
    };
    Some(PriceBasis {
        short,
        detail: format!("{noun}, {clock}"),
    })
}

fn format_price_span(secs: u64) -> String {
    let minutes = secs / 60;
    if minutes == 0 {
        "under a minute".to_string()
    } else if minutes < 60 {
        format!("{minutes}m")
    } else if minutes < 24 * 60 {
        format!("{}h", minutes / 60)
    } else {
        format!("{}d", minutes / (24 * 60))
    }
}

fn picker_offering_identity(
    offering: Option<&codewhale_config::catalog::CatalogOffering>,
    id: &str,
) -> (Option<String>, Option<String>) {
    let Some(offering) = offering else {
        return (None, None);
    };
    let differs = |value: &str| !value.eq_ignore_ascii_case(id);
    (
        differs(&offering.wire_model_id).then(|| offering.wire_model_id.clone()),
        offering
            .canonical_model
            .as_deref()
            .filter(|canonical| differs(canonical))
            .map(str::to_string),
    )
}

fn render_picker_model_hint(
    id: &str,
    provider: Option<ProviderKind>,
    metadata: &EffectivePickerMetadata,
    codex_freshness: Option<CodexModelCacheFreshness>,
    provider_catalog_receipt: Option<&(CatalogStatus, bool)>,
) -> String {
    debug_assert_ne!(id, "auto", "Auto rows use the context-aware picker hint");

    let mut parts = Vec::new();

    // `k3` and `kimi-k3` are the same underlying model on two different
    // products, so bare ids read as a confusing duplicate. Name the route:
    // bare `k3` is the Kimi Code membership route (validated pairing with
    // the coding endpoint, #4687), `kimi-k3` is the direct open platform.
    if provider == Some(ProviderKind::Moonshot) {
        match id.trim().to_ascii_lowercase().as_str() {
            "k3" => parts.push("Kimi Code plan route".to_string()),
            "kimi-k3" | "moonshotai/kimi-k3" => parts.push("Moonshot direct route".to_string()),
            _ => {}
        }
    }

    if let Some(context_window) = metadata.context_window {
        // The ChatGPT/Codex OAuth roster reports account-scoped windows (e.g.
        // 272K for gpt-5.x) that differ from the API route's limits by
        // deliberate policy. Label the value as route-scoped so it reads as a
        // route fact, not a wrong generic model limit (TUI-DOG-016).
        if provider == Some(ProviderKind::OpenaiCodex) {
            parts.push(format!(
                "{} ctx · ChatGPT route",
                format_context_window(u64::from(context_window))
            ));
        } else if provider == Some(ProviderKind::Moonshot)
            && id.trim().eq_ignore_ascii_case("k3")
            && context_window == codewhale_models::KIMI_CODE_K3_CONTEXT_WINDOW_TOKENS
        {
            // The membership route's real window is plan-tier dependent
            // (256K on lower tiers, up to 1M on higher ones); this default
            // is the safe floor, raisable via the provider's
            // `context_window` setting when the plan includes 1M.
            parts.push(format!(
                "{} ctx (plan floor; raise via context_window)",
                format_context_window(u64::from(context_window))
            ));
        } else {
            let suffix = if metadata.context_window_unverified {
                " (unverified)"
            } else {
                ""
            };
            parts.push(format!(
                "{} ctx{}",
                format_context_window(u64::from(context_window)),
                suffix
            ));
        }
    }

    if let Some(max_output) = metadata.max_output {
        let suffix = if metadata.max_output_unverified {
            " (assumed floor)"
        } else {
            ""
        };
        parts.push(format!(
            "{} out{}",
            format_context_window(u64::from(max_output)),
            suffix
        ));
    }

    match metadata.tool_calls {
        Some(true) => parts.push("tools".to_string()),
        Some(false) => parts.push("no tools".to_string()),
        None => {}
    }

    if metadata.reasoning_unknown {
        parts.push("reasoning unknown".to_string());
    } else if metadata.reasoning {
        parts.push("reasoning".to_string());
    }

    match metadata.vision {
        SupportState::Supported => parts.push("vision".to_string()),
        SupportState::Unsupported => parts.push("no vision".to_string()),
        SupportState::Unknown => {}
    }

    match &metadata.pricing {
        PickerPricing::Unavailable => {}
        PickerPricing::Known(label) => match metadata.price_basis.as_ref() {
            Some(basis) => parts.push(format!("{label} · {}", basis.detail)),
            None => parts.push(label.clone()),
        },
        PickerPricing::Status(status) => parts.push(
            metadata
                .price_basis
                .as_ref()
                .map_or_else(|| format!("price {status}"), |basis| basis.detail.clone()),
        ),
        PickerPricing::Unknown => parts.push("price unknown".to_string()),
    }
    if let Some(wire) = metadata.wire_model_id.as_deref() {
        parts.push(format!("wire {wire}"));
    }
    if let Some(canonical) = metadata.canonical_model.as_deref() {
        parts.push(format!("canonical {canonical}"));
    }
    let provider_live_source = matches!(metadata.source.as_ref(), Some(CatalogSource::Live { .. }));
    match metadata.source.as_ref() {
        Some(CatalogSource::Live { .. }) => {
            parts.push(provider_catalog_source_label(provider_catalog_receipt))
        }
        Some(CatalogSource::ModelsDevLive { fetched_at }) => {
            let now = codewhale_config::catalog::now_unix();
            let age_secs = now.saturating_sub(*fetched_at);
            if models_dev_live::status().freshness == ModelsDevFreshness::Failed {
                parts.push("refresh failed; cached catalog".to_string());
            } else {
                let status = if *fetched_at > now {
                    CatalogStatus::Unknown
                } else if age_secs >= models_dev_live::DEFAULT_MODELS_DEV_TTL_SECS {
                    CatalogStatus::Stale { age_secs }
                } else {
                    CatalogStatus::Fresh
                };
                parts.push(provider_catalog_source_label(Some(&(status, true))));
            }
        }
        Some(CatalogSource::Bundled | CatalogSource::CodewhaleBundled { .. }) => {
            parts.push("bundled".to_string())
        }
        Some(CatalogSource::CloudFacts { .. }) => parts.push("signed facts".to_string()),
        Some(CatalogSource::ConfigOverride | CatalogSource::UserOverride) => {
            parts.push("user declared (unverified)".to_string())
        }
        None => {}
    }
    if !provider_live_source
        && let Some((CatalogStatus::Failed { reason }, _)) = provider_catalog_receipt
    {
        parts.push(format!("refresh failed ({})", reason.label()));
    }
    if provider == Some(ProviderKind::OpenaiCodex) {
        parts.push(match codex_freshness {
            Some(freshness) => freshness.picker_label().to_string(),
            None => "custom · OAuth roster unconfirmed".to_string(),
        });
    }

    if parts.is_empty() {
        "provider model".to_string()
    } else {
        parts.join(" · ")
    }
}

fn provider_catalog_source_label(receipt: Option<&(CatalogStatus, bool)>) -> String {
    let Some((status, endpoint_matches)) = receipt else {
        return "catalog freshness unknown".to_string();
    };
    if !endpoint_matches {
        return "catalog from different endpoint".to_string();
    }
    match status {
        CatalogStatus::Fresh => "live".to_string(),
        CatalogStatus::Stale { age_secs } => {
            let age_hours = age_secs.saturating_add(3_599) / 3_600;
            format!("stale catalog ({age_hours}h)")
        }
        CatalogStatus::Failed { reason } => {
            format!("refresh failed ({})", reason.label())
        }
        CatalogStatus::Unknown => "catalog freshness unknown".to_string(),
    }
}

impl ModelPickerView {
    /// Rebuild model rows from a fresh app/config snapshot (readiness + catalog).
    pub fn re_resolve_from_app(&mut self, app: &App, config: &Config) {
        self.theme = app.ui_theme;
        let selected = self
            .visible_model_rows()
            .get(self.selected_model_idx)
            .map(|row| {
                (
                    row_provider_identity(row).map(str::to_string),
                    row.id.clone(),
                )
            });
        self.provider_health = app.provider_health.clone();
        self.route_config = config.clone();
        self.initial_external_agent_id = app
            .external_agent
            .as_ref()
            .map(|session| session.agent_id.clone());
        self.pinned_models = picker_pins_for_app(app);
        self.personal_pins.clone_from(&app.pinned_models);
        self.model_action_hits.borrow_mut().clear();
        self.model_rows = picker_model_rows_for_app(app, config);
        self.apply_fleet_route_rows(app, config);
        *self.projection.get_mut() = None;
        self.last_mouse_selected = None;
        self.configured_providers = configured_providers(config)
            .into_iter()
            .filter(|identity| Some(identity) != self.initial_identity.as_ref())
            .collect();
        // Re-anchor to the same exact provider/model after pin sorting changes;
        // preserving only the numeric index can select a different model.
        let reanchored = selected.and_then(|(provider, model)| {
            self.visible_model_rows().iter().position(|row| {
                row.id == model && row_provider_identity(row).map(str::to_owned) == provider
            })
        });
        if let Some(position) = reanchored {
            self.selected_model_idx = position;
            return;
        }
        // Keep selection stable when the row still exists.
        let visible_len = self.visible_model_rows().len();
        if self.selected_model_idx >= visible_len + usize::from(self.show_custom_model_row) {
            self.selected_model_idx = visible_len.saturating_sub(1);
        }
    }
}

impl ModelPickerView {
    /// Exact route of the highlighted catalog row: the target of ⇧P, ⇧F and
    /// Alt+↑↓. `None` on provider-less rows (`auto`) and the custom row.
    fn highlighted_route(&self) -> Option<(ProviderKind, Option<String>, String)> {
        let rows = self.visible_model_rows();
        let row = rows.get(self.selected_model_idx)?;
        Some((row.provider?, row.provider_identity.clone(), row.id.clone()))
    }

    fn toggle_highlighted_pin(&self) -> ViewAction {
        let Some((provider, provider_id, model)) = self.highlighted_route() else {
            return ViewAction::None;
        };
        ViewAction::Emit(ViewEvent::ModelPickerTogglePin {
            provider,
            provider_id,
            model,
        })
    }

    fn set_highlighted_startup(&mut self) -> ViewAction {
        if self.model_row_count() == 0
            || (self.purpose == ModelPickerPurpose::Session
                && self
                    .visible_model_rows()
                    .get(self.selected_model_idx)
                    .is_some_and(|row| row.external_agent.is_some()))
        {
            return ViewAction::None;
        }
        if !self.selected_model_is_selectable() {
            return self.explain_unselectable_selection();
        }
        if self.resolved_context_override_change().is_err() {
            return ViewAction::None;
        }
        ViewAction::EmitAndClose(self.build_apply_event(true))
    }

    fn emit_pin_move(&self, delta: isize) -> ViewAction {
        let Some((provider, provider_id, model)) = self.highlighted_route() else {
            return ViewAction::None;
        };
        ViewAction::Emit(ViewEvent::ModelPickerMovePin {
            provider,
            provider_id,
            model,
            delta,
        })
    }

    /// Show an action receipt inside the picker (see `notice`).
    pub fn set_notice(&mut self, text: String, level: StatusToastLevel) {
        self.notice = Some((text, level));
    }
}

impl ModalView for ModelPickerView {
    fn kind(&self) -> ModalKind {
        ModalKind::ModelPicker
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }

    fn handle_key(&mut self, key: KeyEvent) -> ViewAction {
        self.hovered_action = None;
        self.model_action_hits.borrow_mut().clear();
        self.last_mouse_selected = None;
        self.hovered_row = None;
        self.notice = None;
        // Movement keys come from the shared vocabulary (#6290); the match
        // below owns only the picker's own verbs. The live filter means the
        // typing-safe set — no letter aliases to eat the query.
        if let Some(motion) = codewhale_tui_kit::list_nav::motion_while_typing(&key)
            && self.apply_motion(motion)
        {
            return ViewAction::None;
        }
        match key.code {
            KeyCode::Char('s' | 'S') if key.modifiers == KeyModifiers::CONTROL => {
                self.cycle_sort();
                ViewAction::None
            }
            // Esc carries the browsing context out so the next open can
            // restore it (#4109 picker memory).
            KeyCode::Esc if self.broaden_search() => {
                self.set_provider_filter(None);
                ViewAction::None
            }
            KeyCode::Esc if !self.query.is_empty() => {
                self.update_query(String::new());
                ViewAction::None
            }
            KeyCode::Esc if self.provider_filter.is_some() => {
                self.set_provider_filter(None);
                ViewAction::None
            }
            KeyCode::Esc if self.purpose != ModelPickerPurpose::Session => {
                let editor_id = match self.purpose {
                    ModelPickerPurpose::FleetRoute { editor_id, .. }
                    | ModelPickerPurpose::FleetProfileRoute { editor_id, .. } => editor_id,
                    ModelPickerPurpose::Session => unreachable!(),
                };
                ViewAction::EmitAndClose(ViewEvent::FleetAssignmentPickerDismissed { editor_id })
            }
            KeyCode::Esc => ViewAction::EmitAndClose(ViewEvent::ModelPickerDismissed {
                catalog_view: self.view.browses_all_providers(),
                view: self.view.memory_name().to_string(),
                selected_row_id: {
                    let rows = self.visible_model_rows();
                    rows.get(self.selected_model_idx).map(|row| row.id.clone())
                },
            }),
            KeyCode::Enter if self.model_row_count() == 0 => ViewAction::None,
            KeyCode::Enter if !self.selected_model_is_selectable() => {
                // Never silently ignore Enter on locked models — surface the
                // readiness reason and offer provider setup.
                self.explain_unselectable_selection()
            }
            KeyCode::Enter => {
                if self.resolved_context_override_change().is_err() {
                    return ViewAction::None;
                }
                ViewAction::EmitAndClose(self.build_apply_event(false))
            }
            KeyCode::Char(ch)
                if ch.eq_ignore_ascii_case(&'d')
                    && ((key.modifiers == KeyModifiers::SHIFT && self.query.is_empty())
                        || (key.modifiers == KeyModifiers::ALT
                            && self.purpose == ModelPickerPurpose::Session
                            && self
                                .visible_model_rows()
                                .get(self.selected_model_idx)
                                .is_none_or(|row| row.external_agent.is_none()))) =>
            {
                self.set_highlighted_startup()
            }
            // ⇧P / ⇧F act on the highlighted row while no search is typed;
            // while searching they are query text, so `Step-5-Preview` types
            // its `P` instead of pinning a row. Ctrl+P / Ctrl+F act on the
            // highlighted row either way, so a model found by search can still
            // be pinned or added to Fleet (#6500). Some terminals report the
            // chord as lowercase + SHIFT, hence `eq_ignore_ascii_case`.
            KeyCode::Char(ch)
                if ch.eq_ignore_ascii_case(&'p')
                    && ((key.modifiers == KeyModifiers::SHIFT && self.query.is_empty())
                        || key.modifiers == KeyModifiers::CONTROL) =>
            {
                self.toggle_highlighted_pin()
            }
            KeyCode::Char(ch)
                if ch.eq_ignore_ascii_case(&'f')
                    && self.purpose == ModelPickerPurpose::Session
                    && ((key.modifiers == KeyModifiers::SHIFT && self.query.is_empty())
                        || key.modifiers == KeyModifiers::CONTROL) =>
            {
                let Some((provider, provider_id, model)) = self.highlighted_route() else {
                    return ViewAction::None;
                };
                ViewAction::Emit(ViewEvent::ModelPickerToggleFleet {
                    provider,
                    provider_id,
                    model,
                })
            }
            KeyCode::Up if key.modifiers.contains(KeyModifiers::ALT) && self.query.is_empty() => {
                self.emit_pin_move(-1)
            }
            KeyCode::Down if key.modifiers.contains(KeyModifiers::ALT) && self.query.is_empty() => {
                self.emit_pin_move(1)
            }
            // Cycle catalog views (#4115) without shadowing a typed provider
            // name such as `anthropic` or `azure`.
            KeyCode::Char('A') if key.modifiers == KeyModifiers::SHIFT && self.query.is_empty() => {
                self.toggle_view();
                ViewAction::None
            }
            KeyCode::Char(ch)
                if key.modifiers == KeyModifiers::SHIFT
                    && self.query.is_empty()
                    && ch.eq_ignore_ascii_case(&'t') =>
            {
                self.cycle_provider_filter();
                ViewAction::None
            }
            KeyCode::Char(ch)
                if self.focus == Pane::Model
                    && !key
                        .modifiers
                        .contains(crossterm::event::KeyModifiers::CONTROL) =>
            {
                let mut query = self.query.clone();
                query.push(ch);
                self.update_query(query);
                ViewAction::None
            }
            KeyCode::Char(ch)
                if self.editing_custom_context()
                    && !key
                        .modifiers
                        .contains(crossterm::event::KeyModifiers::CONTROL)
                    && (ch.is_ascii_alphanumeric() || ch == '.' || ch == '_' || ch == ',') =>
            {
                self.custom_context_input.push(ch);
                self.custom_context_error = None;
                ViewAction::None
            }
            KeyCode::Backspace
                if self.editing_custom_context() && !self.custom_context_input.is_empty() =>
            {
                self.custom_context_input.pop();
                self.custom_context_error = None;
                ViewAction::None
            }
            KeyCode::Backspace if self.focus == Pane::Model && !self.query.is_empty() => {
                let mut query = self.query.clone();
                query.pop();
                self.update_query(query);
                ViewAction::None
            }
            // Explicit readiness + catalog refresh (safe, non-destructive).
            // Plain `r` remains a route-search character.
            KeyCode::Char('r') | KeyCode::Char('R')
                if key.modifiers == crossterm::event::KeyModifiers::CONTROL =>
            {
                ViewAction::Emit(ViewEvent::ModelPickerRefresh)
            }
            _ => ViewAction::None,
        }
    }

    fn handle_paste(&mut self, text: &str) -> bool {
        self.model_action_hits.get_mut().clear();
        self.hovered_action = None;
        if self.editing_custom_context() {
            let text = text.trim();
            if !text.is_empty() {
                self.custom_context_input
                    .push_str(&text.replace(char::is_control, " "));
                self.custom_context_error = None;
            }
            return true;
        }
        if self.focus == Pane::Model {
            let sanitized = text
                .trim_end_matches(['\r', '\n'])
                .replace("\r\n", "\n")
                .replace(char::is_control, " ");
            if !sanitized.is_empty() {
                let mut query = self.query.clone();
                query.push_str(&sanitized);
                self.update_query(query);
            }
            return true;
        }
        false
    }

    fn handle_mouse(&mut self, mouse: MouseEvent) -> ViewAction {
        let action = self
            .model_action_hits
            .borrow()
            .iter()
            .find_map(|(rect, action)| {
                rect.contains((mouse.column, mouse.row).into())
                    .then_some(*action)
            });
        if mouse.kind == MouseEventKind::Moved {
            self.hovered_action = action;
        }
        if mouse.kind == MouseEventKind::Down(MouseButton::Left) {
            self.model_action_hits.get_mut().clear();
            self.hovered_action = None;
            if let Some(action) = action {
                self.last_mouse_selected = None;
                return match action {
                    ModelRowAction::Pin => self.toggle_highlighted_pin(),
                    ModelRowAction::Startup => self.set_highlighted_startup(),
                };
            }
        }
        let over_catalog = self
            .catalog_action_hitbox
            .borrow()
            .is_some_and(|rect| rect.contains((mouse.column, mouse.row).into()));
        if mouse.kind == MouseEventKind::Moved {
            self.catalog_action_hovered = over_catalog;
        }
        if over_catalog && mouse.kind == MouseEventKind::Down(MouseButton::Left) {
            self.toggle_view();
            self.catalog_action_hovered = false;
            self.last_mouse_selected = None;
            return ViewAction::None;
        }
        match mouse.kind {
            MouseEventKind::Moved => {
                self.hovered_row =
                    self.row_hitboxes
                        .borrow()
                        .iter()
                        .find_map(|(rect, pane, idx)| {
                            rect.contains((mouse.column, mouse.row).into())
                                .then_some((*pane, *idx))
                        });
                ViewAction::None
            }
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
                self.hovered_action = None;
                self.model_action_hits.borrow_mut().clear();
                self.last_mouse_selected = None;
                self.hovered_row = None;
                let pane = self.pane_hitboxes.borrow().iter().find_map(|(rect, pane)| {
                    rect.contains(ratatui::layout::Position::new(mouse.column, mouse.row))
                        .then_some(*pane)
                });
                let Some(pane) = pane else {
                    return ViewAction::None;
                };
                self.focus = pane;
                if mouse.kind == MouseEventKind::ScrollUp {
                    self.move_up();
                } else {
                    self.move_down();
                }
                ViewAction::None
            }
            MouseEventKind::Down(MouseButton::Left) => {
                let column = self
                    .column_hitboxes
                    .borrow()
                    .iter()
                    .find_map(|(rect, column)| {
                        rect.contains(ratatui::layout::Position::new(mouse.column, mouse.row))
                            .then_some(*column)
                    });
                if let Some(column) = column {
                    // Sorting acts on the Model pane, so the header click
                    // moves focus there too — otherwise the next keystroke or
                    // wheel event edits the pane that previously had focus.
                    self.focus = Pane::Model;
                    self.sort_column(column);
                    return ViewAction::None;
                }
                let clicked = self
                    .row_hitboxes
                    .borrow()
                    .iter()
                    .find_map(|(rect, pane, idx)| {
                        rect.contains(ratatui::layout::Position::new(mouse.column, mouse.row))
                            .then_some((*pane, *idx))
                    });
                let Some((pane, idx)) = clicked else {
                    return ViewAction::None;
                };
                let apply = self.last_mouse_selected == Some((pane, idx))
                    && self.focus == pane
                    && match pane {
                        Pane::Model => self.selected_model_idx == idx,
                        Pane::Effort => self.selected_effort_idx == idx,
                        Pane::Context => self.selected_context_idx == idx,
                    };
                self.focus = pane;
                match pane {
                    Pane::Model => {
                        self.selected_model_idx = idx.min(self.model_row_count().saturating_sub(1));
                        self.select_effort_for_current_model();
                    }
                    Pane::Effort => {
                        self.selected_effort_idx =
                            idx.min(self.current_efforts().len().saturating_sub(1));
                        self.selected_effort_request = self.resolved_effort();
                    }
                    Pane::Context => {
                        self.selected_context_idx =
                            idx.min(CONTEXT_CHOICES.len().saturating_sub(1));
                        self.custom_context_error = None;
                    }
                }
                self.last_mouse_selected = Some((pane, idx));
                if apply && self.selected_model_is_selectable() {
                    if self.resolved_context_override_change().is_err() {
                        return ViewAction::None;
                    }
                    ViewAction::EmitAndClose(self.build_apply_event(false))
                } else if apply {
                    self.explain_unselectable_selection()
                } else {
                    ViewAction::None
                }
            }
            _ => ViewAction::None,
        }
    }

    fn render(&self, area: Rect, buf: &mut Buffer) {
        self.render_route(area, buf);
    }
}

impl ModelPickerView {
    fn render_route(&self, area: Rect, buf: &mut Buffer) {
        self.model_action_hits.borrow_mut().clear();
        self.row_hitboxes.borrow_mut().clear();
        self.column_hitboxes.borrow_mut().clear();
        self.pane_hitboxes.borrow_mut().clear();
        *self.catalog_action_hitbox.borrow_mut() = None;
        let view = self.effective_view();
        let view_action: std::borrow::Cow<'static, str> = match view {
            _ if self.broaden_search() => tr(self.locale, MessageId::RouteActionSearchAnyModel),
            ModelListView::Configured => format!(
                "{} ({})",
                tr(self.locale, MessageId::RouteBrowseCatalog),
                self.model_rows
                    .iter()
                    .filter(|row| row.provider.is_some())
                    .count()
            )
            .into(),
            other => other.next().title_label().into(),
        };
        let title = self
            .assignment_context
            .as_ref()
            .map(|(role, _)| {
                format!(
                    "{} · {role}",
                    tr(self.locale, MessageId::SettingSubjectModel)
                )
            })
            .unwrap_or_else(|| {
                tr(self.locale, MessageId::RouteSurfaceTitle).replace("{view}", view.title_label())
            });
        let title = match self.provider_filter.as_deref() {
            Some(key) => format!("{title} · {}", provider_filter_label(key)),
            None => title,
        };
        let accent = active_modal_accent_color();
        let action_style = if self.catalog_action_hovered {
            menu_style::hovered_row_style().fg(accent)
        } else {
            Style::default().fg(accent).underlined()
        };
        let mut frame = SurfaceFrame::new(title);
        let title_fits_beside_pill = self.assignment_context.is_none()
            || unicode_width::UnicodeWidthStr::width(frame.title.as_ref())
                + unicode_width::UnicodeWidthStr::width(view_action.as_ref())
                + 12
                <= usize::from(area.width);
        if area.width >= 28 && area.height > 0 && title_fits_beside_pill {
            frame = frame.right_pill(view_action.clone(), action_style);
        }
        let (inner, pill_hitbox) = render_surface_frame(area, buf, frame);
        *self.catalog_action_hitbox.borrow_mut() = pill_hitbox;
        let searching = !self.query.is_empty();
        let show_advanced_hints = inner.width >= 88 && inner.height >= 24;
        let mut footer_hints = vec![ActionHint::new(
            "↑↓",
            tr(self.locale, MessageId::PickerActionMove),
        )];
        if self.can_edit_effort() {
            footer_hints.push(ActionHint::new(
                "Tab",
                tr(self.locale, MessageId::PickerActionSwitch),
            ));
        }
        if inner.height >= 12 {
            footer_hints.push(ActionHint::new(
                tr(self.locale, MessageId::RouteActionType),
                if let Some(key) = self.provider_filter.as_deref() {
                    format!(
                        "{} · {}",
                        tr(self.locale, MessageId::SessionsActionSearch),
                        provider_filter_label(key)
                    )
                } else {
                    tr(self.locale, MessageId::RouteActionSearchAnyModel).into_owned()
                },
            ));
        }
        if self.model_row_count() > 0 {
            let action: std::borrow::Cow<'static, str> = if !self.selected_model_is_selectable() {
                tr(self.locale, MessageId::PickerActionUnavailable)
            } else if self.purpose == ModelPickerPurpose::Session {
                format!(
                    "{} · {}",
                    tr(self.locale, self.apply_action_id()),
                    tr(self.locale, MessageId::ConfigSourceSession)
                )
                .into()
            } else {
                tr(self.locale, self.apply_action_id())
            };
            footer_hints.push(ActionHint::new("Enter", action));
        }
        if !searching && inner.height >= 12 {
            footer_hints.push(ActionHint::new("⇧A", view_action));
        }
        footer_hints.push(ActionHint::new(
            "Esc",
            tr(
                self.locale,
                if self.broaden_search() {
                    MessageId::RouteActionSearchAnyModel
                } else if searching {
                    MessageId::PickerActionClearSearch
                } else if self.provider_filter.is_some() {
                    MessageId::PickerActionBrowseAll
                } else {
                    MessageId::PickerActionCancel
                },
            ),
        ));
        let content = render_modal_footer(inner, buf, &footer_hints);

        self.ensure_projection();
        let total_models = self
            .model_rows
            .iter()
            .filter(|row| row.provider.is_some())
            .count();
        let visible_count = self
            .projection
            .borrow()
            .as_ref()
            .map_or(0, |p| p.rows.len());

        let show_rule = content.height >= 10;
        let show_filter_bar = content.height >= 6;
        let show_routes = self.purpose == ModelPickerPurpose::Session && content.height >= 10;
        let stacked_routes = show_routes && content.width < 72;
        let top_rows = 1
            + u16::from(show_filter_bar)
            + u16::from(show_rule)
            + u16::from(show_routes)
            + u16::from(stacked_routes);
        let shell = ratatui::layout::Layout::default()
            .direction(ratatui::layout::Direction::Vertical)
            .constraints([
                ratatui::layout::Constraint::Length(top_rows),
                ratatui::layout::Constraint::Min(1),
            ])
            .split(content);
        let top = shell[0];
        let provider_label = self
            .resolved_admitted_identity()
            .as_ref()
            .or(self.initial_identity.as_ref())
            .map_or("unavailable", |identity| {
                identity
                    .compatibility()
                    .map_or(identity.key.as_str(), |row| row.label)
            })
            .to_string();
        let blocked_suffix = self
            .visible_model_rows()
            .get(self.selected_model_idx)
            .and_then(|row| row.blocked_reason.as_deref())
            .map(|reason| format!(" · ! {reason}"))
            .unwrap_or_default();
        let preview = self.purpose == ModelPickerPurpose::Session
            && self.assignment_context.is_none()
            && self.notice.is_none()
            && blocked_suffix.is_empty()
            && self.selected_model_is_selectable()
            && self.highlighted_route().is_some();
        let status_row = Rect { height: 1, ..top };
        Paragraph::new(Line::from(vec![
            Span::styled(
                self.assignment_context
                    .as_ref()
                    .map(|(_, scope)| format!("{scope} · "))
                    .unwrap_or_else(|| {
                        if preview {
                            format!(
                                "Enter {} → ",
                                tr(self.locale, MessageId::ConfigSourceSession)
                            )
                        } else {
                            format!("{} ", tr(self.locale, MessageId::RouteProviderLabel))
                        }
                    }),
                Style::default().fg(palette::TEXT_MUTED),
            ),
            Span::styled(
                if preview {
                    fit_identifier(
                        &format!("{provider_label} / {}", self.resolved_model()),
                        usize::from(top.width.saturating_sub(18)),
                    )
                } else {
                    provider_label
                },
                Style::default().fg(palette::TEXT_PRIMARY).bold(),
            ),
            Span::styled(blocked_suffix, Style::default().fg(palette::STATUS_WARNING)),
            Span::styled(
                self.notice
                    .as_ref()
                    .map(|(text, _)| format!(" · {text}"))
                    .unwrap_or_default(),
                self.notice
                    .as_ref()
                    .map(|(_, level)| palette::chrome_style(&self.theme, level.ink()))
                    .unwrap_or_default(),
            ),
            Span::styled(
                if self.assignment_context.is_some() {
                    ""
                } else {
                    catalog_freshness_title_suffix()
                },
                Style::default().fg(palette::TEXT_MUTED),
            ),
        ]))
        .render(status_row, buf);

        if show_filter_bar && top.height >= 2 {
            let filter_row = Rect {
                y: top.y.saturating_add(1),
                height: 1,
                ..top
            };
            let ascii = crate::tui::color_compat::ascii_safe_enabled();
            let caret = if ascii { "_" } else { "▏" };
            let count_text = format!("{visible_count}/{total_models}");
            let mut filter_spans = if searching {
                vec![
                    Span::styled(
                        tr(self.locale, MessageId::HelpFilterPrefix),
                        Style::default().fg(accent).bold(),
                    ),
                    Span::styled(
                        self.query.clone(),
                        Style::default().fg(palette::TEXT_PRIMARY).bold(),
                    ),
                    Span::styled(caret, Style::default().fg(accent)),
                ]
            } else {
                vec![
                    Span::styled("/ ", Style::default().fg(palette::TEXT_DIM)),
                    Span::styled(
                        tr(self.locale, MessageId::ModelPickerFilterPlaceholder),
                        Style::default().fg(palette::TEXT_DIM),
                    ),
                ]
            };
            filter_spans.push(Span::styled(
                format!("  ({count_text})"),
                Style::default().fg(palette::TEXT_MUTED),
            ));
            Paragraph::new(Line::from(filter_spans)).render(filter_row, buf);
        }
        if show_routes {
            let current = self.initial_external_agent_id.clone().unwrap_or_else(|| {
                format!("{}/{}", self.initial_provider_identity, self.initial_model)
            });
            let startup = self
                .startup_route
                .as_ref()
                .map(|(provider, model)| format!("{provider}/{model}"))
                .unwrap_or_else(|| tr(self.locale, MessageId::ConfigUnavailable).into_owned());
            let width = if stacked_routes {
                top.width
            } else {
                top.width / 2
            };
            for (index, (label, value)) in [
                (MessageId::ModelPickerSectionCurrent, current),
                (MessageId::ConfigFactStartup, startup),
            ]
            .into_iter()
            .enumerate()
            {
                let x = if stacked_routes {
                    top.x
                } else {
                    top.x + index as u16 * width
                };
                let y = top.y + 2 + if stacked_routes { index as u16 } else { 0 };
                let label = format!("{}  ", tr(self.locale, label));
                let available = usize::from(width)
                    .saturating_sub(unicode_width::UnicodeWidthStr::width(label.as_str()) + 1);
                Paragraph::new(Line::from(vec![
                    Span::styled(label, Style::default().fg(palette::TEXT_SOFT)),
                    Span::styled(
                        codewhale_tui_kit::ui_text::semantic_truncate(&value, available),
                        Style::default().fg(palette::TEXT_PRIMARY),
                    ),
                ]))
                .render(Rect::new(x, y, width, 1), buf);
            }
        }
        if show_rule && top.height >= top_rows {
            render_modal_rule(
                Rect {
                    y: top.y.saturating_add(top_rows.saturating_sub(1)),
                    height: 1,
                    ..top
                },
                buf,
            );
        }

        let mut layout = widen_model_pane(ListDetailLayout::split(shell[1], 24));
        if !self.can_edit_effort() {
            layout.list = shell[1];
        } else if layout.stacked && shell[1].height < 12 {
            let model_height = if self.focus == Pane::Model {
                shell[1].height.saturating_sub(1)
            } else {
                u16::from(shell[1].height > 0)
            };
            layout.list = Rect::new(shell[1].x, shell[1].y, shell[1].width, model_height);
            layout.detail = Rect::new(
                shell[1].x,
                shell[1].y + model_height,
                shell[1].width,
                shell[1].height.saturating_sub(model_height),
            );
        }

        let projection = self.projection.borrow();
        let model_rows = &projection.as_ref().unwrap().rows;
        let model_title = if self.query.trim().is_empty() {
            format!("Model · {}", self.effective_view().title_label())
        } else {
            format!("Model: {}", self.query.trim())
        };
        self.render_pane(
            layout.list,
            buf,
            &model_title,
            model_rows,
            PaneRenderState {
                pane: Pane::Model,
                selected: self.selected_model_idx,
                focused: self.focus == Pane::Model,
            },
        );

        if !self.can_edit_effort() {
            return;
        }
        if !layout.stacked && layout.detail.x > layout.list.right() {
            let div_x = layout.list.right();
            let div_sym = if crate::tui::color_compat::ascii_safe_enabled() {
                "|"
            } else {
                "│"
            };
            let div_style = Style::default().fg(active_modal_border_color());
            for y in shell[1].top()..shell[1].bottom() {
                buf[(div_x, y)].set_symbol(div_sym).set_style(div_style);
            }
        }
        let effort_provider = self.resolved_provider().unwrap_or(self.initial_provider);
        let current_efforts = self.current_efforts();
        let selected_effort_idx = self
            .selected_effort_idx
            .min(current_efforts.len().saturating_sub(1));
        let effort_rows: Vec<PaneRow> = current_efforts
            .iter()
            .map(|effort| {
                let label = effort
                    .display_label_for_provider(effort_provider)
                    .to_string();
                let hint = match effort {
                    ReasoningEffort::Auto => "choose per turn".to_string(),
                    ReasoningEffort::Off => "no extra reasoning".to_string(),
                    ReasoningEffort::Minimal => "minimal reasoning".to_string(),
                    ReasoningEffort::Low => "lighter reasoning".to_string(),
                    ReasoningEffort::Medium => "balanced reasoning".to_string(),
                    ReasoningEffort::High => "deeper reasoning".to_string(),
                    ReasoningEffort::XHigh => "extra-high reasoning".to_string(),
                    ReasoningEffort::Ultra => "ultra reasoning".to_string(),
                    ReasoningEffort::Max => "maximum reasoning".to_string(),
                };
                PaneRow::effort(label, hint)
            })
            .collect();
        let detail_pane = if show_advanced_hints && layout.detail.height >= 4 {
            let sep = if crate::tui::color_compat::ascii_safe_enabled() {
                " - "
            } else {
                " · "
            };
            let mut parts = Vec::new();
            if !searching {
                parts.push(match self.provider_filter.as_deref() {
                    Some(filter) => format!(
                        "⇧T {}: {}",
                        tr(self.locale, MessageId::RouteProviderLabel),
                        provider_filter_label(filter)
                    ),
                    None => format!("⇧T {}", tr(self.locale, MessageId::RouteProviderLabel)),
                });
            }
            parts.push(format!(
                "Ctrl+S {}",
                tr(self.locale, MessageId::SessionsActionSort)
            ));
            if self.highlighted_route().is_some() && self.purpose == ModelPickerPurpose::Session {
                let fleet_key = if searching { "Ctrl+F" } else { "⇧F" };
                parts.push(format!(
                    "{fleet_key} {}",
                    tr(self.locale, MessageId::PickerActionFleet)
                ));
            }
            let hint_paragraph = Paragraph::new(Line::from(Span::styled(
                parts.join(sep),
                Style::default().fg(palette::TEXT_DIM),
            )))
            .wrap(ratatui::widgets::Wrap { trim: true });
            let max_hint_height = layout.detail.height.saturating_sub(3).min(4);
            let hint_height = u16::try_from(hint_paragraph.line_count(layout.detail.width.max(1)))
                .unwrap_or(max_hint_height)
                .clamp(1, max_hint_height.max(1));
            if layout.detail.height >= hint_height.saturating_add(2) {
                let body_height = layout.detail.height.saturating_sub(hint_height);
                let hint_area = Rect::new(
                    layout.detail.x,
                    layout.detail.y.saturating_add(body_height),
                    layout.detail.width,
                    hint_height,
                );
                hint_paragraph.render(hint_area, buf);
                Rect {
                    height: body_height,
                    ..layout.detail
                }
            } else {
                layout.detail
            }
        } else {
            layout.detail
        };
        if self.can_edit_context() && detail_pane.height >= 10 {
            let effort_height = (effort_rows.len() as u16)
                .saturating_add(2)
                .min(detail_pane.height.saturating_sub(6))
                .max(3);
            let thinking_area = Rect {
                height: effort_height,
                ..detail_pane
            };
            let context_area = Rect {
                y: detail_pane.y.saturating_add(effort_height),
                height: detail_pane.height.saturating_sub(effort_height),
                ..detail_pane
            };
            self.render_pane(
                thinking_area,
                buf,
                "Thinking",
                &effort_rows,
                PaneRenderState {
                    pane: Pane::Effort,
                    selected: selected_effort_idx,
                    focused: self.focus == Pane::Effort,
                },
            );
            self.render_context_pane(context_area, buf);
        } else if self.can_edit_context() && self.focus == Pane::Context {
            self.render_context_pane(detail_pane, buf);
        } else {
            self.render_pane(
                detail_pane,
                buf,
                "Thinking",
                &effort_rows,
                PaneRenderState {
                    pane: Pane::Effort,
                    selected: selected_effort_idx,
                    focused: self.focus == Pane::Effort,
                },
            );
        }
    }

    fn render_context_pane(&self, area: Rect, buf: &mut Buffer) {
        if area.height < 3 || area.width < 12 {
            return;
        }
        let focused = self.focus == Pane::Context;
        let selected_idx = self
            .selected_context_idx
            .min(CONTEXT_CHOICES.len().saturating_sub(1));
        let warning_text = self
            .custom_context_error
            .as_deref()
            .unwrap_or(CONTEXT_WARNING_LINE);
        let warning_style = if self.custom_context_error.is_some() {
            Style::default().fg(palette::STATUS_ERROR)
        } else {
            Style::default().fg(palette::TEXT_DIM)
        };
        let warning_para = Paragraph::new(Line::from(Span::styled(warning_text, warning_style)))
            .wrap(ratatui::widgets::Wrap { trim: true });
        let max_warn_height = area.height.saturating_sub(3).min(3);
        let warn_height = u16::try_from(warning_para.line_count(area.width.max(1)))
            .unwrap_or(max_warn_height)
            .clamp(1, max_warn_height.max(1));
        let pane_height = area.height.saturating_sub(warn_height);
        let pane_area = Rect {
            height: pane_height,
            ..area
        };
        let warn_area = Rect {
            y: area.y.saturating_add(pane_height),
            height: warn_height,
            ..area
        };
        let rows: Vec<PaneRow> = CONTEXT_CHOICES
            .iter()
            .map(|choice| match choice {
                ContextChoice::Auto => {
                    PaneRow::effort("auto".to_string(), "catalog/provider limit".to_string())
                }
                ContextChoice::Tokens(tokens) => PaneRow::effort(
                    format_context_window(u64::from(*tokens)),
                    format!("{tokens} tokens"),
                ),
                ContextChoice::Custom => {
                    let label = if self.custom_context_input.is_empty() {
                        "custom".to_string()
                    } else {
                        format!("custom [{}]", self.custom_context_input)
                    };
                    PaneRow::effort(label, "type e.g. 272k, 1m".to_string())
                }
            })
            .collect();
        self.render_pane(
            pane_area,
            buf,
            "Context",
            &rows,
            PaneRenderState {
                pane: Pane::Context,
                selected: selected_idx,
                focused,
            },
        );
        warning_para.render(warn_area, buf);
    }
}

/// Rows one PageUp/PageDown travels. Pages clamp at the ends per the shared
/// vocabulary instead of wrapping (#6290).
const MODEL_PAGE: usize = 5;

/// Previous index in a list that rotates: 0 wraps to the last row.
/// `count` must be non-zero.
fn wrapping_prev(index: usize, count: usize) -> usize {
    if index == 0 {
        count - 1
    } else {
        (index - 1).min(count - 1)
    }
}

/// Next index in a list that rotates: the last row wraps to 0.
/// `count` must be non-zero.
fn wrapping_next(index: usize, count: usize) -> usize {
    if index + 1 >= count { 0 } else { index + 1 }
}

pub(crate) fn picker_efforts_for_route(
    provider: ProviderKind,
    base_url: &str,
    wire_model: &str,
    model_is_auto: bool,
) -> Vec<ReasoningEffort> {
    if model_is_auto {
        return AUTO_MODEL_PICKER_EFFORTS.to_vec();
    }
    distinct_effective_efforts(
        route_picker_efforts(provider, base_url, wire_model),
        provider,
        base_url,
        wire_model,
    )
}

/// The tier a concrete route receives for `effort`: the route-constrained
/// receipt tier when the route's dialect is narrower than the generic
/// normalization (Z.ai GLM, Kimi Code K3), otherwise
/// [`ReasoningEffort::normalize_for_route`]. This is the effective tier the
/// effort status line and Work receipts report, so the ladder and the cycler
/// dedupe against the same value the operator sees.
pub(crate) fn effective_tier_for_route(
    effort: ReasoningEffort,
    provider: ProviderKind,
    base_url: &str,
    wire_model: &str,
) -> ReasoningEffort {
    match codewhale_engine::work_graph::constrained_effective_reasoning_for_route(
        effort.into(),
        provider,
        base_url,
        wire_model,
    )
    .map(codewhale_engine::reasoning_preference::EffectiveReasoningEffort::from)
    {
        Some(codewhale_engine::reasoning_preference::EffectiveReasoningEffort::Tier(tier)) => tier,
        _ => effort.normalize_for_route(provider, base_url, wire_model),
    }
}

/// Drop rungs that resolve to the same effective tier as another rung on the
/// route (#6650). The picker and the Ctrl+T cycler walk this ladder, so a rung
/// whose effective tier is already offered would be a row that changes
/// nothing and a key press that does nothing — DeepSeek's `medium` lands on
/// `high`, Z.ai GLM-5.2's `low` lands on `high`, an always-thinking route's
/// `off` lands on its lowest tier, and a catalog `thinking: disabled` value
/// the effort dialect cannot express lands on the catalog default. When two
/// rungs collide, the one whose own value is the effective tier wins, so the
/// row names what the route will receive. `Auto` always stays: it is the
/// "leave it to the route" preference, not a tier, and is displayed as its
/// own state. Routes whose effective tier cannot be proven (a custom endpoint,
/// an enabled-but-untiered toggle) keep their rows.
fn distinct_effective_efforts(
    efforts: Vec<ReasoningEffort>,
    provider: ProviderKind,
    base_url: &str,
    wire_model: &str,
) -> Vec<ReasoningEffort> {
    let effective =
        |effort: ReasoningEffort| effective_tier_for_route(effort, provider, base_url, wire_model);
    let mut seen = Vec::with_capacity(efforts.len());
    let mut distinct = Vec::with_capacity(efforts.len());
    for &effort in &efforts {
        if effort == ReasoningEffort::Auto {
            distinct.push(effort);
            continue;
        }
        let tier = effective(effort);
        if (tier != effort && efforts.contains(&tier)) || seen.contains(&tier) {
            continue;
        }
        seen.push(tier);
        distinct.push(effort);
    }
    distinct
}

fn route_picker_efforts(
    provider: ProviderKind,
    base_url: &str,
    wire_model: &str,
) -> Vec<ReasoningEffort> {
    // Exact-route overrides still win over catalog metadata: Kimi Code K3
    // (including the K3.1 family spellings, which inherit the K3 contracts on
    // the same membership endpoints) and OpenAI Codex have wire dialects the
    // generic Models.dev shape does not fully describe.
    if codewhale_runtime::config::is_exact_kimi_code_k3_route(provider, base_url, wire_model)
        || codewhale_runtime::config::is_kimi_code_k31_route(provider, base_url, wire_model)
    {
        return KIMI_CODE_K3_PICKER_EFFORTS.to_vec();
    }
    if provider == ProviderKind::OpenaiCodex {
        // Per-account tier metadata is reachable only through
        // `codex_model_cache::model_roster_for(config)`: the roster snapshot is
        // keyed by the signed-in registration, so this signature-only helper
        // cannot read it and keeps the conservative wire ladder. The roster
        // does carry tiers when the account publishes them (#6396).
        return CODEX_PICKER_EFFORTS.to_vec();
    }
    if provider == ProviderKind::OllamaCloud {
        return OLLAMA_CLOUD_PICKER_EFFORTS.to_vec();
    }
    if provider == ProviderKind::Vllm
        && let Some(spec) = codewhale_config::local_reasoning::local_reasoning_spec(wire_model)
    {
        return std::iter::once(ReasoningEffort::Auto)
            .chain(
                spec.tiers
                    .iter()
                    .filter_map(|tier| ReasoningEffort::from_catalog_token(tier)),
            )
            .collect();
    }
    if let Some(offering) = ReasoningEffort::offering_for_reasoning(provider, base_url, wire_model)
        && let Some(catalog_efforts) = catalog_picker_efforts(&offering)
    {
        return catalog_efforts;
    }
    // A route that states the model has no reasoning gets no tier rows (#6396).
    // An unstated fact keeps the provider ladder: a tier is a wire dialect, and
    // unknown support is not the same claim as no support.
    if ReasoningEffort::offering_for_reasoning(provider, base_url, wire_model)
        .is_some_and(|offering| offering.reasoning == Some(false))
    {
        return vec![ReasoningEffort::Auto];
    }
    if matches!(provider, codewhale_config::ProviderKind::Deepseek) {
        return DEEPSEEK_PICKER_EFFORTS.to_vec();
    }
    DEFAULT_PICKER_EFFORTS.to_vec()
}

/// Build thinking-tier rows from Models.dev `reasoning_options` when present.
///
/// Expected shape (already parsed onto the catalog offering):
/// `[{ "type": "effort", "values": ["high", "max"] }]`.
/// Non-effort option types (e.g. MiniMax `thinking`) are mapped when their
/// values collapse cleanly onto our tier vocabulary; unknown values are
/// skipped. Returns `None` when the catalog has no usable effort list so the
/// caller can keep the provider default rather than inventing tiers.
fn catalog_picker_efforts(
    offering: &codewhale_config::catalog::CatalogOffering,
) -> Option<Vec<ReasoningEffort>> {
    if let Some(mut efforts) = ReasoningEffort::catalog_effort_values_for_offering(offering) {
        if !efforts.contains(&ReasoningEffort::Auto) {
            efforts.insert(0, ReasoningEffort::Auto);
        }
        return Some(efforts);
    }

    let mut efforts = Vec::new();
    let mut has_toggle = false;
    for option in &offering.reasoning_options {
        let Some(option_type) = option.get("type").and_then(|value| value.as_str()) else {
            continue;
        };
        if option_type.eq_ignore_ascii_case("toggle") {
            has_toggle = true;
            continue;
        }
        if !option_type.eq_ignore_ascii_case("thinking") {
            continue;
        }
        let Some(values) = option.get("values").and_then(|value| value.as_array()) else {
            continue;
        };
        for value in values {
            let Some(raw) = value.as_str() else {
                continue;
            };
            let effort = match raw.trim().to_ascii_lowercase().as_str() {
                "always_on" | "always-on" => Some(ReasoningEffort::Max),
                _ => ReasoningEffort::from_catalog_token(raw),
            };
            if let Some(effort) = effort
                && !efforts.contains(&effort)
            {
                efforts.push(effort);
            }
        }
    }
    if efforts.is_empty() {
        return None;
    }
    if has_toggle && !efforts.contains(&ReasoningEffort::Off) {
        efforts.insert(0, ReasoningEffort::Off);
    }
    if !efforts.contains(&ReasoningEffort::Auto) {
        efforts.insert(0, ReasoningEffort::Auto);
    }
    Some(efforts)
}

fn normalize_picker_effort(
    effort: ReasoningEffort,
    provider: ProviderKind,
    base_url: &str,
    wire_model: &str,
    model_is_auto: bool,
) -> ReasoningEffort {
    let normalized = if model_is_auto {
        effort
    } else {
        effort.normalize_for_route(provider, base_url, wire_model)
    };
    let efforts = picker_efforts_for_route(provider, base_url, wire_model, model_is_auto);
    if efforts.contains(&normalized) {
        return normalized;
    }
    // Catalog-driven lists may keep Low/Medium that route normalization would
    // otherwise collapse. Prefer the operator's exact choice when the picker
    // still shows it.
    if efforts.contains(&effort) {
        return effort;
    }
    default_picker_effort(provider, &efforts)
}

fn default_picker_effort(provider: ProviderKind, efforts: &[ReasoningEffort]) -> ReasoningEffort {
    let preferred = if provider == ProviderKind::OpenaiCodex {
        ReasoningEffort::Medium
    } else {
        ReasoningEffort::High
    };
    if efforts.contains(&preferred) {
        preferred
    } else {
        efforts
            .iter()
            .copied()
            .find(|effort| *effort != ReasoningEffort::Auto && *effort != ReasoningEffort::Off)
            .or_else(|| efforts.first().copied())
            .unwrap_or(preferred)
    }
}

fn default_picker_effort_idx(
    provider: ProviderKind,
    base_url: &str,
    wire_model: &str,
    model_is_auto: bool,
) -> usize {
    let efforts = picker_efforts_for_route(provider, base_url, wire_model, model_is_auto);
    let default_effort = default_picker_effort(provider, &efforts);
    efforts
        .iter()
        .position(|effort| *effort == default_effort)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use codewhale_config::catalog::CatalogRefreshError;

    /// The K3.1 membership route must offer the K3 ladder — without the arm
    /// the generic default list hides the documented Low/Medium rungs the
    /// route actually honors, mirroring the bare-k3 treatment. A gateway URL
    /// keeps the generic ladder: the dialect is vendor-route scoped, not
    /// spelling scoped.
    #[test]
    fn kimi_k31_membership_route_offers_the_k3_effort_ladder() {
        for base_url in [
            codewhale_config::descriptors::defaults::DEFAULT_KIMI_CODE_BASE_URL,
            "https://api.kimi.ai/coding/v1",
        ] {
            for model in ["k3.1-pro", "k3.1-pro-highspeed"] {
                assert_eq!(
                    picker_efforts_for_route(ProviderKind::Moonshot, base_url, model, false),
                    picker_efforts_for_route(
                        ProviderKind::Moonshot,
                        base_url,
                        codewhale_config::catalog::reviewed::constants::KIMI_CODE_K3_MODEL,
                        false,
                    ),
                    "{base_url} {model}: the K3.1 membership route must offer bare k3's ladder"
                );
            }
        }
        // A gateway spelling keeps the generic dialect, exactly like bare k3
        // on the same gateway.
        assert_eq!(
            picker_efforts_for_route(
                ProviderKind::Moonshot,
                "https://gateway.example/v1",
                "k3.1-pro",
                false,
            ),
            picker_efforts_for_route(
                ProviderKind::Moonshot,
                "https://gateway.example/v1",
                codewhale_config::catalog::reviewed::constants::KIMI_CODE_K3_MODEL,
                false,
            ),
        );
    }

    #[test]
    fn picker_ladder_drops_rungs_that_resolve_to_an_offered_tier() {
        use ReasoningEffort::*;
        // DeepSeek collapses minimal/medium/xhigh/ultra onto low/high/max, so
        // a catalog that published every spelling still shows one row per
        // wire tier (#6650).
        assert_eq!(
            distinct_effective_efforts(
                vec![Auto, Off, Minimal, Low, Medium, High, XHigh, Ultra, Max],
                ProviderKind::Deepseek,
                codewhale_config::descriptors::defaults::DEFAULT_DEEPSEEK_BASE_URL,
                "deepseek-v4.1-flash",
            ),
            vec![Auto, Off, Low, High, Max]
        );
        // When the alias comes first, the rung that names the tier still wins.
        assert_eq!(
            distinct_effective_efforts(
                vec![Auto, Medium, High, Max],
                ProviderKind::Deepseek,
                codewhale_config::descriptors::defaults::DEFAULT_DEEPSEEK_BASE_URL,
                "deepseek-v4.1-flash",
            ),
            vec![Auto, High, Max]
        );
    }

    #[test]
    fn configured_model_picker_and_runtime_share_exact_persisted_metadata() {
        let _env = crate::test_support::lock_test_env();
        let _catalog = codewhale_engine::provider_lake::lock_live_snapshot();
        let mut config: Config = toml::from_str(include_str!(
            "../../../config/tests/fixtures/custom_models.toml"
        ))
        .unwrap();
        let id = "deepseek-v4.1-flash-expires-on-0910";
        let base = "https://models.example.test/v1";
        let metadata = effective_picker_metadata(&config, Some(ProviderKind::Deepseek), id);
        assert_eq!(metadata.display_name.as_deref(), Some("Temporary preview"));
        assert_eq!(metadata.context_window, Some(96000));
        assert_eq!(metadata.max_output, Some(8000));
        assert_eq!(metadata.tool_calls, Some(true));
        assert_eq!(metadata.source, Some(CatalogSource::ConfigOverride));
        let mut row = model_row(ProviderKind::Deepseek, true);
        row.id = id.into();
        row.metadata = metadata.clone();
        let chips = model_row_meta_chips(&row);
        assert_eq!(chips[0], "user declared (unverified)");
        assert!(chips.iter().any(|chip| chip.starts_with("estimate ")));
        assert!(fit_meta_chips(&chips, 30).starts_with("user declared"));
        assert!(
            render_picker_model_hint(id, Some(ProviderKind::Deepseek), &metadata, None, None)
                .contains("user declared")
        );
        assert!(
            codewhale_engine::provider_lake::configured_catalog_models_for_route(
                &config,
                ProviderKind::Deepseek,
                "deepseek",
                base
            )
            .iter()
            .any(|model| model == id)
        );
        let route = codewhale_engine::route_runtime::resolve_runtime_route(
            &config,
            ProviderKind::Deepseek,
            Some(id),
        )
        .unwrap();
        assert_eq!(route.model, id);
        assert_eq!(Some(route.context_window.tokens), metadata.context_window);
        assert_eq!(
            route.context_window.source,
            codewhale_engine::route_runtime::ContextWindowSource::UserDeclared
        );
        assert!(!route.context_window.source.is_verified());
        assert_eq!(
            route.candidate.capabilities().image_input,
            SupportState::Supported
        );
        assert_eq!(
            route.candidate.capabilities().native_tool_calls,
            SupportState::Unknown
        );
        assert_eq!(
            codewhale_engine::route_budget::route_output_limit_tokens(Some(
                route.candidate.limits()
            )),
            metadata.max_output
        );
        assert_eq!(input_price_per_million(&row), Some(0.4));
        let mut cny_row = row.clone();
        config.custom_models.as_mut().unwrap()[0].cost_currency = Some("CNY".into());
        cny_row.metadata = effective_picker_metadata(&config, Some(ProviderKind::Deepseek), id);
        assert_eq!(input_price_per_million(&cny_row), None);
        assert_eq!(cny_row.metadata.pricing, PickerPricing::Unknown);
        cny_row.id = "a-cny".into();
        row.id = "z-usd".into();
        let mut prices = [&cny_row, &row];
        sort_model_rows_for_view(&mut prices, |row| *row, ModelListView::Cheap, &[]);
        assert_eq!(prices[0].id, "z-usd");
        assert_eq!(prices[1].id, "a-cny");
        row.id = id.into();
        config.custom_models.as_mut().unwrap()[0].cost_currency = None;
        // /load replaces the same metadata alongside the provider route.
        let mut reloaded = config.clone();
        reloaded.custom_models.as_mut().unwrap()[0].reasoning = None;
        reloaded.custom_models.as_mut().unwrap()[0].limit = None;
        reloaded.custom_models.as_mut().unwrap()[0].cost = None;
        reloaded.custom_models.as_mut().unwrap()[0].tool_call = None;
        reloaded.custom_models.as_mut().unwrap()[0].modalities = None;
        config.refresh_provider_routes_from(&reloaded);
        let unknown = effective_picker_metadata(&config, Some(ProviderKind::Deepseek), id);
        // An automatic request allowance is policy, not discovered metadata.
        // Its limits are covered by route_budget; the picker must stay unknown.
        assert_eq!(unknown.context_window, None);
        assert_eq!(unknown.max_output, None);
        assert_eq!(unknown.tool_calls, None);
        assert_eq!(unknown.vision, SupportState::Unknown);
        assert_eq!(unknown.pricing, PickerPricing::Unknown);
        row.metadata = unknown;
        assert!(model_row_meta_chips(&row).contains(&"reasoning unknown".to_string()));
    }

    fn model_row(provider: ProviderKind, in_default_view: bool) -> ModelPickerRow {
        ModelPickerRow {
            id: "model".to_string(),
            provider: Some(provider),
            provider_identity: None,
            admitted_identity: (provider != ProviderKind::Custom)
                .then(|| Config::default().test_identity_for_kind(provider)),
            route_selection: None,
            hint: String::new(),
            metadata: EffectivePickerMetadata::default(),
            selectable: true,
            blocked_reason: None,
            default_rank: in_default_view.then_some((DefaultSection::Current, 0)),
            credentialed: false,
            not_listed: None,
            external_agent: None,
        }
    }

    /// #6523 review: named custom providers are exact config keys, so a pin
    /// on `TeamA` must not mark the same model under `teama`; built-in slugs
    /// stay case-insensitive aliases.
    #[test]
    fn pin_matching_is_exact_for_named_custom_providers_only() {
        let pin = |provider: &str| PinnedModel {
            provider: provider.to_string(),
            model: "model".to_string(),
            label: None,
        };
        let custom = |identity: &str| ModelPickerRow {
            provider_identity: Some(identity.to_string()),
            ..model_row(ProviderKind::Custom, true)
        };
        assert!(pin_names_row(&pin("TeamA"), &custom("TeamA")));
        assert!(!pin_names_row(&pin("TeamA"), &custom("teama")));
        assert!(!pin_names_row(&pin("teama"), &custom("TeamA")));

        let builtin = model_row(ProviderKind::Deepseek, true);
        assert!(pin_names_row(&pin("deepseek"), &builtin));
        assert!(pin_names_row(&pin("DeepSeek"), &builtin));
    }

    /// The catalog sort ranks pins with the same exact match that marks them:
    /// a `TeamA` pin must not lift an unmarked `teama` row into the pinned
    /// block above the groups.
    #[test]
    fn catalog_sort_ranks_only_rows_the_pin_names() {
        let pins = vec![PinnedModel {
            provider: "TeamA".to_string(),
            model: "model".to_string(),
            label: None,
        }];
        let custom = |identity: &str| ModelPickerRow {
            provider_identity: Some(identity.to_string()),
            ..model_row(ProviderKind::Custom, true)
        };
        let owned = [
            model_row(ProviderKind::Deepseek, true),
            model_row(ProviderKind::Google, true),
            model_row(ProviderKind::Openai, true),
            custom("teama"),
            custom("TeamA"),
        ];
        let mut rows: Vec<&ModelPickerRow> = owned.iter().collect();
        sort_model_rows_for_view(&mut rows, |row| *row, ModelListView::Catalog, &pins);

        let order: Vec<Option<&str>> = rows.iter().map(|row| row_provider_identity(row)).collect();
        assert_eq!(
            order,
            vec![
                Some("TeamA"),
                Some("openai"),
                Some("google"),
                Some("deepseek"),
                Some("teama")
            ]
        );
        assert!(pin_for_row(&pins, rows[0]).is_some());
        assert!(pin_for_row(&pins, rows[4]).is_none());
    }

    #[test]
    fn locked_model_keeps_keyboard_focus_visible_without_becoming_selectable() {
        let mut picker = test_picker();
        picker.model_rows[0].selectable = false;
        picker.model_rows[0].blocked_reason = Some("needs key".to_string());
        let area = Rect::new(0, 0, 100, 32);
        let mut buf = Buffer::empty(area);
        picker.render(area, &mut buf);
        let hit = picker
            .row_hitboxes
            .borrow()
            .iter()
            .find(|(_, pane, idx)| *pane == Pane::Model && *idx == 0)
            .unwrap()
            .0;
        assert_eq!(buf[(hit.right() - 1, hit.y)].bg, palette::SELECTION_BG);
        assert!(!picker.model_rows[0].selectable);
    }

    #[test]
    fn workbench_hover_preserves_model_selection_and_clears_on_keyboard_input() {
        let mut picker = test_picker();
        picker
            .model_rows
            .push(model_row(ProviderKind::Deepseek, true));
        let area = Rect::new(0, 0, 100, 32);
        let mut buf = Buffer::empty(area);
        picker.render(area, &mut buf);
        let hit = picker
            .row_hitboxes
            .borrow()
            .iter()
            .find(|(_, pane, idx)| *pane == Pane::Model && *idx == 1)
            .unwrap()
            .0;
        picker.handle_mouse(MouseEvent {
            kind: MouseEventKind::Moved,
            column: hit.x,
            row: hit.y,
            modifiers: KeyModifiers::NONE,
        });
        assert_eq!(picker.hovered_row, Some((Pane::Model, 1)));
        assert_eq!(picker.selected_model_idx, 0);
        picker.render(area, &mut buf);
        assert_eq!(buf[(hit.right() - 1, hit.y)].bg, palette::SURFACE_ELEVATED);
        picker.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        assert_eq!(picker.hovered_row, None);
    }

    fn test_picker() -> ModelPickerView {
        ModelPickerView {
            initial_model: "model".to_string(),
            previous_model: "model".to_string(),
            initial_provider: ProviderKind::Openai,
            initial_provider_identity: ProviderKind::Openai.as_str().to_string(),
            initial_identity: Some(
                Config::default()
                    .builtin_provider_identity(ProviderKind::Openai)
                    .unwrap(),
            ),
            initial_external_agent_id: None,
            initial_effort: ReasoningEffort::Auto,
            selected_effort_request: ReasoningEffort::Auto,
            active_accepts_custom_model_ids: false,
            query: String::new(),
            provider_filter: None,
            selected_model_idx: 0,
            selected_effort_idx: 0,
            selected_context_idx: 0,
            initial_context_override: None,
            custom_context_input: String::new(),
            custom_context_error: None,
            focus: Pane::Model,
            show_custom_model_row: false,
            model_rows: vec![model_row(ProviderKind::Openai, true)],
            route_config: Config::default(),
            provider_health: Default::default(),
            view: ModelListView::Configured,
            configured_providers: Vec::new(),
            row_hitboxes: RefCell::new(Vec::new()),
            last_mouse_selected: None,
            hovered_row: None,
            locale: Locale::En,
            pinned_models: Vec::new(),
            personal_pins: Vec::new(),
            startup_route: None,
            model_action_hits: RefCell::default(),
            hovered_action: None,
            projection: RefCell::new(None),
            sort: None,
            column_hitboxes: RefCell::new(Vec::new()),
            pane_hitboxes: RefCell::new(Vec::new()),
            catalog_action_hitbox: RefCell::new(None),
            catalog_action_hovered: false,
            purpose: ModelPickerPurpose::Session,
            assignment_context: None,
            notice: None,
            theme: codewhale_palette::UI_THEME,
        }
    }

    #[test]
    fn selected_model_actions_have_localized_mouse_targets_across_terminal_sizes() {
        for (width, height, locale) in [
            (40, 12, Locale::En),
            (40, 12, Locale::ZhHans),
            (48, 36, Locale::ZhHans),
            (120, 36, Locale::En),
        ] {
            let mut picker = test_picker();
            picker.locale = locale;
            picker.startup_route = Some(("openai".into(), "model".into()));
            picker.personal_pins.push(PinnedModel {
                provider: "openai".into(),
                model: "model".into(),
                label: None,
            });
            let screen = render_text(&picker, width, height);
            let compact_text = screen.replace(' ', "");
            for label in [
                MessageId::ModelPickerSectionCurrent,
                MessageId::PickerActionUnpin,
                MessageId::PickerActionSetStartup,
            ] {
                assert!(
                    compact_text.contains(&tr(locale, label).replace(' ', "")),
                    "{screen}"
                );
            }
            if height >= 36 {
                assert!(screen.contains("openai/model"));
            }
            let hit = |action| {
                picker
                    .model_action_hits
                    .borrow()
                    .iter()
                    .find(|(_, id)| *id == action)
                    .unwrap()
                    .0
            };
            let pin = hit(ModelRowAction::Pin);
            let startup = hit(ModelRowAction::Startup);
            let selected = picker
                .row_hitboxes
                .borrow()
                .iter()
                .find(|(_, pane, i)| *pane == Pane::Model && *i == 0)
                .unwrap()
                .0;
            assert!(pin.y > selected.y && pin.y <= selected.y + 2);
            assert!(startup.y >= pin.y && startup.y <= pin.y + 1);
            let click = |rect: Rect| MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                column: rect.x + 1,
                row: rect.y,
                modifiers: KeyModifiers::NONE,
            };
            assert!(
                matches!(picker.handle_mouse(click(pin)), ViewAction::Emit(ViewEvent::ModelPickerTogglePin {model, ..}) if model=="model")
            );
            assert!(matches!(
                picker.handle_mouse(click(startup)),
                ViewAction::None
            ));
            render_text(&picker, width, height);
            assert!(
                matches!(picker.handle_mouse(click(startup)), ViewAction::EmitAndClose(ViewEvent::ModelPickerApplied {model,save_as_startup_default:true,..}) if model=="model")
            );
            picker.update_query("model".into());
            let screen = render_text(&picker, width, height);
            assert!(screen.contains("Alt+D"));
            assert!(matches!(
                picker.handle_key(KeyEvent::new(KeyCode::Char('d'), KeyModifiers::ALT)),
                ViewAction::EmitAndClose(ViewEvent::ModelPickerApplied {
                    save_as_startup_default: true,
                    ..
                })
            ));
        }
    }

    #[test]
    fn queued_action_click_after_row_change_or_paste_cannot_apply_a_new_route() {
        let mut picker = test_picker();
        let mut other = model_row(ProviderKind::Openai, true);
        other.id = "other".into();
        picker.model_rows.push(other);
        render_text(&picker, 120, 36);
        let click = |rect: Rect| MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: rect.x + 1,
            row: rect.y,
            modifiers: KeyModifiers::NONE,
        };
        let button = |picker: &ModelPickerView| {
            picker
                .model_action_hits
                .borrow()
                .iter()
                .find(|(_, action)| *action == ModelRowAction::Startup)
                .unwrap()
                .0
        };
        let initial = button(&picker);
        let other_row = picker
            .row_hitboxes
            .borrow()
            .iter()
            .find(|(_, pane, idx)| *pane == Pane::Model && *idx == 1)
            .unwrap()
            .0;
        assert!(matches!(
            picker.handle_mouse(click(other_row)),
            ViewAction::None
        ));
        assert!(matches!(
            picker.handle_mouse(click(initial)),
            ViewAction::None
        ));
        render_text(&picker, 120, 36);
        let second = button(&picker);
        assert!(picker.handle_paste("model"));
        assert!(matches!(
            picker.handle_mouse(click(second)),
            ViewAction::None
        ));
    }

    #[test]
    fn provider_continuation_selects_only_an_available_model_on_the_exact_route() {
        let mut picker = test_picker();
        let identity = picker
            .route_config
            .test_identity_for_kind(ProviderKind::Openai);
        let mut intended = model_row(ProviderKind::Openai, true);
        intended.id = "intended".into();
        let mut other = model_row(ProviderKind::Anthropic, true);
        other.id = "intended".into();
        picker.model_rows.extend([other, intended]);
        picker.browse_provider(&identity, Some("intended"));
        assert_eq!(
            picker.intended_model(&identity).as_deref(),
            Some("intended")
        );
        assert!(
            picker
                .visible_model_rows()
                .iter()
                .all(|row| row.admitted_identity.as_ref() == Some(&identity))
        );
        picker
            .model_rows
            .iter_mut()
            .find(|row| row.id == "intended" && row.provider == Some(ProviderKind::Openai))
            .unwrap()
            .selectable = false;
        *picker.projection.get_mut() = None;
        picker.browse_provider(&identity, Some("intended"));
        assert_eq!(picker.intended_model(&identity).as_deref(), Some("model"));
    }

    #[test]
    fn fleet_only_pin_and_distinct_startup_are_reported_independently() {
        let mut picker = test_picker();
        picker.startup_route = Some(("openai".into(), "saved-model".into()));
        picker.pinned_models.push(PinnedModel {
            provider: "openai".into(),
            model: "model".into(),
            label: Some("Fleet".into()),
        });
        let screen = render_text(&picker, 100, 36);
        assert!(screen.contains("openai/model"), "{screen}");
        assert!(screen.contains("openai/saved-model"), "{screen}");
        assert!(screen.contains("⇧P pin"), "{screen}");
        assert!(!screen.contains("Unpin"), "{screen}");
    }

    #[test]
    fn empty_scoped_search_can_expand_without_losing_the_query() {
        let mut picker = test_picker();
        picker.view = ModelListView::Catalog;
        picker.model_rows[0].id = "ember".into();
        picker.set_provider_filter(Some("anthropic".into()));
        picker.update_query("ember".into());
        assert_eq!(picker.model_row_count(), 0);
        assert!(picker.broaden_search());
        let screen = render_text(&picker, 100, 30);
        assert!(screen.contains("No matches"));
        picker.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(picker.provider_filter.is_none());
        assert_eq!(picker.query, "ember");
        assert_eq!(picker.model_row_count(), 1);
        picker.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(picker.query.is_empty());
        assert_eq!(picker.initial_model, "model");
    }

    #[test]
    fn catalog_header_click_matches_keyboard_at_compact_and_wide_sizes() {
        for (width, height) in [(40, 12), (80, 24), (140, 40)] {
            let mut mouse_picker = test_picker();
            let mut key_picker = test_picker();
            let area = Rect::new(0, 0, width, height);
            mouse_picker.render(area, &mut Buffer::empty(area));
            let hit = mouse_picker
                .catalog_action_hitbox
                .borrow()
                .expect("catalog action");
            assert!(area.contains((hit.x, hit.y).into()));
            assert!(hit.right() <= area.right());
            assert!(matches!(
                mouse_picker.handle_mouse(MouseEvent {
                    kind: MouseEventKind::Down(MouseButton::Left),
                    column: hit.x,
                    row: hit.y,
                    modifiers: KeyModifiers::NONE,
                }),
                ViewAction::None
            ));
            key_picker.handle_key(KeyEvent::new(KeyCode::Char('A'), KeyModifiers::SHIFT));
            assert_eq!(mouse_picker.view, key_picker.view);
            assert_eq!(
                mouse_picker.selected_model_idx,
                key_picker.selected_model_idx
            );
            let empty = Rect::new(0, 0, 0, 0);
            mouse_picker.render(empty, &mut Buffer::empty(empty));
            assert!(mouse_picker.catalog_action_hitbox.borrow().is_none());
        }
    }

    #[test]
    fn fleet_purpose_enter_hands_the_absolute_route_to_the_editor() {
        let mut picker = test_picker();
        picker.purpose = ModelPickerPurpose::FleetRoute {
            target: FleetRouteTarget::Member(1),
            editor_id: uuid::Uuid::nil(),
            initial_reasoning: None,
            allow_inherit: true,
        };
        let action = picker.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(
            matches!(
                &action,
                ViewAction::EmitAndClose(ViewEvent::FleetRoutePicked {
                    target: FleetRouteTarget::Member(1),
                    provider: ProviderKind::Openai,
                    provider_id: Some(provider_id),
                    model,
                    editor_id,
                    reasoning: None,
                }) if provider_id == "openai" && model == "model" && editor_id.is_nil()
            ),
            "{action:?}"
        );
        assert!(matches!(
            picker.handle_key(KeyEvent::new(KeyCode::Char('D'), KeyModifiers::SHIFT)),
            ViewAction::EmitAndClose(ViewEvent::FleetRoutePicked { .. })
        ));
        // The session-purpose picker is untouched by the new purpose.
        let mut session = test_picker();
        assert!(matches!(
            session.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
            ViewAction::EmitAndClose(ViewEvent::ModelPickerApplied { .. })
        ));
    }

    #[test]
    fn profile_role_picker_assigns_only_its_owner_and_search_cancels_before_closing() {
        let editor_id = uuid::Uuid::new_v4();
        let mut picker = test_picker().with_assignment_context("reviewer", "Choose where to save");
        picker.purpose = ModelPickerPurpose::FleetProfileRoute {
            editor_id,
            initial_reasoning: None,
        };
        assert!(
            matches!(picker.build_apply_event(false), ViewEvent::FleetProfileRoutePicked {
            editor_id: owner, provider: ProviderKind::Openai, model, ..
        } if owner == editor_id && model == "model")
        );
        for (width, height) in [(40, 12), (80, 24), (140, 40)] {
            let area = Rect::new(0, 0, width, height);
            let mut buf = Buffer::empty(area);
            picker.render(area, &mut buf);
            let text: String = buf.content().iter().map(|cell| cell.symbol()).collect();
            assert!(text.contains("reviewer"), "{text}");
            assert!(text.contains("Choose where to save"), "{text}");
        }
        picker.locale = Locale::ZhHans;
        let area = Rect::new(0, 0, 100, 24);
        let mut buf = Buffer::empty(area);
        picker.render(area, &mut buf);
        let title: String = buf
            .content()
            .iter()
            .map(|cell| cell.symbol())
            .collect::<String>()
            .split_whitespace()
            .collect();
        assert!(title.contains("模型·reviewer"));
        picker.update_query("model".into());
        assert!(matches!(
            picker.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)),
            ViewAction::None
        ));
        assert!(picker.query.is_empty());
        assert!(
            matches!(picker.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)), ViewAction::EmitAndClose(ViewEvent::FleetAssignmentPickerDismissed { editor_id: owner }) if owner == editor_id)
        );
        picker.model_rows[0].selectable = false;
        *picker.projection.get_mut() = None;
        assert!(matches!(
            picker.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
            ViewAction::Emit(ViewEvent::StatusToast {
                level: crate::tui::app::StatusToastLevel::Error,
                ..
            })
        ));
    }

    #[test]
    fn fleet_locked_builtin_explains_setup_without_switching_the_session() {
        let mut picker = test_picker();
        picker.purpose = ModelPickerPurpose::FleetRoute {
            target: FleetRouteTarget::Operator,
            editor_id: uuid::Uuid::nil(),
            initial_reasoning: None,
            allow_inherit: true,
        };
        picker.model_rows[0].selectable = false;
        *picker.projection.get_mut() = None;
        assert!(matches!(
            picker.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
            ViewAction::Emit(ViewEvent::StatusToast {
                message,
                level: crate::tui::app::StatusToastLevel::Error,
            }) if message.contains("/provider")
        ));
    }

    #[test]
    fn fleet_picker_keeps_the_rows_exact_pin_and_effort_after_refresh() {
        let _env = crate::test_support::lock_test_env();
        let _live = codewhale_engine::provider_lake::lock_live_snapshot();
        let (config, mut app, home, _workspace) =
            resumed_openrouter_session_with_named_custom_routes();
        let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", home.path());
        codewhale_engine::provider_catalog_live::reset_cache_for_test();
        codewhale_engine::provider_lake::clear_live_snapshot();
        app.model_picker_memory = Some(crate::tui::app::ModelPickerMemory {
            catalog_view: true,
            view: Some("catalog".to_string()),
            selected_row_id: Some(app.model.clone()),
        });
        let session_route = (app.api_provider, app.model.clone());
        let mut picker = ModelPickerView::new_for_fleet_route(
            &app,
            &config,
            FleetRouteTarget::Member(0),
            uuid::Uuid::nil(),
            FleetRouteSelection {
                provider: Some("command_code".to_string()),
                model: Some("deepseek/deepseek-v4-flash".to_string()),
                reasoning: Some(ReasoningEffort::High),
                allow_inherit: true,
            },
        );
        assert_eq!(
            picker.resolved_provider_identity().as_deref(),
            Some("command_code")
        );
        assert_eq!(picker.resolved_model(), "deepseek/deepseek-v4-flash");
        assert_eq!(picker.selected_effort_request, ReasoningEffort::High);
        assert!(picker.can_edit_effort());
        assert_eq!(
            picker
                .visible_model_rows()
                .iter()
                .filter(|row| row.id == "deepseek/deepseek-v4-flash"
                    && row_provider_identity(row) == Some("command_code"))
                .count(),
            1
        );
        picker.selected_effort_request = ReasoningEffort::Low;
        picker.re_resolve_from_app(&app, &config);
        assert!(picker.can_edit_effort());
        assert!(matches!(
            picker.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
            ViewAction::EmitAndClose(ViewEvent::FleetRoutePicked {
                provider: ProviderKind::Custom, provider_id: Some(identity), model,
                reasoning: Some(ReasoningEffort::Low), ..
            }) if identity == "command_code" && model == "deepseek/deepseek-v4-flash"
        ));
        assert_eq!((app.api_provider, app.model.clone()), session_route);
        assert!(matches!(
            picker.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)),
            ViewAction::EmitAndClose(ViewEvent::FleetAssignmentPickerDismissed { .. })
        ));
        for query in [
            "openrouter:new-fixture-model",
            "openrouter new-fixture-model",
        ] {
            picker.update_query(query.to_string());
            assert_eq!(picker.resolved_provider(), Some(ProviderKind::Openrouter));
            assert_eq!(picker.resolved_model(), "new-fixture-model");
        }
        // A slash is part of a model id, not a provider switch: compatible
        // routes routinely serve names such as openai/gpt-5.
        picker.update_query("openrouter/new-fixture-model".to_string());
        assert_eq!(picker.resolved_provider(), Some(ProviderKind::Custom));
        assert_eq!(picker.resolved_model(), "openrouter/new-fixture-model");
    }

    #[test]
    fn fleet_shortlist_picker_has_no_inherit_or_reasoning_edits() {
        let _env = crate::test_support::lock_test_env();
        let _live = codewhale_engine::provider_lake::lock_live_snapshot();
        let (config, app, home, _workspace) = resumed_openrouter_session_with_named_custom_routes();
        let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", home.path());
        let mut picker = ModelPickerView::new_for_fleet_route(
            &app,
            &config,
            FleetRouteTarget::Member(0),
            uuid::Uuid::nil(),
            FleetRouteSelection {
                provider: Some("command_code".to_string()),
                model: Some("deepseek/deepseek-v4-flash".to_string()),
                reasoning: None,
                allow_inherit: false,
            },
        );
        for _ in 0..2 {
            assert!(!picker.can_edit_effort());
            assert!(
                picker
                    .visible_model_rows()
                    .iter()
                    .all(|row| row.id != "auto")
            );
            picker.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
            assert_eq!(picker.focus, Pane::Model);
            render_text(&picker, 150, 42);
            assert!(
                picker
                    .pane_hitboxes
                    .borrow()
                    .iter()
                    .all(|(_, pane)| *pane == Pane::Model)
            );
            assert!(matches!(
                picker.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
                ViewAction::EmitAndClose(ViewEvent::FleetRoutePicked {
                    reasoning: None,
                    ..
                })
            ));
            picker.re_resolve_from_app(&app, &config);
        }
        picker.update_query("auto".to_string());
        assert!(
            !matches!(picker.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)), ViewAction::EmitAndClose(ViewEvent::FleetRoutePicked { model, .. }) if model == "auto")
        );
    }

    #[test]
    fn fleet_inherited_route_is_selectable_and_named_without_session_autorouting_claims() {
        let _env = crate::test_support::lock_test_env();
        let _live = codewhale_engine::provider_lake::lock_live_snapshot();
        let (config, app, home, _workspace) = resumed_openrouter_session_with_named_custom_routes();
        let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", home.path());
        let mut picker = ModelPickerView::new_for_fleet_route(
            &app,
            &config,
            FleetRouteTarget::Member(0),
            uuid::Uuid::nil(),
            FleetRouteSelection {
                provider: None,
                model: None,
                reasoning: None,
                allow_inherit: true,
            },
        );
        assert_eq!(picker.resolved_model(), "auto");
        assert!(picker.selected_model_is_selectable());
        assert!(
            render_text(&picker, 150, 42)
                .contains(tr(app.ui_locale, MessageId::FleetRouteInherited).as_ref())
        );
        assert_eq!(picker.current_efforts(), vec![ReasoningEffort::Auto]);
        assert!(
            matches!(picker.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)), ViewAction::EmitAndClose(ViewEvent::FleetRoutePicked { model, reasoning: None, .. }) if model == "auto")
        );
    }

    fn render_text(picker: &ModelPickerView, width: u16, height: u16) -> String {
        let area = Rect::new(0, 0, width, height);
        let mut buffer = Buffer::empty(area);
        picker.render(area, &mut buffer);
        (0..height)
            .map(|y| {
                (0..width)
                    .map(|x| buffer[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn deepseek_picker_heading_hides_legacy_family_metadata() {
        assert_eq!(
            catalog_family_for_identity(ProviderKind::Deepseek, None, "deepseek-v4-pro").as_deref(),
            Some("DeepSeek")
        );
    }

    #[test]
    fn default_view_shows_only_sectioned_rows_and_auto() {
        let row = model_row(ProviderKind::Deepseek, false);
        assert!(!model_row_visible_by_default(&row));
        assert!(model_row_visible_by_default(&model_row(
            ProviderKind::Deepseek,
            true
        )));
        let mut auto = model_row(ProviderKind::Deepseek, false);
        auto.provider = None;
        assert!(model_row_visible_by_default(&auto));
    }

    #[test]
    fn lowercase_picker_action_letters_begin_a_model_search() {
        for ch in ['a', 'p', 'r'] {
            let mut picker = test_picker();
            assert!(matches!(
                picker.handle_key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE)),
                ViewAction::None
            ));
            assert_eq!(picker.query, ch.to_string(), "{ch} must begin a search");
            assert_eq!(picker.view, ModelListView::Configured);
        }
    }

    #[test]
    fn shifted_picker_actions_cycle_views_pin_and_refresh_explicitly() {
        let mut picker = test_picker();

        assert!(matches!(
            picker.handle_key(KeyEvent::new(KeyCode::Char('A'), KeyModifiers::SHIFT)),
            ViewAction::None
        ));
        assert_eq!(picker.view, ModelListView::Catalog);
        assert!(picker.query.is_empty());

        assert!(matches!(
            picker.handle_key(KeyEvent::new(KeyCode::Char('P'), KeyModifiers::SHIFT)),
            ViewAction::Emit(ViewEvent::ModelPickerTogglePin {
                provider: ProviderKind::Openai,
                provider_id: None,
                model,
            }) if model == "model"
        ));
        assert!(picker.query.is_empty());

        assert!(matches!(
            picker.handle_key(KeyEvent::new(KeyCode::Char('F'), KeyModifiers::SHIFT)),
            ViewAction::Emit(ViewEvent::ModelPickerToggleFleet {
                provider: ProviderKind::Openai,
                provider_id: None,
                model,
            }) if model == "model"
        ));
        assert!(picker.query.is_empty());

        assert!(matches!(
            picker.handle_key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::CONTROL)),
            ViewAction::Emit(ViewEvent::ModelPickerRefresh)
        ));
    }

    #[test]
    fn fleet_models_lead_the_pins_the_picker_sorts_by() {
        let _lock = crate::test_support::lock_test_env();
        let temp = tempfile::tempdir().expect("tempdir");
        let home = temp.path().join("home");
        let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", home.as_os_str());
        let workspace = temp.path().join("repo");
        std::fs::create_dir_all(&workspace).expect("workspace");
        codewhale_engine::fleet::members::add_fleet_model(
            &workspace,
            "openrouter",
            "z-ai/glm-5.3-flash",
            &["scout".to_string()],
        )
        .expect("fleet add");

        let options = crate::tui::app::TuiOptions {
            ..crate::tui::test_support::test_tui_options(workspace.clone())
        };
        let mut app = crate::tui::app::App::new(options, &Config::default());
        app.workspace = workspace;
        app.pinned_models = vec![PinnedModel {
            provider: "anthropic".to_string(),
            model: "claude-haiku-4-5".to_string(),
            label: None,
        }];

        let pins = picker_pins_for_app(&app);
        assert_eq!(pins.len(), 2, "fleet model then the person's pin: {pins:?}");
        assert_eq!(pins[0].provider, "openrouter");
        assert_eq!(pins[0].model, "z-ai/glm-5.3-flash");
        assert_eq!(pins[0].label.as_deref(), Some("fleet · explore"));
        assert_eq!(pins[1].model, "claude-haiku-4-5");
    }

    #[test]
    fn fleet_case_distinct_pins_keep_labels_order_and_refresh_selection() {
        std::thread::Builder::new()
            .stack_size(16 * 1024 * 1024)
            .spawn(|| {
                let _lock = crate::test_support::lock_test_env();
                let root = tempfile::tempdir().unwrap();
                let _home = crate::test_support::EnvVarGuard::set(
                    "CODEWHALE_HOME",
                    root.path().join("home"),
                );
                let workspace = root.path().join("workspace");
                std::fs::create_dir_all(&workspace).unwrap();
                let lower = "preview-fixture";
                let upper = "Preview-fixture";
                let mut config: Config = toml::from_str(include_str!(
                    "../../../config/tests/fixtures/custom_models.toml"
                ))
                .unwrap();
                config.default_text_model = Some(lower.into());
                config
                    .set_provider_model_override(
                        &config.test_identity_for_kind(ProviderKind::Deepseek),
                        Some(lower.into()),
                    )
                    .unwrap();
                config
                    .set_provider_api_key_override(
                        &config.test_identity_for_kind(ProviderKind::Deepseek),
                        Some("fixture-key".into()),
                    )
                    .unwrap();
                config.custom_models.as_mut().unwrap()[0].id = lower.into();
                let mut second = config.custom_models.as_ref().unwrap()[0].clone();
                second.id = upper.into();
                config.custom_models.as_mut().unwrap().push(second);
                codewhale_engine::fleet::members::add_fleet_model(
                    &workspace,
                    "deepseek",
                    lower,
                    &["scout".into()],
                )
                .unwrap();
                codewhale_engine::fleet::members::add_fleet_model(
                    &workspace,
                    "deepseek",
                    upper,
                    &["reviewer".into()],
                )
                .unwrap();
                let options = crate::tui::test_support::test_tui_options(workspace.clone());
                let mut app = App::new(options, &config);
                app.workspace = workspace.clone();
                let pins = picker_pins_for_app(&app);
                let rows = picker_model_rows_for_app(&app, &config);
                for pin in &pins {
                    let row = rows
                        .iter()
                        .find(|row| {
                            row.provider == Some(ProviderKind::Deepseek) && row.id == pin.model
                        })
                        .unwrap();
                    assert!(row.hint.starts_with(pin.label.as_deref().unwrap()));
                    assert!(
                        row.hint
                            .contains(&format!("exact deepseek / {}", pin.model))
                    );
                }
                let mut picker = ModelPickerView::new(&app, &config);
                let visible = picker.visible_model_rows();
                // The current route leads (#6533); the pins follow it. The
                // configured `default_text_model` is the startup route, so the
                // lower pin is also the current row.
                assert_eq!(app.model, lower);
                assert_eq!(visible[0].id, app.model);
                let lower_index = visible.iter().position(|row| row.id == lower).unwrap();
                let upper_index = visible.iter().position(|row| row.id == upper).unwrap();
                assert!(
                    lower_index < upper_index,
                    "saved pin order precedes lexical order"
                );
                drop(visible);
                picker.selected_model_idx = upper_index;
                picker.re_resolve_from_app(&app, &config);
                assert_eq!(
                    picker.resolved_model(),
                    upper,
                    "refresh cannot select its case sibling"
                );

                // The still-saved upper route remains a distinct stale row after its
                // declaration disappears; a live lower row cannot hide it.
                config
                    .custom_models
                    .as_mut()
                    .unwrap()
                    .retain(|row| row.id == lower);
                let options = crate::tui::test_support::test_tui_options(workspace.clone());
                let mut reloaded = App::new(options, &config);
                reloaded.workspace = workspace;
                let rows = picker_model_rows_for_app(&reloaded, &config);
                let stale = rows
                    .iter()
                    .filter(|row| row.provider == Some(ProviderKind::Deepseek) && row.id == upper)
                    .collect::<Vec<_>>();
                assert_eq!(stale.len(), 1);
                assert_eq!(stale[0].blocked_reason.as_deref(), Some("stale pin"));
                assert!(
                    rows.iter()
                        .any(|row| row.provider == Some(ProviderKind::Deepseek)
                            && row.id == lower
                            && row.blocked_reason.as_deref() != Some("stale pin"))
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn wide_picker_footer_advertises_shifted_view_and_pin_actions() {
        let picker = test_picker();
        let text = render_text(&picker, 100, 30);

        assert!(text.contains("⇧A"), "missing shifted view hint: {text}");
        assert!(text.contains("⇧P"), "missing shifted pin hint: {text}");
        assert!(text.contains("⇧F"), "missing shifted fleet hint: {text}");

        let lines: Vec<&str> = text.lines().collect();
        let esc_idx = lines
            .iter()
            .rposition(|line| line.contains("Esc"))
            .expect("footer line");
        let start_idx = lines[..=esc_idx]
            .iter()
            .rposition(|line| line.contains("↑↓"))
            .unwrap_or(esc_idx);
        let footer_block = lines[start_idx..=esc_idx].join("\n");
        assert!(
            footer_block.contains("↑↓"),
            "footer missing move: {footer_block}"
        );
        assert!(
            footer_block.contains("Enter"),
            "footer missing apply: {footer_block}"
        );
        assert!(
            footer_block.contains("⇧A"),
            "footer missing views: {footer_block}"
        );
        assert!(
            !footer_block.contains("Ctrl+S") && !footer_block.contains("⇧D"),
            "footer must stay calm at 6 core actions: {footer_block}"
        );
    }

    #[test]
    fn full_catalog_navigation_sort_refresh_and_mouse_stay_coherent() {
        const PROBE: &str = "CODEWHALE_PICKER_CATALOG_PROBE";
        if std::env::var_os(PROBE).is_none() {
            let fixture = tempfile::tempdir().expect("picker fixture");
            let home = fixture.path().join("home");
            let workspace = fixture.path().join("workspace");
            std::fs::create_dir_all(&home).unwrap();
            std::fs::create_dir_all(&workspace).unwrap();
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "tui::model_picker::tests::full_catalog_navigation_sort_refresh_and_mouse_stay_coherent", "--nocapture", "--test-threads=1"])
                .env_clear()
                .env(PROBE, "1")
                .env("HOME", &home)
                .env("USERPROFILE", &home)
                .env("XDG_CONFIG_HOME", home.join("config"))
                .env("XDG_CACHE_HOME", home.join("cache"))
                .env("XDG_DATA_HOME", home.join("data"))
                .env("CODEWHALE_HOME", home.join(".codewhale"))
                .env("CODEWHALE_DISABLE_MODELS_DEV_FETCH", "1")
                .env("CODEWHALE_NO_UPDATE_CHECK", "1")
                .env("CODEWHALE_TELEMETRY", "0")
                .current_dir(&workspace)
                .output().expect("isolated picker test");
            assert!(
                output.status.success(),
                "{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
            return;
        }
        let config = Config::default();
        let mut app = App::new(
            crate::tui::test_support::test_tui_options(std::env::current_dir().unwrap()),
            &config,
        );
        let mut picker = ModelPickerView::new(&app, &config);
        picker.handle_key(KeyEvent::new(KeyCode::Char('A'), KeyModifiers::SHIFT));
        let count = picker.model_row_count();
        assert!(count >= 200, "use the actual full catalog: {count} rows");
        let projection_storage = || {
            let projection = picker.projection.borrow();
            let projection = projection.as_ref().unwrap();
            (projection.indices.as_ptr(), projection.rows.as_ptr())
        };
        let initial_storage = projection_storage();
        let started = std::time::Instant::now();
        for _ in 0..30 {
            picker.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
            render_text(&picker, 150, 42);
            let projection = picker.projection.borrow();
            let projection = projection.as_ref().unwrap();
            assert_eq!(
                (projection.indices.as_ptr(), projection.rows.as_ptr()),
                initial_storage,
                "navigation must not rebuild the full catalog or formatted rows"
            );
        }
        assert!(
            started.elapsed() < std::time::Duration::from_secs(5),
            "30 navigation+render iterations over {count} catalog rows must stay fast"
        );

        // Every catalog entry must remain visible when highlighted, even when
        // adjacent providers each require a separate family heading.
        for (width, height) in [(80, 24), (100, 30), (150, 42)] {
            for selected in 0..count {
                picker.selected_model_idx = selected;
                render_text(&picker, width, height);
                let panes = picker.pane_hitboxes.borrow();
                let area = panes
                    .iter()
                    .find(|(_, pane)| *pane == Pane::Model)
                    .unwrap()
                    .0;
                let hitboxes = picker.row_hitboxes.borrow();
                assert!(
                    hitboxes
                        .iter()
                        .any(|(_, pane, index)| *pane == Pane::Model && *index == selected),
                    "selected row {selected} disappeared at {width}x{height}"
                );
                for (rect, pane, _) in hitboxes.iter().filter(|(_, pane, _)| *pane == Pane::Model) {
                    assert_eq!(*pane, Pane::Model);
                    assert!(rect.y >= area.y && rect.bottom() <= area.bottom());
                }
            }
        }

        picker.handle_key(KeyEvent::new(KeyCode::Home, KeyModifiers::NONE));
        render_text(&picker, 150, 42);
        let (effort_rect, _, _) = *picker
            .row_hitboxes
            .borrow()
            .iter()
            .find(|(_, pane, index)| *pane == Pane::Effort && *index == 1)
            .unwrap();
        picker.handle_mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: effort_rect.x + 1,
            row: effort_rect.y,
            modifiers: KeyModifiers::NONE,
        });
        assert_eq!(picker.focus, Pane::Effort);
        let before = picker.selected_model_idx;
        let requested_effort = picker.selected_effort_request;
        let model_area = picker
            .pane_hitboxes
            .borrow()
            .iter()
            .find(|(_, pane)| *pane == Pane::Model)
            .unwrap()
            .0;
        picker.handle_mouse(MouseEvent {
            kind: MouseEventKind::ScrollDown,
            column: model_area.x + 1,
            row: model_area.y + 3,
            modifiers: KeyModifiers::NONE,
        });
        assert_eq!(picker.focus, Pane::Model);
        assert_eq!(picker.selected_model_idx, wrapping_next(before, count));
        assert_eq!(picker.selected_effort_request, requested_effort);

        // Actual header hitboxes sort in both directions without changing the
        // selected provider/model; missing context is never treated as zero.
        let selected = (picker.resolved_provider(), picker.resolved_model());
        for column in [
            ModelSortColumn::Model,
            ModelSortColumn::Provider,
            ModelSortColumn::Context,
        ] {
            for descending in [false, true] {
                render_text(&picker, 150, 42);
                let rect = picker
                    .column_hitboxes
                    .borrow()
                    .iter()
                    .find(|(_, target)| *target == column)
                    .unwrap()
                    .0;
                picker.handle_mouse(MouseEvent {
                    kind: MouseEventKind::Down(MouseButton::Left),
                    column: rect.x,
                    row: rect.y,
                    modifiers: KeyModifiers::NONE,
                });
                assert_eq!(picker.sort, Some(ModelSort { column, descending }));
                assert_eq!(
                    picker.focus,
                    Pane::Model,
                    "header click must focus the Model pane"
                );
                assert_eq!(
                    (picker.resolved_provider(), picker.resolved_model()),
                    selected
                );
                let visible = picker.visible_model_rows();
                let rows: Vec<_> = visible
                    .iter()
                    .filter(|row| row.provider.is_some())
                    .collect();
                if column == ModelSortColumn::Context {
                    let mut unknown = false;
                    let mut previous = None;
                    for row in rows {
                        match row.metadata.context_window {
                            None => unknown = true,
                            Some(context) => {
                                assert!(!unknown, "unknown context must stay last");
                                if let Some(previous) = previous {
                                    assert!(if descending {
                                        previous >= context
                                    } else {
                                        previous <= context
                                    });
                                }
                                previous = Some(context);
                            }
                        }
                    }
                }
            }
        }
        picker.handle_key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL));
        assert_eq!(picker.sort, None, "cycle returns to default view/pin order");
        picker.update_query("openrouter".to_string());
        assert!(
            picker
                .visible_model_rows()
                .iter()
                .all(|row| row.provider == Some(ProviderKind::Openrouter))
        );
        assert_eq!(
            picker.projection.borrow().as_ref().unwrap().query,
            "openrouter"
        );
        picker.update_query(String::new());
        assert_eq!(picker.model_row_count(), count);
        let selected = (picker.resolved_provider(), picker.resolved_model());
        app.pinned_models.push(PinnedModel {
            provider: "openrouter".into(),
            model: "z-ai/glm-5.3-flash".into(),
            label: None,
        });
        picker.re_resolve_from_app(&app, &config);
        assert_eq!(picker.visible_model_rows()[0].id, "z-ai/glm-5.3-flash");
        assert_eq!(
            (picker.resolved_provider(), picker.resolved_model()),
            selected
        );

        // A real catalog/readiness refresh replaces cached presentation facts.
        let mut offering = codewhale_engine::provider_lake::catalog_offering_for_model(
            ProviderKind::Deepseek,
            "deepseek-v4-pro",
        )
        .unwrap();
        offering.limit.as_mut().unwrap().context = Some(777_000);
        codewhale_engine::provider_lake::set_live_snapshot(
            codewhale_config::catalog::CatalogSnapshot {
                offerings: vec![offering],
            },
            codewhale_engine::provider_lake::LiveSource::ModelsDev,
        );
        picker.re_resolve_from_app(&app, &config);
        let visible = picker.visible_model_rows();
        let row = visible
            .iter()
            .find(|row| row.provider == Some(ProviderKind::Deepseek) && row.id == "deepseek-v4-pro")
            .unwrap();
        assert_eq!(row.metadata.context_window, Some(777_000));
        let index = visible
            .iter()
            .position(|row| {
                row.provider == Some(ProviderKind::Deepseek) && row.id == "deepseek-v4-pro"
            })
            .unwrap();
        assert!(
            picker.projection.borrow().as_ref().unwrap().rows[index]
                .meta
                .contains(&format_context_window(777_000))
        );
    }

    #[test]
    fn family_heading_viewport_reserves_the_selected_row_before_hitboxes() {
        let rows: Vec<_> = (0..32)
            .map(|index| PaneRow {
                primary: format!("model-{index}"),
                route: format!("provider-{index}"),
                group: Some(format!("family-{index}")),
                ..PaneRow::default()
            })
            .collect();
        for height in 1..12 {
            for selected in 0..rows.len() {
                let (start, end) = pane_row_window(selected, &rows, height);
                assert!(
                    start <= selected && selected < end,
                    "{start}..{end} omits {selected} at height {height}"
                );
                let lines: usize = (start..end)
                    .map(|index| 1 + usize::from(height > 1 && group_header_before(&rows, index)))
                    .sum();
                assert!(lines <= height);
            }
        }
    }

    #[test]
    fn baseten_picker_models_use_exact_identity_and_direct_provider_label() {
        let _env = crate::test_support::lock_test_env();
        let _live = codewhale_engine::provider_lake::lock_live_snapshot();
        let home = tempfile::tempdir().expect("test home");
        let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", home.path());
        codewhale_engine::provider_catalog_live::reset_cache_for_test();
        codewhale_engine::provider_lake::clear_live_snapshot();

        // No compiled seeds: a custom route offers nothing until a live
        // listing lands for its exact endpoint (#6289).
        assert!(
            provider_catalog_model_ids(
                ProviderKind::Custom,
                codewhale_config::catalog::BASETEN_PROVIDER_ID,
                codewhale_config::catalog::BASETEN_BASE_URL,
            )
            .is_empty()
        );

        let fingerprint = codewhale_config::catalog::base_url_fingerprint(
            codewhale_config::catalog::BASETEN_BASE_URL,
        );
        codewhale_engine::provider_catalog_live::record_success(
            codewhale_config::catalog::ProviderCatalogDelta {
                provider: codewhale_config::catalog::BASETEN_PROVIDER_ID.to_string(),
                base_url_fingerprint: fingerprint.clone(),
                fetched_at: 1,
                offerings: vec![codewhale_config::catalog::CatalogOffering {
                    provider: codewhale_config::catalog::BASETEN_PROVIDER_ID.to_string(),
                    wire_model_id: codewhale_config::catalog::BASETEN_DEFAULT_MODEL.to_string(),
                    endpoint_key: "chat".to_string(),
                    source: CatalogSource::Live {
                        base_url_fingerprint: fingerprint,
                        fetched_at: 1,
                    },
                    ..Default::default()
                }],
            },
        );

        let models = provider_catalog_model_ids(
            ProviderKind::Custom,
            codewhale_config::catalog::BASETEN_PROVIDER_ID,
            codewhale_config::catalog::BASETEN_BASE_URL,
        );
        assert_eq!(
            models,
            vec![codewhale_config::catalog::BASETEN_DEFAULT_MODEL.to_string()]
        );

        let row = ModelPickerRow {
            id: codewhale_config::catalog::BASETEN_DEFAULT_MODEL.to_string(),
            provider: Some(ProviderKind::Custom),
            provider_identity: Some(codewhale_config::catalog::BASETEN_PROVIDER_ID.to_string()),
            admitted_identity: None,
            route_selection: None,
            hint: String::new(),
            metadata: EffectivePickerMetadata::default(),
            selectable: true,
            blocked_reason: None,
            default_rank: None,
            credentialed: false,
            not_listed: None,
            external_agent: None,
        };
        let labels = route_labels_for_rows(&[&row]);
        // No compiled display names: the route label is the table key itself.
        assert_eq!(labels.get("baseten").map(String::as_str), Some("baseten"));
    }

    #[test]
    fn provider_catalog_hint_never_calls_failed_or_mismatched_rows_live() {
        assert_eq!(
            provider_catalog_source_label(Some(&(CatalogStatus::Fresh, true))),
            "live"
        );
        assert_eq!(
            provider_catalog_source_label(Some(&(
                CatalogStatus::Failed {
                    reason: CatalogRefreshError::Unauthorized,
                },
                true,
            ))),
            "refresh failed (unauthorized)"
        );
        assert_eq!(
            provider_catalog_source_label(Some(&(CatalogStatus::Fresh, false))),
            "catalog from different endpoint"
        );
        assert_eq!(
            provider_catalog_source_label(None),
            "catalog freshness unknown"
        );
    }

    #[test]
    fn first_provider_catalog_failure_is_visible_on_bundled_fallback_rows() {
        let _env = crate::test_support::lock_test_env();
        let _live = codewhale_engine::provider_lake::lock_live_snapshot();
        let home = tempfile::tempdir().expect("test home");
        let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", home.path());
        codewhale_engine::provider_catalog_live::reset_cache_for_test();
        codewhale_engine::provider_lake::clear_live_snapshot();

        let config = {
            let __cw_config_init_0_0 = Some("openrouter".to_string());
            let mut __cw_config_init_0_value: Config = Config::default();
            __cw_config_init_0_value.provider = __cw_config_init_0_0;
            __cw_config_init_0_value
        };
        let identity = config.test_identity_for_kind(ProviderKind::Openrouter);
        let base_url = config.base_url_for_route(&identity);
        let fingerprint = codewhale_config::catalog::base_url_fingerprint(&base_url);
        let ticket = codewhale_engine::provider_catalog_live::begin_scoped_refresh(
            &config, &identity, &base_url,
        )
        .expect("bind the OpenRouter refresh");
        assert_eq!(
            codewhale_engine::provider_catalog_live::record_failure_if_current(
                &ticket,
                identity.key.as_str(),
                &fingerprint,
                CatalogRefreshError::Unauthorized,
            ),
            Some(CatalogStatus::Failed {
                reason: CatalogRefreshError::Unauthorized,
            })
        );

        let model = provider_catalog_model_ids(identity.provider, identity.key.as_str(), &base_url)
            .into_iter()
            .next()
            .expect("bundled OpenRouter fallback");
        let mut rows = Vec::new();
        let codex_roster = CodexModelRoster {
            models: Vec::new(),
            freshness: CodexModelCacheFreshness::Missing,
            fetched_at: None,
            observed_at: None,
            observation_persisted: false,
            source: "codex_cli_cache",
        };
        push_provider_model_rows(
            &mut rows,
            &identity,
            vec![model.clone()],
            ProviderKind::Openrouter,
            &config,
            &codex_roster,
            &codewhale_engine::provider_readiness::ProviderReadinessSnapshot::default(),
        );
        let row = rows.iter().find(|row| row.id == model).unwrap();
        assert!(row.hint.contains("bundled"), "{}", row.hint);
        assert!(
            row.hint.contains("refresh failed (unauthorized)"),
            "{}",
            row.hint
        );

        codewhale_engine::provider_catalog_live::reset_cache_for_test();
        codewhale_engine::provider_lake::clear_live_snapshot();
    }

    #[test]
    fn same_model_on_distinct_custom_routes_keeps_readiness_and_applied_identity() {
        let _env = crate::test_support::lock_test_env();
        let _live = codewhale_engine::provider_lake::lock_live_snapshot();
        let (config, app, home, _workspace) = resumed_openrouter_session_with_named_custom_routes();
        let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", home.path());
        codewhale_engine::provider_catalog_live::reset_cache_for_test();
        codewhale_engine::provider_lake::clear_live_snapshot();

        const MODEL: &str = "deepseek/deepseek-v4-flash";
        let mut picker = ModelPickerView::new(&app, &config);
        // The uncredentialed route is outside the default view (#6533); the
        // full catalog lists both.
        picker.view = ModelListView::Catalog;
        *picker.projection.get_mut() = None;
        let shared: Vec<(usize, Option<String>, bool)> = picker
            .visible_model_rows()
            .iter()
            .enumerate()
            .filter(|(_, row)| row.provider == Some(ProviderKind::Custom) && row.id == MODEL)
            .map(|(index, row)| (index, row.provider_identity.clone(), row.selectable))
            .collect();
        assert_eq!(
            shared.len(),
            2,
            "one shared model id on two routes must not collapse: {shared:?}"
        );

        for (index, identity, selectable) in shared {
            let identity = identity.expect("custom rows carry their exact route identity");
            // Each route is judged by its own table: only the credentialed one
            // can be attempted, even though neither is the selected provider.
            assert_eq!(
                selectable,
                identity == "command_code",
                "{identity} readiness must come from its own route"
            );
            picker.selected_model_idx = index;
            match picker.build_apply_event(false) {
                ViewEvent::ModelPickerApplied {
                    model,
                    identity: admitted,
                    ..
                } => {
                    assert_eq!(model, MODEL);
                    let admitted = admitted.expect("selected row carries its exact admitted route");
                    assert_eq!(admitted.provider, ProviderKind::Custom);
                    assert_eq!(
                        admitted.persisted_id(),
                        Some(identity.as_str()),
                        "applying a row must switch to the route that row describes"
                    );
                }
                other => panic!("unexpected picker event: {other:?}"),
            }
        }

        codewhale_engine::provider_catalog_live::reset_cache_for_test();
        codewhale_engine::provider_lake::clear_live_snapshot();
    }

    #[test]
    fn model_rows_keep_case_distinct_custom_identities() {
        let mut rows = Vec::new();
        for identity in ["CustomA", "customa"] {
            push_model_row(
                &mut rows,
                "shared-model".to_string(),
                Some(ProviderKind::Custom),
                Some(identity.to_string()),
                String::new(),
                EffectivePickerMetadata::default(),
                true,
                None,
            );
        }
        assert_eq!(rows.len(), 2);
    }

    /// #6016 fixture: a session resumed on OpenRouter while two named custom
    /// routes are configured, neither of them the config's selected provider.
    fn resumed_openrouter_session_with_named_custom_routes()
    -> (Config, App, tempfile::TempDir, tempfile::TempDir) {
        let config: Config = toml::from_str(
            r#"
provider = "openrouter"

[providers.openrouter]
api_key = "fixture-openrouter-key"

[providers.command_code]
kind = "openai-compatible"
base_url = "https://command.example.test/v1"
model = "deepseek/deepseek-v4-flash"
api_key = "fixture-command-key"

# Same model id on a second route, deliberately without credentials: the two
# routes must stay separate rows with separate readiness.
[providers.other_code]
kind = "openai-compatible"
base_url = "https://other.example.test/v1"
model = "deepseek/deepseek-v4-flash"
"#,
        )
        .expect("named custom fixture");

        let home = tempfile::tempdir().expect("test home");
        let workspace = tempfile::tempdir().expect("test workspace");
        let options = crate::tui::test_support::test_tui_options(workspace.path());
        let mut app = App::new(options, &config);
        // The resumed session stays on the provider it was created with.
        app.api_provider = ProviderKind::Openrouter;
        app.provider_identity = Some(
            config
                .builtin_provider_identity(ProviderKind::Openrouter)
                .unwrap(),
        );
        app.model = "z-ai/glm-5.3".to_string();
        app.active_route_base_url =
            codewhale_config::descriptors::defaults::DEFAULT_OPENROUTER_BASE_URL.to_string();
        (config, app, home, workspace)
    }

    /// A custom relay's roster exists only in the listing that route itself
    /// answered, so nothing else can fill its rows in. Filtering every one of
    /// them out of the default view left `/model` showing a single row for a
    /// route the provider panel had just listed a dozen for.
    #[test]
    fn a_custom_relays_live_roster_reaches_the_default_view() {
        let _env = crate::test_support::lock_test_env();
        let _live = codewhale_engine::provider_lake::lock_live_snapshot();
        let (config, app, home, _workspace) = resumed_openrouter_session_with_named_custom_routes();
        let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", home.path());
        codewhale_engine::provider_catalog_live::reset_cache_for_test();
        codewhale_engine::provider_lake::clear_live_snapshot();

        // The listing the relay answered, recorded the way the probe records
        // it. `command_code` is not the session's route, so the row can only
        // reach the default view through the relay-roster rule.
        let identity = config
            .resolve_provider_selection_identity("command_code")
            .expect("custom relay route");
        let base_url = config.base_url_for_route(&identity);
        let fingerprint = codewhale_config::catalog::base_url_fingerprint(&base_url);
        let ticket = codewhale_engine::provider_catalog_live::begin_scoped_refresh(
            &config, &identity, &base_url,
        )
        .expect("bind the relay refresh");
        let offering = |id: &str| codewhale_config::catalog::CatalogOffering {
            provider: "command_code".to_string(),
            wire_model_id: id.to_string(),
            source: codewhale_config::catalog::CatalogSource::Live {
                base_url_fingerprint: fingerprint.clone(),
                fetched_at: 7,
            },
            ..Default::default()
        };
        let roster: Vec<_> = (0..ROUTE_ROSTER_ROWS_IN_DEFAULT_VIEW + 5)
            .map(|index| offering(&format!("relay-{index}")))
            .collect();
        codewhale_engine::provider_catalog_live::record_success_if_current(
            &ticket,
            codewhale_config::catalog::ProviderCatalogDelta {
                provider: "command_code".to_string(),
                base_url_fingerprint: fingerprint,
                fetched_at: 7,
                offerings: roster,
            },
        )
        .expect("the relay listing is recorded");

        let picker = ModelPickerView::new(&app, &config);
        assert_eq!(picker.view, ModelListView::Configured);
        let visible: Vec<_> = picker
            .visible_model_rows()
            .iter()
            .filter(|row| {
                row.provider == Some(ProviderKind::Custom)
                    && row_provider_identity(row) == Some("command_code")
                    && row.id.starts_with("relay-")
            })
            .map(|row| row.id.clone())
            .collect();
        assert_eq!(
            visible.len(),
            ROUTE_ROSTER_ROWS_IN_DEFAULT_VIEW,
            "the relay's own roster shows in the default view, bounded per route: {visible:?}"
        );
        assert!(
            visible.contains(&"relay-0".to_string()),
            "the first listed row is offered: {visible:?}"
        );
    }

    #[test]
    fn resumed_session_lists_every_configured_custom_route_by_identity() {
        let _env = crate::test_support::lock_test_env();
        let _live = codewhale_engine::provider_lake::lock_live_snapshot();
        let (config, app, home, _workspace) = resumed_openrouter_session_with_named_custom_routes();
        let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", home.path());
        codewhale_engine::provider_catalog_live::reset_cache_for_test();
        codewhale_engine::provider_lake::clear_live_snapshot();

        let rows = picker_model_rows_for_app(&app, &config);
        let custom: Vec<_> = rows
            .iter()
            .filter(|row| row.provider == Some(ProviderKind::Custom))
            .collect();
        let identities: Vec<_> = custom
            .iter()
            .filter_map(|row| row.provider_identity.as_deref())
            .collect();
        assert!(
            identities.contains(&"command_code"),
            "configured custom route B must stay visible in a resumed session: {custom:#?}"
        );
        assert!(
            identities.contains(&"other_code"),
            "every configured custom route keeps its own rows: {custom:#?}"
        );
        // A credentialed custom route offers its configured model by
        // default; one without credentials stays behind search (#6533).
        for (identity, visible) in [("command_code", true), ("other_code", false)] {
            let row = custom
                .iter()
                .find(|row| {
                    row.provider_identity.as_deref() == Some(identity)
                        && row.id == "deepseek/deepseek-v4-flash"
                })
                .unwrap_or_else(|| panic!("{identity} row missing: {custom:#?}"));
            assert_eq!(
                model_row_visible_by_default(row),
                visible,
                "{identity} default-view visibility: {row:#?}"
            );
        }

        codewhale_engine::provider_catalog_live::reset_cache_for_test();
        codewhale_engine::provider_lake::clear_live_snapshot();
    }

    #[test]
    fn shared_custom_model_opens_on_exact_active_route_despite_other_route_pin() {
        let _env = crate::test_support::lock_test_env();
        let _live = codewhale_engine::provider_lake::lock_live_snapshot();
        let (mut config, mut app, home, _workspace) =
            resumed_openrouter_session_with_named_custom_routes();
        let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", home.path());
        codewhale_engine::provider_catalog_live::reset_cache_for_test();
        codewhale_engine::provider_lake::clear_live_snapshot();

        const MODEL: &str = "deepseek/deepseek-v4-flash";
        config.provider = Some("other_code".to_string());
        config
            .providers
            .as_mut()
            .unwrap()
            .custom
            .get_mut("other_code")
            .unwrap()
            .api_key = Some("fixture-other-key".to_string());
        app.set_provider_identity(ProviderKind::Custom, "other_code");
        app.set_model_selection(MODEL.to_string());
        app.active_route_base_url = "https://other.example.test/v1".to_string();
        app.pinned_models = vec![PinnedModel {
            provider: "command_code".to_string(),
            model: MODEL.to_string(),
            label: None,
        }];

        // Opening a picker must keep the current route even if a different
        // credentialed route exposing the same wire model sorts first.
        let mut picker = ModelPickerView::new(&app, &config);
        assert_eq!(
            picker.resolved_provider_identity().as_deref(),
            Some("other_code")
        );
        picker.ensure_projection();
        {
            let projection = picker.projection.borrow();
            let rows = &projection.as_ref().unwrap().rows;
            assert!(rows.iter().any(|row| row.route == "command_code"));
            assert!(rows.iter().any(|row| row.route == "other_code"));
            let active: Vec<_> = rows.iter().filter(|row| row.active).collect();
            assert_eq!(active.len(), 1);
            assert_eq!(active[0].route, "other_code");
        }
        let rendered = render_text(&picker, 140, 40);
        assert!(rendered.contains("command_code"), "{rendered}");
        assert!(rendered.contains("other_code"), "{rendered}");

        // Legacy memory has no route identity; ambiguity must preserve the
        // active route instead of resurrecting the first same-named model.
        picker.restore_memory(Some(&crate::tui::app::ModelPickerMemory {
            catalog_view: true,
            view: Some("catalog".to_string()),
            selected_row_id: Some(MODEL.to_string()),
        }));
        assert!(matches!(
            picker.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
            ViewAction::EmitAndClose(ViewEvent::ModelPickerApplied {
                identity: Some(identity),
                model,
                save_as_startup_default: false,
                ..
            }) if identity.persisted_id() == Some("other_code") && model == MODEL
        ));
        assert!(matches!(
            picker.build_event_with_startup_default(true, None),
            ViewEvent::ModelPickerApplied {
                identity: Some(identity),
                save_as_startup_default: true,
                ..
            } if identity.persisted_id() == Some("other_code")
        ));
        codewhale_engine::provider_catalog_live::reset_cache_for_test();
        codewhale_engine::provider_lake::clear_live_snapshot();
    }

    #[test]
    fn locked_custom_model_names_exact_auth_route_without_opening_another_key_editor() {
        let mut picker = test_picker();
        let mut row = model_row(ProviderKind::Custom, true);
        row.provider_identity = Some("other_code".to_string());
        row.selectable = false;
        picker.model_rows = vec![row];
        assert!(matches!(
            picker.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
            ViewAction::Emit(ViewEvent::StatusToast {
                message,
                level: crate::tui::app::StatusToastLevel::Error,
            }) if message.contains("other_code/model")
                && message.contains("Open /provider and select other_code")
        ));

        // Built-in providers retain their existing guided-auth handoff.
        let mut picker = test_picker();
        picker.model_rows[0].selectable = false;
        assert!(matches!(
            picker.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
            ViewAction::Emit(ViewEvent::ModelPickerNeedsAuth {
                identity,
                ..
            }) if identity.provider == ProviderKind::Openai
        ));
    }

    /// #6533 fixture shaped like the founder's state: a legacy
    /// `[enabled_models]` GLM-5.2, a leftover OpenRouter test model, recent
    /// use of models no config names, and a Fleet pin on a provider with no
    /// configured model.
    fn founder_shaped_app(home: &std::path::Path, workspace: &std::path::Path) -> (Config, App) {
        let settings_path = codewhale_runtime::settings::Settings::path().expect("settings path");
        std::fs::create_dir_all(settings_path.parent().unwrap()).unwrap();
        std::fs::write(
            &settings_path,
            "[enabled_models]\nzai = [\"GLM-5.2\", \"GLM-5.3\"]\n",
        )
        .unwrap();
        assert!(settings_path.starts_with(home));
        codewhale_engine::fleet::members::add_fleet_model(
            workspace,
            "xai",
            "grok-4.6",
            &["reviewer".to_string()],
        )
        .expect("fleet add");
        let config: Config = toml::from_str(
            r#"
provider = "deepseek"

[providers.deepseek]
api_key = "fixture-deepseek-key"
model = "deepseek-flash"

[providers.openrouter]
api_key = "fixture-openrouter-key"
model = "stealth/ox-alpha"

[providers.zai]
api_key = "fixture-zai-key"
model = "GLM-5.3"

[providers.xai]
api_key = "fixture-xai-key"
"#,
        )
        .expect("founder fixture");
        let mut app = App::new(
            crate::tui::test_support::test_tui_options(workspace),
            &config,
        );
        app.workspace = workspace.to_path_buf();
        app.api_provider = ProviderKind::Deepseek;
        app.provider_identity = Some(
            config
                .builtin_provider_identity(ProviderKind::Deepseek)
                .unwrap(),
        );
        app.auto_model = false;
        app.model = "deepseek-flash".to_string();
        app.provider_models
            .insert("deepseek".to_string(), "deepseek-flash".to_string());
        let now = chrono::Utc::now();
        let mut usage = app.route_usage.write().unwrap();
        usage.record("xai", "grok-4.7", now);
        usage.record("zai", "GLM-5.3", now - chrono::Duration::days(8));
        usage.record("deepseek", "deepseek-flash", now);
        drop(usage);
        (config, app)
    }

    fn default_view(picker: &ModelPickerView) -> Vec<(String, String, Option<DefaultSection>)> {
        picker
            .visible_model_rows()
            .iter()
            .filter(|row| row.provider.is_some())
            .map(|row| {
                (
                    row_provider_identity(row).unwrap_or_default().to_string(),
                    row.id.clone(),
                    row.default_rank.map(|(section, _)| section),
                )
            })
            .collect()
    }

    #[test]
    fn default_view_ranks_by_use_and_keeps_the_long_tail_behind_search() {
        std::thread::Builder::new()
            .stack_size(16 * 1024 * 1024)
            .spawn(|| {
                let _env = crate::test_support::lock_test_env();
                let _live = codewhale_engine::provider_lake::lock_live_snapshot();
                let root = tempfile::tempdir().unwrap();
                let home = root.path().join("home");
                let workspace = root.path().join("repo");
                std::fs::create_dir_all(&workspace).unwrap();
                let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", &home);
                codewhale_engine::provider_catalog_live::reset_cache_for_test();
                codewhale_engine::provider_lake::clear_live_snapshot();
                let (config, app) = founder_shaped_app(&home, &workspace);

                let mut picker = ModelPickerView::new(&app, &config);
                assert_eq!(picker.view, ModelListView::Configured);
                let rows = default_view(&picker);
                let sections: Vec<_> = rows.iter().map(|(_, _, section)| *section).collect();
                let mut sorted = sections.clone();
                sorted.sort();
                assert_eq!(sections, sorted, "sections render in order: {rows:#?}");
                assert_eq!(
                    rows[0],
                    (
                        "deepseek".to_string(),
                        "deepseek-flash".to_string(),
                        Some(DefaultSection::Current)
                    ),
                    "{rows:#?}"
                );
                assert_eq!(
                    rows[1],
                    (
                        "xai".to_string(),
                        "grok-4.6".to_string(),
                        Some(DefaultSection::Pinned)
                    ),
                    "a Fleet pin shows although xai names no model: {rows:#?}"
                );
                let grok_46 = picker
                    .visible_model_rows()
                    .iter()
                    .find(|row| row.id == "grok-4.6")
                    .unwrap()
                    .hint
                    .clone();
                assert!(grok_46.starts_with("fleet · "), "{grok_46}");
                assert_eq!(
                    rows[2],
                    (
                        "xai".to_string(),
                        "grok-4.7".to_string(),
                        Some(DefaultSection::Recent)
                    ),
                    "{rows:#?}"
                );
                assert_eq!(
                    (rows[3].1.as_str(), rows[3].2),
                    ("GLM-5.3", Some(DefaultSection::Recent)),
                    "{rows:#?}"
                );
                for hidden in ["glm-5.2", "stealth/ox-alpha"] {
                    assert!(
                        !rows
                            .iter()
                            .any(|(_, id, _)| id.eq_ignore_ascii_case(hidden)),
                        "{hidden} has no use and must stay out of the default view: {rows:#?}"
                    );
                }
                for (identity, _, _) in &rows {
                    assert!(
                        rows.iter()
                            .filter(|(other, _, section)| other == identity
                                && *section == Some(DefaultSection::ProviderDefault))
                            .count()
                            <= 1,
                        "at most one default per provider: {rows:#?}"
                    );
                }
                assert!(
                    rows.iter()
                        .any(|(identity, id, section)| identity == "deepseek"
                            && id == "deepseek-v4-pro"
                            && *section == Some(DefaultSection::Roster)),
                    "the active provider's roster is listed: {rows:#?}"
                );

                picker.update_query("GLM-5.2".to_string());
                assert!(
                    picker
                        .visible_model_rows()
                        .iter()
                        .any(|row| row.provider == Some(ProviderKind::Zai)
                            && row.id.eq_ignore_ascii_case("GLM-5.2")),
                    "search still finds an unused model"
                );
                picker.update_query("ox-alpha".to_string());
                let ox = picker
                    .visible_model_rows()
                    .iter()
                    .find(|row| row.id == "stealth/ox-alpha")
                    .cloned()
                    .expect("leftover config model is searchable");
                assert_eq!(ox.not_listed, None, "no roster, no verdict");

                // The Fleet picker shares the builder: the edited row leads,
                // then pins, recent use and defaults in the same order.
                let fleet = ModelPickerView::new_for_fleet_route(
                    &app,
                    &config,
                    FleetRouteTarget::Member(0),
                    uuid::Uuid::nil(),
                    FleetRouteSelection {
                        provider: Some("xai".to_string()),
                        model: Some("grok-4.6".to_string()),
                        reasoning: None,
                        allow_inherit: true,
                    },
                );
                let fleet_rows = default_view(&fleet);
                let sections: Vec<_> = fleet_rows.iter().map(|(_, _, section)| *section).collect();
                let mut sorted = sections.clone();
                sorted.sort();
                assert_eq!(sections, sorted, "{fleet_rows:#?}");
                assert_eq!(
                    fleet_rows[0],
                    (
                        "xai".to_string(),
                        "grok-4.6".to_string(),
                        Some(DefaultSection::Current)
                    ),
                    "{fleet_rows:#?}"
                );
                let recent = |rows: &[(String, String, Option<DefaultSection>)]| {
                    rows.iter()
                        .filter(|(_, _, section)| *section == Some(DefaultSection::Recent))
                        .map(|(identity, id, _)| (identity.clone(), id.clone()))
                        .collect::<Vec<_>>()
                };
                assert_eq!(
                    recent(&fleet_rows),
                    [
                        ("deepseek".to_string(), "deepseek-flash".to_string()),
                        ("xai".to_string(), "grok-4.7".to_string()),
                        ("zai".to_string(), "GLM-5.3".to_string()),
                    ],
                    "the session's own route is ordinary recent use here: {fleet_rows:#?}"
                );

                codewhale_engine::provider_catalog_live::reset_cache_for_test();
                codewhale_engine::provider_lake::clear_live_snapshot();
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn not_listed_needs_a_fresh_roster_and_never_hides_the_row() {
        std::thread::Builder::new()
            .stack_size(16 * 1024 * 1024)
            .spawn(|| {
                let _env = crate::test_support::lock_test_env();
                let _live = codewhale_engine::provider_lake::lock_live_snapshot();
                let root = tempfile::tempdir().unwrap();
                let home = root.path().join("home");
                let workspace = root.path().join("repo");
                std::fs::create_dir_all(&workspace).unwrap();
                let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", &home);
                codewhale_engine::provider_catalog_live::reset_cache_for_test();
                codewhale_engine::provider_lake::clear_live_snapshot();
                let (config, mut app) = founder_shaped_app(&home, &workspace);
                // OpenRouter was used recently, so its leftover model is its
                // default row and reaches the default view.
                app.note_route_used("openrouter", "stealth/ox-alpha");

                let roster = |provider: ProviderKind, ids: &[&str], fetched_at: u64| {
                    let identity = config.test_identity_for_kind(provider);
                    let base_url = config.base_url_for_route(&identity);
                    let fingerprint = codewhale_config::catalog::base_url_fingerprint(&base_url);
                    let ticket = codewhale_engine::provider_catalog_live::begin_scoped_refresh(
                        &config, &identity, &base_url,
                    )
                    .expect("bind the fixture roster refresh");
                    codewhale_engine::provider_catalog_live::record_success_if_current(
                        &ticket,
                        codewhale_config::catalog::ProviderCatalogDelta {
                            provider: identity.key.to_string(),
                            base_url_fingerprint: fingerprint.clone(),
                            fetched_at,
                            offerings: ids
                                .iter()
                                .map(|id| codewhale_config::catalog::CatalogOffering {
                                    provider: identity.key.to_string(),
                                    wire_model_id: (*id).to_string(),
                                    endpoint_key: "chat".to_string(),
                                    source: CatalogSource::Live {
                                        base_url_fingerprint: fingerprint.clone(),
                                        fetched_at,
                                    },
                                    ..Default::default()
                                })
                                .collect(),
                        },
                    )
                    .expect("publish the fixture roster");
                    codewhale_engine::provider_catalog_live::status_for_route(
                        provider,
                        identity.key.as_str(),
                        &base_url,
                    )
                };
                let observed = chrono::Utc::now();
                let now = u64::try_from(observed.timestamp()).unwrap();
                // DeepSeek's roster is 15 days old and lacks the current model.
                assert!(matches!(
                    roster(
                        ProviderKind::Deepseek,
                        &["deepseek-v4-flash", "deepseek-v4-pro"],
                        now - 15 * 86_400
                    ),
                    CatalogStatus::Stale { .. }
                ));
                let picker = ModelPickerView::new(&app, &config);
                let rows = picker.visible_model_rows();
                let flash = rows.iter().find(|row| row.id == "deepseek-flash").unwrap();
                assert_eq!(flash.not_listed, None, "a stale roster gives no verdict");
                let ox = rows
                    .iter()
                    .find(|row| row.id == "stealth/ox-alpha")
                    .expect("recently used route's model is in the default view");
                assert_eq!(ox.not_listed, None, "no OpenRouter roster yet");
                drop(rows);

                assert_eq!(
                    roster(ProviderKind::Openrouter, &["openai/gpt-5"], now),
                    CatalogStatus::Fresh
                );
                let picker = ModelPickerView::new(&app, &config);
                let rows = picker.visible_model_rows();
                let ox = rows
                    .iter()
                    .find(|row| row.id == "stealth/ox-alpha")
                    .expect("a not-listed row is dimmed, never hidden");
                let checked = observed.format("%Y-%m-%d").to_string();
                assert_eq!(
                    ox.not_listed,
                    Some(NotListed {
                        provider: ProviderKind::Openrouter
                            .provider()
                            .display_name()
                            .to_string(),
                        checked: checked.clone(),
                    })
                );
                assert!(
                    !ox.selectable,
                    "fresh authoritative absence blocks selection"
                );
                drop(rows);
                let text = render_text(&picker, 160, 40);
                assert!(
                    text.contains(&format!("(checked {checked})")),
                    "the reason is rendered: {text}"
                );
                assert_eq!(
                    config
                        .provider_config_for(
                            &config.test_identity_for_kind(ProviderKind::Openrouter)
                        )
                        .and_then(|entry| entry.model.as_deref()),
                    Some("stealth/ox-alpha"),
                    "config is never rewritten"
                );

                codewhale_engine::provider_catalog_live::reset_cache_for_test();
                codewhale_engine::provider_lake::clear_live_snapshot();
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn external_agents_appear_in_model_picker_with_runnable_and_blocked_reasons() {
        use codewhale_app_server::runtime_api::ExternalAgentDiscoveryRow;
        let temp = tempfile::tempdir().unwrap();
        let config: Config = toml::from_str(
            r#"[providers.openai_codex]
model = "gpt-5-codex"
"#,
        )
        .unwrap();
        let options = crate::tui::app::TuiOptions {
            model: "deepseek-chat".to_string(),
            workspace: temp.path().to_path_buf(),
            config_path: None,
            config_profile: None,
            allow_shell: false,
            use_mouse_capture: false,
            use_bracketed_paste: false,
            max_subagents: 1,
            skills_dir: temp.path().join("skills"),
            memory_path: temp.path().join("memory"),
            mcp_config_path: temp.path().join("mcp.json"),
            use_memory: false,
            start_in_agent_mode: false,
            skip_onboarding: true,
            yolo: false,
            resume_session_id: None,
            initial_input: None,
            startup_notice: None,
        };
        let mut app = App::new(options, &config);
        app.external_agents = vec![
            ExternalAgentDiscoveryRow {
                id: "opencode".to_string(),
                name: "OpenCode".to_string(),
                state: "installed".to_string(),
                version: Some("1.20.0".to_string()),
                acp: Some("native".to_string()),
                transport: Some("acp".to_string()),
                transports: vec!["acp".to_string()],
                website: "https://opencode.ai".to_string(),
                min_version: Some("1.15.5".to_string()),
                upgrade: Some("npm i -g opencode-ai@latest".to_string()),
                login: Some("opencode auth login".to_string()),
                adapter: None,
                adapter_installed: false,
                needs_update: false,
                runnable: true,
                custom: false,
                reason_code: None,
                reason: None,
            },
            ExternalAgentDiscoveryRow {
                id: "claude".to_string(),
                name: "Claude Agent".to_string(),
                state: "installed".to_string(),
                version: Some("2.2.0".to_string()),
                acp: Some("adapter".to_string()),
                transport: None,
                transports: Vec::new(),
                website: "https://github.com/agentclientprotocol/claude-agent-acp".to_string(),
                min_version: Some("2.1.226".to_string()),
                upgrade: None,
                login: Some("claude auth login".to_string()),
                adapter: Some("@agentclientprotocol/claude-agent-acp".to_string()),
                adapter_installed: false,
                needs_update: false,
                runnable: false,
                custom: false,
                reason_code: Some("adapter_missing".to_string()),
                reason: Some(
                    "It runs through the ACP adapter @agentclientprotocol/claude-agent-acp, which is not installed."
                        .to_string(),
                ),
            },
            ExternalAgentDiscoveryRow {
                id: "copilot".to_string(),
                name: "GitHub Copilot CLI".to_string(),
                state: "not_installed".to_string(),
                version: None,
                acp: None,
                transport: None,
                transports: Vec::new(),
                website: "https://docs.github.com/copilot".to_string(),
                min_version: None,
                upgrade: None,
                login: Some("copilot login".to_string()),
                adapter: None,
                adapter_installed: false,
                needs_update: false,
                runnable: false,
                custom: false,
                reason_code: Some("not_installed".to_string()),
                reason: Some("GitHub Copilot CLI is not installed.".to_string()),
            },
        ];

        for (id, name) in [("antigravity", "Antigravity"), ("codex", "Codex")] {
            app.external_agents.push(ExternalAgentDiscoveryRow {
                id: id.into(),
                name: name.into(),
                ..app.external_agents[0].clone()
            });
        }

        let mut picker = ModelPickerView::new(&app, &config);
        let visible_ids: Vec<String> = picker
            .visible_model_rows()
            .iter()
            .map(|row| row.id.clone())
            .collect();
        assert!(visible_ids.contains(&"opencode".to_string()));
        assert!(visible_ids.contains(&"claude".to_string()));
        assert!(!visible_ids.contains(&"copilot".to_string()));

        let agents: Vec<_> = visible_ids
            .iter()
            .filter(|id| ["opencode", "claude", "codex", "antigravity"].contains(&id.as_str()))
            .map(String::as_str)
            .collect();
        assert!(
            agents.iter().position(|id| *id == "codex")
                < agents.iter().position(|id| *id == "antigravity")
        );
        assert_eq!(agents.last(), Some(&"claude"));

        let opencode_idx = visible_ids.iter().position(|id| id == "opencode").unwrap();
        picker.selected_model_idx = opencode_idx;
        assert!(picker.selected_model_is_selectable());
        assert!(!picker.can_edit_effort());
        let action = picker.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(matches!(
            action,
            ViewAction::EmitAndClose(ViewEvent::ExternalAgentSelected {
                ref agent_id,
                ref agent_name,
            }) if agent_id == "opencode" && agent_name == "OpenCode"
        ));

        let claude_idx = visible_ids.iter().position(|id| id == "claude").unwrap();
        picker.selected_model_idx = claude_idx;
        assert!(!picker.selected_model_is_selectable());
        let blocked = picker.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        match blocked {
            ViewAction::Emit(ViewEvent::StatusToast {
                message,
                level: StatusToastLevel::Warning,
            }) => {
                assert!(message.contains("Claude Agent"), "{message}");
                assert!(
                    message.contains("@agentclientprotocol/claude-agent-acp"),
                    "{message}"
                );
                assert!(!message.contains("claude auth login"), "{message}");
            }
            other => panic!("expected an error notice for blocked external agent, got {other:?}"),
        }

        picker.update_query("agents".to_string());
        assert!(
            picker
                .visible_model_rows()
                .iter()
                .any(|row| row.id == "antigravity" && row.external_agent.is_some())
        );
        picker.update_query("codex".to_string());
        {
            let visible = picker.visible_model_rows();
            assert_eq!(
                visible[0].external_agent.as_ref().unwrap().agent_id,
                "codex"
            );
            assert!(visible.iter().any(|row| {
                row.id == "gpt-5-codex"
                    && row.provider == Some(ProviderKind::OpenaiCodex)
                    && row_provider_identity(row) == Some("openai-codex")
            }));
        }
        picker.update_query("gemini".to_string());
        {
            let visible = picker.visible_model_rows();
            assert!(
                visible
                    .iter()
                    .any(|row| row.id == "antigravity" && row.external_agent.is_some())
            );
            assert!(
                visible
                    .iter()
                    .any(|row| row.provider == Some(ProviderKind::Google))
            );
        }

        picker.update_query("copilot".to_string());
        let searched: Vec<String> = picker
            .visible_model_rows()
            .iter()
            .map(|row| row.id.clone())
            .collect();
        assert!(searched.contains(&"copilot".to_string()));

        let fleet_picker = ModelPickerView::new_for_fleet_route(
            &app,
            &config,
            FleetRouteTarget::Member(0),
            uuid::Uuid::new_v4(),
            FleetRouteSelection {
                provider: None,
                model: None,
                reasoning: None,
                allow_inherit: true,
            },
        );
        assert!(
            fleet_picker
                .model_rows
                .iter()
                .all(|row| row.external_agent.is_none())
        );
    }

    #[test]
    fn context_section_cycles_via_tab_renders_warning_and_applies_override() {
        let mut config = Config::default();
        config.provider = Some("stepfun".to_string());
        config
            .providers
            .get_or_insert_with(Default::default)
            .stepfun = codewhale_runtime::config::ProviderConfig {
            api_key: Some("test-stepfun-key".to_string()),
            model: Some("step-5".to_string()),
            ..Default::default()
        };
        let options = crate::tui::test_support::test_tui_options(std::path::PathBuf::from("."));
        let mut app = App::new(options, &config);
        app.model = "step-5".to_string();
        let mut picker = ModelPickerView::new(&app, &config);
        assert_eq!(picker.focus, Pane::Model);
        assert!(picker.can_edit_context());
        picker.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        assert_eq!(picker.focus, Pane::Effort);
        picker.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        assert_eq!(picker.focus, Pane::Context);

        let rendered = render_text(&picker, 150, 42);
        assert!(rendered.contains("Context"));
        assert!(rendered.contains("model_context_windows"));

        picker.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        assert_eq!(picker.selected_context_idx, 1);
        assert!(matches!(
            picker.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
            ViewAction::EmitAndClose(ViewEvent::ModelPickerApplied {
                context_window_override: Some(Some(128_000)),
                ..
            })
        ));
    }

    #[test]
    fn context_section_custom_input_validates_bounds() {
        let mut config = Config::default();
        config.provider = Some("stepfun".to_string());
        config
            .providers
            .get_or_insert_with(Default::default)
            .stepfun = codewhale_runtime::config::ProviderConfig {
            api_key: Some("test-stepfun-key".to_string()),
            model: Some("step-5".to_string()),
            ..Default::default()
        };
        let options = crate::tui::test_support::test_tui_options(std::path::PathBuf::from("."));
        let mut app = App::new(options, &config);
        app.model = "step-5".to_string();
        let mut picker = ModelPickerView::new(&app, &config);
        picker.focus = Pane::Context;
        picker.selected_context_idx = CONTEXT_CHOICES.len() - 1;
        picker.initial_context_override = Some(2048);
        picker.custom_context_input = "2048".to_string();
        assert!(matches!(
            picker.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
            ViewAction::EmitAndClose(ViewEvent::ModelPickerApplied {
                context_window_override: None,
                ..
            })
        ));
        picker.custom_context_input.clear();
        for ch in ['1', '0', '0'] {
            picker.handle_key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE));
        }
        assert!(matches!(
            picker.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
            ViewAction::None
        ));
        assert!(picker.custom_context_error.is_some());

        picker.custom_context_input.clear();
        app.view_stack.push(picker);
        crate::tui::paste::handle_paste(
            &mut app,
            crate::tui::paste::PasteSource::Terminal(" 272k\n"),
        );
        assert!(app.input.is_empty());
        assert!(matches!(
            app.view_stack
                .handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE))
                .as_slice(),
            [ViewEvent::ModelPickerApplied {
                context_window_override: Some(Some(272_000)),
                ..
            }]
        ));
    }

    #[test]
    fn model_row_matches_provider_aliases_and_multi_token_queries() {
        let mut anthropic_row = model_row(ProviderKind::Anthropic, true);
        anthropic_row.id = "custom-sonnet".to_string();
        assert!(model_row_matches_query(
            &anthropic_row,
            "claude",
            ProviderKind::Deepseek
        ));
        assert!(model_row_matches_query(
            &anthropic_row,
            "claude sonnet",
            ProviderKind::Deepseek
        ));
        assert!(!model_row_matches_query(
            &anthropic_row,
            "grok",
            ProviderKind::Deepseek
        ));

        let mut google_row = model_row(ProviderKind::Google, true);
        google_row.id = "experimental-model".to_string();
        assert!(model_row_matches_query(
            &google_row,
            "gemini",
            ProviderKind::Deepseek
        ));

        let mut xai_row = model_row(ProviderKind::Xai, true);
        xai_row.id = "fast-model".to_string();
        assert!(model_row_matches_query(
            &xai_row,
            "grok",
            ProviderKind::Deepseek
        ));

        let mut alibaba_row = model_row(ProviderKind::ModelstudioTokenPlan, true);
        alibaba_row.id = "studio-model".to_string();
        assert!(model_row_matches_query(
            &alibaba_row,
            "qwen",
            ProviderKind::Deepseek
        ));
        assert!(model_row_matches_query(
            &alibaba_row,
            "dashscope",
            ProviderKind::Deepseek
        ));

        let mut moonshot_row = model_row(ProviderKind::Moonshot, true);
        moonshot_row.id = "direct-model".to_string();
        assert!(model_row_matches_query(
            &moonshot_row,
            "kimi",
            ProviderKind::Deepseek
        ));

        let mut zai_row = model_row(ProviderKind::Zai, true);
        zai_row.id = "direct-model".to_string();
        assert!(model_row_matches_query(
            &zai_row,
            "glm",
            ProviderKind::Deepseek
        ));

        let mut openai_row = model_row(ProviderKind::Openai, true);
        openai_row.id = "o-series".to_string();
        assert!(model_row_matches_query(
            &openai_row,
            "gpt",
            ProviderKind::Deepseek
        ));
        assert!(model_row_matches_query(
            &openai_row,
            "chatgpt",
            ProviderKind::Deepseek
        ));
    }

    #[test]
    fn release_date_suffixes_humanize_only_when_non_colliding_and_stay_searchable() {
        assert_eq!(
            parse_trailing_release_date("claude-sonnet-4-20250514"),
            Some(("claude-sonnet-4", "Updated May 14, 2025".to_string()))
        );
        assert_eq!(
            parse_trailing_release_date("qwen-max-1017"),
            Some(("qwen-max", "Updated Oct 17".to_string()))
        );
        assert_eq!(
            parse_trailing_release_date("gpt-5-2025-10-17"),
            Some(("gpt-5", "Updated Oct 17, 2025".to_string()))
        );
        assert_eq!(parse_trailing_release_date("model-2025"), None);
        assert_eq!(
            parse_trailing_release_date("deepseek-v4.1-flash-expires-on-0910"),
            None
        );

        let temp = tempfile::tempdir().unwrap();
        let config = Config::default();
        let options = crate::tui::app::TuiOptions {
            model: "deepseek-chat".to_string(),
            workspace: temp.path().to_path_buf(),
            config_path: None,
            config_profile: None,
            allow_shell: false,
            use_mouse_capture: false,
            use_bracketed_paste: false,
            max_subagents: 1,
            skills_dir: temp.path().join("skills"),
            memory_path: temp.path().join("memory"),
            mcp_config_path: temp.path().join("mcp.json"),
            use_memory: false,
            start_in_agent_mode: false,
            skip_onboarding: true,
            yolo: false,
            resume_session_id: None,
            initial_input: None,
            startup_notice: None,
        };
        let app = App::new(options, &config);
        let mut picker = ModelPickerView::new(&app, &config);

        let mut unique_dated = model_row(ProviderKind::Anthropic, true);
        unique_dated.id = "solo-model-20250514".to_string();
        unique_dated.default_rank = Some((DefaultSection::Roster, 0));

        let mut colliding_a = model_row(ProviderKind::Anthropic, true);
        colliding_a.id = "twin-model-2025-10-17".to_string();
        colliding_a.default_rank = Some((DefaultSection::Roster, 1));

        let mut colliding_b = model_row(ProviderKind::Anthropic, true);
        colliding_b.id = "twin-model".to_string();
        colliding_b.default_rank = Some((DefaultSection::Roster, 2));

        picker.model_rows = vec![unique_dated, colliding_a, colliding_b];
        picker.view = ModelListView::Catalog;
        *picker.projection.borrow_mut() = None;
        picker.ensure_projection();

        let projection = picker.projection.borrow();
        let proj = projection.as_ref().unwrap();
        let solo_pos = proj
            .indices
            .iter()
            .position(|&idx| picker.model_rows[idx].id == "solo-model-20250514")
            .unwrap();
        assert_eq!(proj.rows[solo_pos].primary, "solo-model");
        assert!(
            proj.rows[solo_pos]
                .meta
                .iter()
                .any(|chip| chip == "Updated May 14, 2025")
        );

        let twin_pos = proj
            .indices
            .iter()
            .position(|&idx| picker.model_rows[idx].id == "twin-model-2025-10-17")
            .unwrap();
        assert_eq!(proj.rows[twin_pos].primary, "twin-model-2025-10-17");
        assert!(
            !proj.rows[twin_pos]
                .meta
                .iter()
                .any(|chip| chip.starts_with("Updated "))
        );
        drop(projection);

        picker.update_query("20250514".to_string());
        let visible = picker.visible_model_rows();
        assert_eq!(visible.len(), 1);
        assert_eq!(visible[0].id, "solo-model-20250514");
        drop(visible);
        picker.selected_model_idx = 0;
        assert_eq!(picker.resolved_model(), "solo-model-20250514");
    }

    #[test]
    fn external_agent_rows_surface_cached_model_count_and_thinking_levels() {
        use codewhale_app_server::runtime_api::ExternalAgentDiscoveryRow;
        let roster = CodexModelRoster {
            models: vec![
                CodexModelMetadata {
                    id: "gpt-5.4-codex".to_string(),
                    display_name: None,
                    context_window: Some(272_000),
                    image_input: None,
                    reasoning: Some(true),
                    efforts: vec!["low".to_string(), "medium".to_string(), "high".to_string()],
                },
                CodexModelMetadata {
                    id: "gpt-5.5-codex".to_string(),
                    display_name: None,
                    context_window: Some(272_000),
                    image_input: None,
                    reasoning: Some(true),
                    efforts: vec!["medium".to_string(), "high".to_string(), "max".to_string()],
                },
            ],
            freshness: CodexModelCacheFreshness::Fresh,
            fetched_at: None,
            observed_at: None,
            source: "test",
            observation_persisted: false,
        };
        let temp = tempfile::tempdir().unwrap();
        let config = Config::default();
        let options = crate::tui::app::TuiOptions {
            model: "deepseek-chat".to_string(),
            workspace: temp.path().to_path_buf(),
            config_path: None,
            config_profile: None,
            allow_shell: false,
            use_mouse_capture: false,
            use_bracketed_paste: false,
            max_subagents: 1,
            skills_dir: temp.path().join("skills"),
            memory_path: temp.path().join("memory"),
            mcp_config_path: temp.path().join("mcp.json"),
            use_memory: false,
            start_in_agent_mode: false,
            skip_onboarding: true,
            yolo: false,
            resume_session_id: None,
            initial_input: None,
            startup_notice: None,
        };
        let mut app = App::new(options, &config);
        app.external_agents = vec![ExternalAgentDiscoveryRow {
            id: "codex".to_string(),
            name: "Codex".to_string(),
            state: "installed".to_string(),
            version: Some("0.50.0".to_string()),
            acp: Some("native".to_string()),
            transport: Some("acp".to_string()),
            transports: vec!["acp".to_string()],
            website: "https://openai.com".to_string(),
            min_version: None,
            upgrade: None,
            login: None,
            adapter: None,
            adapter_installed: false,
            needs_update: false,
            runnable: true,
            custom: false,
            reason_code: None,
            reason: None,
        }];
        let mut rows = Vec::new();
        push_external_agent_rows(&mut rows, &app, &roster);
        assert_eq!(rows.len(), 1);
        let agent = rows[0].external_agent.as_ref().unwrap();
        assert_eq!(agent.cached_model_count, Some(2));
        assert_eq!(agent.thinking_levels, vec!["low", "medium", "high", "max"]);
        let chips = external_agent_meta_chips(&rows[0], agent);
        assert!(chips.iter().any(|chip| chip == "2 cached models"));
        assert!(
            chips
                .iter()
                .any(|chip| chip == "thinking: low/medium/high/max")
        );
        assert!(rows[0].hint.contains("2 cached models"));
        assert!(rows[0].hint.contains("thinking: low/medium/high/max"));
    }

    #[test]
    fn paste_in_model_pane_updates_query_and_sanitizes_control_chars() {
        let config = Config::default();
        let options = crate::tui::test_support::test_tui_options(std::path::PathBuf::from("."));
        let app = App::new(options, &config);
        let mut picker = ModelPickerView::new(&app, &config);
        assert_eq!(picker.focus, Pane::Model);
        assert!(picker.handle_paste("deepseek\x07chat\r\n"));
        assert_eq!(picker.query, "deepseek chat");
        assert!(picker.handle_paste("\n"));
        assert_eq!(picker.query, "deepseek chat");
    }
}

#[cfg(test)]
mod push_model_id_tests {
    use super::push_model_id;

    #[test]
    fn case_variant_model_ids_stay_listed_but_auto_stays_reserved() {
        let mut models = Vec::new();
        push_model_id(&mut models, "auto");
        push_model_id(&mut models, "Auto");
        push_model_id(&mut models, "Org/Model-A");
        push_model_id(&mut models, "org/model-a");
        push_model_id(&mut models, "org/model-a");
        assert_eq!(models, ["auto", "Org/Model-A", "org/model-a"]);
    }
}
