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

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseEvent};
use ratatui::{buffer::Buffer, layout::Rect};

use codewhale_config::catalog::{CatalogSource, CatalogStatus, ModelMaker};
use codewhale_config::model_reference::ModelReferenceCard;
use codewhale_config::pricing::OfferingPricing;

use crate::tui::app::{App, StatusToastLevel};
use crate::tui::provider_picker::{
    model_connection_name, provider_search_aliases, suggested_provider_rank,
};
use crate::tui::views::fleet_detail::{FleetRouteSelection, FleetRouteTarget};
use crate::tui::views::setup_window::{Table, sentence_case};
use crate::tui::views::{ModalKind, ModalView, ViewAction, ViewEvent};
use codewhale_config::ProviderKind;
use codewhale_config::catalog::reviewed::constants::DEEPSEEK_ALIAS_REPLACEMENT;
use codewhale_engine::codex_model_cache::{self};
use codewhale_engine::model_profile::{
    CapabilityOverride, SupportState, resolved_capability_profile_for_route_with_overrides,
    resolved_capability_profile_with_overrides,
};
use codewhale_engine::models_dev_live::{self, ModelsDevFreshness, ModelsDevProvenance};
use codewhale_engine::provider_lake::catalog_offering_for_model_identity;
use codewhale_engine::reasoning_preference::ReasoningEffort;
use codewhale_localization::{Locale, MessageId, tr};
use codewhale_runtime::codex_model_roster::{
    CodexModelCacheFreshness, CodexModelMetadata, CodexModelRoster,
};
use codewhale_runtime::config::Config;
use codewhale_runtime::settings::PinnedModel;
use codewhale_util::utils::format_context_window;

mod context;
mod current_route;
mod keys;
mod re_resolve;
mod rows;
mod view;

pub(crate) use keys::stale_list_words;

use context::CONTEXT_CHOICES;
use rows::{PaneRow, RowNeed, table_of};
use view::PickerHits;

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
pub(super) enum RowLink {
    Provider,
    Maker,
}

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
    search_origin: Option<usize>,
    slash_search: bool,
    provider_filter: Option<String>,
    maker_filter: Option<String>,
    /// Filters and selection to restore when Escape leaves an owner page.
    filter_history: Vec<(Option<String>, Option<String>, usize)>,
    /// Provider or maker link focused on the highlighted row.
    row_link: Option<RowLink>,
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
    nothing_chosen: bool,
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
    hits: RefCell<PickerHits>,
    keys_selected: Option<usize>,
    hovered_key: Option<usize>,
    resting_lines: std::cell::Cell<u16>,
    // Navigation only changes selection. Catalog projections are rebuilt when
    // the query, view, sort, pins or readiness/catalog snapshot changes.
    projection: RefCell<Option<ModelPickerProjection>>,
    sort: Option<ModelSort>,
    purpose: ModelPickerPurpose,
    assignment_context: Option<(String, String)>,
    /// Receipt of the last ⇧P / ⇧F / refresh with its typed toast level. The
    /// picker covers the status line, so this line is the only place those
    /// actions can confirm or refuse (#6500). Cleared by the next key.
    notice: Option<(String, StatusToastLevel)>,
    checking_list: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ModelSortColumn {
    Model,
    Provider,
    Maker,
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
    maker_filter: Option<String>,
    view: ModelListView,
    sort: Option<ModelSort>,
    indices: Vec<usize>,
    rows: Vec<PaneRow>,
    table: std::rc::Rc<Table>,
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
    need: Option<RowNeed>,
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
    maker: Option<ModelMaker>,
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
        self.configured_providers =
            current_route::other_chosen_providers(config, self.initial_identity.as_ref());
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
                row.need = None;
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
        let configured_providers =
            current_route::other_chosen_providers(config, app.admitted_provider_identity().ok());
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
        let show_custom_model_row = initial_external_agent_id.is_none()
            && selected_model_idx.is_none()
            && !app.nothing_chosen();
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
            search_origin: None,
            slash_search: false,
            provider_filter: None,
            maker_filter: None,
            filter_history: Vec::new(),
            row_link: None,
            selected_model_idx,
            selected_effort_idx,
            selected_context_idx: 0,
            initial_context_override: None,
            custom_context_input: String::new(),
            custom_context_error: None,
            focus: Pane::Model,
            show_custom_model_row,
            nothing_chosen: app.nothing_chosen(),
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
            hits: RefCell::default(),
            keys_selected: None,
            hovered_key: None,
            resting_lines: std::cell::Cell::default(),
            projection: RefCell::new(None),
            sort: None,
            purpose: ModelPickerPurpose::Session,
            assignment_context: None,
            notice: None,
            checking_list: app.model_list.is_checking(),
        };
        view.restore_memory(app.model_picker_memory.as_ref());
        view.select_context_for_current_model();
        view
    }

    /// Restore the browsing context from the last dismissed picker (#4109):
    /// the named catalog view and, when the remembered row still exists in
    /// that view, the highlighted row. The active model remains the selection
    /// when nothing was remembered or the row is gone. An agent session
    /// restores nothing, so its own row stays highlighted.
    fn restore_memory(&mut self, memory: Option<&crate::tui::app::ModelPickerMemory>) {
        let Some(memory) = memory.filter(|_| self.initial_external_agent_id.is_none()) else {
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
                && cached.maker_filter == self.maker_filter
                && cached.view == self.view
                && cached.sort == self.sort
        }) {
            return;
        }
        let query = self.query.trim();
        let mut agents_first = false;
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
                    let maker_matches = self.maker_filter.as_deref().is_none_or(|filter| {
                        row.metadata
                            .maker
                            .as_ref()
                            .is_some_and(|maker| maker.id == filter)
                    });
                    (visible && provider_matches && maker_matches).then_some(index)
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
            let canonical = normalize_picker_search_text(&query_lower);
            agents_first = indices.iter().any(|index| {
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
                let normalized = normalize_picker_search_text(&id);
                let exact = id == query_lower || (!canonical.is_empty() && normalized == canonical);
                let name_match = !canonical.is_empty()
                    && (normalized.contains(&canonical)
                        || row.metadata.display_name.as_deref().is_some_and(|name| {
                            normalize_picker_search_text(name).contains(&canonical)
                        }));
                (
                    row.external_agent.is_some() != agents_first,
                    !exact,
                    !row.selectable,
                    !name_match,
                    !row.credentialed,
                    !provider_matches,
                    row.not_listed.is_some(),
                    row_provider_identity(row) != Some(self.initial_provider_identity.as_str()),
                    !id.starts_with(&query_lower),
                    std::cmp::Reverse(model_version_key(&id)),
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
            .map(|row| {
                let pin = pin_for_row(&self.pinned_models, row);
                let route = if let Some(agent) = &row.external_agent {
                    rows::agent_state_words(self.locale, agent)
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
                let inherited = self.purpose != ModelPickerPurpose::Session
                    && row.id == "auto"
                    && row.provider.is_none();
                let active = if let Some(agent) = row.external_agent.as_ref() {
                    self.initial_external_agent_id.as_deref() == Some(agent.agent_id.as_str())
                } else {
                    self.row_is_current(row)
                };
                let group = self.row_group(
                    row,
                    pin.is_some(),
                    &route,
                    configured_sections,
                    agents_first,
                );
                let heads_in_use = configured_sections
                    && matches!(row.default_rank, Some((DefaultSection::Current, _)));
                let pin_label = pin.map(|pin| {
                    pin.label.clone().unwrap_or_else(|| {
                        tr(self.locale, MessageId::ModelPickerPinnedChip).into_owned()
                    })
                });
                let (note, keep_note) = self.row_note(row, active, pin_label, heads_in_use);
                PaneRow {
                    primary: if let Some(agent) = &row.external_agent {
                        agent.agent_name.clone()
                    } else if inherited {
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
                    maker: row
                        .metadata
                        .maker
                        .as_ref()
                        .map(|maker| maker.label.clone())
                        .unwrap_or_default(),
                    agent: row.external_agent.is_some(),
                    context: if row.provider.is_none() {
                        String::new()
                    } else {
                        rows::context_cell(self.locale, row)
                    },
                    price: match &row.external_agent {
                        Some(agent) => agent
                            .version
                            .as_deref()
                            .map(str::trim)
                            .filter(|version| !version.is_empty())
                            .map(|version| format!("v{version}"))
                            .unwrap_or_default(),
                        None => rows::price_cell(self.locale, row),
                    },
                    wide: if row.external_agent.is_some() || row.provider.is_some() {
                        String::new()
                    } else if inherited {
                        row.hint.clone()
                    } else {
                        tr(self.locale, MessageId::ModelPickerAutoRow).into_owned()
                    },
                    note,
                    keep_note,
                    updated: humanized_release.map(|(_, updated)| updated),
                    group,
                    active,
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
                    && self.maker_filter.is_none()
            });
        if let Some((model, provider)) = custom.as_ref() {
            let active = query.is_empty();
            let need = self
                .blocked_custom(model.clone(), provider.clone())
                .and_then(|row| row.need);
            rows.push(PaneRow {
                primary: model.clone(),
                route: provider
                    .compatibility()
                    .map(|row| row.label)
                    .unwrap_or(provider.key.as_str())
                    .to_string(),
                note: if let Some(need) = need {
                    sentence_case(&tr(self.locale, need.row_words()))
                } else if active {
                    sentence_case(&tr(self.locale, MessageId::ModelPickerRowInUse))
                } else {
                    String::new()
                },
                keep_note: true,
                locked: need.is_some(),
                active,
                ..PaneRow::default()
            });
        }
        let table = std::rc::Rc::new(table_of(&rows));
        *self.projection.borrow_mut() = Some(ModelPickerProjection {
            query: self.query.clone(),
            provider_filter: self.provider_filter.clone(),
            maker_filter: self.maker_filter.clone(),
            view: self.view,
            sort: self.sort,
            indices,
            rows,
            table,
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
        let custom = self.blocked_custom_row();
        let Some(row) = rows.get(self.selected_model_idx).or(custom.as_ref()) else {
            return ViewAction::None;
        };
        if let Some(agent) = row.external_agent.as_ref() {
            let message = self.agent_block_reason(agent);
            drop(rows);
            self.notice = Some((message.clone(), StatusToastLevel::Warning));
            return ViewAction::Emit(ViewEvent::StatusToast {
                message,
                level: StatusToastLevel::Warning,
            });
        }
        let reason = self.block_reason(row);
        if self.opens_setup(row)
            && let Some(identity) = row.admitted_identity.as_ref()
        {
            if row.need == Some(RowNeed::OtherSignIn) {
                return ViewAction::Emit(ViewEvent::ModelPickerProviderRequested {
                    identity: identity.clone(),
                });
            }
            return ViewAction::Emit(ViewEvent::ModelPickerNeedsAuth {
                identity: identity.clone(),
                model: row.id.clone(),
                reason,
            });
        }
        let named = row_provider_identity(row)
            .map_or_else(|| row.id.clone(), |route| format!("{route}/{}", row.id));
        let message = if matches!(row.need, Some(RowNeed::StalePin | RowNeed::OtherSignIn)) {
            format!("{named}: {reason}")
        } else {
            format!("{named}: {reason} {}", self.setup_command_words(row))
        };
        ViewAction::Emit(ViewEvent::StatusToast {
            message,
            level: StatusToastLevel::Error,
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
        if !self.active_accepts_custom_model_ids && !self.accepts_unlisted_model_id(query) {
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

    fn searching(&self) -> bool {
        self.slash_search || self.search_origin.is_some() || !self.query.is_empty()
    }

    fn update_query(&mut self, next: String) {
        self.selected_model_idx = if next.is_empty() {
            let origin = if self.slash_search {
                self.search_origin
            } else {
                self.search_origin.take()
            };
            origin.unwrap_or(0)
        } else {
            self.search_origin.get_or_insert(self.selected_model_idx);
            0
        };
        self.query = next;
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
    /// and clamp. The region axis toggles between the model list and the
    /// thinking levels.
    fn apply_motion(&mut self, motion: codewhale_tui_kit::list_nav::Motion) -> bool {
        use codewhale_tui_kit::list_nav::Motion;
        if matches!(motion, Motion::RegionPrev | Motion::RegionNext) {
            self.toggle_focus();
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
            Pane::Model if self.has_thinking_levels() => Pane::Effort,
            Pane::Context => Pane::Context,
            Pane::Effort | Pane::Model => Pane::Model,
        };
    }

    fn settle_focus(&mut self) {
        let lost = match self.focus {
            Pane::Model => false,
            Pane::Effort => !self.has_thinking_levels(),
            Pane::Context => !self.can_edit_context(),
        };
        if lost && self.focus == Pane::Context {
            self.leave_context();
        } else if lost {
            self.focus = Pane::Model;
        }
    }

    fn broad_filter_active(&self) -> bool {
        self.provider_filter.is_some() || self.maker_filter.is_some()
    }

    fn broaden_search(&self) -> bool {
        self.broad_filter_active()
            && !self.query.trim().is_empty()
            && self.model_row_count() == 0
    }

    fn next_view(&self) -> ModelListView {
        if self.broad_filter_active() {
            return ModelListView::Catalog;
        }
        if self.effective_view() == self.view {
            self.view.next()
        } else {
            self.view
        }
    }

    fn toggle_view(&mut self) {
        if self.broaden_search() {
            self.leave_owner_page();
            return;
        }
        self.show_view(self.next_view());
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
                        new_session: false,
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
            ModelPickerPurpose::Session => MessageId::PickerActionUse,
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
        use ModelSortColumn::{Context, Maker, Model, Provider};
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
                column: Maker,
                descending: false,
            }),
            Some(ModelSort {
                column: Maker,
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
                .is_some_and(|sort| {
                    matches!(sort.column, ModelSortColumn::Provider | ModelSortColumn::Maker)
                })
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
        self.search_origin = None;
        self.slash_search = false;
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
        if self.provider_filter == next && self.maker_filter.is_none() {
            return;
        }
        self.search_origin = None;
        self.slash_search &= !self.query.is_empty();
        self.provider_filter = next;
        self.maker_filter = None;
        self.row_link = None;
        self.focus = Pane::Model;
        self.selected_model_idx = 0;
        self.clamp_model_selection();
        self.select_effort_for_current_model();
    }

    fn open_owner_page(&mut self, page: RowLink, key: String) {
        self.filter_history
            .push((self.provider_filter.take(), self.maker_filter.take(), self.selected_model_idx));
        self.search_origin = None;
        self.slash_search &= !self.query.is_empty();
        match page {
            RowLink::Provider => self.provider_filter = Some(key),
            RowLink::Maker => self.maker_filter = Some(key),
        }
        self.row_link = None;
        self.focus = Pane::Model;
        self.selected_model_idx = 0;
        self.clamp_model_selection();
        self.select_effort_for_current_model();
    }

    fn leave_owner_page(&mut self) {
        self.row_link = None;
        if let Some((provider, maker, selected)) = self.filter_history.pop() {
            self.provider_filter = provider;
            self.maker_filter = maker;
            self.selected_model_idx = selected;
        } else {
            self.provider_filter = None;
            self.maker_filter = None;
        }
        self.clamp_model_selection();
        self.select_effort_for_current_model();
    }

    pub(super) fn owner_filter_label(&self) -> Option<String> {
        if let Some(provider) = self.provider_filter.as_deref() {
            return Some(provider_filter_label(provider));
        }
        let maker = self.maker_filter.as_deref()?;
        self.model_rows
            .iter()
            .filter_map(|row| row.metadata.maker.as_ref())
            .find(|maker_row| maker_row.id == maker)
            .map(|maker_row| maker_row.label.clone())
    }

    fn row_link_label(&self, link: RowLink) -> Option<String> {
        let rows = self.visible_model_rows();
        let row = rows.get(self.selected_model_idx)?;
        match link {
            RowLink::Provider => Some(route_labels_for_rows(&[row])
                .get(row_provider_identity(row).unwrap_or_default())
                .cloned()
                .unwrap_or_else(|| row_provider_label(row).to_string())),
            RowLink::Maker => row.metadata.maker.as_ref().map(|maker| maker.label.clone()),
        }
    }

    fn owner_cell_target(&self, index: usize, cell: usize) -> Option<(RowLink, String)> {
        let rows = self.visible_model_rows();
        let row = rows.get(index)?;
        match cell {
            0 => row_provider_filter_key(row).map(|key| (RowLink::Provider, key)),
            1 => row
                .metadata
                .maker
                .as_ref()
                .map(|maker| (RowLink::Maker, maker.id.clone())),
            _ => None,
        }
    }

    fn selected_row_link_target(&self, link: RowLink) -> Option<String> {
        let rows = self.visible_model_rows();
        let row = rows.get(self.selected_model_idx)?;
        match link {
            RowLink::Provider => row_provider_filter_key(row),
            RowLink::Maker => row
                .metadata
                .maker
                .as_ref()
                .map(|maker| maker.id.clone()),
        }
    }

    fn open_row_link(&mut self) -> ViewAction {
        let Some(link) = self.row_link else {
            return ViewAction::None;
        };
        if let Some(key) = self.selected_row_link_target(link) {
            self.open_owner_page(link, key);
        }
        ViewAction::None
    }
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
            need: Some(RowNeed::StalePin),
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
    current_route::hide_unchosen_route(&mut rows, app);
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
    let unlisted = crate::tui::external_agent::unlisted_session_agent(app);
    let listed = app.external_agents.iter().chain(unlisted.as_ref());
    for (idx, agent) in listed.enumerate() {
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
            need: None,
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
        let absent = checked.is_some()
            && route.evidence == codewhale_engine::model_inventory::InventoryEvidence::Absent;
        let need = match RowNeed::of(&readiness, Some(provider)) {
            None | Some(RowNeed::Settings) if absent => Some(RowNeed::NotListed),
            need => need,
        };
        let readiness_label = readiness.label();
        let roster_entry = if provider == ProviderKind::OpenaiCodex {
            codex_roster.metadata_for(&id)
        } else {
            None
        };
        let codex_freshness = roster_entry.map(|_| codex_roster.freshness);
        let metadata = effective_picker_metadata_with_codex(
            config,
            Some(provider),
            Some(identity.as_str()),
            &id,
            roster_entry,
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
            row.need = need;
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
        if selectable {
            hint.to_string()
        } else {
            format!("{} · {hint}", readiness.label())
        },
        metadata,
        selectable,
        blocked_reason,
    );
    if let Some(row) = rows.last_mut() {
        row.admitted_identity = captured.cloned();
        row.need = RowNeed::of(&readiness, captured.map(|identity| identity.provider));
    }
}

fn auto_picker_hint(app: &App, config: &Config) -> String {
    let inventory =
        match codewhale_engine::model_inventory::ModelInventory::auto_router_only(config) {
            Ok(inventory) => inventory,
            Err(reason) => {
                return format!(
                    "{} {}",
                    app.tr(MessageId::ModelPickerAutoLocalHint),
                    sentence_case(&reason.to_string())
                );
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
            inventory.router_decision_route.map_or_else(
                || inventory.router_provider.provider().display_name(),
                |route| route.display_name(),
            ),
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
            .tr(MessageId::ModelPickerAutoLastUsed)
            .replace("{provider}", provider_label)
            .replace("{model}", model);
        hint.push(' ');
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
        need: (!selectable).then_some(RowNeed::Settings),
        selectable,
        blocked_reason,
        default_rank: None,
        credentialed: false,
        not_listed: None,
        external_agent: None,
    });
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
            || (!normalized_query.is_empty()
                && normalize_picker_search_text(&candidate).contains(&normalized_query))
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
        let place = if rows::agent_is_missing(agent) { 3 } else { 1 };
        return (place, readiness, rank);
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
                    row.metadata
                        .maker
                        .as_ref()
                        .map(|maker| maker.label.to_ascii_lowercase())
                        .unwrap_or_default(),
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
            ModelSortColumn::Maker => keys[left].2.cmp(&keys[right].2),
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
    let card_output = card
        .as_ref()
        .and_then(|card| card.max_output)
        .map(|tokens| tokens.min(u64::from(u32::MAX)) as u32);
    let canonical_card_limits = (card_context.is_some() || card_output.is_some()).then(|| {
        codewhale_config::route::RouteLimits {
            context_tokens: card_context.map(u64::from),
            output_tokens: card_output.map(u64::from),
            ..Default::default()
        }
    });
    let canonical_card_limits =
        codewhale_engine::route_budget::canonical_route_limits(provider, id, canonical_card_limits);
    let context_window = if context_override.is_some() {
        profile.context_window
    } else if provider == ProviderKind::OpenaiCodex {
        codex_metadata.and_then(|metadata| metadata.context_window)
    } else if preserves_unknown_limits {
        canonical_card_limits
            .as_ref()
            .and_then(|limits| limits.context_tokens)
            .and_then(|tokens| u32::try_from(tokens).ok())
            .or(card_context)
    } else {
        profile.context_window
    };
    // The Codex cache does not publish a route-owned output ceiling. The
    // profile's current value is inherited from the same-id OpenAI API model,
    // so omitting it is more truthful than claiming that API limit for OAuth.
    let max_output = if provider == ProviderKind::OpenaiCodex {
        None
    } else if preserves_unknown_limits {
        canonical_card_limits
            .as_ref()
            .and_then(|limits| limits.output_tokens)
            .and_then(|tokens| u32::try_from(tokens).ok())
            .or(card_output)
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
        maker: offering
            .as_ref()
            .and_then(codewhale_config::catalog::model_maker_for_offering),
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
            let status = models_dev_live::status();
            let now = codewhale_config::catalog::now_unix();
            let age_secs = now.saturating_sub(*fetched_at);
            if status.freshness == ModelsDevFreshness::Failed {
                parts.push("refresh failed; cached catalog".to_string());
            } else if status.provenance == ModelsDevProvenance::Bundled {
                let date = chrono::DateTime::from_timestamp(
                    i64::try_from(*fetched_at).unwrap_or_default(),
                    0,
                )
                .map(|time| time.format("%Y-%m-%d").to_string());
                parts.push(date.map_or_else(
                    || "bundled catalog".to_string(),
                    |date| format!("bundled catalog ({date})"),
                ));
            } else {
                let freshness = if *fetched_at > now {
                    CatalogStatus::Unknown
                } else if age_secs >= models_dev_live::DEFAULT_MODELS_DEV_TTL_SECS {
                    CatalogStatus::Stale { age_secs }
                } else {
                    CatalogStatus::Fresh
                };
                parts.push(provider_catalog_source_label(Some(&(freshness, true))));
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

    fn apply_selection(&mut self) -> ViewAction {
        if self.resolved_context_override_change().is_err() {
            return ViewAction::None;
        }
        ViewAction::EmitAndClose(self.build_apply_event(false))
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

    pub(crate) fn show_list_check(&mut self, checking: bool) -> bool {
        std::mem::replace(&mut self.checking_list, checking) != checking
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
        self.hits.get_mut().forget_actions();
        self.last_mouse_selected = None;
        self.hovered_row = None;
        self.hovered_key = None;
        self.notice = None;
        if let Some(selected) = self.keys_selected {
            return self.keys_view_key(selected, key);
        }
        if self.focus == Pane::Context {
            return self.context_key(key);
        }
        if self.focus == Pane::Effort && key.modifiers.is_empty() {
            match key.code {
                KeyCode::Left => {
                    self.move_up();
                    return ViewAction::None;
                }
                KeyCode::Right => {
                    self.move_down();
                    return ViewAction::None;
                }
                _ => {}
            }
        }
        if !self.searching() && self.focus == Pane::Model {
            match key.code {
                KeyCode::Left if self.selected_row_link_target(RowLink::Provider).is_some() => {
                    self.row_link = Some(RowLink::Provider);
                    return ViewAction::None;
                }
                KeyCode::Right if self.selected_row_link_target(RowLink::Maker).is_some() => {
                    self.row_link = Some(RowLink::Maker);
                    return ViewAction::None;
                }
                _ => {}
            }
        }
        // Movement keys come from the shared vocabulary (#6290); the match
        // below owns only the picker's own verbs. The live filter means the
        // typing-safe set — no letter aliases to eat the query.
        if let Some(motion) = codewhale_tui_kit::list_nav::motion_while_typing(&key)
            && self.apply_motion(motion)
        {
            return ViewAction::None;
        }
        if !matches!(key.code, KeyCode::Enter) {
            self.row_link = None;
        }
        match key.code {
            KeyCode::Char('?' | '？')
                if !key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
            {
                self.open_keys();
                ViewAction::None
            }
            KeyCode::Char('s' | 'S') if key.modifiers == KeyModifiers::CONTROL => {
                self.cycle_sort();
                ViewAction::None
            }
            // Esc carries the browsing context out so the next open can
            // restore it (#4109 picker memory).
            KeyCode::Esc if self.row_link.is_some() => {
                self.row_link = None;
                ViewAction::None
            }
            KeyCode::Esc if self.broaden_search() => {
                self.leave_owner_page();
                ViewAction::None
            }
            KeyCode::Esc if self.searching() => {
                self.slash_search = false;
                self.update_query(String::new());
                ViewAction::None
            }
            KeyCode::Esc if self.broad_filter_active() => {
                self.leave_owner_page();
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
            KeyCode::Enter if self.row_link.is_some() => self.open_row_link(),
            KeyCode::Enter if self.model_row_count() == 0 => ViewAction::None,
            KeyCode::Enter if !self.selected_model_is_selectable() => {
                // Never silently ignore Enter on locked models — surface the
                // readiness reason and offer provider setup.
                self.explain_unselectable_selection()
            }
            KeyCode::Enter => self.apply_selection(),
            KeyCode::Char(ch)
                if ch.eq_ignore_ascii_case(&'d')
                    && ((key.modifiers == KeyModifiers::SHIFT && !self.searching())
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
                    && ((key.modifiers == KeyModifiers::SHIFT && !self.searching())
                        || key.modifiers == KeyModifiers::CONTROL) =>
            {
                self.toggle_highlighted_pin()
            }
            KeyCode::Char(ch)
                if ch.eq_ignore_ascii_case(&'f')
                    && self.purpose == ModelPickerPurpose::Session
                    && ((key.modifiers == KeyModifiers::SHIFT && !self.searching())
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
            KeyCode::Up if key.modifiers.contains(KeyModifiers::ALT) && !self.searching() => {
                self.emit_pin_move(-1)
            }
            KeyCode::Down if key.modifiers.contains(KeyModifiers::ALT) && !self.searching() => {
                self.emit_pin_move(1)
            }
            // Cycle catalog views (#4115) without shadowing a typed provider
            // name such as `anthropic` or `azure`.
            KeyCode::Char('A') if key.modifiers == KeyModifiers::SHIFT && !self.searching() => {
                self.toggle_view();
                ViewAction::None
            }
            KeyCode::Char(ch)
                if key.modifiers == KeyModifiers::SHIFT
                    && !self.searching()
                    && ch.eq_ignore_ascii_case(&'t') =>
            {
                self.cycle_provider_filter();
                ViewAction::None
            }
            KeyCode::Char(ch)
                if ch.eq_ignore_ascii_case(&'w')
                    && ((key.modifiers == KeyModifiers::SHIFT && !self.searching())
                        || key.modifiers == KeyModifiers::ALT) =>
            {
                self.open_context();
                ViewAction::None
            }
            KeyCode::Char('/') if !self.searching() && key.modifiers.is_empty() => {
                self.focus = Pane::Model;
                self.search_origin = Some(self.selected_model_idx);
                self.slash_search = true;
                ViewAction::None
            }
            KeyCode::Char(ch) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.focus = Pane::Model;
                let mut query = self.query.clone();
                query.push(ch);
                self.update_query(query);
                ViewAction::None
            }
            KeyCode::Backspace if !self.query.is_empty() => {
                self.focus = Pane::Model;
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
        self.hits.get_mut().forget_actions();
        self.keys_selected = None;
        if self.editing_custom_context() {
            let text = text.trim();
            if !text.is_empty() {
                self.custom_context_input
                    .push_str(&text.replace(char::is_control, " "));
                self.custom_context_error = None;
            }
            return true;
        }
        if self.focus != Pane::Context {
            self.focus = Pane::Model;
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
        self.picker_mouse(mouse)
    }

    fn occupied_region(&self, area: Rect) -> Rect {
        self.window_region(area)
    }

    fn render(&self, area: Rect, buf: &mut Buffer) {
        self.paint(area, buf);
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
    use super::rows::model_facts;
    use super::*;
    use codewhale_config::catalog::CatalogRefreshError;
    use crossterm::event::{MouseButton, MouseEventKind};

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
        let facts = model_facts(Locale::En, &row, None);
        assert_eq!(facts[0], tr(Locale::En, MessageId::ModelPickerUserDeclared));
        assert!(facts.iter().any(|fact| fact.starts_with("Estimated price")));
        assert!(rows::context_cell(Locale::En, &row).starts_with('~'));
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
        assert!(row.metadata.reasoning_unknown);
        assert_eq!(
            model_facts(Locale::En, &row, None),
            [tr(Locale::En, MessageId::ModelPickerUserDeclared)]
        );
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
            need: None,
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
        assert_eq!(buf[(hit.x, hit.y)].symbol(), "▌");
        assert_ne!(buf[(hit.right() - 1, hit.y)].bg, buf[(hit.x - 1, hit.y)].bg);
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
        assert_eq!(buf[(hit.x, hit.y)].symbol(), " ");
        assert_ne!(buf[(hit.right() - 1, hit.y)].bg, buf[(hit.x - 1, hit.y)].bg);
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
            search_origin: None,
            slash_search: false,
            provider_filter: None,
            maker_filter: None,
            filter_history: Vec::new(),
            row_link: None,
            selected_model_idx: 0,
            selected_effort_idx: 0,
            selected_context_idx: 0,
            initial_context_override: None,
            custom_context_input: String::new(),
            custom_context_error: None,
            focus: Pane::Model,
            show_custom_model_row: false,
            nothing_chosen: false,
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
            hits: RefCell::default(),
            keys_selected: None,
            hovered_key: None,
            resting_lines: std::cell::Cell::new(0),
            projection: RefCell::new(None),
            sort: None,
            purpose: ModelPickerPurpose::Session,
            assignment_context: None,
            notice: None,
            checking_list: false,
        }
    }

    fn click(rect: Rect) -> MouseEvent {
        MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: rect.x + 1,
            row: rect.y,
            modifiers: KeyModifiers::NONE,
        }
    }

    fn offered(picker: &ModelPickerView, code: KeyCode) -> Option<Rect> {
        picker
            .hits
            .borrow()
            .actions
            .iter()
            .find_map(|(rect, key)| (key.code == code).then_some(*rect))
    }

    fn listed_key(picker: &ModelPickerView, code: KeyCode) -> Rect {
        let index = picker
            .key_rows()
            .iter()
            .position(|row| row.key.code == code)
            .unwrap();
        picker
            .hits
            .borrow()
            .keys
            .iter()
            .find_map(|(rect, shown)| (*shown == index).then_some(*rect))
            .unwrap()
    }

    #[test]
    fn pin_and_startup_stay_one_question_mark_and_one_click_away_at_every_size() {
        for (width, height, locale) in [
            (40, 12, Locale::En),
            (40, 12, Locale::ZhHans),
            (48, 36, Locale::ZhHans),
            (120, 36, Locale::En),
        ] {
            let mut picker = test_picker();
            picker.locale = locale;
            picker.personal_pins.push(PinnedModel {
                provider: "openai".into(),
                model: "model".into(),
                label: None,
            });
            for (code, words) in [
                (KeyCode::Char('P'), MessageId::ModelPickerKeysUnpin),
                (KeyCode::Char('D'), MessageId::ModelPickerKeysStartup),
            ] {
                render_text(&picker, width, height);
                let more = offered(&picker, KeyCode::Char('?')).unwrap();
                assert!(matches!(picker.handle_mouse(click(more)), ViewAction::None));
                let screen = render_text(&picker, width, height).replace(' ', "");
                let start: String = tr(locale, words).replace(' ', "").chars().take(8).collect();
                assert!(screen.contains(&start), "{screen}");
                let row = listed_key(&picker, code);
                match picker.handle_mouse(click(row)) {
                    ViewAction::Emit(ViewEvent::ModelPickerTogglePin { model, .. }) => {
                        assert_eq!((code, model.as_str()), (KeyCode::Char('P'), "model"));
                    }
                    ViewAction::EmitAndClose(ViewEvent::ModelPickerApplied {
                        model,
                        save_as_startup_default: true,
                        ..
                    }) => assert_eq!((code, model.as_str()), (KeyCode::Char('D'), "model")),
                    other => panic!("{code:?} at {width}x{height}: {other:?}"),
                }
                assert!(picker.keys_selected.is_none());
            }
            picker.update_query("model".into());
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
        let button = |picker: &ModelPickerView| offered(picker, KeyCode::Enter).unwrap();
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
        let startup = tr(Locale::En, MessageId::ModelPickerStartupWords);
        let screen = render_text(&picker, 100, 36);
        assert!(screen.contains("Fleet"), "{screen}");
        assert!(!screen.contains(startup.as_ref()), "{screen}");
        let words: Vec<_> = picker.key_rows().into_iter().map(|row| row.words).collect();
        assert!(words.contains(&tr(Locale::En, MessageId::ModelPickerKeysPin).into_owned()));

        picker.startup_route = Some(("openai".into(), "model".into()));
        *picker.projection.get_mut() = None;
        let screen = render_text(&picker, 100, 36);
        assert!(screen.contains(startup.as_ref()), "{screen}");
    }

    #[test]
    fn usable_models_rank_above_setup_and_slash_keeps_capitals_as_search_text() {
        let mut picker = test_picker();
        let mut locked = model_row(ProviderKind::Anthropic, false);
        locked.id = "flash-preview".into();
        locked.selectable = false;
        let mut ready = model_row(ProviderKind::Openai, true);
        ready.id = "example-flash".into();
        ready.credentialed = true;
        picker.model_rows = vec![locked, ready];
        picker.view = ModelListView::Catalog;
        picker.selected_model_idx = 1;
        picker.handle_key(KeyEvent::new(KeyCode::Char('/'), KeyModifiers::NONE));
        picker.handle_key(KeyEvent::new(KeyCode::Char('F'), KeyModifiers::SHIFT));
        assert_eq!(picker.query, "F");
        picker.update_query("Flash".into());
        assert_eq!(picker.visible_model_rows()[0].id, "example-flash");
        picker.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert_eq!(picker.selected_model_idx, 1);
        picker.set_provider_filter(Some("openai".into()));
        picker.show_view(ModelListView::Catalog);
        assert_eq!(picker.model_row_count(), 2);
        assert!(picker.provider_filter.is_none());
        assert!(!model_row_matches_query(
            &picker.model_rows[0],
            "鲸",
            ProviderKind::Openai
        ));
    }

    #[test]
    fn clearing_a_slash_query_with_backspace_stays_in_search() {
        let mut picker = test_picker();
        let mut other = model_row(ProviderKind::Openai, true);
        other.id = "deepseek-chat".into();
        picker.model_rows.push(other);
        picker.selected_model_idx = 1;
        let press = |picker: &mut ModelPickerView, code, modifiers| {
            picker.handle_key(KeyEvent::new(code, modifiers))
        };
        for capital in ['D', 'P', 'F', 'A', 'T', 'W'] {
            press(&mut picker, KeyCode::Char('/'), KeyModifiers::NONE);
            press(&mut picker, KeyCode::Char('g'), KeyModifiers::NONE);
            press(&mut picker, KeyCode::Backspace, KeyModifiers::NONE);
            assert!(picker.query.is_empty() && picker.searching());
            assert_eq!(picker.selected_model_idx, 1);
            assert!(matches!(
                press(&mut picker, KeyCode::Char(capital), KeyModifiers::SHIFT),
                ViewAction::None
            ));
            assert_eq!(picker.query, capital.to_string());
            press(&mut picker, KeyCode::Esc, KeyModifiers::NONE);
            assert!(!picker.searching());
            assert_eq!(picker.selected_model_idx, 1);
        }
        press(&mut picker, KeyCode::Char('g'), KeyModifiers::NONE);
        press(&mut picker, KeyCode::Backspace, KeyModifiers::NONE);
        assert!(!picker.searching());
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
        assert!(
            screen.contains("Press Esc to search every provider"),
            "{screen}"
        );
        picker.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(picker.provider_filter.is_none());
        assert_eq!(picker.query, "ember");
        assert_eq!(picker.model_row_count(), 1);
        picker.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(picker.query.is_empty());
        assert_eq!(picker.initial_model, "model");
    }

    #[test]
    fn clicking_all_models_matches_the_keyboard_at_compact_and_wide_sizes() {
        for (width, height) in [(40, 12), (80, 24), (140, 40)] {
            let mut mouse_picker = test_picker();
            let mut key_picker = test_picker();
            let area = Rect::new(0, 0, width, height);
            mouse_picker.render(area, &mut Buffer::empty(area));
            let hit = mouse_picker
                .hits
                .borrow()
                .tabs
                .iter()
                .find_map(|(rect, view)| (*view == ModelListView::Catalog).then_some(*rect))
                .expect("all models choice");
            assert!(area.contains((hit.x, hit.y).into()));
            assert!(hit.right() <= area.right());
            assert!(matches!(
                mouse_picker.handle_mouse(click(hit)),
                ViewAction::None
            ));
            key_picker.handle_key(KeyEvent::new(KeyCode::Char('A'), KeyModifiers::SHIFT));
            assert_eq!(mouse_picker.view, ModelListView::Catalog);
            assert_eq!(mouse_picker.view, key_picker.view);
            assert_eq!(
                mouse_picker.selected_model_idx,
                key_picker.selected_model_idx
            );
            let empty = Rect::new(0, 0, 0, 0);
            mouse_picker.render(empty, &mut Buffer::empty(empty));
            assert!(mouse_picker.hits.borrow().tabs.is_empty());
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
        assert!(title.contains("为reviewer选择模型"), "{title}");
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
            }) if message.contains("/connect")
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
                    .hits
                    .borrow()
                    .panes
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
    fn the_hint_line_stays_short_and_question_mark_lists_every_other_key() {
        let mut picker = test_picker();
        let text = render_text(&picker, 100, 30);
        let hints = text
            .lines()
            .rfind(|line| line.contains("Esc"))
            .expect("hint line");
        for shown in ["Enter use", "Tab thinking", "? more keys", "Esc back"] {
            assert!(hints.contains(shown), "missing {shown}: {hints}");
        }
        assert_eq!(picker.hits.borrow().actions.len(), 4, "{hints}");
        assert!(text.contains("Shift+D set startup default"), "{text}");
        for chord in ["Shift+A", "Shift+F", "Shift+P", "Ctrl+S"] {
            assert!(!text.contains(chord), "{chord} belongs under ?: {text}");
        }

        picker.handle_key(KeyEvent::new(KeyCode::Char('?'), KeyModifiers::NONE));
        assert!(picker.query.is_empty(), "? must not start a search");
        let text = render_text(&picker, 100, 30);
        for chord in [
            "Shift+P", "Shift+D", "Shift+F", "Shift+W", "Shift+T", "Ctrl+S", "Shift+A", "Ctrl+R",
        ] {
            assert!(text.contains(chord), "missing {chord}: {text}");
        }
        picker.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(render_text(&picker, 100, 30).contains("Enter use"));
    }

    #[test]
    fn every_key_listed_under_question_mark_does_what_the_key_does_in_the_list() {
        let act = |action: ViewAction, picker: &ModelPickerView| {
            format!(
                "{action:?} {:?} {:?} {:?} {:?}",
                picker.view, picker.sort, picker.focus, picker.provider_filter
            )
        };
        let fresh = |query: &str| {
            let mut picker = test_picker();
            picker.route_config = Config::default();
            picker.configured_providers = vec![
                picker
                    .route_config
                    .test_identity_for_kind(ProviderKind::Openai),
            ];
            picker.update_query(query.into());
            picker
        };
        for query in ["", "model"] {
            let count = fresh(query).key_rows().len();
            assert!(count >= 4, "{count}");
            for index in 0..count {
                let mut direct = fresh(query);
                let key = direct.key_rows()[index].key;
                let done = direct.handle_key(key);
                let direct = act(done, &direct);
                let mut listed = fresh(query);
                listed.handle_key(KeyEvent::new(KeyCode::Char('?'), KeyModifiers::NONE));
                for _ in 0..index {
                    listed.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
                }
                let done = listed.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
                assert_eq!(act(done, &listed), direct, "{key:?} with {query:?}");
                assert_eq!(listed.query, query);
            }
        }
    }

    #[test]
    fn arrows_change_the_thinking_level_and_typing_returns_to_the_list() {
        let mut picker = test_picker();
        picker.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        assert_eq!(picker.focus, Pane::Effort);
        let before = picker.selected_effort_idx;
        picker.handle_key(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE));
        assert_eq!(picker.selected_effort_idx, before + 1);
        picker.handle_key(KeyEvent::new(KeyCode::Left, KeyModifiers::NONE));
        assert_eq!(picker.selected_effort_idx, before);
        picker.handle_key(KeyEvent::new(KeyCode::Char('m'), KeyModifiers::NONE));
        assert_eq!((picker.focus, picker.query.as_str()), (Pane::Model, "m"));
        picker.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        picker.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        assert_eq!(picker.focus, Pane::Model);
    }

    #[test]
    fn a_model_that_cannot_be_used_says_why_and_what_to_press() {
        for (need, why) in [
            (
                RowNeed::Key,
                "OpenAI API needs a key. Press Enter to set it up.",
            ),
            (
                RowNeed::SignIn,
                "OpenAI API needs you to sign in. Press Enter to set it up.",
            ),
            (
                RowNeed::StalePin,
                "This pinned model is no longer available. Press Shift+P to unpin it.",
            ),
        ] {
            let mut picker = test_picker();
            picker.model_rows[0].selectable = false;
            picker.model_rows[0].need = Some(need);
            picker.model_rows[0].admitted_identity = Some(
                picker
                    .route_config
                    .test_identity_for_kind(ProviderKind::Openai),
            );
            let screen = render_text(&picker, 100, 30);
            assert!(screen.contains(why), "{screen}");
        }
    }

    #[test]
    fn a_search_never_shows_more_matches_than_there_are_models() {
        let mut picker = test_picker();
        for id in ["other", "model-2"] {
            let mut row = model_row(ProviderKind::Openai, true);
            row.id = id.into();
            picker.model_rows.push(row);
        }
        picker.update_query("model".into());
        assert_eq!(picker.model_row_count(), 2);
        assert!(render_text(&picker, 80, 24).contains("2 found"));
        picker.update_query("nothing-like-it".into());
        let screen = render_text(&picker, 80, 24);
        assert!(screen.contains("0 found"), "{screen}");
    }

    #[test]
    fn the_everyday_list_shows_at_least_ten_models_in_a_small_terminal() {
        let mut picker = test_picker();
        for index in 0..40 {
            let mut row = model_row(ProviderKind::Openai, true);
            row.id = format!("model-{index:02}");
            row.default_rank = Some((DefaultSection::Roster, index));
            picker.model_rows.push(row);
        }
        for (width, height, least) in [(60, 20, 6), (80, 24, 10), (120, 36, 18)] {
            render_text(&picker, width, height);
            let shown = picker
                .row_hitboxes
                .borrow()
                .iter()
                .filter(|(_, pane, _)| *pane == Pane::Model)
                .count();
            assert!(shown >= least, "{shown} models at {width}x{height}");
        }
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
            (
                projection.indices.as_ptr(),
                projection.rows.as_ptr(),
                std::rc::Rc::as_ptr(&projection.table),
            )
        };
        let initial_storage = projection_storage();
        let started = std::time::Instant::now();
        for _ in 0..30 {
            picker.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
            render_text(&picker, 150, 42);
            let projection = picker.projection.borrow();
            let projection = projection.as_ref().unwrap();
            assert_eq!(
                (
                    projection.indices.as_ptr(),
                    projection.rows.as_ptr(),
                    std::rc::Rc::as_ptr(&projection.table),
                ),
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
                let hits = picker.hits.borrow();
                let area = hits
                    .panes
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
        while !picker.has_thinking_levels() {
            picker.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        }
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
            .hits
            .borrow()
            .panes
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
        assert!(picker.hits.borrow().headers.is_empty());
        picker.set_sort(Some(ModelSort {
            column: ModelSortColumn::Context,
            descending: false,
        }));
        for column in [
            ModelSortColumn::Model,
            ModelSortColumn::Provider,
            ModelSortColumn::Maker,
            ModelSortColumn::Context,
        ] {
            for descending in [false, true] {
                render_text(&picker, 150, 42);
                let rect = picker
                    .hits
                    .borrow()
                    .headers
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
        assert_eq!(
            picker.projection.borrow().as_ref().unwrap().rows[index].context,
            format_context_window(777_000)
        );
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
            need: None,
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
                && message.contains("Run /connect other_code")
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
                let mut picker = ModelPickerView::new(&app, &config);
                let rows = picker.visible_model_rows();
                let ox_index = rows.iter().position(|row| row.id == "stealth/ox-alpha");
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
                assert!(text.contains("No longer listed"), "{text}");
                picker.selected_model_idx = ox_index.unwrap();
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
                new_session: false,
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

    fn plain(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn unlisted_picker(kind: ProviderKind) -> ModelPickerView {
        let mut picker = test_picker();
        picker.initial_provider = kind;
        picker.initial_provider_identity = kind.as_str().to_string();
        picker.initial_identity = Some(Config::default().test_identity_for_kind(kind));
        picker.initial_model = "vendor/model-9".to_string();
        picker.model_rows.clear();
        picker
    }

    #[test]
    fn an_unlisted_model_without_a_key_says_so_and_enter_opens_setup() {
        let mut typed = unlisted_picker(ProviderKind::Openrouter);
        typed.update_query("vendor/other-8".to_string());
        let mut current = unlisted_picker(ProviderKind::Openrouter);
        current.show_custom_model_row = true;
        for (mut picker, id) in [(typed, "vendor/other-8"), (current, "vendor/model-9")] {
            assert_eq!(picker.custom_model_row().unwrap().0, id);
            assert!(!picker.selected_model_is_selectable());
            let screen = render_text(&picker, 80, 24);
            assert!(screen.contains("OpenRouter needs a key."), "{screen}");
            assert!(screen.contains("Enter set up"), "{screen}");
            assert!(!screen.contains("you can still use it"), "{screen}");
            assert!(matches!(
                picker.handle_key(plain(KeyCode::Enter)),
                ViewAction::Emit(ViewEvent::ModelPickerNeedsAuth { identity, model, .. })
                    if identity.provider == ProviderKind::Openrouter && model == id
            ));
        }
    }

    #[test]
    fn a_cut_or_repeated_provider_is_named_in_full_under_the_list() {
        const LEGACY: &str = "DeepSeek (Anthropic API)";
        let rows = |first: &str, second: &str| {
            let mut picker = test_picker();
            let mut plain = model_row(ProviderKind::Deepseek, true);
            plain.id = first.to_string();
            let mut legacy = model_row(ProviderKind::DeepseekAnthropic, true);
            legacy.id = second.to_string();
            legacy.metadata.context_window = Some(1_000_000);
            picker.model_rows = vec![plain, legacy];
            picker
        };
        let long = "a-model-with-quite-a-long-identifier-from-2026";
        let mut cut = rows("other", long);
        cut.selected_model_idx = 1;
        let screen = render_text(&cut, 60, 20);
        assert!(screen.contains("API)  1M"), "{screen}");
        assert_eq!(screen.matches(LEGACY).count(), 1, "{screen}");
        assert!(screen.contains(&format!("{LEGACY}. ")), "{screen}");

        let mut twice = rows("same", "same");
        assert!(render_text(&twice, 80, 24).contains("  DeepSeek. "));
        twice.selected_model_idx = 1;
        let screen = render_text(&twice, 80, 24);
        assert!(screen.contains(&format!("{LEGACY}. ")), "{screen}");

        let mut plain = rows("one", "two");
        plain.selected_model_idx = 1;
        let screen = render_text(&plain, 80, 24);
        assert!(!screen.contains(&format!("{LEGACY}. ")), "{screen}");
    }

    fn sentence_text(screen: &str) -> String {
        screen
            .split(['│', '\n'])
            .flat_map(str::split_whitespace)
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn the_auto_row_says_who_receives_messages_in_full_at_80x24() {
        use codewhale_runtime::config::{AutoConfig, AutoRouterConfig};

        let _lock = crate::test_support::lock_test_env();
        let temp = tempfile::tempdir().unwrap();
        let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", temp.path());
        for (cross_provider, scope) in [
            (false, "It picks only from the provider in use."),
            (true, "It can pick any provider you can use."),
        ] {
            let mut config =
                Config::default().with_legacy_root(Some("existing-deepseek-key".to_string()), None);
            config.auto = Some(AutoConfig {
                cost_saving: None,
                cross_provider: Some(cross_provider),
                router: Some(AutoRouterConfig {
                    provider: Some("zai".to_string()),
                    model: Some("glm-5-turbo".to_string()),
                    ..Default::default()
                }),
            });
            config.providers.get_or_insert_default().zai.api_key = Some("fixture-key".to_string());
            let app = App::new(
                crate::tui::test_support::test_tui_options(temp.path()),
                &config,
            );
            let mut picker = ModelPickerView::new(&app, &config);
            let index = picker
                .visible_model_rows()
                .iter()
                .position(|row| row.id == "auto")
                .expect("auto row");
            picker.selected_model_idx = index;
            let provider = ProviderKind::Zai.provider().display_name();
            let receiver = format!("recent messages to glm-5-turbo on {provider}.");
            for (width, height) in [(80, 24), (60, 20)] {
                let screen = render_text(&picker, width, height);
                let shown = sentence_text(&screen);
                assert!(shown.contains(&receiver), "{screen}");
                assert!(shown.contains(scope), "{screen}");
            }
        }
    }

    #[test]
    fn a_borrowed_sign_in_is_chosen_in_the_provider_list_and_never_from_models() {
        use codewhale_engine::provider_readiness::ResolvedProviderReadiness::ExternalConsentPendingSelection as Pending;

        assert_eq!(
            RowNeed::of(&Pending, Some(ProviderKind::OpenaiCodex)),
            Some(RowNeed::SignIn)
        );
        let need = RowNeed::of(&Pending, Some(ProviderKind::Xai));
        assert_eq!(need, Some(RowNeed::OtherSignIn));
        let mut picker = test_picker();
        let mut row = model_row(ProviderKind::Xai, true);
        row.selectable = false;
        row.need = need;
        picker.model_rows = vec![row];
        let screen = render_text(&picker, 80, 24);
        assert!(screen.contains("Another app's sign-in"), "{screen}");
        assert!(screen.contains("Enter open /provider"), "{screen}");
        assert!(
            sentence_text(&screen)
                .contains("uses a sign-in from another app. Choose it in /provider first."),
            "{screen}"
        );
        assert!(!screen.contains("needs you to sign in"), "{screen}");
        assert!(matches!(
            picker.handle_key(plain(KeyCode::Enter)),
            ViewAction::Emit(ViewEvent::ModelPickerProviderRequested { identity })
                if identity.provider == ProviderKind::Xai
        ));
    }

    #[test]
    fn a_provider_hidden_by_a_kept_note_is_named_under_the_list() {
        let mut picker = test_picker();
        let mut row = model_row(ProviderKind::DeepseekAnthropic, true);
        row.id = "a-model-with-quite-a-long-identifier-from-2026".to_string();
        picker.startup_route = Some(("deepseek-anthropic".to_string(), row.id.clone()));
        picker.model_rows = vec![model_row(ProviderKind::Openai, true), row];
        assert_eq!(picker.resolved_model(), picker.model_rows[1].id);
        assert!(picker.is_startup_row(&picker.model_rows[1]));
        let screen = render_text(&picker, 60, 20);
        assert_eq!(
            screen.matches("DeepSeek (Anthropic API)").count(),
            1,
            "{screen}"
        );
        assert!(
            sentence_text(&screen).contains("DeepSeek (Anthropic API). "),
            "{screen}"
        );
    }

    #[test]
    fn a_refresh_that_locks_the_model_drops_its_unsaved_context_size() {
        let mut picker = test_picker();
        picker.open_context();
        picker.choose_context(CONTEXT_CHOICES.len() - 1);
        picker.custom_context_input = "272k".to_string();
        picker.model_rows[0].selectable = false;
        picker.settle_focus();
        assert_eq!(picker.focus, Pane::Model);
        assert_eq!(picker.selected_context_idx, 0);
        assert!(picker.custom_context_input.is_empty());
    }

    #[test]
    fn shift_a_leaves_the_tab_that_is_lit() {
        let mut picker = test_picker();
        picker.set_sort(Some(ModelSort {
            column: ModelSortColumn::Provider,
            descending: false,
        }));
        assert_eq!(picker.effective_view(), ModelListView::Catalog);
        assert!(
            picker
                .key_rows()
                .iter()
                .any(|row| row.words.contains("Your models"))
        );
        picker.handle_key(KeyEvent::new(KeyCode::Char('A'), KeyModifiers::SHIFT));
        assert_eq!(picker.effective_view(), ModelListView::Configured);
    }

    #[test]
    fn pin_and_fleet_labels_are_named_under_the_list_at_80_columns() {
        for (label, shown) in [
            (None, "Pinned."),
            (
                Some("fleet · explore, review, implement"),
                "Fleet · explore, review, implement.",
            ),
        ] {
            let mut picker = test_picker();
            picker.model_rows[0].id = "a-model-with-quite-a-long-identifier-2026".to_string();
            picker.pinned_models = vec![PinnedModel {
                provider: "openai".to_string(),
                model: picker.model_rows[0].id.clone(),
                label: label.map(str::to_string),
            }];
            let screen = render_text(&picker, 80, 24);
            assert!(screen.contains(shown), "{screen}");
        }
    }

    #[test]
    fn the_context_choice_stays_shut_without_a_usable_model() {
        let shift_w = KeyEvent::new(KeyCode::Char('W'), KeyModifiers::SHIFT);
        let mut empty = test_picker();
        empty.update_query("nothing matches this".to_string());
        assert_eq!(empty.model_row_count(), 0);
        empty.open_context();
        assert_eq!(empty.focus, Pane::Model);

        let mut locked = test_picker();
        locked.model_rows[0].selectable = false;
        assert!(!locked.can_edit_context());
        locked.handle_key(shift_w);
        assert_eq!(locked.focus, Pane::Model);
        assert!(locked.query.is_empty());

        let mut auto = test_picker();
        auto.model_rows[0].id = "auto".to_string();
        auto.handle_key(shift_w);
        assert_eq!((auto.focus, auto.query.as_str()), (Pane::Model, ""));

        let alt_w = KeyEvent::new(KeyCode::Char('w'), KeyModifiers::ALT);
        let mut searching = test_picker();
        searching.model_rows[0].selectable = false;
        searching.update_query("model".to_string());
        searching.handle_key(alt_w);
        assert_eq!(
            (searching.focus, searching.query.as_str()),
            (Pane::Model, "model")
        );

        let mut usable = test_picker();
        usable.handle_key(shift_w);
        assert_eq!(usable.focus, Pane::Context);
    }

    #[test]
    fn a_refresh_that_drops_the_highlighted_model_closes_its_context_choice() {
        let _lock = crate::test_support::lock_test_env();
        let temp = tempfile::tempdir().unwrap();
        let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", temp.path());
        let config: Config = toml::from_str(
            "provider = \"stepfun\"\n[providers.stepfun]\napi_key = \"test\"\nmodel = \"step-5\"\n[providers.openrouter]\napi_key = \"test\"\n",
        )
        .unwrap();
        let mut app = App::new(
            crate::tui::test_support::test_tui_options(temp.path()),
            &config,
        );
        app.model = "step-5".to_string();
        app.pinned_models = vec![PinnedModel {
            provider: "openrouter".to_string(),
            model: "z-ai/glm-5.3-flash".to_string(),
            label: None,
        }];
        let mut picker = ModelPickerView::new(&app, &config);
        let index = picker
            .visible_model_rows()
            .iter()
            .position(|row| row.id == "z-ai/glm-5.3-flash")
            .expect("pinned row");
        picker.selected_model_idx = index;
        picker.open_context();
        assert_eq!(picker.focus, Pane::Context);
        picker.choose_context(1);
        picker.re_resolve_from_app(&app, &config);
        assert_eq!(
            (picker.focus, picker.selected_context_idx),
            (Pane::Context, 1)
        );

        app.pinned_models.clear();
        picker.re_resolve_from_app(&app, &config);
        assert_eq!(picker.resolved_model(), "step-5");
        assert_eq!(picker.focus, Pane::Model);
        let mut expected = ModelPickerView::new(&app, &config);
        expected.select_effort_for_current_model();
        assert_eq!(picker.selected_effort_idx, expected.selected_effort_idx);
        assert!(matches!(
            picker.handle_key(plain(KeyCode::Enter)),
            ViewAction::EmitAndClose(ViewEvent::ModelPickerApplied {
                context_window_override: None,
                ..
            })
        ));
    }

    #[test]
    fn choosing_a_tab_clears_a_provider_sort() {
        let mut picker = test_picker();
        picker.set_sort(Some(ModelSort {
            column: ModelSortColumn::Provider,
            descending: false,
        }));
        assert_eq!(picker.effective_view(), ModelListView::Catalog);
        picker.show_view(ModelListView::Configured);
        assert_eq!(picker.effective_view(), ModelListView::Configured);
        assert!(picker.sort.is_none());

        let by_context = Some(ModelSort {
            column: ModelSortColumn::Context,
            descending: true,
        });
        picker.set_sort(by_context);
        picker.show_view(ModelListView::Catalog);
        assert!(picker.sort.is_some());
    }

    #[test]
    fn a_full_width_question_mark_opens_and_closes_the_key_list() {
        let mut picker = test_picker();
        picker.handle_key(plain(KeyCode::Char('？')));
        assert!(picker.keys_selected.is_some());
        picker.handle_key(plain(KeyCode::Char('？')));
        assert!(picker.keys_selected.is_none());
        assert!(picker.query.is_empty());
    }

    #[test]
    fn context_window_opens_from_its_key_warns_and_applies_the_chosen_size() {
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
        assert_eq!(picker.focus, Pane::Model);
        picker.handle_key(KeyEvent::new(KeyCode::Char('W'), KeyModifiers::SHIFT));
        assert_eq!(picker.focus, Pane::Context);
        assert!(picker.query.is_empty());

        let rendered = render_text(&picker, 150, 42);
        assert!(rendered.contains("Context window"), "{rendered}");
        assert!(
            rendered.contains("Saved for this model only."),
            "{rendered}"
        );
        picker.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        picker.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert_eq!(
            (picker.focus, picker.selected_context_idx),
            (Pane::Model, 0),
            "Esc leaves the window unchanged"
        );
        picker.handle_key(KeyEvent::new(KeyCode::Char('W'), KeyModifiers::SHIFT));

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
                .updated
                .as_deref()
                .is_some_and(|updated| updated == "Updated May 14, 2025")
        );

        let twin_pos = proj
            .indices
            .iter()
            .position(|&idx| picker.model_rows[idx].id == "twin-model-2025-10-17")
            .unwrap();
        assert_eq!(proj.rows[twin_pos].primary, "twin-model-2025-10-17");
        assert_eq!(proj.rows[twin_pos].updated, None);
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
        let mut picker = test_picker();
        picker.model_rows = rows.clone();
        let about = picker.highlighted_words(true).unwrap();
        assert!(about.contains("Codex runs on its own account."), "{about}");
        assert!(about.contains("2 models."), "{about}");
        assert!(
            about.contains("Thinking: low, medium, high, max."),
            "{about}"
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

    fn row_with_maker(provider: ProviderKind, id: &str, maker: (&str, &str)) -> ModelPickerRow {
        let mut row = model_row(provider, true);
        row.id = id.to_string();
        row.metadata.maker = Some(ModelMaker {
            id: maker.0.to_string(),
            label: maker.1.to_string(),
        });
        row
    }

    fn owner_picker() -> ModelPickerView {
        let mut picker = test_picker();
        picker.view = ModelListView::Catalog;
        picker.model_rows = vec![
            row_with_maker(ProviderKind::Openai, "gpt-5", ("openai", "OpenAI")),
            row_with_maker(ProviderKind::Deepseek, "gpt-5-relay", ("openai", "OpenAI")),
            row_with_maker(ProviderKind::Anthropic, "claude-5", ("anthropic", "Anthropic")),
        ];
        picker.selected_model_idx = 1;
        picker
    }

    #[test]
    fn a_model_row_opens_its_provider_and_maker_pages_and_escape_returns() {
        let mut picker = owner_picker();
        render_text(&picker, 140, 30);
        let expected_maker = picker
            .selected_row_link_target(RowLink::Maker)
            .expect("maker link");
        let expected_count = picker
            .model_rows
            .iter()
            .filter(|row| row.metadata.maker.as_ref().is_some_and(|m| m.id == expected_maker))
            .count();
        let expected_provider = picker
            .selected_row_link_target(RowLink::Provider)
            .expect("provider link");
        picker.handle_key(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE));
        assert_eq!(picker.row_link, Some(RowLink::Maker));
        picker.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(picker.maker_filter.as_deref(), Some(expected_maker.as_str()));
        assert_eq!(picker.model_row_count(), expected_count);
        let screen = render_text(&picker, 140, 30);
        assert!(screen.contains("OpenAI") || screen.contains("Anthropic"), "{screen}");
        picker.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(picker.maker_filter.is_none());
        assert_eq!(picker.selected_model_idx, 1);

        render_text(&picker, 140, 30);
        picker.handle_key(KeyEvent::new(KeyCode::Left, KeyModifiers::NONE));
        assert_eq!(picker.row_link, Some(RowLink::Provider));
        picker.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(picker.provider_filter.as_deref(), Some(expected_provider.as_str()));
        assert_eq!(picker.model_row_count(), 1);
        picker.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(picker.provider_filter.is_none());
        assert_eq!(picker.selected_model_idx, 1);
    }

    #[test]
    fn clicking_the_owner_names_opens_each_page() {
        let mut picker = owner_picker();
        render_text(&picker, 150, 30);
        let maker_rect = picker
            .hits
            .borrow()
            .cells
            .iter()
            .find(|(_, (row, cell))| *row == 0 && *cell == 1)
            .map(|(rect, _)| *rect)
            .expect("maker cell hitbox");
        picker.handle_mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: maker_rect.x,
            row: maker_rect.y,
            modifiers: KeyModifiers::NONE,
        });
        let first_maker = picker.visible_model_rows()[0]
            .metadata
            .maker
            .as_ref()
            .map(|maker| maker.id.clone());
        assert_eq!(picker.maker_filter, first_maker);
        picker.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        render_text(&picker, 150, 30);
        let provider_rect = picker
            .hits
            .borrow()
            .cells
            .iter()
            .find(|(_, (row, cell))| *row == 0 && *cell == 0)
            .map(|(rect, _)| *rect)
            .expect("provider cell hitbox");
        let expected_provider = row_provider_filter_key(&picker.visible_model_rows()[0]);
        picker.handle_mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: provider_rect.x,
            row: provider_rect.y,
            modifiers: KeyModifiers::NONE,
        });
        assert_eq!(picker.provider_filter, expected_provider);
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
