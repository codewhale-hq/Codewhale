//! Unified inventory for Codewhale extensions.
//!
//! This is deliberately a projection over the existing owners of Hooks,
//! Plugins, Marketplace catalogs, Skills, and MCP. It has no registry, trust
//! database, installer, or network fetch of its own. Future actions emitted by
//! this view must delegate to the existing command/mutation controllers.
//! The skills mutation manager remains at `/skills manage`; MCP setup is a
//! read-only suggestions handoff, not an inline installer or credential editor.

use codewhale_engine::mcp::McpServerConfigExt;
use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::BTreeSet;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::{
    buffer::Buffer,
    layout::{Constraint, Direction, Layout, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Paragraph, Widget, Wrap},
};
use unicode_width::UnicodeWidthStr;

use super::{
    CommandPaletteAction, ModalKind, ModalView, ViewAction, ViewEvent, render_modal_footer,
    truncate_view_text,
};
use crate::tui::app::App;
use crate::tui::views::rounded::{
    render_hairline, render_rounded_surface_themed, resolved_surface_bg,
};
use codewhale_localization::{Locale, MessageId, tr};
use codewhale_palette as palette;
use codewhale_tui_kit::menu_style;

mod computer_use;
mod marketplace;
mod plugins;

use marketplace::{marketplace_model, reviewed_product_catalog};
use plugins::plugins_model;
pub(crate) use plugins::{plugin_row_state, plugin_unavailable_reason};

fn localize(locale: Locale, id: MessageId, replacements: &[(&str, &str)]) -> String {
    let mut value = tr(locale, id).into_owned();
    for (name, replacement) in replacements {
        value = value.replace(&format!("{{{name}}}"), replacement);
    }
    value
}

/// All extension surfaces in display order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExtensionsTab {
    Plugins,
    Marketplace,
    Skills,
    Mcp,
    Hooks,
    Command,
}

impl ExtensionsTab {
    pub const ALL: [Self; 6] = [
        Self::Plugins,
        Self::Marketplace,
        Self::Skills,
        Self::Mcp,
        Self::Hooks,
        Self::Command,
    ];

    #[must_use]
    fn label(self, locale: Locale) -> String {
        match self {
            Self::Hooks => tr(locale, MessageId::ExtensionsTabHooks),
            Self::Plugins => tr(locale, MessageId::ExtensionsTabInstalled),
            Self::Marketplace => tr(locale, MessageId::ExtensionsTabMarketplace),
            Self::Skills => tr(locale, MessageId::HelpSkills),
            Self::Mcp => tr(locale, MessageId::ExtensionsTabConnectors),
            Self::Command => tr(locale, MessageId::CommandPaletteTitle),
        }
        .into_owned()
    }

    const fn index(self) -> usize {
        match self {
            Self::Plugins => 0,
            Self::Marketplace => 1,
            Self::Skills => 2,
            Self::Mcp => 3,
            Self::Hooks => 4,
            Self::Command => 5,
        }
    }

    const fn next(self) -> Self {
        Self::ALL[(self.index() + 1) % Self::ALL.len()]
    }

    const fn previous(self) -> Self {
        Self::ALL[(self.index() + Self::ALL.len() - 1) % Self::ALL.len()]
    }
}

/// Marketplace-facing recommendation model.
///
/// `source_reference` is display provenance only. It is intentionally not an
/// install command or executable plan; explicit installation still enters the
/// reviewed plugin installer and trust flow.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginProduct {
    pub id: String,
    pub name: String,
    pub description: String,
    pub publisher: String,
    pub source_reference: String,
    pub connector: bool,
}

impl PluginProduct {
    fn into_row(self, locale: Locale) -> ExtensionItem {
        ExtensionItem {
            id: self.id,
            label: self.name,
            tone: ExtensionTone::Idle,
            description: self.description,
            state: if self.connector {
                tr(locale, MessageId::ExtensionsKindConnector).into_owned()
            } else {
                String::new()
            },
            detail: format!(
                "{} · {}",
                localize(
                    locale,
                    MessageId::ExtensionsByAuthor,
                    &[("author", &self.publisher)],
                ),
                self.source_reference
            ),
            action: None,
            toggle: None,
            update: None,
            remove: None,
        }
    }
}

/// What a row's state *means*, independent of the words it uses to say it.
///
/// Every row on this screen used to paint in one colour, so twenty servers,
/// four of them broken, read as one undifferentiated wall — "incredibly
/// boring, plain, and hard on the eyes because of the sameness". The tone is
/// typed rather than sniffed out of the localized state string, because a
/// screen that only colours correctly in English is not coloured.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExtensionTone {
    /// Working: connected, enabled, active.
    Ready,
    /// Wants a person: auth required, disconnected, not yet reviewed.
    Attention,
    /// Broken: an error or a rejected entry.
    Failure,
    /// Deliberately off, or simply not configured.
    #[default]
    Idle,
}

impl ExtensionTone {
    fn ink(self) -> codewhale_palette::ChromeInk {
        use codewhale_palette::ChromeInk;
        match self {
            Self::Ready => ChromeInk::Outcome,
            Self::Attention => ChromeInk::Attention,
            Self::Failure => ChromeInk::Failure,
            Self::Idle => ChromeInk::Metadata,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionItem {
    pub id: String,
    pub label: String,
    pub description: String,
    pub state: String,
    /// Semantic reading of `state`, resolved through the theme's ink grammar.
    pub tone: ExtensionTone,
    pub detail: String,
    pub action: Option<ExtensionAction>,
    /// Reversible on/off toggle for the row (`e`): enable or disable a
    /// plugin or MCP server without leaving the panel.
    pub toggle: Option<ExtensionAction>,
    pub update: Option<ExtensionAction>,
    /// Destructive removal for the row (`d` / Delete, or the row's
    /// right-click menu; confirmed in two steps either way). Only MCP servers
    /// offer it today; plugins keep their reviewed uninstall flow.
    pub remove: Option<ExtensionAction>,
}

impl ExtensionItem {
    fn secondary_toggle(&self) -> Option<&ExtensionAction> {
        self.toggle
            .as_ref()
            .filter(|toggle| Some(*toggle) != self.action.as_ref())
    }
}

/// Where a row's command lands when the user activates it.
///
/// Every row used to close the panel and drop a slash command into the
/// transcript — inspecting a plugin closed the list and pasted its detail
/// into chat, and a mutation left every other row reading open-time state.
/// Only the row knows which its command is, so the disposition lives on the
/// action: mutations and inspects act in place, and flows that own a
/// different surface (an editor, OAuth login, a composer-bound trust token)
/// still yield the panel to them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowActionDisposition {
    /// Run the command with the panel open; the host refreshes the snapshot
    /// afterwards so every row re-reads live state.
    InPlace,
    /// In place, and the command's text output renders in a pager stacked on
    /// the panel — the inspect path that keeps detail out of the transcript.
    InPlacePager,
    /// The command owns a different surface; the panel yields to it.
    LeavePanel,
}

/// A row affordance. Executable actions route back through the existing slash
/// command controller; status-only actions explain why Enter will not mutate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExtensionAction {
    Command {
        label: String,
        command: String,
        disposition: RowActionDisposition,
    },
    SwitchTab {
        label: String,
        tab: ExtensionsTab,
    },
    Status {
        label: String,
    },
}

impl ExtensionAction {
    fn label(&self) -> &str {
        match self {
            Self::Command { label, .. }
            | Self::SwitchTab { label, .. }
            | Self::Status { label } => label,
        }
    }

    fn command(&self) -> Option<&str> {
        match self {
            Self::Command { command, .. } => Some(command),
            Self::SwitchTab { .. } | Self::Status { .. } => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionGroup {
    pub id: String,
    pub label: String,
    pub items: Vec<ExtensionItem>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExtensionsTabModel {
    pub groups: Vec<ExtensionGroup>,
    pub problem: Option<String>,
}

/// Read model captured when the modal opens. No source is contacted over the
/// network and no extension process is started while building it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExtensionsSnapshot {
    tabs: [ExtensionsTabModel; 6],
    /// MCP manager generation and initializing flag at capture time. The
    /// open panel reports these on its bounded poll so the host rebuilds the
    /// model only when live state actually moved.
    pub mcp_generation: u64,
    pub mcp_initializing: bool,
}

impl ExtensionsSnapshot {
    #[must_use]
    pub fn from_app(app: &App) -> Self {
        let mut snapshot = Self {
            mcp_generation: app.mcp_snapshot_generation,
            mcp_initializing: app.mcp_boot_initializing(),
            ..Self::default()
        };
        snapshot.tabs[ExtensionsTab::Hooks.index()] = hooks_model(app, app.ui_locale);
        snapshot.tabs[ExtensionsTab::Plugins.index()] = plugins_model(app, app.ui_locale);
        snapshot.tabs[ExtensionsTab::Marketplace.index()] = marketplace_model(app, app.ui_locale);
        snapshot.tabs[ExtensionsTab::Skills.index()] = skills_model(app, app.ui_locale);
        snapshot.tabs[ExtensionsTab::Mcp.index()] = mcp_model(app, app.ui_locale);
        snapshot.tabs[ExtensionsTab::Command.index()] = commands_model(app, app.ui_locale);
        snapshot
            .with_recommendations(reviewed_product_catalog(app.ui_locale), app.ui_locale)
            .with_recommended_actions(app)
            .with_installed_recommendations(app)
    }

    #[must_use]
    pub fn with_recommendations(mut self, products: Vec<PluginProduct>, locale: Locale) -> Self {
        if !products.is_empty() {
            self.tabs[ExtensionsTab::Marketplace.index()].groups.insert(
                0,
                ExtensionGroup {
                    id: "recommended".into(),
                    label: tr(locale, MessageId::ExtensionsGroupRecommended).into_owned(),
                    items: products
                        .into_iter()
                        .map(|product| product.into_row(locale))
                        .collect(),
                },
            );
        }
        self
    }

    fn with_recommended_actions(mut self, app: &App) -> Self {
        let configured = codewhale_engine::mcp::load_config_with_workspace_and_plugins(
            &app.mcp_config_path,
            &app.workspace,
            app.plugin_registry.as_ref(),
        )
        .ok();
        let computer_use = self
            .tab(ExtensionsTab::Plugins)
            .groups
            .iter()
            .flat_map(|group| &group.items)
            .find(|item| item.id == computer_use::PRODUCT_ID)
            .cloned();
        let Some(group) = self.tabs[ExtensionsTab::Marketplace.index()]
            .groups
            .iter_mut()
            .find(|group| group.id == "recommended")
        else {
            return self;
        };

        for item in &mut group.items {
            if item.id == computer_use::PRODUCT_ID
                && let Some(switch) = &computer_use
            {
                item.clone_from(switch);
                continue;
            }
            let Some(configured) = &configured else {
                item.action = Some(ExtensionAction::Status {
                    label: tr(app.ui_locale, MessageId::PickerActionUnavailable).into_owned(),
                });
                continue;
            };
            let recommendation = match item.id.as_str() {
                "playwright-browser" => Some(("playwright", "playwright")),
                "chrome-devtools" => Some(("chrome-devtools", "chrome-devtools")),
                _ => None,
            };
            if let Some((server_name, recommendation_id)) = recommendation {
                match configured.servers.get(server_name) {
                    None => {
                        item.state =
                            connector_state(app.ui_locale, MessageId::ExtensionsStateNotInstalled);
                        item.action = Some(ExtensionAction::Command {
                            label: tr(app.ui_locale, MessageId::ExtensionsActionAdd).into_owned(),
                            command: format!("/mcp recommendations {recommendation_id}"),
                            disposition: RowActionDisposition::InPlace,
                        });
                    }
                    Some(server) if !server.is_enabled() => {
                        item.state =
                            connector_state(app.ui_locale, MessageId::HotbarSetupStatusDisabled);
                        item.action = Some(ExtensionAction::Command {
                            label: tr(app.ui_locale, MessageId::ExtensionsActionEnable)
                                .into_owned(),
                            command: format!("/mcp enable {server_name}"),
                            disposition: RowActionDisposition::InPlace,
                        });
                    }
                    Some(_) => {
                        item.state =
                            connector_state(app.ui_locale, MessageId::PickerActionConfigured);
                        item.action = Some(ExtensionAction::Status {
                            label: tr(app.ui_locale, MessageId::PickerActionConfigured)
                                .into_owned(),
                        });
                    }
                }
            } else {
                item.action = Some(ExtensionAction::Status {
                    label: tr(app.ui_locale, MessageId::PickerActionUnavailable).into_owned(),
                });
            }
        }
        self
    }

    fn tab(&self, tab: ExtensionsTab) -> &ExtensionsTabModel {
        &self.tabs[tab.index()]
    }
}

fn connector_state(locale: Locale, state: MessageId) -> String {
    format!(
        "{} · {}",
        tr(locale, MessageId::ExtensionsKindConnector),
        tr(locale, state)
    )
}

fn hooks_model(app: &App, locale: Locale) -> ExtensionsTabModel {
    let config = app.hooks.config();
    let configured = config
        .hooks
        .iter()
        .enumerate()
        .map(|(index, hook)| ExtensionItem {
            id: format!("hook-{index}"),
            tone: if config.enabled {
                ExtensionTone::Ready
            } else {
                ExtensionTone::Idle
            },
            label: hook.name.clone().unwrap_or_else(|| {
                localize(
                    locale,
                    MessageId::ExtensionsHookFallback,
                    &[("event", hook.event.as_str())],
                )
            }),
            description: hook.event.as_str().to_string(),
            state: if config.enabled {
                tr(locale, MessageId::ExtensionsStateEnabled)
            } else {
                tr(locale, MessageId::HotbarSetupStatusDisabled)
            }
            .into_owned(),
            detail: localize(
                locale,
                MessageId::ExtensionsHookDetail,
                &[
                    ("timeout", &hook.timeout_secs.to_string()),
                    ("background", &localized_bool(locale, hook.background)),
                    (
                        "continue_on_error",
                        &localized_bool(locale, hook.continue_on_error),
                    ),
                ],
            ),
            action: Some(ExtensionAction::Command {
                label: tr(locale, MessageId::ExtensionsActionEdit).into_owned(),
                command: "/hooks edit".into(),
                disposition: RowActionDisposition::LeavePanel,
            }),
            toggle: None,
            update: None,
            remove: None,
        })
        .collect::<Vec<_>>();
    let problems = config
        .problems
        .iter()
        .enumerate()
        .map(|(index, problem)| ExtensionItem {
            id: format!("hook-problem-{index}"),
            tone: if problem.rejected {
                ExtensionTone::Failure
            } else {
                ExtensionTone::Attention
            },
            label: problem.name.clone().unwrap_or_else(|| {
                tr(locale, MessageId::ExtensionsHooksConfiguration).into_owned()
            }),
            description: problem.detail.clone(),
            state: if problem.rejected {
                tr(locale, MessageId::ExtensionsStateRejected)
            } else {
                tr(locale, MessageId::ExtensionsStateWarning)
            }
            .into_owned(),
            detail: codewhale_engine::hooks::config::problem_summary(problem),
            action: Some(ExtensionAction::Command {
                label: tr(locale, MessageId::ExtensionsActionEdit).into_owned(),
                command: "/hooks edit".into(),
                disposition: RowActionDisposition::LeavePanel,
            }),
            toggle: None,
            update: None,
            remove: None,
        })
        .collect::<Vec<_>>();
    let mut groups = Vec::new();
    if !configured.is_empty() {
        groups.push(ExtensionGroup {
            id: "configured".into(),
            label: tr(locale, MessageId::ExtensionsGroupConfigured).into_owned(),
            items: configured,
        });
    }
    if !problems.is_empty() {
        groups.push(ExtensionGroup {
            id: "problems".into(),
            label: tr(locale, MessageId::ExtensionsGroupProblems).into_owned(),
            items: problems,
        });
    }
    // A screen with nothing on it and nothing to press is where "need to be
    // able to add hooks!" comes from. The row that teaches the file is the
    // row that opens it.
    if groups.is_empty() {
        groups.push(ExtensionGroup {
            id: "start".into(),
            label: tr(locale, MessageId::ExtensionsGroupConfigured).into_owned(),
            items: vec![ExtensionItem {
                id: "hooks-add".into(),
                tone: ExtensionTone::Idle,
                label: tr(locale, MessageId::ExtensionsHooksAddLabel).into_owned(),
                description: tr(locale, MessageId::ExtensionsHooksAddDescription).into_owned(),
                state: tr(locale, MessageId::ExtensionsStateAvailable).into_owned(),
                detail: ".codewhale/hooks.toml".into(),
                action: Some(ExtensionAction::Command {
                    label: tr(locale, MessageId::ExtensionsActionEdit).into_owned(),
                    command: "/hooks edit".into(),
                    disposition: RowActionDisposition::LeavePanel,
                }),
                toggle: None,
                update: None,
                remove: None,
            }],
        });
    }
    ExtensionsTabModel {
        groups,
        problem: None,
    }
}

fn localized_bool(locale: Locale, value: bool) -> String {
    tr(
        locale,
        if value {
            MessageId::ExtensionsValueYes
        } else {
            MessageId::ExtensionsValueNo
        },
    )
    .into_owned()
}

fn localized_skill_root(locale: Locale, kind: codewhale_skills::roots::SkillRootKind) -> String {
    use codewhale_skills::roots::SkillRootKind;

    match kind {
        SkillRootKind::CodeWhaleProject => {
            tr(locale, MessageId::ExtensionsSkillRootProject).into_owned()
        }
        SkillRootKind::CodeWhaleGlobal => {
            tr(locale, MessageId::ExtensionsSkillRootGlobal).into_owned()
        }
        SkillRootKind::CompatibleProject(harness) => localize(
            locale,
            MessageId::ExtensionsSkillRootCompatibleProject,
            &[("harness", harness.label())],
        ),
        SkillRootKind::CompatibleGlobal(harness) => localize(
            locale,
            MessageId::ExtensionsSkillRootCompatibleGlobal,
            &[("harness", harness.label())],
        ),
        SkillRootKind::Configured => {
            tr(locale, MessageId::ExtensionsSkillRootConfigured).into_owned()
        }
        SkillRootKind::BuiltIn => tr(locale, MessageId::ExtensionsGroupBuiltIn).into_owned(),
        SkillRootKind::ReviewedPluginSnapshot => {
            tr(locale, MessageId::ExtensionsSkillRootReviewedPlugin).into_owned()
        }
        SkillRootKind::RegistryCache => {
            tr(locale, MessageId::ExtensionsSkillRootRegistryCache).into_owned()
        }
    }
}

fn skills_model(app: &App, locale: Locale) -> ExtensionsTabModel {
    use codewhale_skills::audit::{ParserState, SkillAuditMode, scan_with_configured};

    let home = codewhale_paths::user_home();
    let audit = scan_with_configured(
        &app.workspace,
        home.as_deref(),
        Some(&app.skills_dir),
        SkillAuditMode::OwnedOnly,
        None,
    );
    let mut groups = Vec::<ExtensionGroup>::new();
    for skill in audit.skills {
        let group_id = format!("{:?}", skill.root.kind);
        let position = groups.iter().position(|group| group.id == group_id);
        let item = ExtensionItem {
            id: format!("{}:{}", group_id, skill.id.canonical_name),
            tone: ExtensionTone::Ready,
            label: skill.name,
            description: skill.description.unwrap_or_default(),
            state: match skill.parser {
                ParserState::Valid => tr(locale, MessageId::HotbarSetupStatusReady),
                ParserState::Warning(_) => tr(locale, MessageId::ExtensionsStateWarning),
                ParserState::Broken(_) | ParserState::Oversized => {
                    tr(locale, MessageId::ExtensionsStateInvalid)
                }
            }
            .into_owned(),
            detail: skill.safe_display_path,
            // Enter opens the skills manager, which is where install, update,
            // remove and trust already live (`views/skills_manager.rs`, 1,000
            // lines, driving `codewhale_skills::mutation::SkillMutationRequest`). This
            // tab used to dead-end on `action: None` — founder live-test:
            // "skills - no way to delete them or edit or anything either" —
            // even though the manager it needed was one command away. Routing
            // rather than reimplementing: the mutation authority stays in one
            // place.
            action: Some(ExtensionAction::Command {
                label: tr(locale, MessageId::ExtensionsActionManage).into_owned(),
                command: "/skills manage".into(),
                disposition: RowActionDisposition::LeavePanel,
            }),
            toggle: None,
            update: None,
            remove: None,
        };
        if let Some(position) = position {
            groups[position].items.push(item);
        } else {
            groups.push(ExtensionGroup {
                id: group_id.clone(),
                label: localized_skill_root(locale, skill.root.kind),
                items: vec![item],
            });
        }
    }
    ExtensionsTabModel {
        groups,
        problem: None,
    }
}

/// Whether a listed MCP row belongs to the user's own config, and may
/// therefore be removed or toggled from the Extensions panel.
///
/// `owned` is the set of servers in the user's config without plugin
/// contributions; `None` means that config could not be read, in which case
/// ownership is unknown and the gestures are kept rather than silently
/// withdrawn. Plugin-contributed servers are never in that set: their names are
/// synthesized and `/mcp remove` resolves against the config file, so offering
/// the gesture produced a guaranteed "server not found".
fn mcp_row_is_mutable(owned: Option<&BTreeSet<String>>, name: &str) -> bool {
    owned.is_none_or(|owned| owned.contains(name))
}

fn mcp_model(app: &App, locale: Locale) -> ExtensionsTabModel {
    let configured = codewhale_engine::mcp::load_config_with_workspace_and_plugins(
        &app.mcp_config_path,
        &app.workspace,
        app.plugin_registry.as_ref(),
    )
    .ok();
    // The rows above are the union of the user's config and every plugin's
    // contribution. Only the user's own servers can be removed or toggled: a
    // plugin server's name is synthesized (`plugin-{len}-{plugin}-{server}`)
    // and never appears in the config file `/mcp remove` resolves against, so
    // offering the gesture there was a guaranteed 404. Derive the set by
    // loading the same config without plugin contributions and taking the
    // difference, rather than parsing the shape of the synthesized name.
    let user_owned: Option<BTreeSet<String>> =
        codewhale_engine::mcp::load_config_with_workspace(&app.mcp_config_path, &app.workspace)
            .ok()
            .map(|config| config.servers.keys().cloned().collect());
    // Where each row lives. A person asked to "say if they should be global
    // or in a certain project"; the panel could not answer because nothing
    // on the row carried its origin. Resolved once here, not per row.
    let project_owned =
        codewhale_engine::mcp::project_server_names(&app.mcp_config_path, &app.workspace);
    let snapshot = app.mcp_snapshot.as_ref();
    // Configured names are the count authority used by the surrounding shell.
    // Snapshot data enriches those exact rows; it must never independently
    // filter the list down to only the last discovered subset.
    let names = configured.as_ref().map_or_else(
        || {
            snapshot
                .into_iter()
                .flat_map(|snapshot| snapshot.servers.iter().map(|server| server.name.clone()))
                .collect::<BTreeSet<_>>()
        },
        |config| config.servers.keys().cloned().collect::<BTreeSet<_>>(),
    );
    let total = names.len();
    let mut items: Vec<_> = names
        .into_iter()
        .map(|name| {
            let observed = snapshot
                .and_then(|snapshot| snapshot.servers.iter().find(|server| server.name == name));
            let config = configured
                .as_ref()
                .and_then(|configured| configured.servers.get(&name));
            // The config file just read is the authority for on/off. The
            // snapshot is the live pool as of its last event, and a server
            // switched off (or on) since then used to keep its stale live row
            // — a disabled server offered "reconnect" instead of "enable".
            // When the two disagree, the observation belongs to a config the
            // user already changed, so it is not shown as this row's state.
            let config_enabled = config.map(codewhale_mcp::config::McpServerConfig::is_enabled);
            let stale = observed
                .zip(config_enabled)
                .is_some_and(|(server, enabled)| server.enabled != enabled);
            let observed = observed.filter(|_| !stale);
            let enabled = config_enabled
                .or_else(|| observed.map(|server| server.enabled))
                .unwrap_or(true);
            // A `/mcp retry` the person already asked for: connecting now, or
            // queued behind the running turn.
            let retry = enabled
                .then(|| {
                    app.mcp_retries
                        .iter()
                        .find(|pending| pending.server == name)
                })
                .flatten();
            // `connecting` is the engine's real in-flight set (#6033): under
            // lazy boot a configured-but-unstarted server reads "not connected",
            // never "connecting".
            let initializing = retry.is_some()
                || (enabled
                    && app
                        .mcp_connecting
                        .iter()
                        .any(|connecting| connecting == &name)
                    && observed.is_none_or(|server| !server.connected && server.error.is_none()));
            let state = if !enabled {
                tr(locale, MessageId::HotbarSetupStatusDisabled)
            } else if retry.is_some_and(|pending| pending.queued) {
                tr(locale, MessageId::AutomationRunStatusQueued)
            } else if initializing {
                Cow::Borrowed("connecting")
            } else if observed.is_some_and(|server| server.connected) {
                tr(locale, MessageId::ExtensionsStateConnected)
            } else if observed.is_some_and(|server| server.auth_required) {
                Cow::Owned(crate::tui::session_boot::mcp_auth_required_state_label(
                    locale,
                ))
            } else if observed.is_some_and(|server| server.error.is_some()) {
                tr(locale, MessageId::ExtensionsStateError)
            } else if stale {
                // Switched on in the file, still off in the live pool.
                tr(locale, MessageId::McpStateDisconnected)
            } else if observed.is_none() {
                tr(locale, MessageId::ExtensionsStateNotInspected)
            } else if observed.is_some_and(|server| !server.started()) {
                // Nothing in this session has needed it yet. "Not started"
                // read as a failure to someone whose `codewhale mcp tools`
                // had just listed its tools from the shell, which is a
                // separate process with its own connection.
                tr(locale, MessageId::McpStateDisconnected)
            } else {
                tr(locale, MessageId::ExtensionsStateDisconnected)
            }
            .into_owned();
            let not_started = enabled
                && !initializing
                && (stale || observed.is_none_or(|server| !server.started()));
            // The live pool knows this server and has simply not needed it:
            // it has no tool counts to show, only what happens next.
            let waiting_for_first_use = enabled
                && !initializing
                && !stale
                && observed.is_some_and(|server| !server.started());
            let oauth_capable = config.is_some_and(codewhale_engine::mcp::mcp_server_oauth_capable);
            let recovery = match observed {
                Some(server) => server.recovery_kind(oauth_capable),
                None => codewhale_engine::mcp::mcp_recovery_kind(
                    enabled,
                    false,
                    false,
                    None,
                    oauth_capable,
                ),
            };
            let action = match (initializing, recovery) {
                // Still connecting: the state is the whole story.
                (true, _) => ExtensionAction::Status {
                    label: state.clone(),
                },
                // The live pool still holds the pre-edit config, and a
                // single-server retry deliberately never re-reads it; only a
                // reload brings the newly enabled server into the pool.
                (false, Some(_)) if stale && enabled => ExtensionAction::Command {
                    label: tr(locale, MessageId::ExtensionsActionConnect).into_owned(),
                    command: "/mcp reload".into(),
                    disposition: RowActionDisposition::InPlace,
                },
                // Healthy. A row that needs nothing offers nothing — the
                // actionable rows are the ones worth finding in a list of 20.
                (false, None) => ExtensionAction::Status {
                    label: state.clone(),
                },
                (false, Some(recovery))
                    if codewhale_engine::mcp::mcp_name_is_command_safe(&name)
                        || matches!(
                            recovery,
                            codewhale_engine::mcp::McpRecoveryKind::Connect
                                | codewhale_engine::mcp::McpRecoveryKind::Reconnect
                                | codewhale_engine::mcp::McpRecoveryKind::Diagnose
                                | codewhale_engine::mcp::McpRecoveryKind::AwsLogin
                        ) =>
                {
                    ExtensionAction::Command {
                        label: tr(locale, recovery.label_key()).into_owned(),
                        command: recovery.slash_command(&name),
                        // Re-auth hands off to the OAuth login flow; every
                        // other recovery runs against live state the panel
                        // re-reads when it lands.
                        disposition: match recovery {
                            codewhale_engine::mcp::McpRecoveryKind::Reauth => {
                                RowActionDisposition::LeavePanel
                            }
                            _ => RowActionDisposition::InPlace,
                        },
                    }
                }
                (false, Some(_)) => ExtensionAction::Command {
                    label: tr(locale, MessageId::ExtensionsActionDiagnose).into_owned(),
                    command: "/mcp validate".into(),
                    disposition: RowActionDisposition::InPlace,
                },
            };
            let scope = config
                .and_then(|server| server.reviewed_plugin_source())
                .map(|source| {
                    localize(
                        locale,
                        MessageId::ExtensionsScopePlugin,
                        &[("plugin", source.plugin_name())],
                    )
                })
                .unwrap_or_else(|| {
                    tr(
                        locale,
                        if project_owned.contains(&name) {
                            MessageId::ExtensionsScopeProject
                        } else {
                            MessageId::ExtensionsScopeGlobal
                        },
                    )
                    .into_owned()
                });
            let command_safe = codewhale_engine::mcp::mcp_name_is_command_safe(&name);
            let mutable = command_safe && mcp_row_is_mutable(user_owned.as_ref(), &name);
            let toggle = mutable.then(|| {
                if enabled {
                    ExtensionAction::Command {
                        label: tr(locale, MessageId::ExtensionsActionDisable).into_owned(),
                        command: format!("/mcp disable {name}"),
                        disposition: RowActionDisposition::InPlace,
                    }
                } else {
                    ExtensionAction::Command {
                        label: tr(locale, MessageId::ExtensionsActionEnable).into_owned(),
                        command: format!("/mcp enable {name}"),
                        disposition: RowActionDisposition::InPlace,
                    }
                }
            });
            let remove = mutable.then(|| ExtensionAction::Command {
                label: tr(locale, MessageId::ExtensionsActionRemove).into_owned(),
                command: format!("/mcp remove {name}"),
                disposition: RowActionDisposition::InPlace,
            });
            ExtensionItem {
                id: name.clone(),
                tone: match (enabled, initializing, recovery) {
                    (false, ..) => ExtensionTone::Idle,
                    // Lazy boot left it for later: nothing is wrong with it.
                    _ if not_started => ExtensionTone::Idle,
                    (true, true, _) => ExtensionTone::Attention,
                    (true, false, None) => ExtensionTone::Ready,
                    // A server that reports an error is broken; one that only
                    // wants a login or a reconnect is waiting on a person.
                    (true, false, Some(codewhale_engine::mcp::McpRecoveryKind::Diagnose)) => {
                        ExtensionTone::Failure
                    }
                    (true, false, Some(_)) => ExtensionTone::Attention,
                },
                // A plugin's server is shown as `plugin/server`, not as the
                // wire key `plugin-25-<plugin>-<server>`. The length-prefixed
                // form is how the config layer keeps the name unambiguous; it
                // was never meant to be read by a person.
                label: codewhale_engine::mcp::split_qualified_plugin_server_name(&name)
                    .map_or_else(
                        || name.clone(),
                        |(plugin, server)| format!("{plugin}/{server}"),
                    ),
                description: observed.map_or_else(String::new, |server| {
                    if waiting_for_first_use {
                        return server.transport.clone();
                    }
                    localize(
                        locale,
                        MessageId::ExtensionsMcpSummary,
                        &[
                            ("transport", &server.transport),
                            ("tools", &server.tools.len().to_string()),
                            ("resources", &server.resources.len().to_string()),
                        ],
                    )
                }),
                state,
                // The passive snapshot can carry a command line or URL. Do
                // not mirror either into this broad inventory surface.
                detail: format!(
                    "{scope} · {}",
                    observed.map_or_else(
                        || tr(locale, MessageId::ExtensionsMcpNotInspected).into_owned(),
                        |server| {
                            if waiting_for_first_use {
                                return tr(locale, MessageId::ExtensionsMcpNotConnectedYet)
                                    .into_owned();
                            }
                            server.error.clone().unwrap_or_else(|| {
                                localize(
                                    locale,
                                    MessageId::ExtensionsMcpDetail,
                                    &[
                                        ("tools", &server.tools.len().to_string()),
                                        ("resources", &server.resources.len().to_string()),
                                        ("prompts", &server.prompts.len().to_string()),
                                    ],
                                )
                            })
                        },
                    )
                ),
                action: Some(action),
                toggle,
                update: None,
                remove,
            }
        })
        .collect();
    if let Some(configured) = configured.as_ref() {
        let skipped = crate::mcp_cli::skipped_mcp_servers(
            &app.mcp_config_path,
            &app.workspace,
            app.plugin_registry.as_ref(),
            configured,
        );
        items.extend(
            skipped
                .into_iter()
                .map(|server| skipped_mcp_item(server, locale)),
        );
    }
    let groups = if items.is_empty() && configured.is_some() {
        vec![ExtensionGroup {
            id: "mcp-start".into(),
            label: tr(locale, MessageId::ExtensionsMcpEmpty).into_owned(),
            items: vec![ExtensionItem {
                id: "mcp-suggestions".into(),
                tone: ExtensionTone::Idle,
                label: tr(locale, MessageId::ExtensionsMcpBrowse).into_owned(),
                description: tr(locale, MessageId::McpRecommendationsHeading).into_owned(),
                state: tr(locale, MessageId::ExtensionsStateAvailable).into_owned(),
                detail: localize(
                    locale,
                    MessageId::McpRecommendationsSafety,
                    &[("restart_command", "/mcp restart")],
                ),
                action: Some(ExtensionAction::Command {
                    label: tr(locale, MessageId::AutomationActionInspect).into_owned(),
                    command: "/mcp recommendations".into(),
                    disposition: RowActionDisposition::InPlacePager,
                }),
                toggle: None,
                update: None,
                remove: None,
            }],
        }]
    } else {
        mcp_groups(locale, items)
    };
    ExtensionsTabModel {
        groups,
        problem: (configured.is_none() && app.mcp_configured_count > total).then(|| {
            localize(
                locale,
                MessageId::ExtensionsMcpRefresh,
                &[("count", &app.mcp_configured_count.to_string())],
            )
        }),
    }
}

fn skipped_mcp_item(
    server: codewhale_engine::mcp::McpServerSnapshot,
    locale: Locale,
) -> ExtensionItem {
    let reason = server.error.unwrap_or_default();
    ExtensionItem {
        id: reason.clone(),
        label: server.name,
        tone: if server.enabled {
            ExtensionTone::Failure
        } else {
            ExtensionTone::Idle
        },
        description: String::new(),
        state: tr(locale, MessageId::ExtensionsStateRejected).into_owned(),
        detail: reason,
        action: None,
        toggle: None,
        update: None,
        remove: None,
    }
}

/// Group id of the `/mcp` rows whose one action is a login.
const MCP_LOGIN_GROUP_ID: &str = "login";

/// Whether a row's one action is the login flow.
fn mcp_item_needs_login(item: &ExtensionItem) -> bool {
    item.action
        .as_ref()
        .and_then(ExtensionAction::command)
        .is_some_and(|command| command.starts_with("/mcp login "))
}

/// Order the `/mcp` rows by what a person has to do about them. Everything
/// that needs a human leads: with twenty servers configured, the four that
/// failed or want re-auth were impossible to pick out of a flat alphabetical
/// list — founder live-test on the same screen. Within that, the servers
/// that only need a login come first, as their own group, because "failed"
/// is the wrong word for an expired login and the fix is one key (#5926):
/// Enter on the row runs `/mcp login <server>`. Real failures follow with
/// their reason in the detail line; a healthy server renders its state and
/// sorts below.
fn mcp_groups(locale: Locale, items: Vec<ExtensionItem>) -> Vec<ExtensionGroup> {
    let (login, rest): (Vec<_>, Vec<_>) = items.into_iter().partition(mcp_item_needs_login);
    // "Needs attention" is for rows that are broken or waiting on a person.
    // A switched-off server or one lazy boot has not started yet keeps its
    // `enable` / `connect` action but sorts with the rest: listing eight
    // servers as needing attention when six were simply idle buried the two
    // that were actually failing.
    let (attention, healthy): (Vec<_>, Vec<_>) = rest.into_iter().partition(|item| {
        matches!(item.tone, ExtensionTone::Attention | ExtensionTone::Failure)
            && item.action.as_ref().is_none_or(|a| a.command().is_some())
    });
    [
        (
            MCP_LOGIN_GROUP_ID,
            MessageId::ExtensionsGroupNeedsLogin,
            login,
        ),
        (
            "attention",
            MessageId::ExtensionsGroupNeedsAttention,
            attention,
        ),
        ("servers", MessageId::ExtensionsGroupServers, healthy),
    ]
    .into_iter()
    .filter(|(_, _, items)| !items.is_empty())
    .map(|(id, label, items)| ExtensionGroup {
        id: id.into(),
        label: tr(locale, label).into_owned(),
        items,
    })
    .collect()
}

fn commands_model(app: &App, locale: Locale) -> ExtensionsTabModel {
    crate::commands::user_registry::with_registry_for_app(app, |registry| {
        let mut user = Vec::new();
        let mut workspace = Vec::new();
        let mut entries: Vec<_> = registry
            .iter()
            .filter(|metadata| {
                metadata.plugin_authority.is_none()
                    && metadata.extension.is_none()
                    && !metadata.hidden
            })
            .collect();
        entries.sort_by(|a, b| a.name.cmp(&b.name));
        for metadata in entries {
            let error = registry.dispatch_error(&metadata.name);
            let scope = tr(
                locale,
                if metadata.workspace_sourced {
                    MessageId::ExtensionsScopeProject
                } else {
                    MessageId::ExtensionsScopeGlobal
                },
            );
            let mut detail_parts = vec![scope.into_owned()];
            if let Some(usage) = metadata.display_usage() {
                detail_parts.push(usage.to_string());
            }
            if !metadata.aliases.is_empty() {
                let aliases = metadata
                    .aliases
                    .iter()
                    .map(|alias| format!("/{alias}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                detail_parts.push(aliases);
            }
            if let Some(reason) = error.as_deref() {
                detail_parts.push(reason.to_string());
            }
            let item = ExtensionItem {
                id: format!("command:{}", metadata.name),
                label: format!("/{}", metadata.name),
                description: metadata.description.clone().unwrap_or_default(),
                tone: if error.is_some() {
                    ExtensionTone::Failure
                } else {
                    ExtensionTone::Ready
                },
                state: if error.is_some() {
                    tr(locale, MessageId::ExtensionsStateInvalid)
                } else {
                    tr(locale, MessageId::ExtensionsStateEnabled)
                }
                .into_owned(),
                detail: detail_parts.join(" · "),
                action: None,
                toggle: None,
                update: None,
                remove: None,
            };
            if metadata.workspace_sourced {
                workspace.push(item);
            } else {
                user.push(item);
            }
        }
        let groups = [
            ("user", MessageId::ExtensionsGroupUser, user),
            ("workspace", MessageId::ExtensionsGroupWorkspace, workspace),
        ]
        .into_iter()
        .filter(|(_, _, items)| !items.is_empty())
        .map(|(id, label, items)| ExtensionGroup {
            id: id.into(),
            label: tr(locale, label).into_owned(),
            items,
        })
        .collect();
        ExtensionsTabModel {
            groups,
            problem: None,
        }
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ExtensionsFocus {
    Tabs,
    Search,
    List,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum VisibleEntry<'a> {
    Group(&'a ExtensionGroup),
    Item(&'a ExtensionGroup, &'a ExtensionItem),
    Problem(&'a str),
    Empty,
}

/// Stable identity of a visible row across snapshot refreshes. An item is
/// keyed by its own id alone: a refresh may regroup it (MCP login-first).
#[derive(Debug, Clone, PartialEq, Eq)]
enum EntryKey {
    Group(String),
    Item(String),
    Problem,
}

impl EntryKey {
    fn of(entry: VisibleEntry<'_>) -> Option<Self> {
        match entry {
            VisibleEntry::Group(group) => Some(Self::Group(group.id.clone())),
            VisibleEntry::Item(_, item) => Some(Self::Item(item.id.clone())),
            VisibleEntry::Problem(_) => Some(Self::Problem),
            VisibleEntry::Empty => None,
        }
    }
}

#[derive(Default)]
struct HitAreas {
    tabs: Vec<(Rect, ExtensionsTab)>,
    search: Option<Rect>,
    rows: Vec<(Rect, usize)>,
}

const UPDATE_KEY: char = 'u';

pub struct ExtensionsView {
    snapshot: ExtensionsSnapshot,
    locale: Locale,
    active_tab: ExtensionsTab,
    focus: ExtensionsFocus,
    query: String,
    selected: [usize; 6],
    scroll: [usize; 6],
    folded_groups: BTreeSet<String>,
    /// The live theme, captured at open so row ink resolves through the same
    /// grammar the rest of the chrome uses instead of raw palette constants.
    theme: codewhale_palette::UiTheme,
    hits: RefCell<HitAreas>,
    hovered_row: Option<usize>,
    hovered_tab: Option<ExtensionsTab>,
    /// Last time `tick` asked the host for a fresh snapshot. Bounds the poll
    /// so a per-frame tick cannot turn into a rebuild every frame.
    last_poll: std::time::Instant,
    /// Row id whose removal is armed. A second `d` / Delete on the same row
    /// confirms; any navigation or Esc disarms.
    pending_remove: Option<String>,
}

impl ExtensionsView {
    #[must_use]
    pub fn new(app: &App, tab: ExtensionsTab) -> Self {
        let mut view =
            Self::from_snapshot_with_locale(ExtensionsSnapshot::from_app(app), tab, app.ui_locale);
        view.theme = app.ui_theme;
        view
    }

    fn from_snapshot_with_locale(
        snapshot: ExtensionsSnapshot,
        tab: ExtensionsTab,
        locale: Locale,
    ) -> Self {
        let mut view = Self {
            snapshot,
            locale,
            active_tab: tab,
            focus: ExtensionsFocus::List,
            query: String::new(),
            selected: [0; 6],
            scroll: [0; 6],
            folded_groups: BTreeSet::new(),
            theme: codewhale_palette::UI_THEME,
            hits: RefCell::new(HitAreas::default()),
            hovered_row: None,
            hovered_tab: None,
            last_poll: std::time::Instant::now(),
            pending_remove: None,
        };
        // Each tab lands on a real item, preserving login-first MCP sorting.
        // Group headings remain reachable for folding with Up.
        for initial_tab in ExtensionsTab::ALL {
            view.active_tab = initial_tab;
            if let Some(index) = view
                .visible_entries()
                .iter()
                .position(|entry| matches!(entry, VisibleEntry::Item(_, _)))
            {
                view.selected[initial_tab.index()] = index;
            }
        }
        view.active_tab = tab;
        view
    }

    fn fold_key(&self, group: &ExtensionGroup) -> String {
        format!("{}:{}", self.active_tab.index(), group.id)
    }

    fn group_matches(&self, group: &ExtensionGroup, query: &str) -> bool {
        group.label.to_lowercase().contains(query)
            || group.items.iter().any(|item| item_matches(item, query))
    }

    fn visible_entries(&self) -> Vec<VisibleEntry<'_>> {
        let model = self.snapshot.tab(self.active_tab);
        let query = self.query.trim().to_lowercase();
        let searching = !query.is_empty();
        let mut entries = Vec::new();
        if let Some(problem) = model.problem.as_deref() {
            entries.push(VisibleEntry::Problem(problem));
        }
        for group in &model.groups {
            if searching && !self.group_matches(group, &query) {
                continue;
            }
            entries.push(VisibleEntry::Group(group));
            let folded = !searching && self.folded_groups.contains(&self.fold_key(group));
            if folded {
                continue;
            }
            let group_name_matches = searching && group.label.to_lowercase().contains(&query);
            entries.extend(
                group
                    .items
                    .iter()
                    .filter(|item| !searching || group_name_matches || item_matches(item, &query))
                    .map(|item| VisibleEntry::Item(group, item)),
            );
        }
        if entries.is_empty() {
            entries.push(VisibleEntry::Empty);
        }
        entries
    }

    fn clamp_selection(&mut self) {
        let len = self.visible_entries().len();
        let index = self.active_tab.index();
        self.selected[index] = self.selected[index].min(len.saturating_sub(1));
        self.scroll[index] = self.scroll[index].min(self.selected[index]);
    }

    fn move_selection(&mut self, delta: isize) {
        self.pending_remove = None;
        let len = self.visible_entries().len();
        if len == 0 {
            return;
        }
        let index = self.active_tab.index();
        self.selected[index] =
            (self.selected[index] as isize + delta).rem_euclid(len as isize) as usize;
    }

    fn selected_item(&self) -> Option<&ExtensionItem> {
        let selected = self.selected[self.active_tab.index()];
        match self.visible_entries().get(selected).copied() {
            Some(VisibleEntry::Item(_, item)) => Some(item),
            _ => None,
        }
    }

    #[cfg(test)]
    pub(crate) fn render_text_for_test(&self, width: u16, height: u16) -> String {
        let area = Rect::new(0, 0, width, height);
        let mut buf = Buffer::empty(area);
        self.render(area, &mut buf);
        let mut text = String::new();
        for y in area.y..area.bottom() {
            for x in area.x..area.right() {
                text.push_str(buf[(x, y)].symbol());
            }
            text.push('\n');
        }
        text
    }

    /// `e`: run the row's reversible on/off command in place.
    fn toggle_selected(&mut self) -> ViewAction {
        self.pending_remove = None;
        Self::run_control(self.selected_item().and_then(|item| item.toggle.as_ref()))
    }

    fn update_selected(&mut self) -> ViewAction {
        self.pending_remove = None;
        Self::run_control(self.selected_item().and_then(|item| item.update.as_ref()))
    }

    fn run_control(control: Option<&ExtensionAction>) -> ViewAction {
        match control {
            Some(ExtensionAction::Command { command, .. }) => {
                ViewAction::Emit(ViewEvent::ExecutePanelCommand {
                    command: command.clone(),
                    pager_title: None,
                })
            }
            _ => ViewAction::None,
        }
    }

    /// `d` / Delete: arm removal on the first gesture, run the
    /// row's remove command on the second. Rows without a remove command
    /// ignore the gesture.
    fn remove_selected(&mut self) -> ViewAction {
        let Some((id, command)) = self.selected_item().and_then(|item| match &item.remove {
            Some(ExtensionAction::Command { command, .. }) => {
                Some((item.id.clone(), command.clone()))
            }
            _ => None,
        }) else {
            self.pending_remove = None;
            return ViewAction::None;
        };
        if self.pending_remove.as_deref() == Some(id.as_str()) {
            self.pending_remove = None;
            return ViewAction::Emit(ViewEvent::ExecutePanelCommand {
                command,
                pager_title: None,
            });
        }
        self.pending_remove = Some(id);
        ViewAction::None
    }

    /// The selected row's context menu: its own action, details, its on/off
    /// switch and — last, behind an in-menu confirm — its removal. Only
    /// what the row actually offers is listed.
    fn row_menu(&self, column: u16, row: u16) -> Option<ViewEvent> {
        use crate::tui::context_menu::ContextMenuEntry;
        use crate::tui::views::{ContextMenuAction, ExtensionMenuVerb};

        let item = self.selected_item()?;
        let entry = |label: String, verb: ExtensionMenuVerb| {
            ContextMenuEntry::new(
                label,
                String::new(),
                ContextMenuAction::Extension {
                    item_id: item.id.clone(),
                    verb,
                },
            )
        };
        let details = tr(self.locale, MessageId::CtxMenuOpenDetails).into_owned();
        let mut entries = Vec::new();
        match &item.action {
            Some(ExtensionAction::SwitchTab { label, .. }) => {
                entries.push(entry(sentence_case(label), ExtensionMenuVerb::Activate).primary());
            }
            Some(ExtensionAction::Command { label, .. }) => {
                entries.push(entry(sentence_case(label), ExtensionMenuVerb::Activate).primary());
                entries.push(entry(details, ExtensionMenuVerb::Details));
            }
            _ => entries.push(entry(details, ExtensionMenuVerb::Details).primary()),
        }
        if let Some(ExtensionAction::Command { label, .. }) = item.secondary_toggle() {
            entries.push(entry(sentence_case(label), ExtensionMenuVerb::Toggle));
        }
        if let Some(ExtensionAction::Command { label, .. }) = &item.update {
            entries.push(entry(sentence_case(label), ExtensionMenuVerb::Update));
        }
        if let Some(ExtensionAction::Command { label, .. }) = &item.remove {
            entries.push(
                entry(
                    format!("{}…", sentence_case(label)),
                    ExtensionMenuVerb::Remove,
                )
                .confirm(tr(self.locale, MessageId::CtxMenuConfirmArmed))
                .section_start(),
            );
        }
        Some(ViewEvent::OpenContextMenu {
            title: item.label.clone(),
            entries,
            column,
            row,
        })
    }

    /// Run a row-menu verb on the row with `item_id`. The menu closed before
    /// this runs and a poll may have rebuilt the list meanwhile, so the row
    /// is found again by id rather than by index. `None` when it is gone.
    pub(crate) fn run_menu_verb(
        &mut self,
        item_id: &str,
        verb: crate::tui::views::ExtensionMenuVerb,
    ) -> Option<ViewAction> {
        use crate::tui::views::ExtensionMenuVerb;

        let index = self
            .visible_entries()
            .iter()
            .position(|entry| matches!(entry, VisibleEntry::Item(_, item) if item.id == item_id))?;
        self.selected[self.active_tab.index()] = index;
        self.pending_remove = None;
        Some(match verb {
            ExtensionMenuVerb::Activate => self.activate_selected(),
            ExtensionMenuVerb::Toggle => self.toggle_selected(),
            ExtensionMenuVerb::Update => self.update_selected(),
            ExtensionMenuVerb::Details => {
                let item = self.selected_item()?;
                ViewAction::Emit(ViewEvent::OpenTextPager {
                    title: item.label.clone(),
                    content: item_details(item),
                })
            }
            // Confirmed in the menu; the command's own result is the receipt.
            ExtensionMenuVerb::Remove => match &self.selected_item()?.remove {
                Some(ExtensionAction::Command { command, .. }) => {
                    ViewAction::Emit(ViewEvent::ExecutePanelCommand {
                        command: command.clone(),
                        pager_title: None,
                    })
                }
                _ => ViewAction::None,
            },
        })
    }

    fn activate_selected(&mut self) -> ViewAction {
        let selected = self.selected[self.active_tab.index()];
        match self.visible_entries().get(selected).copied() {
            Some(VisibleEntry::Group(group)) => {
                let group = group.clone();
                let key = self.fold_key(&group);
                if !self.folded_groups.remove(&key) {
                    self.folded_groups.insert(key);
                }
                self.clamp_selection();
                ViewAction::None
            }
            Some(VisibleEntry::Item(_, item)) => match item.action.as_ref() {
                Some(ExtensionAction::Command {
                    command,
                    disposition,
                    ..
                }) => match disposition {
                    RowActionDisposition::LeavePanel => {
                        ViewAction::EmitAndClose(ViewEvent::CommandPaletteSelected {
                            action: CommandPaletteAction::ExecuteCommand {
                                command: command.clone(),
                            },
                        })
                    }
                    RowActionDisposition::InPlace => {
                        ViewAction::Emit(ViewEvent::ExecutePanelCommand {
                            command: command.clone(),
                            pager_title: None,
                        })
                    }
                    RowActionDisposition::InPlacePager => {
                        ViewAction::Emit(ViewEvent::ExecutePanelCommand {
                            command: command.clone(),
                            pager_title: Some(item.label.clone()),
                        })
                    }
                },
                Some(ExtensionAction::SwitchTab { tab, .. }) => {
                    let tab = *tab;
                    self.query.clear();
                    self.set_tab(tab);
                    ViewAction::None
                }
                _ => ViewAction::Emit(ViewEvent::OpenTextPager {
                    title: item.label.clone(),
                    content: item_details(item),
                }),
            },
            Some(VisibleEntry::Problem(problem)) => ViewAction::Emit(ViewEvent::OpenTextPager {
                title: self.active_tab.label(self.locale),
                content: problem.to_string(),
            }),
            _ => ViewAction::None,
        }
    }

    /// Swap in a fresh read model while keeping everything the user is doing:
    /// active tab, focus, search query, selection, scroll, and folded groups
    /// all survive. The selection follows its entity, not its row number: a
    /// refresh that reorders the list (a server logs in, a plugin is
    /// installed) keeps the same item selected, so a later `e`/`d` can never
    /// act on whatever row slid into the old index. It only moves when the
    /// selected entity is gone.
    pub fn refresh_snapshot(&mut self, snapshot: ExtensionsSnapshot) {
        let active = self.active_tab;
        let anchors = ExtensionsTab::ALL.map(|tab| {
            self.active_tab = tab;
            self.visible_entries()
                .get(self.selected[tab.index()])
                .copied()
                .and_then(EntryKey::of)
        });
        self.snapshot = snapshot;
        for (tab, anchor) in ExtensionsTab::ALL.into_iter().zip(anchors) {
            self.active_tab = tab;
            if let Some(index) = anchor.and_then(|anchor| {
                self.visible_entries()
                    .iter()
                    .position(|entry| EntryKey::of(*entry).as_ref() == Some(&anchor))
            }) {
                self.selected[tab.index()] = index;
            }
            self.clamp_selection();
        }
        self.active_tab = active;
    }

    fn set_tab(&mut self, tab: ExtensionsTab) {
        self.hovered_row = None;
        self.hovered_tab = None;
        self.pending_remove = None;
        self.active_tab = tab;
        self.clamp_selection();
    }

    fn selected_status(&self) -> String {
        if let Some(item) = self.selected_item()
            && self.pending_remove.as_deref() == Some(item.id.as_str())
        {
            return localize(
                self.locale,
                MessageId::ExtensionsRemoveArmed,
                &[("name", &item.label)],
            );
        }
        let index = self.selected[self.active_tab.index()];
        match self.visible_entries().get(index).copied() {
            Some(VisibleEntry::Group(group)) => localize(
                self.locale,
                MessageId::ExtensionsGroupStatus,
                &[("count", &group.items.len().to_string())],
            ),
            Some(VisibleEntry::Item(_, item)) => [&item.label, &item.state, &item.detail]
                .into_iter()
                .filter(|part| !part.is_empty())
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join(" · "),
            Some(VisibleEntry::Problem(problem)) => problem.to_string(),
            Some(VisibleEntry::Empty) | None => self.empty_message(),
        }
    }

    fn empty_message(&self) -> String {
        if self.query.is_empty() {
            tr(self.locale, MessageId::ExtensionsNoItems).into_owned()
        } else {
            localize(
                self.locale,
                MessageId::ExtensionsNoMatches,
                &[("query", &self.query)],
            )
        }
    }
}

fn item_details(item: &ExtensionItem) -> String {
    [&item.state, &item.description, &item.detail]
        .into_iter()
        .filter(|part| !part.is_empty())
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join("\n\n")
}

fn item_matches(item: &ExtensionItem, query: &str) -> bool {
    item.label.to_lowercase().contains(query)
        || item.description.to_lowercase().contains(query)
        || item.state.to_lowercase().contains(query)
        || item.detail.to_lowercase().contains(query)
        || [&item.action, &item.toggle, &item.update]
            .into_iter()
            .flatten()
            .any(|action| action.label().to_lowercase().contains(query))
}

impl ModalView for ExtensionsView {
    fn kind(&self) -> ModalKind {
        ModalKind::Extensions
    }

    fn handle_paste(&mut self, text: &str) -> bool {
        if self.focus != ExtensionsFocus::Search {
            return false;
        }
        let sanitized = text
            .trim_end_matches(['\r', '\n'])
            .replace("\r\n", "\n")
            .replace(char::is_control, " ");
        if !sanitized.is_empty() {
            self.query.push_str(&sanitized);
            self.clamp_selection();
        }
        true
    }

    fn handle_key(&mut self, key: KeyEvent) -> ViewAction {
        self.hovered_row = None;
        self.hovered_tab = None;
        // One navigation grammar (grokbuild, the stated authority): Tab and
        // Shift+Tab / BackTab move across the tab bar, always — even during
        // a search, which keeps its query on the new tab. `/` searches, Esc
        // backs out, ↑↓ move, Enter acts. Tab never cycles focus.
        if key.code == KeyCode::BackTab
            || (key.code == KeyCode::Tab && key.modifiers.contains(KeyModifiers::SHIFT))
        {
            self.set_tab(self.active_tab.previous());
            return ViewAction::None;
        }
        if key.code == KeyCode::Tab {
            self.set_tab(self.active_tab.next());
            return ViewAction::None;
        }
        if self.focus == ExtensionsFocus::Search {
            match key.code {
                KeyCode::Esc => {
                    if self.query.is_empty() {
                        self.focus = ExtensionsFocus::List;
                    } else {
                        self.query.clear();
                        self.clamp_selection();
                    }
                }
                KeyCode::Backspace => {
                    self.query.pop();
                    self.clamp_selection();
                }
                KeyCode::Enter | KeyCode::Down => self.focus = ExtensionsFocus::List,
                KeyCode::Char(ch)
                    if !key.modifiers.intersects(
                        KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER,
                    ) =>
                {
                    self.query.push(ch);
                    self.clamp_selection();
                }
                _ => {}
            }
            return ViewAction::None;
        }
        if self.pending_remove.is_some()
            && !matches!(
                key.code,
                KeyCode::Char('d') | KeyCode::Delete | KeyCode::Enter | KeyCode::Char('y')
            )
        {
            // Anything but the confirming key disarms a pending removal.
            self.pending_remove = None;
            if key.code == KeyCode::Esc {
                return ViewAction::None;
            }
        }
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => ViewAction::Close,
            KeyCode::Char('/') => {
                self.focus = ExtensionsFocus::Search;
                ViewAction::None
            }
            KeyCode::Char('e') => {
                self.focus = ExtensionsFocus::List;
                self.toggle_selected()
            }
            KeyCode::Char(UPDATE_KEY) if key.modifiers.is_empty() => self.update_selected(),
            KeyCode::Char('d') | KeyCode::Delete => {
                self.focus = ExtensionsFocus::List;
                self.remove_selected()
            }
            KeyCode::Char('y') | KeyCode::Enter if self.pending_remove.is_some() => {
                self.remove_selected()
            }
            // Left/Right and `[`/`]` are the same move for hands that reach
            // for them; the advertised chord is Tab.
            KeyCode::Left | KeyCode::Char('[') | KeyCode::Char('h') => {
                self.set_tab(self.active_tab.previous());
                ViewAction::None
            }
            KeyCode::Right | KeyCode::Char(']') | KeyCode::Char('l') => {
                self.set_tab(self.active_tab.next());
                ViewAction::None
            }
            KeyCode::Up | KeyCode::Char('k') => {
                self.focus = ExtensionsFocus::List;
                self.move_selection(-1);
                ViewAction::None
            }
            KeyCode::Down | KeyCode::Char('j') => {
                self.focus = ExtensionsFocus::List;
                self.move_selection(1);
                ViewAction::None
            }
            // Space is the switch. Both references this panel follows bind
            // it that way — grokbuild's `space toggle` and Codex's
            // `space enable/disable` — and it is the gesture a person
            // reaches for on a list of things that are on or off. `e` stays
            // as an alias. A row with no switch (a group heading, a
            // marketplace candidate) keeps Space's old meaning rather than
            // swallowing the key.
            KeyCode::Char(' ') => {
                self.focus = ExtensionsFocus::List;
                match self.toggle_selected() {
                    ViewAction::None => self.activate_selected(),
                    action => action,
                }
            }
            KeyCode::Enter => {
                self.focus = ExtensionsFocus::List;
                self.activate_selected()
            }
            _ => ViewAction::None,
        }
    }

    fn handle_mouse(&mut self, mouse: MouseEvent) -> ViewAction {
        match mouse.kind {
            MouseEventKind::Moved => {
                let hits = self.hits.borrow();
                let point = (mouse.column, mouse.row).into();
                self.hovered_row = hits
                    .rows
                    .iter()
                    .find_map(|(rect, row)| rect.contains(point).then_some(*row));
                self.hovered_tab = hits
                    .tabs
                    .iter()
                    .find_map(|(rect, tab)| rect.contains(point).then_some(*tab));
                return ViewAction::None;
            }
            // The wheel moves this list, not the transcript behind it.
            MouseEventKind::ScrollUp => {
                self.pending_remove = None;
                self.focus = ExtensionsFocus::List;
                self.move_selection(-1);
                return ViewAction::None;
            }
            MouseEventKind::ScrollDown => {
                self.pending_remove = None;
                self.focus = ExtensionsFocus::List;
                self.move_selection(1);
                return ViewAction::None;
            }
            // Right-click on a row selects it and opens that row's menu. It
            // used to arm (then run) the row's removal, so two right-clicks
            // deleted an extension with no menu ever shown.
            MouseEventKind::Down(MouseButton::Right) => {
                self.pending_remove = None;
                let row = self
                    .hits
                    .borrow()
                    .rows
                    .iter()
                    .find(|(rect, _)| rect.contains((mouse.column, mouse.row).into()))
                    .map(|(_, row)| *row);
                let Some(row) = row else {
                    return ViewAction::None;
                };
                self.focus = ExtensionsFocus::List;
                self.selected[self.active_tab.index()] = row;
                return self
                    .row_menu(mouse.column, mouse.row)
                    .map_or(ViewAction::None, ViewAction::Emit);
            }
            MouseEventKind::Down(MouseButton::Left) => {}
            _ => return ViewAction::None,
        }
        let hits = self.hits.borrow();
        if let Some((_, tab)) = hits
            .tabs
            .iter()
            .find(|(rect, _)| rect.contains((mouse.column, mouse.row).into()))
            .copied()
        {
            drop(hits);
            self.focus = ExtensionsFocus::Tabs;
            self.set_tab(tab);
            return ViewAction::None;
        }
        if hits
            .search
            .is_some_and(|rect| rect.contains((mouse.column, mouse.row).into()))
        {
            drop(hits);
            self.focus = ExtensionsFocus::Search;
            return ViewAction::None;
        }
        if let Some((_, row)) = hits
            .rows
            .iter()
            .find(|(rect, _)| rect.contains((mouse.column, mouse.row).into()))
            .copied()
        {
            drop(hits);
            self.focus = ExtensionsFocus::List;
            self.selected[self.active_tab.index()] = row;
            return self.activate_selected();
        }
        ViewAction::None
    }

    fn render(&self, area: Rect, buf: &mut Buffer) {
        *self.hits.borrow_mut() = HitAreas::default();
        let body = render_rounded_surface_themed(
            area,
            buf,
            tr(self.locale, MessageId::ExtensionsTitle).into_owned(),
            None,
            self.focus == ExtensionsFocus::Search,
            Some(&self.theme),
        );
        if body.width == 0 || body.height < 5 {
            return;
        }
        let surface_bg = resolved_surface_bg(&self.theme);
        let border_color = if self.theme.border != ratatui::style::Color::Reset {
            self.theme.border
        } else {
            palette::BORDER_COLOR
        };
        let spacious = body.height >= 16;
        let status_lines: Vec<Line<'static>> = if spacious && self.pending_remove.is_none() {
            match self.selected_item() {
                Some(item) => {
                    let mut heading = vec![Span::styled(
                        item.label.clone(),
                        Style::default()
                            .fg(palette::TEXT_PRIMARY)
                            .add_modifier(Modifier::BOLD),
                    )];
                    if !item.state.is_empty() {
                        heading.push(Span::styled(" · ", Style::default().fg(border_color)));
                        heading.push(Span::styled(
                            item.state.clone(),
                            Style::default().fg(item.tone.ink().color(&self.theme)),
                        ));
                    }
                    let mut lines = vec![Line::from(heading)];
                    for (text, ink) in [
                        (&item.description, palette::TEXT_SOFT),
                        (&item.detail, palette::TEXT_MUTED),
                    ] {
                        if !text.is_empty() {
                            lines.push(Line::from(Span::styled(
                                text.clone(),
                                Style::default().fg(ink),
                            )));
                        }
                    }
                    lines
                }
                None => vec![Line::from(Span::styled(
                    self.selected_status(),
                    Style::default().fg(palette::TEXT_MUTED),
                ))],
            }
        } else {
            vec![Line::from(Span::styled(
                self.selected_status(),
                Style::default().fg(if self.pending_remove.is_some() {
                    palette::STATUS_WARNING
                } else {
                    palette::TEXT_MUTED
                }),
            ))]
        };
        let status = Paragraph::new(status_lines).wrap(Wrap { trim: false });
        let status_height = if spacious {
            u16::try_from(status.line_count(body.width))
                .unwrap_or(u16::MAX)
                .saturating_add(1)
                .clamp(4, (body.height / 3).max(4))
        } else {
            1
        };
        let rows = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(1),
                Constraint::Length(1),
                Constraint::Min(1),
                Constraint::Length(status_height),
                Constraint::Length(1),
            ])
            .split(body);

        let mut hits = HitAreas::default();
        let mut x = rows[0].x;
        let available = rows[0].right();
        let cells = |label: &str| {
            u16::try_from(UnicodeWidthStr::width(label))
                .unwrap_or(u16::MAX)
                .saturating_add(2)
        };
        let mut labels: Vec<(ExtensionsTab, String)> = ExtensionsTab::ALL
            .iter()
            .map(|tab| (*tab, tab.label(self.locale)))
            .collect();
        let row_cells = available.saturating_sub(x);
        let total = labels
            .iter()
            .fold(0u16, |sum, (_, label)| sum.saturating_add(cells(label)));
        if total > row_cells {
            for (tab, label) in &mut labels {
                if *tab == ExtensionsTab::Marketplace {
                    *label =
                        tr(self.locale, MessageId::ExtensionsTabMarketplaceCompact).into_owned();
                }
            }
        }
        let mut first = 0;
        if let Some(active_index) = labels.iter().position(|(tab, _)| *tab == self.active_tab) {
            while first < active_index
                && labels[first..=active_index]
                    .iter()
                    .fold(0u16, |sum, (_, label)| sum.saturating_add(cells(label)))
                    > row_cells
            {
                first += 1;
            }
        }
        for (tab, label) in labels.into_iter().skip(first) {
            let width = cells(&label);
            if width > available.saturating_sub(x) {
                break;
            }
            let tab_area = Rect::new(x, rows[0].y, width, 1);
            let active = tab == self.active_tab;
            let focused = active && self.focus == ExtensionsFocus::Tabs;
            let style = if focused {
                menu_style::selected_row_style()
            } else if self.hovered_tab == Some(tab) {
                menu_style::hovered_row_style().fg(palette::TEXT_PRIMARY)
            } else if active {
                Style::default()
                    .fg(palette::WHALE_ACTION)
                    .add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
            } else {
                Style::default().fg(palette::TEXT_MUTED)
            };
            Paragraph::new(Line::from(Span::styled(format!(" {label} "), style)))
                .render(tab_area, buf);
            hits.tabs.push((tab_area, tab));
            x = x.saturating_add(width);
        }

        let search_style = if self.focus == ExtensionsFocus::Search {
            Style::default()
                .fg(palette::WHALE_ACTION)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(palette::TEXT_MUTED)
        };
        let cursor = if self.focus == ExtensionsFocus::Search {
            "_"
        } else {
            ""
        };
        Paragraph::new(Line::from(vec![
            Span::styled(
                tr(self.locale, MessageId::ExtensionsSearchLabel),
                search_style,
            ),
            Span::styled(
                format!("{}{cursor}", self.query),
                Style::default().fg(palette::TEXT_PRIMARY),
            ),
        ]))
        .render(rows[1], buf);
        hits.search = Some(rows[1]);

        let entries = self.visible_entries();
        let list_height = usize::from(rows[2].height);
        let mut scroll = self.scroll[self.active_tab.index()];
        let selected = self.selected[self.active_tab.index()];
        if selected < scroll {
            scroll = selected;
        } else if selected >= scroll.saturating_add(list_height.max(1)) {
            scroll = selected.saturating_sub(list_height.saturating_sub(1));
        }
        let ascii = crate::tui::color_compat::ascii_safe_enabled();
        for (visible_offset, (entry_index, entry)) in entries
            .iter()
            .enumerate()
            .skip(scroll)
            .take(list_height)
            .enumerate()
        {
            let row_area = Rect::new(
                rows[2].x,
                rows[2].y.saturating_add(visible_offset as u16),
                rows[2].width,
                1,
            );
            let is_selected = entry_index == selected;
            let hovered = self.hovered_row == Some(entry_index);
            let style = if is_selected && self.focus == ExtensionsFocus::List {
                menu_style::selected_row_style()
            } else if hovered {
                menu_style::hovered_row_style().fg(palette::TEXT_PRIMARY)
            } else if is_selected {
                Style::default()
                    .fg(palette::WHALE_ACTION)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(palette::TEXT_PRIMARY)
            };
            let mut parts: Vec<(String, Option<codewhale_palette::ChromeInk>)> = Vec::new();
            match entry {
                VisibleEntry::Group(group) => {
                    let folded = self.folded_groups.contains(&self.fold_key(group));
                    let chevron = if folded {
                        if ascii { ">" } else { "▸" }
                    } else if ascii {
                        "v"
                    } else {
                        "▾"
                    };
                    parts.push((
                        if group.id == "mcp-start" {
                            format!("{chevron} {}", group.label)
                        } else {
                            format!("{chevron} {} ({})", group.label, group.items.len())
                        },
                        Some(codewhale_palette::ChromeInk::Identity),
                    ));
                }
                VisibleEntry::Item(_, item) => {
                    let dot = match item.tone {
                        ExtensionTone::Ready => {
                            if ascii {
                                "*"
                            } else {
                                "●"
                            }
                        }
                        ExtensionTone::Idle => {
                            if ascii {
                                "o"
                            } else {
                                "○"
                            }
                        }
                        ExtensionTone::Attention => "!",
                        ExtensionTone::Failure => {
                            if ascii {
                                "x"
                            } else {
                                "✗"
                            }
                        }
                    };
                    parts.push((format!("{dot} "), Some(item.tone.ink())));
                    parts.push((item.label.clone(), None));
                    if !item.state.is_empty() {
                        let separator = if item.id == computer_use::PRODUCT_ID {
                            " "
                        } else {
                            " · "
                        };
                        parts.push((format!("{separator}{}", item.state), Some(item.tone.ink())));
                    }
                }
                VisibleEntry::Problem(problem) => parts.push((
                    format!("! {problem}"),
                    Some(codewhale_palette::ChromeInk::Failure),
                )),
                VisibleEntry::Empty => parts.push((
                    self.empty_message(),
                    Some(codewhale_palette::ChromeInk::MetadataHint),
                )),
            }

            let joined = parts
                .iter()
                .map(|(text, _)| text.as_str())
                .collect::<String>();
            let clipped = truncate_view_text(&joined, usize::from(row_area.width));
            let spans = if is_selected || hovered || clipped.len() != joined.len() {
                vec![Span::styled(clipped, style)]
            } else {
                parts
                    .into_iter()
                    .filter(|(text, _)| !text.is_empty())
                    .map(|(text, ink)| {
                        let span_style = match ink {
                            Some(ink) => Style::default().fg(ink.color(&self.theme)),
                            None => style,
                        };
                        Span::styled(text, span_style)
                    })
                    .collect()
            };
            Paragraph::new(Line::from(spans))
                .style(style)
                .render(row_area, buf);
            hits.rows.push((row_area, entry_index));
        }

        if spacious && rows[3].height > 1 {
            render_hairline(rows[3], buf, border_color, surface_bg);
            status.render(
                Rect::new(
                    rows[3].x,
                    rows[3].y.saturating_add(1),
                    rows[3].width,
                    rows[3].height.saturating_sub(1),
                ),
                buf,
            );
        } else {
            status.render(rows[3], buf);
        }
        let enter_label = match entries.get(selected).copied() {
            Some(VisibleEntry::Item(_, item)) => Some(
                item.action
                    .as_ref()
                    .filter(|action| !matches!(action, ExtensionAction::Status { .. }))
                    .map_or_else(
                        || tr(self.locale, MessageId::AutomationActionInspect).into_owned(),
                        |action| action.label().to_string(),
                    ),
            ),
            Some(VisibleEntry::Group(_)) => {
                Some(tr(self.locale, MessageId::ExtensionsActionFold).into_owned())
            }
            Some(VisibleEntry::Problem(_)) => {
                Some(tr(self.locale, MessageId::AutomationActionInspect).into_owned())
            }
            _ => None,
        };
        let mut hints = vec![
            (
                0u8,
                super::ActionHint::new("Tab", tr(self.locale, MessageId::ExtensionsActionTabs)),
            ),
            (
                3,
                super::ActionHint::new("↑↓", tr(self.locale, MessageId::LaunchHintMove)),
            ),
        ];
        if let Some(label) = enter_label {
            hints.push((0, super::ActionHint::new("Enter", label)));
        }
        if let Some(item) = self.selected_item() {
            if let Some(update) = item.update.as_ref() {
                hints.push((
                    1,
                    super::ActionHint::new(UPDATE_KEY.to_string(), update.label().to_string()),
                ));
            }
            if let Some(toggle) = item.secondary_toggle() {
                hints.push((
                    1,
                    super::ActionHint::new("Space", toggle.label().to_string()),
                ));
            }
            if let Some(remove) = item.remove.as_ref() {
                hints.push((2, super::ActionHint::new("d", remove.label().to_string())));
            }
        }
        hints.push((
            0,
            super::ActionHint::new("/", tr(self.locale, MessageId::SessionsActionSearch)),
        ));
        hints.push((
            0,
            super::ActionHint::new("Esc", tr(self.locale, MessageId::SessionsActionClose)),
        ));
        let (mut ranks, mut hints): (Vec<u8>, Vec<super::ActionHint>) = hints.into_iter().unzip();
        for shed in [3, 2, 1] {
            if super::action_footer_lines(&hints, rows[4].width).len() <= 1 {
                break;
            }
            let mut kept = ranks.iter().map(|rank| *rank != shed);
            hints.retain(|_| kept.next().unwrap_or(true));
            ranks.retain(|rank| *rank != shed);
        }
        render_modal_footer(rows[4], buf, &hints);
        *self.hits.borrow_mut() = hits;
    }

    fn tick(&mut self) -> ViewAction {
        // MCP rows go live while the panel is open — a retry lands, a login
        // finishes, a diagnosis resolves — and the open-time capture would
        // read stale until reopen. Ask the host for a fresh model at a
        // bounded cadence; it rebuilds only when the generation or the
        // initializing flag actually moved.
        if self.last_poll.elapsed() < std::time::Duration::from_millis(750) {
            return ViewAction::None;
        }
        self.last_poll = std::time::Instant::now();
        ViewAction::Emit(ViewEvent::RefreshExtensions {
            mcp_generation: self.snapshot.mcp_generation,
            mcp_initializing: self.snapshot.mcp_initializing,
        })
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

/// Row action labels are lower-case verbs ("remove", "enable") written for
/// the footer; a menu row starts with a capital.
fn sentence_case(label: &str) -> String {
    let mut chars = label.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests;
