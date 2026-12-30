//! Plugin bundle and marketplace management over the Runtime API.
//!
//! `GET /v1/apps/plugins` and `GET /v1/apps/plugins/{selector}` expose the
//! same registry the TUI reads, with the same honest state vocabulary
//! (`active`, `enabled-untrusted`, `unstaged`, …) and the same capability
//! inventory a terminal review shows. Mutations run through the exact
//! reviewed paths the TUI uses — `plugins::mutation::execute` for
//! install/update/uninstall (installs always land disabled and untrusted)
//! and the registry's hash-bound receipt flow for trust/enable/disable —
//! so a GUI client can never bypass a review the TUI would require.
//!
//! Marketplace endpoints share `plugins::marketplace::document` with the
//! `/plugin marketplace` command: local catalog documents only, tiers are
//! display-only, and installs route through the same reviewed installer.

use std::collections::{BTreeMap, HashMap};
use std::io::Read;
use std::net::SocketAddr;
use std::path::{Path as FsPath, PathBuf};
use std::sync::Arc;

use axum::Json;
use axum::body::{Body, to_bytes};
use axum::extract::{ConnectInfo, Path, Query, RawQuery, State};
use axum::http::uri::Authority;
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode, Uri, header};
use axum::response::Response;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use codewhale_plugins::host_services::{
    HostServiceWireState, PersonVia, PluginApprover, PluginCohort, ReviewApproval, ReviewPeer,
    cohort_of, host_service_wire_state, offered,
};
use codewhale_plugins::marketplace::document::{
    CatalogInstallResolution, load_catalog_document, resolve_candidate_install,
};
use codewhale_plugins::marketplace::store::MarketplaceStore;
use codewhale_plugins::mutation::{
    PluginMutationContext, PluginMutationOutcome, PluginMutationRequest,
};
use codewhale_plugins::types::{
    LoadedPlugin, PluginDiagnostic, PluginDiagnosticLevel, PluginReviewEntry, PluginScope,
};

use super::{ApiError, PolicyOrApiError, RuntimeApiState};

const PLUGIN_UI_MAX_BYTES: u64 = 8 * 1024 * 1024;
const PLUGIN_UI_SLOT: &str = "customize.plugins.detail";
const PLUGIN_UI_SEATS: [&str; 6] = [
    PLUGIN_UI_SLOT,
    "conversation.composer.dock",
    "conversation.chat.node",
    "workpane.panel",
    "sidebar.section",
    "command.row",
];
const DSH_BOOTSTRAP_ENTRY: &str = "__codewhale_dsh_bootstrap.js";
const DSH_FRAME_MODULES: [&str; 9] = [
    "react",
    "react-dom",
    "react-dom/client",
    "react/jsx-runtime",
    "@deepseek-ai/dsh-client-store",
    "@deepseek-ai/dsh-client-ui-primitives",
    "@deepseek-ai/dsh-settings",
    "@deepseek-ai/dsh-tools",
    "@deepseek-ai/dsh-credentials",
];
const DSH_ROUTE_METHODS: [&str; 5] = ["GET", "POST", "PUT", "PATCH", "DELETE"];

enum DshSeat {
    Seat(&'static str),
    Unsupported(&'static str),
}

const DSH_SEAT_TABLE: [(&str, DshSeat); 41] = [
    ("plugins.bundle.config", DshSeat::Seat(PLUGIN_UI_SLOT)),
    ("plugins.row.config", DshSeat::Seat(PLUGIN_UI_SLOT)),
    ("plugins.tab", DshSeat::Seat(PLUGIN_UI_SLOT)),
    ("plugins.detail.section", DshSeat::Seat(PLUGIN_UI_SLOT)),
    ("plugins.item", DshSeat::Seat(PLUGIN_UI_SLOT)),
    ("plugins.detail.actions", DshSeat::Seat(PLUGIN_UI_SLOT)),
    ("plugins.detail.badge", DshSeat::Seat(PLUGIN_UI_SLOT)),
    ("settings.section", DshSeat::Seat(PLUGIN_UI_SLOT)),
    ("settings.section.icon", DshSeat::Seat(PLUGIN_UI_SLOT)),
    ("settings.plugin.item", DshSeat::Seat(PLUGIN_UI_SLOT)),
    ("settings.general.item", DshSeat::Seat(PLUGIN_UI_SLOT)),
    ("settings.plugins.tab", DshSeat::Seat(PLUGIN_UI_SLOT)),
    ("web-ui.plugin.item", DshSeat::Seat(PLUGIN_UI_SLOT)),
    (
        "conversation.chat.node",
        DshSeat::Seat("conversation.chat.node"),
    ),
    (
        "conversation.chat.turnTail",
        DshSeat::Seat("conversation.chat.node"),
    ),
    (
        "conversation.chat.assistant-actions",
        DshSeat::Seat("conversation.chat.node"),
    ),
    (
        "conversation.chat.commandview",
        DshSeat::Seat("conversation.chat.node"),
    ),
    (
        "conversation.chat.text-interaction",
        DshSeat::Seat("conversation.chat.node"),
    ),
    (
        "conversation.user.text.node",
        DshSeat::Seat("conversation.chat.node"),
    ),
    (
        "tool.call.toolview",
        DshSeat::Seat("conversation.chat.node"),
    ),
    ("conversation.view", DshSeat::Seat("conversation.chat.node")),
    (
        "conversation.input.dock",
        DshSeat::Seat("conversation.composer.dock"),
    ),
    (
        "conversation.input.overlay",
        DshSeat::Seat("conversation.composer.dock"),
    ),
    (
        "conversation.input.right",
        DshSeat::Seat("conversation.composer.dock"),
    ),
    (
        "conversation.composer.dock",
        DshSeat::Seat("conversation.composer.dock"),
    ),
    ("sidebar.right.pane.tab", DshSeat::Seat("workpane.panel")),
    (
        "sidebar.right.pane.tab.title",
        DshSeat::Seat("workpane.panel"),
    ),
    ("shell.overlay", DshSeat::Seat("workpane.panel")),
    ("main", DshSeat::Seat("workpane.panel")),
    ("main.conversation", DshSeat::Seat("workpane.panel")),
    ("main.page-menu", DshSeat::Seat("workpane.panel")),
    ("sidebar.panellist", DshSeat::Seat("sidebar.section")),
    ("sidebar.channels", DshSeat::Seat("sidebar.section")),
    ("sidebar.workspaces", DshSeat::Seat("sidebar.section")),
    ("sidebar.footer.action", DshSeat::Seat("sidebar.section")),
    (
        "sidebar.session.row.leading",
        DshSeat::Seat("sidebar.section"),
    ),
    (
        "sidebar.workspaces.session.row.action",
        DshSeat::Seat("sidebar.section"),
    ),
    (
        "conversation.session.header.actions",
        DshSeat::Seat("command.row"),
    ),
    (
        "conversation.session.header.lineage",
        DshSeat::Seat("command.row"),
    ),
    (
        "conversation.session.header.utilities",
        DshSeat::Seat("command.row"),
    ),
    ("contextMenu.icon", DshSeat::Unsupported("no ADE seat yet")),
];

// ---------------------------------------------------------------------------
// Response shapes
// ---------------------------------------------------------------------------

#[derive(Debug, Serialize)]
pub(super) struct PluginInventorySummary {
    pub(super) skills: usize,
    pub(super) mcp_servers: usize,
    pub(super) stdio_mcp_servers: usize,
    pub(super) remote_mcp_servers: usize,
    pub(super) commands: usize,
    pub(super) agents: usize,
    pub(super) hooks: usize,
    pub(super) lsp: usize,
    pub(super) native: usize,
    pub(super) filesystem_roots: Vec<String>,
    pub(super) network_hosts: Vec<String>,
    pub(super) lifecycle_mutation: bool,
}

#[derive(Debug, Serialize)]
pub(super) struct PluginDiagnosticEntry {
    pub(super) level: &'static str,
    pub(super) code: String,
    pub(super) message: String,
    pub(super) path: Option<String>,
}

#[derive(Debug, Serialize)]
pub(super) struct PluginSummaryEntry {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) display_name: Option<String>,
    pub(super) icon: Option<String>,
    pub(super) author: Option<String>,
    pub(super) homepage: Option<String>,
    pub(super) platforms: Vec<String>,
    pub(super) version: String,
    pub(super) description: Option<String>,
    pub(super) scope: &'static str,
    pub(super) origin: &'static str,
    pub(super) path: String,
    pub(super) state: &'static str,
    pub(super) enabled: bool,
    pub(super) trust_status: &'static str,
    pub(super) active: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) native_service_state: Option<&'static str>,
    pub(super) approved_by: Option<PluginApprover>,
    pub(super) enabled_by: Option<PluginApprover>,
    pub(super) cohort: PluginCohort,
    pub(super) outside_reach: bool,
    pub(super) host_services: Vec<PluginHostServiceEntry>,
    pub(super) compatibility: &'static str,
    pub(super) inventory: PluginInventorySummary,
    pub(super) content_hash: String,
    pub(super) capability_hash: String,
    pub(super) state_generation: u64,
    pub(super) diagnostics: Vec<PluginDiagnosticEntry>,
}

#[derive(Debug, Serialize)]
pub(super) struct PluginHostServiceEntry {
    pub(super) service: &'static str,
    pub(super) state: HostServiceWireState,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) withheld_by: Vec<ReviewPeer>,
}

#[derive(Debug, Serialize)]
pub(super) struct PluginsResponse {
    pub(super) workspace: String,
    pub(super) plugins: Vec<PluginSummaryEntry>,
    pub(super) registry_diagnostics: Vec<PluginDiagnosticEntry>,
    pub(super) validation_clean: bool,
}

/// One reviewed-plugin MCP server in the trust-review payload. Environment
/// and header maps expose only key names; URLs expose only their network
/// authority. Command and argument text remain the bundle's declared launch
/// instructions for review, so bundles should pass credentials through env.
#[derive(Debug, Serialize)]
pub(super) struct PluginMcpServerReview {
    pub(super) name: String,
    pub(super) kind: &'static str,
    pub(super) command: Option<String>,
    pub(super) args: Vec<String>,
    pub(super) url: Option<String>,
    pub(super) env_keys: Vec<String>,
    pub(super) header_keys: Vec<String>,
}

#[derive(Debug, Serialize)]
pub(super) struct PluginSkillReview {
    pub(super) name: String,
    pub(super) description: String,
}

/// The capability review a human approves (or rejects) before trusting a
/// bundle. Structured so a GUI renders it without parsing prose.
#[derive(Debug, Serialize)]
pub(super) struct PluginReviewPayload {
    /// Confirmation token binding a trust call to this exact content and
    /// capability set (`POST .../trust {"token": ...}`).
    pub(super) token: String,
    pub(super) capabilities: Vec<&'static str>,
    pub(super) unsupported_capabilities: Vec<&'static str>,
    pub(super) filesystem_roots: Vec<String>,
    pub(super) network_hosts: Vec<String>,
    pub(super) lifecycle_mutation: bool,
    pub(super) mcp_servers: Vec<PluginMcpServerReview>,
    pub(super) skills: Vec<PluginSkillReview>,
    pub(super) commands: Vec<String>,
    pub(super) agents: Vec<String>,
    pub(super) hooks: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) host_services: Option<codewhale_plugins::host_services::HostServiceReview>,
}

#[derive(Debug, Serialize)]
pub(super) struct PluginDetailResponse {
    #[serde(flatten)]
    pub(super) summary: PluginSummaryEntry,
    pub(super) repository: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) installed_from: Option<String>,
    pub(super) license: Option<String>,
    pub(super) keywords: Vec<String>,
    pub(super) staged: bool,
    pub(super) reviewed_at: Option<String>,
    pub(super) review_history: Vec<PluginReviewEntry>,
    pub(super) review: PluginReviewPayload,
    pub(super) ui_slots: Vec<PluginUiSlotDeclaration>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) ui_slots_unavailable: Option<PluginUiSlotsUnavailable>,
}

#[derive(Debug, Serialize)]
pub(super) struct PluginUiSlotDeclaration {
    pub(super) slot: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) dsh_slot: Option<String>,
}

#[derive(Debug, Serialize)]
pub(super) struct PluginUiSlotsUnavailable {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) code: Option<&'static str>,
    pub(super) message: String,
}

#[derive(Debug, Serialize)]
pub(super) struct PluginMutationResponse {
    pub(super) outcome: &'static str,
    pub(super) name: String,
    pub(super) path: Option<String>,
    pub(super) content_hash: Option<String>,
    pub(super) note: Option<&'static str>,
    /// Fresh post-mutation state of the affected bundle, when it still
    /// exists (uninstall removes it).
    pub(super) plugin: Option<PluginSummaryEntry>,
}

#[derive(Debug, Serialize)]
pub(super) struct PluginActionResponse {
    pub(super) name: String,
    pub(super) action: &'static str,
    pub(super) state: &'static str,
    pub(super) note: Option<&'static str>,
}

#[derive(Debug, Serialize)]
pub(super) struct PluginUiBridge {
    pub(super) kind: &'static str,
    pub(super) dsh_version: String,
    pub(super) compatibility_digest: String,
}

#[derive(Debug, Serialize)]
pub(super) struct PluginUiSlotResponse {
    pub(super) slot: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) dsh_slot: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) bridge: Option<PluginUiBridge>,
    pub(super) base: String,
    pub(super) entry: String,
    pub(super) revision: String,
}

#[derive(Debug)]
enum UiFileError {
    Missing,
    TooLarge,
    Invalid(String),
    Internal(String),
}

// ---------------------------------------------------------------------------
// Request shapes
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
pub(super) struct InstallPluginRequest {
    /// Install spec accepted by `PluginInstallSource::parse`: a local path
    /// (plain or `path:<dir>`), `github:owner/repo`, or an HTTPS tarball URL.
    pub(super) source: String,
    /// When present, the install is refused (and rolled back) unless the
    /// installed tree matches this reviewed content hash.
    #[serde(default)]
    pub(super) expected_content_hash: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(super) struct PluginUiQuery {
    pub(super) slot: Option<String>,
    pub(super) dsh_slot: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(super) struct DshPreviewRequest {
    /// DeepSeek Harness bundle package directory; relative paths resolve
    /// against the workspace.
    pub(super) path: String,
}

#[derive(Debug, Serialize)]
pub(super) struct DshPreviewResponse {
    /// Pass to `POST /v1/apps/plugins/install` as `source`, with
    /// `content_hash` as `expected_content_hash`, to install exactly this
    /// reviewed bundle.
    pub(super) install_source: String,
    pub(super) content_hash: String,
    pub(super) conversion: codewhale_plugins::install::dsh::DshConversion,
}

#[derive(Debug, Deserialize)]
pub(super) struct TrustPluginRequest {
    /// Review token from `GET /v1/apps/plugins/{selector}`. Required: trust
    /// is an explicit confirmation bound to both SHA-256 receipts.
    pub(super) token: String,
    #[serde(default)]
    pub(super) host_services_token: Option<String>,
    #[serde(flatten)]
    pub(super) expected: PluginExpectation,
}

#[derive(Debug, Default, Deserialize)]
pub(super) struct PluginExpectation {
    #[serde(default)]
    pub(super) expected_content_hash: Option<String>,
    #[serde(default)]
    pub(super) expected_state_generation: Option<u64>,
}

impl PluginExpectation {
    fn from_body(body: Option<Json<Self>>) -> Self {
        body.map(|Json(expected)| expected).unwrap_or_default()
    }

    fn check(
        &self,
        registry: &codewhale_plugins::PluginRegistry,
        selector: &str,
    ) -> Result<(), ApiError> {
        if self.expected_content_hash.is_none() && self.expected_state_generation.is_none() {
            return Ok(());
        }
        let current = registry.get(selector).is_some_and(|plugin| {
            self.expected_content_hash
                .as_deref()
                .is_none_or(|hash| hash == plugin.content_hash)
                && self
                    .expected_state_generation
                    .is_none_or(|generation| generation == plugin.state_generation)
        });
        if current {
            Ok(())
        } else {
            Err(plugin_changed(selector))
        }
    }
}

fn plugin_changed(selector: &str) -> ApiError {
    ApiError::conflict(format!(
        "plugin '{selector}' changed after it was reviewed; reload its detail before changing it"
    ))
    .with_code("plugin_changed")
}

#[derive(Debug, Deserialize)]
pub(super) struct AddMarketplaceRequest {
    pub(super) name: String,
    /// LOCAL catalog document path (kimi/claude/codex/dsh/codewhale format,
    /// auto-detected). Never fetched over the network.
    pub(super) path: String,
}

#[derive(Debug, Deserialize)]
pub(super) struct InstallMarketplaceCandidateRequest {
    pub(super) candidate: String,
}

// ---------------------------------------------------------------------------
// Shared helpers
// ---------------------------------------------------------------------------

fn registry_for_state(state: &RuntimeApiState) -> Arc<codewhale_plugins::PluginRegistry> {
    state
        .plugin_discovery
        .registry_for_workspace(&state.workspace)
}

fn diagnostic_entry(diagnostic: &PluginDiagnostic) -> PluginDiagnosticEntry {
    PluginDiagnosticEntry {
        level: match diagnostic.level {
            PluginDiagnosticLevel::Warning => "warning",
            PluginDiagnosticLevel::Error => "error",
        },
        code: diagnostic.code.to_string(),
        message: diagnostic.message.clone(),
        path: diagnostic.path.as_ref().map(|p| p.display().to_string()),
    }
}

fn inventory_summary(plugin: &LoadedPlugin) -> PluginInventorySummary {
    let inventory = &plugin.inventory;
    PluginInventorySummary {
        skills: inventory.skills,
        mcp_servers: inventory.mcp_servers,
        stdio_mcp_servers: inventory.stdio_mcp_servers,
        remote_mcp_servers: inventory.remote_mcp_servers,
        commands: inventory.commands,
        agents: inventory.agents,
        hooks: inventory.hooks,
        lsp: inventory.lsp,
        native: inventory.native,
        filesystem_roots: inventory.filesystem_roots.clone(),
        network_hosts: inventory.network_hosts.clone(),
        lifecycle_mutation: inventory.lifecycle_mutation,
    }
}

fn summary_host_services(
    plugin: &LoadedPlugin,
    registry: Option<&codewhale_plugins::PluginRegistry>,
) -> Vec<PluginHostServiceEntry> {
    if let Some(review) = registry.and_then(|reg| match plugin.approved_by.as_ref() {
        Some(approver) => reg.host_service_review_for(plugin.id.as_str(), approver),
        None => reg.host_service_review(plugin.id.as_str()),
    }) {
        return review
            .lines
            .into_iter()
            .map(|line| {
                let state = host_service_wire_state(&plugin.host_services, &line);
                let withheld_by = if state == HostServiceWireState::CanUse {
                    line.withheld_by
                } else {
                    Vec::new()
                };
                PluginHostServiceEntry {
                    service: line.service.name(),
                    state,
                    withheld_by,
                }
            })
            .collect();
    }
    plugin
        .inventory
        .host_services
        .iter()
        .copied()
        .map(|service| PluginHostServiceEntry {
            service: service.name(),
            state: if offered(service) && plugin.host_services.contains(&service) {
                HostServiceWireState::CanUse
            } else {
                HostServiceWireState::NotOffered
            },
            withheld_by: Vec::new(),
        })
        .collect()
}

fn needs_native_review(plugin: &LoadedPlugin) -> bool {
    codewhale_plugins::builtin::is_bundled_agent_teams(plugin.scope, plugin.name())
        && plugin.trusted()
        && plugin.approved_by.is_none()
        && plugin.inventory.native > 0
}

fn plugin_summary(
    plugin: &LoadedPlugin,
    registry: Option<&codewhale_plugins::PluginRegistry>,
) -> PluginSummaryEntry {
    let needs_native_review = needs_native_review(plugin);
    PluginSummaryEntry {
        id: plugin.id.as_str().to_string(),
        name: plugin.name().to_string(),
        display_name: plugin.manifest.plugin.display_name.clone(),
        icon: plugin.manifest.plugin.icon.clone(),
        author: plugin.manifest.plugin.author.clone(),
        homepage: plugin.manifest.plugin.homepage.clone(),
        platforms: plugin
            .manifest
            .when
            .as_ref()
            .and_then(|when| when.os.clone())
            .unwrap_or_default(),
        version: plugin.manifest.plugin.version.clone(),
        description: plugin.manifest.plugin.description.clone(),
        scope: plugin.scope.as_str(),
        origin: plugin.origin.as_str(),
        path: plugin.canonical_root.display().to_string(),
        state: if needs_native_review {
            "disabled"
        } else {
            plugin.state_label()
        },
        enabled: plugin.enabled && !needs_native_review,
        trust_status: if needs_native_review {
            "not-reviewed"
        } else {
            plugin.trust_status.as_str()
        },
        active: plugin.active() && !needs_native_review,
        native_service_state: (plugin.inventory.native > 0).then(|| {
            if needs_native_review {
                return "needs_review";
            }
            if !plugin.active() || !codewhale_plugins::activation::extension_host_policy_enabled() {
                return "disabled";
            }
            registry
                .and_then(|registry| registry.authority_for(plugin.id.as_str()))
                .map_or("not_started", |authority| {
                    codewhale_engine::extension_host::manager().native_service_state(&authority)
                })
        }),
        approved_by: plugin.approved_by.clone(),
        enabled_by: plugin.enabled_by.clone(),
        cohort: cohort_of(plugin.approved_by.as_ref()),
        outside_reach: plugin.outside_reach,
        host_services: summary_host_services(plugin, registry),
        compatibility: plugin.compatibility().as_str(),
        inventory: inventory_summary(plugin),
        content_hash: plugin.content_hash.clone(),
        capability_hash: plugin.capability_hash.clone(),
        state_generation: plugin.state_generation,
        diagnostics: plugin.diagnostics.iter().map(diagnostic_entry).collect(),
    }
}

fn mcp_server_review(
    name: &str,
    cfg: &codewhale_mcp::config::McpServerConfig,
) -> PluginMcpServerReview {
    let mut env_keys: Vec<String> = cfg.env.keys().cloned().collect();
    env_keys.sort();
    let mut header_keys: Vec<String> = cfg.headers.keys().cloned().collect();
    header_keys.sort();
    PluginMcpServerReview {
        name: name.to_string(),
        kind: if cfg.url.is_some() { "remote" } else { "stdio" },
        command: cfg.command.clone(),
        args: cfg.args.clone(),
        url: cfg
            .url
            .as_deref()
            .map(codewhale_config::structural_url_authority),
        env_keys,
        header_keys,
    }
}

async fn component_names(
    paths: &[std::path::PathBuf],
    extension: Option<&str>,
    lowercase: bool,
) -> Vec<String> {
    codewhale_plugins::runtime::component_file_names(paths, extension, lowercase, 512)
        .await
        .0
}

async fn review_payload(
    plugin: &LoadedPlugin,
    registry: Option<&codewhale_plugins::PluginRegistry>,
) -> PluginReviewPayload {
    let mut mcp_servers: Vec<_> = plugin
        .manifest
        .mcp_servers
        .as_ref()
        .map(|servers| {
            servers
                .iter()
                .map(|(name, cfg)| mcp_server_review(name, cfg))
                .collect()
        })
        .unwrap_or_default();
    mcp_servers.sort_by(|a, b| a.name.cmp(&b.name));
    let commands = component_names(&plugin.components.commands, Some("md"), true).await;
    let agents = component_names(&plugin.components.agents, Some("toml"), false).await;
    let hooks = component_names(&plugin.components.hooks, None, false).await;
    let mut skills: Vec<_> = plugin
        .skill_snapshots
        .iter()
        .map(|skill| PluginSkillReview {
            name: skill.name.clone(),
            description: skill.description.clone(),
        })
        .collect();
    skills.sort_by(|a, b| a.name.cmp(&b.name));

    let host_services = registry
        .and_then(|reg| {
            reg.host_service_review_for(plugin.name(), &PluginApprover::person(PersonVia::App))
        })
        .filter(|review| !review.lines.is_empty());

    PluginReviewPayload {
        token: plugin.review_token(),
        capabilities: plugin.inventory.supported_labels(),
        unsupported_capabilities: plugin.inventory.unsupported_labels(),
        filesystem_roots: plugin.inventory.filesystem_roots.clone(),
        network_hosts: plugin.inventory.network_hosts.clone(),
        lifecycle_mutation: plugin.inventory.lifecycle_mutation,
        mcp_servers,
        skills,
        commands,
        agents,
        hooks,
        host_services,
    }
}

async fn plugin_detail(
    plugin: &LoadedPlugin,
    registry: Option<&codewhale_plugins::PluginRegistry>,
) -> PluginDetailResponse {
    let installed_from = if plugin.scope == PluginScope::User {
        let bundle_root = plugin.canonical_root.clone();
        tokio::task::spawn_blocking(move || {
            codewhale_plugins::install::installed_from(&bundle_root)
        })
        .await
        .ok()
        .flatten()
    } else {
        None
    };
    PluginDetailResponse {
        summary: plugin_summary(plugin, registry),
        repository: plugin.manifest.plugin.repository.clone(),
        installed_from,
        license: plugin.manifest.plugin.license.clone(),
        keywords: plugin.manifest.plugin.keywords.clone(),
        staged: plugin.staged_root.is_some(),
        reviewed_at: plugin.reviewed_at.clone(),
        review_history: plugin.review_history.clone(),
        review: review_payload(plugin, registry).await,
        ui_slots: Vec::new(),
        ui_slots_unavailable: None,
    }
}

fn find_plugin(state: &RuntimeApiState, selector: &str) -> Result<LoadedPlugin, ApiError> {
    registry_for_state(state)
        .get(selector)
        .cloned()
        .ok_or_else(|| ApiError::not_found(format!("plugin '{selector}' not found")))
}

fn ui_relative_path(raw: &str) -> Result<PathBuf, &'static str> {
    let raw = raw.strip_prefix("./").unwrap_or(raw);
    if raw.is_empty() {
        return Err("it is empty");
    }
    if raw.starts_with('/') || raw.contains('\\') {
        return Err("it must be a relative path without backslashes");
    }
    if raw.contains('\0') {
        return Err("it contains a NUL byte");
    }
    let mut relative = PathBuf::new();
    for component in FsPath::new(raw).components() {
        match component {
            std::path::Component::Normal(part) => relative.push(part),
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => return Err("it must not contain '..'"),
            std::path::Component::RootDir | std::path::Component::Prefix(_) => {
                return Err("it must be relative");
            }
        }
    }
    if relative.as_os_str().is_empty() {
        return Err("it is empty");
    }
    Ok(relative)
}

fn ui_relative_display(relative: &FsPath) -> String {
    relative
        .components()
        .filter_map(|component| match component {
            std::path::Component::Normal(part) => Some(part.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("/")
}

fn ui_client_entry(manifest: &Value) -> Option<String> {
    let export = manifest.get("exports")?.get("./client")?;
    match export {
        Value::String(target) => Some(target.clone()),
        Value::Object(targets) => ["import", "default", "."]
            .iter()
            .find_map(|key| targets.get(*key).and_then(Value::as_str))
            .map(str::to_string),
        _ => None,
    }
}

fn ui_content_type(path: &FsPath) -> &'static str {
    match path
        .extension()
        .and_then(std::ffi::OsStr::to_str)
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("js" | "mjs" | "cjs") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("json") => "application/json; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("gif") => "image/gif",
        Some("ico") => "image/x-icon",
        Some("woff") => "font/woff",
        Some("woff2") => "font/woff2",
        Some("ttf") => "font/ttf",
        _ => "application/octet-stream",
    }
}

fn is_dsh_static_ui_asset(path: &FsPath) -> bool {
    let ext = path
        .extension()
        .and_then(std::ffi::OsStr::to_str)
        .map(str::to_ascii_lowercase);
    match ext.as_deref() {
        Some(
            "css" | "svg" | "png" | "jpg" | "jpeg" | "webp" | "gif" | "ico" | "woff" | "woff2"
            | "ttf",
        ) => true,
        Some("json") => !matches!(
            path.file_name().and_then(std::ffi::OsStr::to_str),
            Some("package.json" | "CONVERSION.json")
        ),
        _ => false,
    }
}

fn ui_asset_response(bytes: Vec<u8>, content_type: &'static str) -> Response {
    let mut response = Response::new(Body::from(bytes));
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    if content_type == "image/svg+xml" {
        headers.insert(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static("default-src 'none'; style-src 'unsafe-inline'; sandbox"),
        );
    } else {
        headers.insert(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static("default-src 'none'; sandbox"),
        );
    }
    response
}

#[derive(Clone)]
struct PluginUiGrant {
    service: Arc<tokio::sync::OnceCell<PluginRouteService>>,
    selector: String,
    authority: codewhale_config::PluginAuthority,
    state_file: Option<Arc<std::fs::File>>,
    root: PathBuf,
    root_file: Arc<std::fs::File>,
    ui_prefix: PathBuf,
    file_hashes: Arc<BTreeMap<PathBuf, String>>,
    expires: std::time::Instant,
    dsh: Option<Arc<DshServed>>,
}

struct PluginRouteService {
    _attachment: codewhale_engine::extension_host::HostAttachment,
    _expiry_cancel: tokio::sync::oneshot::Sender<()>,
}

struct DshClosure {
    package: String,
    entry: String,
    files: BTreeMap<String, String>,
    imports: BTreeMap<String, BTreeMap<String, Option<String>>>,
    host_provided: Vec<String>,
}

struct DshServed {
    closure: DshClosure,
}

#[derive(Default)]
pub(super) struct PluginUiGrants {
    entries: parking_lot::Mutex<HashMap<String, PluginUiGrant>>,
}

impl PluginUiGrants {
    fn insert(&self, grant: PluginUiGrant) -> String {
        let mut entries = self.entries.lock();
        let now = std::time::Instant::now();
        entries.retain(|_, value| value.expires > now);
        if entries.len() >= 256
            && let Some(oldest) = entries
                .iter()
                .min_by_key(|(_, value)| value.expires)
                .map(|(key, _)| key.clone())
        {
            entries.remove(&oldest);
        }
        loop {
            let revision = format!("\"{}\"", uuid::Uuid::new_v4());
            if !entries.contains_key(&revision) {
                entries.insert(revision.clone(), grant);
                return revision;
            }
        }
    }

    fn revoke_selector(&self, selector: &str) {
        self.entries
            .lock()
            .retain(|_, value| value.selector != selector);
    }

    fn get(&self, revision: &str) -> Option<PluginUiGrant> {
        let mut entries = self.entries.lock();
        let now = std::time::Instant::now();
        entries.retain(|_, value| value.expires > now);
        entries.get(revision).cloned()
    }
}

fn ui_file_refusal(plugin: &LoadedPlugin, display: &str, error: UiFileError) -> ApiError {
    match error {
        UiFileError::Missing => ApiError::not_found(format!(
            "plugin '{}' has no staged file '{display}'",
            plugin.name()
        ))
        .with_code("plugin_ui_file_not_reviewed"),
        UiFileError::TooLarge => ApiError::payload_too_large(format!(
            "plugin '{}' file '{display}' exceeds the 8 MiB plugin UI limit",
            plugin.name()
        )),
        UiFileError::Invalid(reason) => ApiError::bad_request(format!(
            "plugin '{}' file '{display}' is not a readable staged file: {reason}",
            plugin.name()
        )),
        UiFileError::Internal(reason) => ApiError::internal(format!(
            "plugin '{}' file '{display}' could not be read: {reason}",
            plugin.name()
        )),
    }
}

fn ui_root_matches(grant: &PluginUiGrant) -> Result<(), UiFileError> {
    let metadata = std::fs::symlink_metadata(&grant.root)
        .map_err(|error| UiFileError::Internal(error.to_string()))?;
    if !metadata.is_dir() || codewhale_util::path_identity::metadata_is_link_or_reparse(&metadata) {
        return Err(UiFileError::Invalid("the staged root changed".into()));
    }
    let (canonical, current) = codewhale_util::workspace_dir::open_workspace_directory(&grant.root)
        .map_err(|error| UiFileError::Internal(error.to_string()))?;
    if canonical != grant.root
        || !codewhale_util::files::same_file(&grant.root_file, &current)
            .map_err(|error| UiFileError::Internal(error.to_string()))?
    {
        return Err(UiFileError::Invalid("the staged root changed".into()));
    }
    Ok(())
}

fn verified_ui_file(grant: &PluginUiGrant, relative: &FsPath) -> Result<Vec<u8>, UiFileError> {
    let expected = grant
        .file_hashes
        .get(relative)
        .ok_or(UiFileError::Missing)?;
    ui_root_matches(grant)?;
    let file = codewhale_util::fs_confined::open_read(&grant.root, &grant.root.join(relative))
        .map_err(|error| match error.kind() {
            std::io::ErrorKind::NotFound => UiFileError::Missing,
            _ => UiFileError::Invalid(error.to_string()),
        })?;
    let metadata = file
        .metadata()
        .map_err(|error| UiFileError::Internal(error.to_string()))?;
    if metadata.len() > PLUGIN_UI_MAX_BYTES {
        return Err(UiFileError::TooLarge);
    }
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    file.take(PLUGIN_UI_MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| UiFileError::Internal(error.to_string()))?;
    if bytes.len() as u64 > PLUGIN_UI_MAX_BYTES {
        return Err(UiFileError::TooLarge);
    }
    let mut hash = Sha256::new();
    hash.update(b"codewhale-plugin-file-bytes-v1\0");
    hash.update(&bytes);
    let actual = hash
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    if actual != *expected {
        return Err(UiFileError::Invalid(
            "the file no longer matches its reviewed bytes".into(),
        ));
    }
    ui_root_matches(grant)?;
    Ok(bytes)
}

fn admit_ui_grant(
    state: &RuntimeApiState,
    grant: &PluginUiGrant,
) -> Result<Arc<codewhale_plugins::PluginRegistry>, ApiError> {
    if grant.expires <= std::time::Instant::now() {
        return Err(ui_stale_revision());
    }
    let registry = registry_for_state(state);
    if !registry
        .get(&grant.selector)
        .is_some_and(LoadedPlugin::active)
        || registry.authority_for(&grant.selector).as_ref() != Some(&grant.authority)
    {
        return Err(ui_stale_revision());
    }
    codewhale_plugins::registry::capture_plugin_state_authority(
        &grant.authority,
        grant.state_file.as_deref(),
    )
    .map_err(|_| ui_stale_revision())?;
    ui_root_matches(grant).map_err(|_| ui_stale_revision())?;
    Ok(registry)
}

fn valid_dsh_slot_key(key: &str) -> bool {
    let mut chars = key.chars();
    key.len() <= 128
        && chars
            .next()
            .is_some_and(|first| first.is_ascii_alphanumeric())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

fn ui_stale_revision() -> ApiError {
    ApiError {
        status: StatusCode::PRECONDITION_FAILED,
        message: "plugin UI authorization has expired or changed; reopen the plugin".into(),
        code: None,
    }
}

struct PreparedPluginUi {
    entry: String,
    dsh_slot: Option<String>,
    bridge: Option<PluginUiBridge>,
    grant: PluginUiGrant,
}

fn seat_not_admitted(plugin: &LoadedPlugin, seat: &str, dsh_slot: Option<&str>) -> ApiError {
    let key = dsh_slot
        .map(|key| format!(" key '{key}'"))
        .unwrap_or_default();
    ApiError::not_found(format!(
        "plugin '{}' has no admitted client for seat '{seat}'{key}",
        plugin.name()
    ))
    .with_code("plugin_ui_seat_not_admitted")
}

fn ui_unsupported(message: impl Into<String>) -> ApiError {
    ApiError::bad_request(message).with_code("plugin_ui_unsupported")
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn dsh_client_closure(conversion: &Value) -> Option<DshClosure> {
    let closure = conversion
        .get("client_closures")?
        .as_array()?
        .iter()
        .find(|closure| closure.get("root").and_then(Value::as_str) == Some(""))?;
    let files = closure
        .get("files")?
        .as_object()?
        .iter()
        .map(|(path, hash)| Some((path.clone(), hash.as_str()?.to_string())))
        .collect::<Option<BTreeMap<_, _>>>()?;
    let entry = closure.get("entry")?.as_str()?.to_string();
    if !files.contains_key(&entry) {
        return None;
    }
    let imports: BTreeMap<String, BTreeMap<String, Option<String>>> =
        serde_json::from_value(closure.get("imports")?.clone()).ok()?;
    for (from, edges) in &imports {
        if !files.contains_key(from)
            || edges
                .values()
                .flatten()
                .any(|target| !files.contains_key(target))
        {
            return None;
        }
    }
    Some(DshClosure {
        package: closure
            .get("package")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        entry,
        files,
        imports,
        host_provided: closure
            .get("host_provided")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| item.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default(),
    })
}

fn verify_dsh_closure(
    grant: &PluginUiGrant,
    closure: &DshClosure,
) -> Result<Vec<(String, Vec<u8>)>, UiFileError> {
    let mut verified = Vec::with_capacity(closure.files.len());
    for (path, expected) in &closure.files {
        let relative = ui_relative_path(path)
            .map_err(|reason| UiFileError::Invalid(format!("closure file '{path}': {reason}")))?;
        let bytes = verified_ui_file(grant, &relative)?;
        if sha256_hex(&bytes) != *expected {
            return Err(UiFileError::Invalid(format!(
                "closure file '{path}' no longer matches its reviewed hash"
            )));
        }
        verified.push((path.clone(), bytes));
    }
    Ok(verified)
}

fn has_esm_syntax(text: &str) -> bool {
    text.contains("import.meta")
        || text.lines().any(|line| {
            let line = line.trim_start();
            [
                "import ", "import{", "import\"", "import'", "export ", "export{", "export*",
            ]
            .iter()
            .any(|prefix| line.starts_with(prefix))
        })
}

fn dsh_closure_unsupported(closure: &DshClosure, verified: &[(String, Vec<u8>)]) -> Option<String> {
    let missing: Vec<&str> = closure
        .host_provided
        .iter()
        .map(String::as_str)
        .filter(|module| !DSH_FRAME_MODULES.contains(module))
        .take(5)
        .collect();
    if !missing.is_empty() {
        return Some(format!(
            "this DSH client requires modules the plugin frame does not provide yet: {}",
            missing.join(", ")
        ));
    }
    for (path, bytes) in verified {
        let Ok(text) = std::str::from_utf8(bytes) else {
            return Some(format!("closure file '{path}' is not UTF-8 text"));
        };
        if path.ends_with(".json") {
            if serde_json::from_str::<Value>(text).is_err() {
                return Some(format!("closure file '{path}' is not valid JSON"));
            }
        } else if has_esm_syntax(text) {
            return Some(format!(
                "closure file '{path}' uses ES module syntax; only CommonJS closures are served"
            ));
        }
    }
    None
}

fn quoted_in(text: &str, key: &str) -> bool {
    ['"', '\'', '`']
        .iter()
        .any(|quote| text.contains(&format!("{quote}{key}{quote}")))
}

fn declared_dsh_keys(verified: &[(String, Vec<u8>)]) -> Vec<&'static (&'static str, DshSeat)> {
    let texts: Vec<String> = verified
        .iter()
        .filter(|(path, _)| path.rsplit('/').next() != Some("package.json"))
        .map(|(_, bytes)| String::from_utf8_lossy(bytes).into_owned())
        .collect();
    DSH_SEAT_TABLE
        .iter()
        .filter(|(key, _)| texts.iter().any(|text| quoted_in(text, key)))
        .collect()
}

fn admit_dsh_seat(
    plugin: &LoadedPlugin,
    seat: &str,
    requested: Option<&str>,
    declared: &[&'static (&'static str, DshSeat)],
) -> Result<String, ApiError> {
    if let Some(key) = requested {
        let Some((_, mapped)) = declared.iter().find(|(name, _)| *name == key) else {
            return Err(seat_not_admitted(plugin, seat, requested));
        };
        return match mapped {
            DshSeat::Unsupported(reason) => Err(ApiError {
                status: StatusCode::UNPROCESSABLE_ENTITY,
                message: format!(
                    "plugin '{}' declares '{key}', which has no Codewhale seat: {reason}",
                    plugin.name()
                ),
                code: Some("plugin_ui_seat_unsupported"),
            }),
            DshSeat::Seat(mapped_seat) if *mapped_seat == seat => Ok(key.to_string()),
            DshSeat::Seat(_) => Err(seat_not_admitted(plugin, seat, requested)),
        };
    }
    let mut on_seat = declared.iter().filter_map(|(name, mapped)| match mapped {
        DshSeat::Seat(mapped_seat) if *mapped_seat == seat => Some(*name),
        _ => None,
    });
    match (on_seat.next(), on_seat.next()) {
        (None, _) => Err(seat_not_admitted(plugin, seat, None)),
        (Some(key), None) => Ok(key.to_string()),
        (Some(_), Some(_)) => Err(ApiError::bad_request(format!(
            "plugin '{}' admits more than one client key on seat '{seat}'; pass dsh_slot",
            plugin.name()
        ))
        .with_code("plugin_ui_dsh_slot_required")),
    }
}

fn dsh_bridge() -> Result<PluginUiBridge, ApiError> {
    let receipt: Value = serde_json::from_slice(codewhale_plugins::activation::DSH_COMPATIBILITY)
        .map_err(|_| {
        ApiError::internal("the pinned DSH compatibility receipt is unreadable")
    })?;
    let version = receipt
        .get("target_dsh_version")
        .and_then(Value::as_str)
        .ok_or_else(|| ApiError::internal("the pinned DSH compatibility receipt has no version"))?;
    Ok(PluginUiBridge {
        kind: "dsh-client",
        dsh_version: version.to_string(),
        compatibility_digest: sha256_hex(codewhale_plugins::activation::DSH_COMPATIBILITY),
    })
}

const DSH_BOOTSTRAP_HEAD: &str = r#""use strict";
(function () {
  var files = {
"#;

const DSH_BOOTSTRAP_TAIL: &str = r#"  var cache = Object.create(null);
  var hostRequire = null;
  function load(path) {
    if (Object.prototype.hasOwnProperty.call(cache, path)) return cache[path].exports;
    var module = { exports: {} };
    cache[path] = module;
    files[path].call(module.exports, module, module.exports, makeRequire(path));
    return module.exports;
  }
  function makeRequire(from) {
    return function (id) {
      var edges = imports[from];
      if (typeof id !== "string" || !edges || !Object.prototype.hasOwnProperty.call(edges, id)) {
        throw new Error("the plugin client requires an undeclared module: " + id);
      }
      var resolved = edges[id];
      if (resolved !== null) return load(resolved);
      if (hosts.indexOf(id) < 0) throw new Error("the plugin client requires an undeclared host service: " + id);
      return hostRequire(id);
    };
  }
  window.__ModuleLoader__.load({
    id: PLUGIN_ID,
    factory: function (require) {
      hostRequire = require;
      return load(ENTRY);
    }
  });
})();
"#;

fn dsh_bootstrap(
    selector: &str,
    closure: &DshClosure,
    verified: &[(String, Vec<u8>)],
) -> Result<Vec<u8>, UiFileError> {
    let quote = |text: &str| {
        serde_json::to_string(text).map_err(|error| UiFileError::Internal(error.to_string()))
    };
    let mut out = String::from(DSH_BOOTSTRAP_HEAD);
    for (path, bytes) in verified {
        let text = std::str::from_utf8(bytes)
            .map_err(|_| UiFileError::Invalid(format!("closure file '{path}' is not UTF-8")))?;
        out.push_str("    ");
        out.push_str(&quote(path)?);
        out.push_str(": function (module, exports, require) {\n");
        if path.ends_with(".json") {
            out.push_str("module.exports = JSON.parse(");
            out.push_str(&quote(text)?);
            out.push_str(");");
        } else {
            out.push_str(text);
        }
        out.push_str("\n},\n");
    }
    out.push_str("  };\n");
    out.push_str(&format!(
        "  var PLUGIN_ID = {};\n  var ENTRY = {};\n",
        quote(if closure.package.is_empty() {
            selector
        } else {
            &closure.package
        })?,
        quote(&closure.entry)?
    ));
    let imports = serde_json::to_string(&closure.imports)
        .map_err(|error| UiFileError::Internal(error.to_string()))?;
    let hosts = serde_json::to_string(&closure.host_provided)
        .map_err(|error| UiFileError::Internal(error.to_string()))?;
    out.push_str(&format!(
        "  var imports = JSON.parse({});\n  var hosts = JSON.parse({});\n",
        quote(&imports)?,
        quote(&hosts)?
    ));
    out.push_str(DSH_BOOTSTRAP_TAIL);
    Ok(out.into_bytes())
}

enum PluginUiSource {
    Dsh {
        closure: DshClosure,
        declared: Vec<&'static (&'static str, DshSeat)>,
    },
    Native {
        raw_entry: String,
    },
}

struct LoadedPluginUi {
    plugin: LoadedPlugin,
    grant: PluginUiGrant,
    source: PluginUiSource,
}

fn load_plugin_ui(state: &RuntimeApiState, selector: &str) -> Result<LoadedPluginUi, ApiError> {
    let registry = registry_for_state(state);
    let plugin = registry
        .get(selector)
        .cloned()
        .ok_or_else(|| ApiError::not_found(format!("plugin '{selector}' not found")))?;
    if !plugin.active() {
        return Err(ApiError::bad_request(format!(
            "plugin '{}' must be active before loading its client UI",
            plugin.name()
        )));
    }
    let staged_root = plugin.staged_root.as_ref().ok_or_else(|| {
        ApiError::bad_request(format!(
            "plugin '{}' has no staged runtime snapshot",
            plugin.name()
        ))
    })?;
    let authority = registry
        .authority_for(selector)
        .ok_or_else(|| ApiError::bad_request("plugin UI has no reviewed authority"))?;
    let state_file = codewhale_plugins::registry::capture_plugin_state_authority(&authority, None)
        .map_err(|_| ui_stale_revision())?;
    codewhale_plugins::registry::verify_plugin_authority(&authority)
        .map_err(|_| ui_stale_revision())?;
    let validated =
        codewhale_plugins::manifest::PluginManifest::validate_from_path(&authority.staged_manifest)
            .map_err(|_| ui_stale_revision())?;
    if validated.content_hash != authority.content_hash
        || validated.capability_hash != authority.capability_hash
    {
        return Err(ui_stale_revision());
    }
    let metadata = std::fs::symlink_metadata(staged_root).map_err(|_| ui_stale_revision())?;
    if !metadata.is_dir() || codewhale_util::path_identity::metadata_is_link_or_reparse(&metadata) {
        return Err(ui_stale_revision());
    }
    let (root, root_file) = codewhale_util::workspace_dir::open_workspace_directory(staged_root)
        .map_err(|_| ui_stale_revision())?;
    if root != validated.canonical_root {
        return Err(ui_stale_revision());
    }
    let mut grant = PluginUiGrant {
        service: Default::default(),
        selector: selector.to_string(),
        authority,
        state_file: state_file.map(Arc::new),
        root,
        root_file: Arc::new(root_file),
        ui_prefix: PathBuf::new(),
        file_hashes: Arc::new(validated.file_hashes),
        expires: std::time::Instant::now() + std::time::Duration::from_secs(3600),
        dsh: None,
    };
    let mut found = None;
    for candidate in ["package.json", "source/package.json"] {
        let relative = FsPath::new(candidate);
        if grant.file_hashes.contains_key(relative) {
            let bytes = verified_ui_file(&grant, relative)
                .map_err(|error| ui_file_refusal(&plugin, candidate, error))?;
            found = Some((relative.to_path_buf(), bytes));
            break;
        }
    }
    let (manifest_path, bytes) = found.ok_or_else(|| ApiError::not_found(format!("plugin '{}' declares no dsh.client UI; package.json is absent from its staged bundle and source/ directory", plugin.name())).with_code("plugin_ui_not_declared"))?;
    let manifest: Value = serde_json::from_slice(&bytes).map_err(|error| {
        ApiError::bad_request(format!(
            "plugin '{}' {} is not valid JSON: {error}",
            plugin.name(),
            ui_relative_display(&manifest_path)
        ))
    })?;
    if manifest
        .get("dsh")
        .and_then(|dsh| dsh.get("client"))
        .is_none_or(Value::is_null)
    {
        return Err(ApiError::not_found(format!("plugin '{}' declares no dsh.client UI in {}; add dsh.client and exports[\"./client\"] to expose client assets", plugin.name(), ui_relative_display(&manifest_path))).with_code("plugin_ui_not_declared"));
    }
    let conversion_path = FsPath::new("CONVERSION.json");
    let mut closure = None;
    if grant.file_hashes.contains_key(conversion_path) {
        let bytes = verified_ui_file(&grant, conversion_path)
            .map_err(|error| ui_file_refusal(&plugin, "CONVERSION.json", error))?;
        let conversion: Value = serde_json::from_slice(&bytes).map_err(|_| {
            ApiError::bad_request("plugin UI conversion report is invalid")
                .with_code("plugin_ui_unsupported")
        })?;
        if conversion.get("schema").and_then(Value::as_str)
            == Some("codewhale.plugin-conversion.v1")
            && conversion
                .pointer("/source/dialect")
                .and_then(Value::as_str)
                == Some("dsh")
        {
            closure = Some(dsh_client_closure(&conversion).ok_or_else(|| {
                ui_unsupported(
                    "this DSH client UI was not converted and is not supported by Codewhale yet",
                )
            })?);
        }
    }
    grant.ui_prefix = manifest_path
        .parent()
        .unwrap_or(FsPath::new(""))
        .to_path_buf();
    if let Some(closure) = closure {
        let verified = verify_dsh_closure(&grant, &closure)
            .map_err(|error| ui_file_refusal(&plugin, "client closure", error))?;
        if let Some(reason) = dsh_closure_unsupported(&closure, &verified) {
            return Err(ui_unsupported(format!(
                "plugin '{}': {reason}",
                plugin.name()
            )));
        }
        let declared = declared_dsh_keys(&verified);
        return Ok(LoadedPluginUi {
            plugin,
            grant,
            source: PluginUiSource::Dsh { closure, declared },
        });
    }
    let raw_entry = ui_client_entry(&manifest).unwrap_or_else(|| "client.js".into());
    Ok(LoadedPluginUi {
        plugin,
        grant,
        source: PluginUiSource::Native { raw_entry },
    })
}

fn admit_native_seat(
    plugin: &LoadedPlugin,
    seat: &str,
    dsh_slot: Option<&str>,
) -> Result<(), ApiError> {
    if seat != PLUGIN_UI_SLOT || dsh_slot.is_some() {
        return Err(seat_not_admitted(plugin, seat, dsh_slot));
    }
    Ok(())
}

fn verified_native_entry(
    plugin: &LoadedPlugin,
    grant: &PluginUiGrant,
    raw: &str,
) -> Result<PathBuf, ApiError> {
    let relative = ui_relative_path(raw).map_err(|reason| {
        ApiError::bad_request(format!(
            "plugin '{}' dsh.client entry '{raw}' is invalid: {reason}",
            plugin.name()
        ))
    })?;
    verified_ui_file(grant, &grant.ui_prefix.join(&relative))
        .map_err(|error| ui_file_refusal(plugin, &ui_relative_display(&relative), error))?;
    Ok(relative)
}

fn prepare_plugin_ui(
    state: &RuntimeApiState,
    selector: &str,
    seat: &str,
    dsh_slot: Option<&str>,
) -> Result<PreparedPluginUi, ApiError> {
    let LoadedPluginUi {
        plugin,
        mut grant,
        source,
    } = load_plugin_ui(state, selector)?;
    match source {
        PluginUiSource::Dsh { closure, declared } => {
            let key = admit_dsh_seat(&plugin, seat, dsh_slot, &declared)?;
            grant.dsh = Some(Arc::new(DshServed { closure }));
            admit_ui_grant(state, &grant)?;
            Ok(PreparedPluginUi {
                entry: DSH_BOOTSTRAP_ENTRY.to_string(),
                dsh_slot: Some(key),
                bridge: Some(dsh_bridge()?),
                grant,
            })
        }
        PluginUiSource::Native { raw_entry } => {
            admit_native_seat(&plugin, seat, dsh_slot)?;
            let relative = verified_native_entry(&plugin, &grant, &raw_entry)?;
            admit_ui_grant(state, &grant)?;
            Ok(PreparedPluginUi {
                entry: ui_relative_display(&relative),
                dsh_slot: None,
                bridge: None,
                grant,
            })
        }
    }
}

fn admitted_ui_slots(
    state: &RuntimeApiState,
    selector: &str,
) -> Result<Vec<PluginUiSlotDeclaration>, ApiError> {
    let LoadedPluginUi {
        plugin,
        grant,
        source,
    } = load_plugin_ui(state, selector)?;
    let mut slots = Vec::new();
    match &source {
        PluginUiSource::Dsh { declared, .. } => {
            for seat in PLUGIN_UI_SEATS {
                for (key, _) in declared.iter().copied() {
                    if admit_dsh_seat(&plugin, seat, Some(*key), declared).is_ok() {
                        slots.push(PluginUiSlotDeclaration {
                            slot: seat,
                            dsh_slot: Some((*key).to_string()),
                        });
                    }
                }
            }
        }
        PluginUiSource::Native { raw_entry } => {
            verified_native_entry(&plugin, &grant, raw_entry)?;
            slots.extend(
                PLUGIN_UI_SEATS
                    .into_iter()
                    .filter(|seat| admit_native_seat(&plugin, seat, None).is_ok())
                    .map(|slot| PluginUiSlotDeclaration {
                        slot,
                        dsh_slot: None,
                    }),
            );
        }
    }
    admit_ui_grant(state, &grant)?;
    Ok(slots)
}

fn plugin_ui_base(
    state: &RuntimeApiState,
    selector: &str,
    headers: &HeaderMap,
    uri: &Uri,
) -> Result<String, ApiError> {
    let raw = headers
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
        .or_else(|| uri.authority().map(Authority::as_str))
        .ok_or_else(|| {
            ApiError::bad_request(
                "plugin UI requires a loopback Host header so the sandboxed client can build an absolute asset base",
            )
        })?;
    if raw.is_empty()
        || raw.contains('@')
        || raw.contains('/')
        || raw.contains('?')
        || raw.contains('#')
        || raw.bytes().any(|byte| byte <= b' ' || byte == 0x7f)
    {
        return Err(ApiError::bad_request(
            "plugin UI Host must be a loopback authority with no credentials, path, query or fragment",
        ));
    }
    let authority: Authority = raw
        .parse()
        .map_err(|_| ApiError::bad_request("plugin UI Host is not a valid loopback authority"))?;
    if !crate::unauthenticated_guard::host_is_loopback(raw) {
        return Err(ApiError::bad_request(format!(
            "plugin UI Host '{raw}' is not a loopback host; expected 127.0.0.1, [::1] or localhost"
        )));
    }
    let port_specified = if let Some(rest) = raw.strip_prefix('[') {
        match rest.split_once(']') {
            Some((_, "")) => false,
            Some((_, after)) if after.starts_with(':') => true,
            _ => {
                return Err(ApiError::bad_request(
                    "plugin UI Host must be a loopback authority with no credentials, path, query or fragment",
                ));
            }
        }
    } else {
        raw.contains(':')
    };
    let host_port = authority.port_u16().filter(|port| *port != 0);
    if port_specified && host_port.is_none() {
        return Err(ApiError::bad_request(
            "plugin UI Host must carry a numeric listener port",
        ));
    }
    let host = authority.host();
    let host = if host.contains(':') {
        format!("[{host}]")
    } else {
        host.to_string()
    };
    let port = host_port
        .or_else(|| (state.bind_port != 0).then_some(state.bind_port))
        .ok_or_else(|| ApiError::bad_request("plugin UI Host is missing the listener port"))?;
    Ok(format!(
        "http://{host}:{port}/v1/apps/plugins/{}/ui/",
        urlencoding::encode(selector)
    ))
}

/// Execute an install/update/uninstall through the reviewed mutation
/// controller using the server's own config for network policy, then
/// invalidate the MCP pool so merged plugin servers reload on next use.
async fn run_plugin_mutation(
    state: &RuntimeApiState,
    request: PluginMutationRequest,
    expected: PluginExpectation,
) -> Result<PluginMutationResponse, PolicyOrApiError> {
    let network = {
        let config = state.config.read();
        config
            .network
            .clone()
            .map(codewhale_net::network_policy::NetworkPolicy::from)
            .unwrap_or_default()
    };
    let ctx = PluginMutationContext {
        network: &network,
        max_size: codewhale_plugins::install::DEFAULT_MAX_SIZE_BYTES,
    };
    let mut registry = (*registry_for_state(state)).clone();
    if let PluginMutationRequest::Update { selector }
    | PluginMutationRequest::Uninstall { selector } = &request
    {
        expected.check(&registry, selector)?;
    }
    let receipt = codewhale_plugins::mutation::execute(request, &ctx, &mut registry)
        .await
        .map_err(|error| {
            if error
                .downcast_ref::<codewhale_plugins::mutation::PluginInstallationChanged>()
                .is_some()
            {
                ApiError::conflict(format!("plugin mutation failed: {error:#}"))
                    .with_code("plugin_changed")
            } else if error
                .downcast_ref::<codewhale_plugins::install::PluginNameConflict>()
                .is_some()
                || error
                    .downcast_ref::<codewhale_plugins::install::PluginContentMismatch>()
                    .is_some()
                || error
                    .downcast_ref::<codewhale_plugins::install::PluginArchiveMismatch>()
                    .is_some()
            {
                ApiError::conflict(format!("plugin mutation failed: {error:#}"))
            } else {
                ApiError::internal(format!("plugin mutation failed: {error:#}"))
            }
        })?;

    // Policy outcomes are not server errors: report the blocked host with
    // the same wording the skill lifecycle API uses.
    let outcome = match &receipt.outcome {
        PluginMutationOutcome::NeedsApproval(host) => {
            return Err(PolicyOrApiError::Policy {
                message: format!(
                    "network access to '{host}' requires explicit approval; \
                     approve the host in your network policy before installing this plugin"
                ),
                code: "network_approval_required",
                host: host.clone(),
            });
        }
        PluginMutationOutcome::NetworkDenied(host) => {
            return Err(PolicyOrApiError::Policy {
                message: format!(
                    "network access to '{host}' was denied by the active network policy"
                ),
                code: "network_denied",
                host: host.clone(),
            });
        }
        PluginMutationOutcome::Installed => "installed",
        PluginMutationOutcome::Updated => "updated",
        PluginMutationOutcome::NoChange => "no_change",
        PluginMutationOutcome::Uninstalled => "uninstalled",
    };

    state.plugin_ui_grants.revoke_selector(&receipt.name);

    // Mutations can change merged plugin MCP servers. Advance the existing
    // shared generation so each captured workspace pool reloads on next use.
    state
        .workspace_scopes
        .mcp_generation
        .fetch_add(1, std::sync::atomic::Ordering::SeqCst);

    let registry = registry_for_state(state);
    let plugin = registry
        .get(receipt.name.as_str())
        .map(|plugin| plugin_summary(plugin, Some(&registry)));
    let note = match receipt.outcome {
        PluginMutationOutcome::Installed => Some(
            "Installed disabled and untrusted. Open this plugin's detail \
             to review its capabilities, then trust and enable it.",
        ),
        PluginMutationOutcome::Updated => Some(
            "Installed content refreshed. Review its current capabilities \
             and trust it if needed before enabling.",
        ),
        _ => None,
    };
    Ok(PluginMutationResponse {
        outcome,
        name: receipt.name.clone(),
        path: receipt.path.as_ref().map(|p| p.display().to_string()),
        content_hash: receipt.installed_content_hash.or(receipt.content_hash),
        note,
        plugin,
    })
}

/// Run a registry state mutation (`trust`/`enable`/`restage`/`disable`/`revoke`)
/// against a fresh registry, then invalidate the MCP pool. Trust is the only
/// one with a precondition beyond the registry's own checks: the request
/// token must match the bundle's review token.
async fn run_registry_mutation(
    state: &RuntimeApiState,
    selector: &str,
    mutation: RegistryMutation<'_>,
    expected: PluginExpectation,
) -> Result<PluginActionResponse, ApiError> {
    let registry = registry_for_state(state);
    expected.check(&registry, selector)?;
    if let RegistryMutation::Trust { token, .. } = &mutation {
        let Some(plugin) = registry.get(selector) else {
            return Err(ApiError::not_found(format!(
                "plugin '{selector}' not found"
            )));
        };
        if token != &plugin.review_token() {
            return Err(ApiError::bad_request(
                "review token does not match this bundle's content and capability set; \
                 reload this plugin's detail and confirm the current review token",
            ));
        }
    }

    let action = match mutation {
        RegistryMutation::Trust { .. } => "trusted",
        RegistryMutation::Enable => "enabled",
        RegistryMutation::Restage => "restaged",
        RegistryMutation::Disable => "disabled",
        RegistryMutation::Revoke => "trust-revoked",
    };

    let mut registry = (*registry).clone();
    let result = match (mutation, expected.expected_state_generation) {
        (
            RegistryMutation::Trust {
                host_services_token,
                ..
            },
            _,
        ) => registry
            .trust_reviewed(
                selector,
                ReviewApproval {
                    approved_by: PluginApprover::person(PersonVia::App),
                    host_services: host_services_token.map(str::to_owned),
                },
            )
            .map(|()| true),
        (RegistryMutation::Enable, _) => registry
            .enable_by(selector, PluginApprover::person(PersonVia::App))
            .map(|()| true),
        (RegistryMutation::Restage, _) => registry.restage(selector).map(|()| true),
        (RegistryMutation::Disable, Some(generation)) => {
            registry.disable_expecting(selector, generation)
        }
        (RegistryMutation::Disable, None) => registry.disable(selector).map(|()| true),
        (RegistryMutation::Revoke, Some(generation)) => {
            registry.revoke_trust_expecting(selector, generation)
        }
        (RegistryMutation::Revoke, None) => registry.revoke_trust(selector).map(|()| true),
    };
    let applied = result.map_err(|error| {
        ApiError::conflict(format!("{action} failed for '{selector}': {error}"))
    })?;
    if !applied {
        return Err(plugin_changed(selector));
    }

    state.plugin_ui_grants.revoke_selector(selector);

    state
        .workspace_scopes
        .mcp_generation
        .fetch_add(1, std::sync::atomic::Ordering::SeqCst);

    let fresh = registry_for_state(state);
    codewhale_engine::extension_host::plugins_changed(Arc::clone(&fresh));
    let Some(plugin) = fresh.get(selector) else {
        return Ok(PluginActionResponse {
            name: selector.to_string(),
            action,
            state: "removed",
            note: None,
        });
    };
    let note = match (action, plugin.state_label()) {
        ("enabled", "enabled-untrusted") => Some(
            "enabled-untrusted: the bundle is not trusted; open this plugin's \
             detail, review its capabilities and trust it first",
        ),
        ("enabled", _) => {
            let inactive = plugin.inventory.unsupported_labels();
            (!inactive.is_empty()).then_some(
                "supported declarative components are active; inventory-only \
                 capabilities stay inactive",
            )
        }
        _ => None,
    };
    Ok(PluginActionResponse {
        name: selector.to_string(),
        action,
        state: plugin.state_label(),
        note,
    })
}

enum RegistryMutation<'a> {
    Trust {
        token: &'a str,
        host_services_token: Option<&'a str>,
    },
    Enable,
    Restage,
    Disable,
    Revoke,
}

fn open_marketplace_store(state: &RuntimeApiState) -> Result<MarketplaceStore, ApiError> {
    MarketplaceStore::open(registry_for_state(state).state_path()).ok_or_else(|| {
        ApiError::internal(
            "this plugin registry has no persistence store; \
             marketplace catalogs cannot be saved",
        )
    })
}

fn load_marketplace_state(
    store: &MarketplaceStore,
) -> Result<codewhale_plugins::marketplace::store::MarketplaceState, ApiError> {
    store.load().map_err(|error| {
        ApiError::internal(format!(
            "marketplace state is fail-closed and will not be rewritten: {error}"
        ))
    })
}

// ---------------------------------------------------------------------------
// Marketplace DTOs
// ---------------------------------------------------------------------------

#[derive(Debug, Serialize)]
pub(super) struct MarketplaceInstallPlanEntry {
    pub(super) installable: bool,
    pub(super) spec: Option<String>,
    pub(super) source_kind: Option<String>,
    pub(super) reason: Option<String>,
}

#[derive(Debug, Serialize)]
pub(super) struct MarketplaceCandidateEntry {
    pub(super) name: String,
    pub(super) display_name: Option<String>,
    pub(super) icon: Option<String>,
    pub(super) platforms: Vec<String>,
    pub(super) description: Option<String>,
    pub(super) version: Option<String>,
    pub(super) author: Option<String>,
    pub(super) homepage: Option<String>,
    pub(super) repository: Option<String>,
    pub(super) license: Option<String>,
    pub(super) keywords: Vec<String>,
    pub(super) categories: Vec<String>,
    pub(super) tier: String,
    pub(super) compatibility: Option<&'static str>,
    pub(super) install: MarketplaceInstallPlanEntry,
    /// Name occupancy, not an assertion that the catalog and local bytes match.
    pub(super) existing_plugin: Option<PluginSummaryEntry>,
    pub(super) diagnostics: Vec<PluginDiagnosticEntry>,
}

#[derive(Debug, Serialize)]
pub(super) struct MarketplaceCatalogEntry {
    pub(super) name: String,
    pub(super) display_name: Option<String>,
    pub(super) description: Option<String>,
    pub(super) format: &'static str,
    pub(super) tier: String,
    pub(super) added_at: String,
    pub(super) source_path: String,
    pub(super) candidate_count: usize,
    pub(super) warning_count: usize,
    pub(super) error_count: usize,
    pub(super) diagnostics: Vec<PluginDiagnosticEntry>,
    pub(super) candidates: Vec<MarketplaceCandidateEntry>,
}

#[derive(Debug, Serialize)]
pub(super) struct MarketplacesResponse {
    pub(super) marketplaces: Vec<MarketplaceCatalogEntry>,
}

#[derive(Debug, Serialize)]
pub(super) struct MarketplaceActionResponse {
    pub(super) name: String,
    pub(super) action: &'static str,
    pub(super) candidate_count: Option<usize>,
    pub(super) warning_count: Option<usize>,
}

fn marketplace_candidate_entry(
    entry: &codewhale_plugins::marketplace::store::StoredMarketplaceCatalog,
    candidate: &codewhale_plugins::marketplace::types::MarketplaceCandidate,
    registry: &codewhale_plugins::PluginRegistry,
) -> MarketplaceCandidateEntry {
    let mut existing_plugin = None;
    let install = match resolve_candidate_install(entry, candidate, registry) {
        CatalogInstallResolution::Supported { spec, source_kind } => MarketplaceInstallPlanEntry {
            installable: true,
            spec: Some(spec),
            source_kind: Some(source_kind),
            reason: None,
        },
        CatalogInstallResolution::AlreadyPresent { plugin, reason } => {
            existing_plugin = Some(plugin_summary(plugin, Some(registry)));
            MarketplaceInstallPlanEntry {
                installable: false,
                spec: None,
                source_kind: None,
                reason: Some(reason),
            }
        }
        CatalogInstallResolution::Unsupported { reason } => MarketplaceInstallPlanEntry {
            installable: false,
            spec: None,
            source_kind: None,
            reason: Some(reason),
        },
        CatalogInstallResolution::HasErrors { diagnostics } => MarketplaceInstallPlanEntry {
            installable: false,
            spec: None,
            source_kind: None,
            reason: Some(format!("candidate has parse errors: {diagnostics}")),
        },
    };
    MarketplaceCandidateEntry {
        name: candidate.name.clone(),
        display_name: candidate.display_name.clone(),
        icon: candidate.icon.clone(),
        platforms: candidate
            .when
            .as_ref()
            .and_then(|when| when.os.clone())
            .unwrap_or_default(),
        description: candidate.description.clone(),
        version: candidate.version.clone(),
        author: candidate.author.clone(),
        homepage: candidate.homepage.clone(),
        repository: candidate.repository.clone(),
        license: candidate.license.clone(),
        keywords: candidate.keywords.clone(),
        categories: candidate.categories.clone(),
        tier: candidate.provenance.tier.to_string(),
        compatibility: candidate.compatibility.as_ref().map(|c| c.as_str()),
        install,
        existing_plugin,
        diagnostics: candidate
            .diagnostics
            .iter()
            .map(|d| PluginDiagnosticEntry {
                level: match d.level {
                    PluginDiagnosticLevel::Warning => "warning",
                    PluginDiagnosticLevel::Error => "error",
                },
                code: d.code.to_string(),
                message: d.message.clone(),
                path: None,
            })
            .collect(),
    }
}

fn marketplace_catalog_entry(
    name: &str,
    entry: &codewhale_plugins::marketplace::store::StoredMarketplaceCatalog,
    registry: &codewhale_plugins::PluginRegistry,
) -> MarketplaceCatalogEntry {
    MarketplaceCatalogEntry {
        name: name.to_string(),
        display_name: entry.catalog.display_name.clone(),
        description: entry.catalog.description.clone(),
        format: entry.catalog.format.as_str(),
        tier: entry.catalog.provenance.tier.to_string(),
        added_at: entry.added_at.clone(),
        source_path: entry.source_path.clone(),
        candidate_count: entry.catalog.total_candidates(),
        warning_count: entry.catalog.warning_count(),
        error_count: entry.catalog.error_count(),
        diagnostics: entry
            .catalog
            .diagnostics
            .iter()
            .map(|d| PluginDiagnosticEntry {
                level: match d.level {
                    PluginDiagnosticLevel::Warning => "warning",
                    PluginDiagnosticLevel::Error => "error",
                },
                code: d.code.to_string(),
                message: d.message.clone(),
                path: None,
            })
            .collect(),
        candidates: entry
            .catalog
            .candidates
            .iter()
            .map(|candidate| marketplace_candidate_entry(entry, candidate, registry))
            .collect(),
    }
}

// ---------------------------------------------------------------------------
// Handlers — plugins
// ---------------------------------------------------------------------------

/// `GET /v1/apps/plugins`
pub(super) async fn list_plugins(
    State(state): State<RuntimeApiState>,
) -> Result<Json<PluginsResponse>, ApiError> {
    let registry = registry_for_state(&state);
    Ok(Json(PluginsResponse {
        workspace: state.workspace.display().to_string(),
        plugins: registry
            .list()
            .iter()
            .map(|p| plugin_summary(p, Some(&registry)))
            .collect(),
        registry_diagnostics: registry
            .diagnostics()
            .iter()
            .map(diagnostic_entry)
            .collect(),
        validation_clean: registry.validation_is_clean(),
    }))
}

/// `GET /v1/apps/plugins/{selector}`
pub(super) async fn get_plugin(
    State(state): State<RuntimeApiState>,
    Path(selector): Path<String>,
) -> Result<Json<PluginDetailResponse>, ApiError> {
    let registry = registry_for_state(&state);
    let plugin = registry
        .get(&selector)
        .cloned()
        .ok_or_else(|| ApiError::not_found(format!("plugin '{selector}' not found")))?;
    let mut detail = plugin_detail(&plugin, Some(&registry)).await;
    let policy = codewhale_plugins::activation::extension_host_policy_enabled();
    let state_for_slots = state.clone();
    let slots = tokio::task::spawn_blocking(move || {
        let _scope = codewhale_plugins::activation::PolicyScope::propagate(policy);
        admitted_ui_slots(&state_for_slots, &selector)
    })
    .await
    .map_err(|_| ApiError::internal("plugin UI slot listing failed"))?;
    match slots {
        Ok(slots) => detail.ui_slots = slots,
        Err(error) if error.code == Some("plugin_ui_not_declared") => {}
        Err(error) => {
            detail.ui_slots_unavailable = Some(PluginUiSlotsUnavailable {
                code: error.code,
                message: error.message,
            });
        }
    }
    Ok(Json(detail))
}

pub(super) async fn get_plugin_ui(
    State(state): State<RuntimeApiState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path(selector): Path<String>,
    Query(query): Query<PluginUiQuery>,
    headers: HeaderMap,
    uri: Uri,
) -> Result<Json<PluginUiSlotResponse>, ApiError> {
    if !peer.ip().is_loopback() {
        return Err(ApiError::forbidden(
            "plugin UI metadata is available only from loopback",
        ));
    }
    let slot = query.slot.ok_or_else(|| {
        ApiError::bad_request(format!(
            "the 'slot' query parameter is required; seats: {}",
            PLUGIN_UI_SEATS.join(", ")
        ))
        .with_code("plugin_ui_seat_unknown")
    })?;
    if !PLUGIN_UI_SEATS.contains(&slot.as_str()) {
        return Err(ApiError::bad_request(format!(
            "slot '{slot}' is not a plugin UI seat; seats: {}",
            PLUGIN_UI_SEATS.join(", ")
        ))
        .with_code("plugin_ui_seat_unknown"));
    }
    if let Some(key) = &query.dsh_slot
        && !valid_dsh_slot_key(key)
    {
        return Err(ApiError::bad_request(
            "dsh_slot must be 1 to 128 characters of letters, digits, '.', '_' or '-', starting with a letter or digit",
        )
        .with_code("plugin_ui_dsh_slot_invalid"));
    }
    let state_for_prepare = state.clone();
    let selector_for_prepare = selector.clone();
    let seat = slot.clone();
    let requested_key = query.dsh_slot.clone();
    let policy = codewhale_plugins::activation::extension_host_policy_enabled();
    let prepared = tokio::task::spawn_blocking(move || {
        let _scope = codewhale_plugins::activation::PolicyScope::propagate(policy);
        prepare_plugin_ui(
            &state_for_prepare,
            &selector_for_prepare,
            &seat,
            requested_key.as_deref(),
        )
    })
    .await
    .map_err(|_| ApiError::internal("plugin UI preparation failed"))??;
    let base = plugin_ui_base(&state, &selector, &headers, &uri)?;
    let revision = state.plugin_ui_grants.insert(prepared.grant);
    Ok(Json(PluginUiSlotResponse {
        slot,
        dsh_slot: prepared.dsh_slot,
        bridge: prepared.bridge,
        base,
        entry: prepared.entry,
        revision,
    }))
}

const MAX_PLUGIN_ROUTE_RESPONSE_HEADERS: usize = 64;
const MAX_PLUGIN_ROUTE_HEADER_VALUE_BYTES: usize = 8 * 1024;

fn grant_for_request(
    state: &RuntimeApiState,
    selector: &str,
    headers: &HeaderMap,
) -> Result<(PluginUiGrant, String), ApiError> {
    let mut values = headers.get_all(header::IF_MATCH).iter();
    let first = values.next().ok_or_else(|| ApiError {
        status: StatusCode::PRECONDITION_REQUIRED,
        message: "plugin UI revision is required".into(),
        code: None,
    })?;
    if values.next().is_some() {
        return Err(ui_stale_revision());
    }
    let revision = first.to_str().map_err(|_| ui_stale_revision())?.to_string();
    let grant = state
        .plugin_ui_grants
        .get(&revision)
        .ok_or_else(ui_stale_revision)?;
    if grant.selector != selector || grant.authority.workspace != state.workspace {
        return Err(ui_stale_revision());
    }
    Ok((grant, revision))
}

fn allowlisted_plugin_route_request_headers(headers: &HeaderMap) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for (name, value) in headers {
        let lower = name.as_str().to_ascii_lowercase();
        let allowed = matches!(
            lower.as_str(),
            "content-type" | "accept" | "accept-language"
        ) || (lower.starts_with("x-")
            && !lower.starts_with("x-codewhale-")
            && !lower.starts_with("x-deepseek-")
            && !lower.starts_with("x-forwarded-")
            && !lower.starts_with("x-auth-")
            && lower != "x-real-ip"
            && lower != "x-api-key");
        if !allowed {
            continue;
        }
        if let Ok(text) = value.to_str() {
            out.push((lower, text.to_string()));
        }
    }
    out
}

fn is_stripped_plugin_route_response_header(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "set-cookie"
            | "authorization"
            | "cookie"
            | "www-authenticate"
            | "proxy-authenticate"
            | "content-security-policy"
            | "content-security-policy-report-only"
            | "referrer-policy"
            | "location"
            | "content-length"
            | "transfer-encoding"
            | "connection"
            | "keep-alive"
            | "upgrade"
            | "strict-transport-security"
            | "x-frame-options"
            | "cache-control"
            | "x-content-type-options"
    ) || lower.starts_with("access-control-")
}

async fn validated_service_grant(
    state: &RuntimeApiState,
    selector: &str,
    headers: &HeaderMap,
) -> Result<
    (
        PluginUiGrant,
        String,
        Arc<codewhale_plugins::PluginRegistry>,
    ),
    ApiError,
> {
    let (grant, revision) = grant_for_request(state, selector, headers)?;
    let state = state.clone();
    let policy = codewhale_plugins::activation::extension_host_policy_enabled();
    tokio::task::spawn_blocking(move || {
        let _scope = codewhale_plugins::activation::PolicyScope::propagate(policy);
        codewhale_plugins::registry::verify_plugin_authority(&grant.authority)
            .map_err(|_| ui_stale_revision())?;
        let registry = admit_ui_grant(&state, &grant)?;
        if state.plugin_ui_grants.get(&revision).is_none() {
            return Err(ui_stale_revision());
        }
        Ok((grant, revision, registry))
    })
    .await
    .map_err(|_| ApiError::internal("plugin service check failed"))?
}

pub(super) async fn get_plugin_service(
    State(state): State<RuntimeApiState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path(selector): Path<String>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    if !peer.ip().is_loopback() {
        return Err(ApiError::forbidden(
            "plugin service state is available only from loopback",
        ));
    }
    let (grant, revision, registry) = validated_service_grant(&state, &selector, &headers).await?;
    let plugin = registry.get(&selector).ok_or_else(ui_stale_revision)?;
    let (service_state, reason) = if plugin.inventory.native == 0 {
        ("not_declared", None)
    } else if !codewhale_plugins::activation::extension_host_policy_enabled() {
        ("disabled", None)
    } else if needs_native_review(plugin) {
        ("needs_review", None)
    } else {
        codewhale_engine::extension_host::manager().native_service_status(&grant.authority)
    };
    let mut payload = serde_json::json!({"revision":revision,"state":service_state});
    if let Some(reason) = reason {
        payload["reason"] = serde_json::json!(reason);
    }
    Ok(Json(payload))
}

pub(super) async fn plugin_route_bridge(
    State(state): State<RuntimeApiState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path((selector, path)): Path<(String, String)>,
    RawQuery(raw_query): RawQuery,
    method: axum::http::Method,
    headers: HeaderMap,
    body: Body,
) -> Result<Response, ApiError> {
    if !peer.ip().is_loopback() {
        return Err(ApiError::forbidden(
            "plugin routes are available only from loopback",
        ));
    }
    let (grant, revision, registry) = validated_service_grant(&state, &selector, &headers).await?;
    if grant.dsh.is_none() {
        return Err(ApiError::forbidden(
            "this plugin UI grant has no DSH client and no plugin routes",
        )
        .with_code("plugin_route_not_admitted"));
    }
    let authority = grant.authority.clone();
    let service = grant.service.clone();
    let expires = grant.expires;
    let policy = codewhale_plugins::activation::extension_host_policy_enabled();
    let relative = ui_relative_path(&path).map_err(|reason| {
        ApiError::bad_request(format!("plugin route path '{path}' is invalid: {reason}"))
    })?;
    if !DSH_ROUTE_METHODS.contains(&method.as_str()) {
        return Err(ApiError {
            status: StatusCode::METHOD_NOT_ALLOWED,
            message: format!("plugin routes do not accept {method}"),
            code: None,
        });
    }
    let max_req = codewhale_engine::extension_host::MAX_PLUGIN_ROUTE_REQUEST_BYTES;
    let body_bytes = to_bytes(body, max_req).await.map_err(|_| {
        ApiError::payload_too_large("plugin route request body exceeds the 4 MiB limit")
    })?;
    let path = format!("/{}", ui_relative_display(&relative));
    let mut session_id = None;
    let mut model = None;
    let mut workspace = None;
    let mut stop_turn = None;
    if codewhale_plugins::builtin::is_bundled_agent_teams_id(
        authority.plugin_id.as_str(),
        &authority.plugin_name,
    ) {
        if registry
            .get(&selector)
            .is_none_or(|plugin| plugin.approved_by.is_none())
        {
            return Err(ApiError::forbidden(
                "Review and enable Agent Teams before using its native service",
            )
            .with_code("plugin_review_required"));
        }
        if !(method == axum::http::Method::GET
            && path.starts_with("/plugins/dsh-agent-teams/assets/"))
        {
            let mut stop = false;
            let requested = match method {
                axum::http::Method::GET if path == "/plugins/dsh-agent-teams/state" => {
                    let mut ids = url::form_urlencoded::parse(
                        raw_query.as_deref().unwrap_or_default().as_bytes(),
                    )
                    .filter(|(key, _)| key == "session");
                    let first = ids.next().map(|(_, value)| value.into_owned());
                    first.filter(|_| ids.next().is_none())
                }
                axum::http::Method::POST
                    if matches!(
                        path.as_str(),
                        "/plugins/dsh-agent-teams/plan" | "/plugins/dsh-agent-teams/halt"
                    ) =>
                {
                    serde_json::from_slice::<Value>(&body_bytes)
                        .ok()
                        .and_then(|body| {
                            stop = path.ends_with("/halt")
                                || body.get("action")?.as_str()? == "discard";
                            body.get("sessionId")?.as_str().map(str::to_owned)
                        })
                }
                _ => None,
            }
            .filter(|id| !id.is_empty() && id.trim() == id)
            .ok_or_else(|| ApiError::bad_request("Agent Teams requires one local conversation"))?;
            let thread = state
                .runtime_threads
                .get_thread(&requested)
                .await
                .map_err(super::map_thread_err)?;
            if thread.id != requested || thread.archived || thread.workspace != registry.workspace()
            {
                return Err(ApiError::forbidden(
                    "Agent Teams requires an active conversation in this workspace",
                ));
            }
            if method == axum::http::Method::POST
                && let Some(turn_id) = state.runtime_threads.active_turn_id(&thread.id).await
            {
                if !stop {
                    return Err(ApiError::bad_request(
                        "Wait for the current turn to finish before changing the team plan",
                    ));
                }
                stop_turn = Some((thread.id.clone(), turn_id, thread.workspace.clone()));
            }
            model = Some(thread.model);
            session_id = Some(thread.id);
            workspace = Some(
                thread
                    .workspace
                    .to_str()
                    .ok_or_else(|| ApiError::bad_request("Agent Teams requires a UTF-8 workspace"))?
                    .to_owned(),
            );
        }
    }
    let request = codewhale_engine::extension_host::PluginRouteRequest {
        model,
        workspace,
        session_id,
        method: method.as_str().to_string(),
        path,
        query: raw_query.filter(|q| !q.is_empty()),
        headers: allowlisted_plugin_route_request_headers(&headers),
        body: body_bytes.to_vec(),
    };
    if policy
        && registry
            .get(&selector)
            .is_some_and(|plugin| plugin.inventory.native > 0)
    {
        service
            .get_or_try_init(|| async {
                if state.plugin_ui_grants.get(&revision).is_none() {
                    return Err(ui_stale_revision());
                }
                let host = codewhale_engine::extension_host::manager();
                let attachment = host.attach_plugin_route(registry, authority.clone());
                attachment.reconcile().await.map_err(|_| ApiError {
                    status: StatusCode::SERVICE_UNAVAILABLE,
                    message: "the plugin service could not start".into(),
                    code: Some("plugin_host_unavailable"),
                })?;
                let grants = Arc::downgrade(&state.plugin_ui_grants);
                let expiry_revision = revision.clone();
                let (cancel, cancelled) = tokio::sync::oneshot::channel();
                tokio::spawn(async move {
                    tokio::select! {
                        () = tokio::time::sleep_until(expires.into()) => {
                            if let Some(grants) = grants.upgrade() {
                                grants.entries.lock().remove(&expiry_revision);
                            }
                        }
                        _ = cancelled => {}
                    }
                });
                Ok::<_, ApiError>(PluginRouteService {
                    _attachment: attachment,
                    _expiry_cancel: cancel,
                })
            })
            .await?;
    }
    if state.plugin_ui_grants.get(&revision).is_none() {
        return Err(ui_stale_revision());
    }
    let mut result = codewhale_engine::extension_host::dispatch_plugin_route(&authority, request)
        .await
        .map_err(|error| match error {
            codewhale_engine::extension_host::PluginRouteError::NotFound => {
                ApiError::not_found("plugin did not register a handler for this route")
                    .with_code("plugin_route_not_found")
            }
            codewhale_engine::extension_host::PluginRouteError::HostUnavailable(reason) => {
                ApiError {
                    status: StatusCode::SERVICE_UNAVAILABLE,
                    message: format!("plugin host is unavailable: {reason}"),
                    code: Some("plugin_host_unavailable"),
                }
            }
            codewhale_engine::extension_host::PluginRouteError::RequestTooLarge => {
                ApiError::payload_too_large("plugin route request body exceeds the 4 MiB limit")
            }
            codewhale_engine::extension_host::PluginRouteError::ResponseTooLarge => ApiError {
                status: StatusCode::BAD_GATEWAY,
                message: "plugin route response body exceeds the 8 MiB limit".into(),
                code: Some("plugin_route_response_too_large"),
            },
            codewhale_engine::extension_host::PluginRouteError::Timeout => ApiError {
                status: StatusCode::GATEWAY_TIMEOUT,
                message: "plugin route timed out".into(),
                code: Some("plugin_route_timeout"),
            },
            codewhale_engine::extension_host::PluginRouteError::ExecutionFailed(reason) => {
                ApiError {
                    status: StatusCode::BAD_GATEWAY,
                    message: format!("plugin route failed: {reason}"),
                    code: Some("plugin_route_failed"),
                }
            }
        })?;
    let status = StatusCode::from_u16(result.status).unwrap_or(StatusCode::BAD_GATEWAY);
    let team_stop = result.begin_team_stop();
    let interrupt_failed = if status.is_success()
        && let Some((thread, turn, root)) = stop_turn
    {
        state
            .runtime_threads
            .interrupt_turn_in_workspace(&thread, &turn, Some(&root))
            .await
            .is_err()
            && state.runtime_threads.active_turn_id(&thread).await.as_ref() == Some(&turn)
    } else {
        false
    };
    result
        .finish_team_stop(team_stop)
        .await
        .map_err(|error| ApiError {
            status: StatusCode::BAD_GATEWAY,
            message: format!("Team shutdown incomplete: {error}"),
            code: Some("plugin_team_stop_failed"),
        })?;
    if interrupt_failed {
        return Err(ApiError {
            status: StatusCode::BAD_GATEWAY,
            message: "The team stopped but the captain turn could not be interrupted".into(),
            code: Some("plugin_team_stop_failed"),
        });
    }
    let mut response = Response::new(Body::from(result.body));
    *response.status_mut() = status;
    let out_headers = response.headers_mut();
    let mut forwarded_count = 0usize;
    for (name, value) in result.headers {
        if forwarded_count >= MAX_PLUGIN_ROUTE_RESPONSE_HEADERS {
            break;
        }
        if value.len() > MAX_PLUGIN_ROUTE_HEADER_VALUE_BYTES
            || is_stripped_plugin_route_response_header(&name)
        {
            continue;
        }
        let Ok(header_name) = HeaderName::from_bytes(name.as_bytes()) else {
            continue;
        };
        let Ok(header_value) = HeaderValue::from_str(&value) else {
            continue;
        };
        out_headers.append(header_name, header_value);
        forwarded_count += 1;
    }
    out_headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    out_headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    out_headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("default-src 'none'; sandbox"),
    );
    out_headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    Ok(response)
}

pub(super) async fn get_plugin_ui_asset(
    State(state): State<RuntimeApiState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path((selector, path)): Path<(String, String)>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    if !peer.ip().is_loopback() {
        return Err(ApiError::forbidden(
            "plugin UI assets are available only from loopback",
        ));
    }
    let (grant, revision) = grant_for_request(&state, &selector, &headers)?;
    let relative = ui_relative_path(&path).map_err(|reason| {
        ApiError::bad_request(format!("plugin UI path '{path}' is invalid: {reason}"))
    })?;
    let content_type = ui_content_type(&relative);
    let is_dsh_bootstrap = grant.dsh.is_some() && relative == FsPath::new(DSH_BOOTSTRAP_ENTRY);
    if grant.dsh.is_some() && !is_dsh_bootstrap && !is_dsh_static_ui_asset(&relative) {
        return Err(
            ApiError::not_found("plugin UI file is not in the reviewed client closure")
                .with_code("plugin_ui_file_not_reviewed"),
        );
    }
    let state_for_asset = state.clone();
    let policy = codewhale_plugins::activation::extension_host_policy_enabled();
    let bytes = tokio::task::spawn_blocking(move || {
        let _scope = codewhale_plugins::activation::PolicyScope::propagate(policy);
        codewhale_plugins::registry::verify_plugin_authority(&grant.authority)
            .map_err(|_| ui_stale_revision())?;
        let bytes = if is_dsh_bootstrap {
            let dsh = grant
                .dsh
                .as_ref()
                .expect("is_dsh_bootstrap requires a DSH grant");
            let verified =
                verify_dsh_closure(&grant, &dsh.closure).map_err(|_| ui_stale_revision())?;
            dsh_bootstrap(&grant.selector, &dsh.closure, &verified)
                .map_err(|_| ui_stale_revision())?
        } else {
            let bundle_path = if grant.dsh.is_some() {
                relative.clone()
            } else {
                grant.ui_prefix.join(&relative)
            };
            verified_ui_file(&grant, &bundle_path).map_err(|error| match error {
                UiFileError::Missing => {
                    ApiError::not_found("plugin UI file is not in the reviewed bundle")
                        .with_code("plugin_ui_file_not_reviewed")
                }
                UiFileError::TooLarge => {
                    ApiError::payload_too_large("plugin UI file exceeds the 8 MiB limit")
                }
                _ => ui_stale_revision(),
            })?
        };
        admit_ui_grant(&state_for_asset, &grant)?;
        if state_for_asset.plugin_ui_grants.get(&revision).is_none() {
            return Err(ui_stale_revision());
        }
        Ok::<_, ApiError>(bytes)
    })
    .await
    .map_err(|_| ApiError::internal("plugin UI read failed"))??;
    Ok(ui_asset_response(bytes, content_type))
}

/// `POST /v1/apps/plugins/install`
pub(super) async fn install_plugin_api(
    State(state): State<RuntimeApiState>,
    Json(req): Json<InstallPluginRequest>,
) -> Result<(StatusCode, Json<PluginMutationResponse>), PolicyOrApiError> {
    let source =
        codewhale_plugins::install::PluginInstallSource::parse(&req.source).map_err(|error| {
            ApiError::bad_request(format!(
                "invalid plugin install source '{}': {error:#}; expected a local \
                 path, github:owner/repo, npm:<pkg>, git:<url>, dsh:<pkg-or-path>, \
                 or an HTTPS tarball URL",
                req.source
            ))
        })?;
    let request = match req.expected_content_hash {
        Some(expected) => PluginMutationRequest::InstallExact {
            source,
            expected_content_hash: expected,
        },
        None => PluginMutationRequest::Install { source },
    };
    let response = run_plugin_mutation(&state, request, PluginExpectation::default()).await?;
    Ok((StatusCode::CREATED, Json(response)))
}

/// `POST /v1/apps/plugins/import/dsh/preview`: convert a DeepSeek Harness
/// bundle package into scratch and return its receipt and review hash.
/// Nothing is installed; the install endpoint does that with the same hash.
pub(super) async fn preview_dsh_plugin_api(
    State(state): State<RuntimeApiState>,
    Json(req): Json<DshPreviewRequest>,
) -> Result<Json<DshPreviewResponse>, ApiError> {
    let requested = std::path::PathBuf::from(req.path.trim());
    let path = if requested.is_absolute() {
        requested
    } else {
        state.workspace.join(requested)
    };
    let network = {
        let config = state.config.read();
        config
            .network
            .clone()
            .map(codewhale_net::network_policy::NetworkPolicy::from)
            .unwrap_or_default()
    };
    let policy = codewhale_plugins::activation::extension_host_policy_enabled();
    let preview = tokio::task::spawn_blocking(move || {
        let _scope = codewhale_plugins::activation::PolicyScope::propagate(policy);
        let canonical = path
            .canonicalize()
            .map_err(|_| format!("DSH package not found at {}", path.display()))?;
        codewhale_plugins::install::preview_dsh_with_network(&canonical, &network)
            .map(|(conversion, content_hash)| (canonical, conversion, content_hash))
            .map_err(|error| format!("{error:#}"))
    })
    .await
    .map_err(|error| ApiError::internal(format!("DSH preview task failed: {error}")))?;
    let (canonical, conversion, content_hash) =
        preview.map_err(|error| ApiError::bad_request(format!("DSH import refused: {error}")))?;
    Ok(Json(DshPreviewResponse {
        install_source: format!("dsh:{}", canonical.display()),
        content_hash,
        conversion,
    }))
}

/// `POST /v1/apps/plugins/{selector}/update`
pub(super) async fn update_plugin_api(
    State(state): State<RuntimeApiState>,
    Path(selector): Path<String>,
    body: Option<Json<PluginExpectation>>,
) -> Result<Json<PluginMutationResponse>, PolicyOrApiError> {
    find_plugin(&state, &selector)?;
    Ok(Json(
        run_plugin_mutation(
            &state,
            PluginMutationRequest::Update {
                selector: selector.clone(),
            },
            PluginExpectation::from_body(body),
        )
        .await?,
    ))
}

/// `DELETE /v1/apps/plugins/{selector}`
pub(super) async fn uninstall_plugin_api(
    State(state): State<RuntimeApiState>,
    Path(selector): Path<String>,
    body: Option<Json<PluginExpectation>>,
) -> Result<Json<PluginMutationResponse>, PolicyOrApiError> {
    find_plugin(&state, &selector)?;
    Ok(Json(
        run_plugin_mutation(
            &state,
            PluginMutationRequest::Uninstall {
                selector: selector.clone(),
            },
            PluginExpectation::from_body(body),
        )
        .await?,
    ))
}

/// `POST /v1/apps/plugins/{selector}/trust`
pub(super) async fn trust_plugin_api(
    State(state): State<RuntimeApiState>,
    Path(selector): Path<String>,
    Json(req): Json<TrustPluginRequest>,
) -> Result<Json<PluginActionResponse>, ApiError> {
    Ok(Json(
        run_registry_mutation(
            &state,
            &selector,
            RegistryMutation::Trust {
                token: &req.token,
                host_services_token: req.host_services_token.as_deref(),
            },
            req.expected,
        )
        .await?,
    ))
}

/// `POST /v1/apps/plugins/{selector}/enable`
pub(super) async fn enable_plugin_api(
    State(state): State<RuntimeApiState>,
    Path(selector): Path<String>,
    body: Option<Json<PluginExpectation>>,
) -> Result<Json<PluginActionResponse>, ApiError> {
    Ok(Json(
        run_registry_mutation(
            &state,
            &selector,
            RegistryMutation::Enable,
            PluginExpectation::from_body(body),
        )
        .await?,
    ))
}

pub(super) async fn restage_plugin_api(
    State(state): State<RuntimeApiState>,
    Path(selector): Path<String>,
    body: Option<Json<PluginExpectation>>,
) -> Result<Json<PluginActionResponse>, ApiError> {
    Ok(Json(
        run_registry_mutation(
            &state,
            &selector,
            RegistryMutation::Restage,
            PluginExpectation::from_body(body),
        )
        .await?,
    ))
}

/// `POST /v1/apps/plugins/{selector}/disable`
pub(super) async fn disable_plugin_api(
    State(state): State<RuntimeApiState>,
    Path(selector): Path<String>,
    body: Option<Json<PluginExpectation>>,
) -> Result<Json<PluginActionResponse>, ApiError> {
    Ok(Json(
        run_registry_mutation(
            &state,
            &selector,
            RegistryMutation::Disable,
            PluginExpectation::from_body(body),
        )
        .await?,
    ))
}

/// `POST /v1/apps/plugins/{selector}/revoke`
pub(super) async fn revoke_plugin_api(
    State(state): State<RuntimeApiState>,
    Path(selector): Path<String>,
    body: Option<Json<PluginExpectation>>,
) -> Result<Json<PluginActionResponse>, ApiError> {
    Ok(Json(
        run_registry_mutation(
            &state,
            &selector,
            RegistryMutation::Revoke,
            PluginExpectation::from_body(body),
        )
        .await?,
    ))
}

// ---------------------------------------------------------------------------
// Handlers — marketplaces
// ---------------------------------------------------------------------------

async fn with_marketplace_store<T: Send + 'static>(
    state: &RuntimeApiState,
    work: impl FnOnce(RuntimeApiState, MarketplaceStore) -> Result<T, ApiError> + Send + 'static,
) -> Result<T, ApiError> {
    let state = state.clone();
    tokio::task::spawn_blocking(move || {
        let store = open_marketplace_store(&state)?;
        work(state, store)
    })
    .await
    .map_err(|_| ApiError::internal("marketplace store task failed"))?
}

/// `GET /v1/apps/marketplaces`
pub(super) async fn list_marketplaces(
    State(state): State<RuntimeApiState>,
) -> Result<Json<MarketplacesResponse>, ApiError> {
    let marketplaces = with_marketplace_store(&state, |state, store| {
        let marketplace_state = load_marketplace_state(&store)?;
        let registry = registry_for_state(&state);
        Ok(marketplace_state
            .catalogs()
            .iter()
            .map(|(name, entry)| marketplace_catalog_entry(name, entry, &registry))
            .collect())
    })
    .await?;
    Ok(Json(MarketplacesResponse { marketplaces }))
}

/// `GET /v1/apps/marketplaces/{name}`
pub(super) async fn get_marketplace(
    State(state): State<RuntimeApiState>,
    Path(name): Path<String>,
) -> Result<Json<MarketplaceCatalogEntry>, ApiError> {
    let entry = with_marketplace_store(&state, move |state, store| {
        let marketplace_state = load_marketplace_state(&store)?;
        let entry = marketplace_state
            .get(&name)
            .ok_or_else(|| ApiError::not_found(format!("marketplace '{name}' not found")))?;
        Ok(marketplace_catalog_entry(
            &name,
            entry,
            &registry_for_state(&state),
        ))
    })
    .await?;
    Ok(Json(entry))
}

/// `POST /v1/apps/marketplaces`
pub(super) async fn add_marketplace(
    State(state): State<RuntimeApiState>,
    Json(req): Json<AddMarketplaceRequest>,
) -> Result<(StatusCode, Json<MarketplaceActionResponse>), ApiError> {
    let response = with_marketplace_store(&state, move |state, store| {
        let loaded = load_catalog_document(&req.name, &state.workspace, &req.path)
            .map_err(ApiError::bad_request)?;
        let candidate_count = loaded.candidate_count;
        let warning_count = loaded.warning_count;
        store
            .add(&loaded.entry.catalog.id.clone(), loaded.entry)
            .map_err(ApiError::conflict)?;
        Ok(MarketplaceActionResponse {
            name: req.name,
            action: "added",
            candidate_count: Some(candidate_count),
            warning_count: Some(warning_count),
        })
    })
    .await?;
    Ok((StatusCode::CREATED, Json(response)))
}

/// `DELETE /v1/apps/marketplaces/{name}`
pub(super) async fn remove_marketplace(
    State(state): State<RuntimeApiState>,
    Path(name): Path<String>,
) -> Result<Json<MarketplaceActionResponse>, ApiError> {
    let target = name.clone();
    let removed = with_marketplace_store(&state, move |_, store| {
        store
            .remove(&target)
            .map_err(|error| ApiError::internal(format!("remove marketplace: {error}")))
    })
    .await?;
    if !removed {
        return Err(ApiError::not_found(format!(
            "marketplace '{name}' not found"
        )));
    }
    Ok(Json(MarketplaceActionResponse {
        name,
        action: "removed",
        candidate_count: None,
        warning_count: None,
    }))
}

/// `POST /v1/apps/marketplaces/{name}/install`
///
/// Resolves the stored candidate through the shared plan resolver, then
/// routes through the reviewed installer exactly like
/// `POST /v1/apps/plugins/install`.
pub(super) async fn install_marketplace_candidate_api(
    State(state): State<RuntimeApiState>,
    Path(name): Path<String>,
    Json(req): Json<InstallMarketplaceCandidateRequest>,
) -> Result<(StatusCode, Json<PluginMutationResponse>), PolicyOrApiError> {
    let spec = with_marketplace_store(&state, move |state, store| {
        let marketplace_state = load_marketplace_state(&store)?;
        let entry = marketplace_state
            .get(&name)
            .ok_or_else(|| ApiError::not_found(format!("marketplace '{name}' not found")))?;
        let candidate = entry
            .catalog
            .candidate_by_name(&req.candidate)
            .ok_or_else(|| {
                ApiError::not_found(format!(
                    "candidate '{}' not found in marketplace '{name}'",
                    req.candidate
                ))
            })?;
        let registry = registry_for_state(&state);
        match resolve_candidate_install(entry, candidate, &registry) {
            CatalogInstallResolution::Supported { spec, .. } => Ok(spec),
            CatalogInstallResolution::AlreadyPresent { reason, .. } => {
                Err(ApiError::conflict(reason))
            }
            CatalogInstallResolution::Unsupported { reason } => Err(ApiError::conflict(format!(
                "candidate '{}' cannot be installed by Codewhale: {reason}",
                req.candidate
            ))),
            CatalogInstallResolution::HasErrors { diagnostics } => {
                Err(ApiError::conflict(format!(
                    "candidate '{}' has parse errors and cannot be installed: {diagnostics}",
                    req.candidate
                )))
            }
        }
    })
    .await?;
    let response = run_plugin_mutation(
        &state,
        PluginMutationRequest::Install {
            source: codewhale_plugins::install::PluginInstallSource::parse(&spec).map_err(
                |error| {
                    ApiError::internal(format!(
                        "resolved install spec '{spec}' no longer parses: {error:#}"
                    ))
                },
            )?,
        },
        PluginExpectation::default(),
    )
    .await?;
    Ok((StatusCode::CREATED, Json(response)))
}

// ---------------------------------------------------------------------------
// Plugin catalog: built-in and experimental rows backed by `[features]`
// ---------------------------------------------------------------------------

#[derive(Debug, Serialize)]
pub(super) struct CatalogRow {
    pub(super) id: String,
    pub(super) title: String,
    pub(super) description: Option<String>,
    pub(super) icon: Option<String>,
    pub(super) experimental: bool,
    pub(super) enabled: bool,
    pub(super) available: bool,
    pub(super) unavailable_reason: Option<String>,
    pub(super) settings_schema: Option<Value>,
    pub(super) settings: Option<Value>,
    pub(super) restart_required: bool,
    pub(super) backing: &'static str,
    pub(super) dsh_package: Option<String>,
}

#[derive(Debug, Serialize)]
pub(super) struct CatalogResponse {
    pub(super) builtin: Vec<CatalogRow>,
    pub(super) experimental: Vec<CatalogRow>,
    pub(super) more: Vec<CatalogRow>,
}

#[derive(Debug, Serialize)]
pub(super) struct CatalogRowEnvelope {
    pub(super) row: CatalogRow,
}

const CATALOG_BUILTIN_KEYS: &[&str] = &["subagents", "web_search", "shell_tool", "plugin_creator"];
const AGENT_LOOP_ID: &str = "agent_loop";

fn catalog_title(key: &str) -> String {
    match key {
        "subagents" => "Subagent".to_string(),
        "web_search" => "Web search".to_string(),
        "shell_tool" => "Shell".to_string(),
        "plugin_creator" => "Plugin creator".to_string(),
        other => super::humanize_schema_key(other),
    }
}

fn catalog_description(key: &str) -> Option<String> {
    let text = match key {
        "subagents" => "Delegate bounded tasks to focused child agents with isolated context.",
        "web_search" => "Search and fetch live web pages while answering.",
        "shell_tool" => "Run commands in your workspace terminal with approval controls.",
        "plugin_creator" => "Enable the built-in plugin_manager tool and Creator mode host module.",
        "apply_patch" => "Apply structured multi-file patches as one reviewed change.",
        "mcp" => "Connect Model Context Protocol servers and their tools.",
        "exec_policy" => "Check shell commands against your exec policy before they run.",
        "vision_model" => "Send images to a vision-capable model for analysis.",
        "code_mode" => "Compose MCP and plugin tools through one eager execute_tools call.",
        "extension_host" => {
            "Run reviewed plugins' native code in the TypeScript plugin host. Changing this re-reviews every plugin after a restart."
        }
        "data_host" => "Present data validation results with the pinned TypeScript presenter.",
        "speech_host" => "Prepare speech input and output with the pinned TypeScript adapter.",
        "pdf_host" => "Orchestrate PDF outcomes with the pinned TypeScript adapter.",
        "ocr_host" => "Choose the OCR engine with the pinned TypeScript adapter.",
        "web_search_host" => "Run web queries through the pinned TypeScript provider adapters.",
        "web_extract_host" => "Select readable page regions with the pinned TypeScript adapter.",
        "github_host" => "Present GitHub and local reports with the pinned TypeScript adapter.",
        "review_host" => "Present captured reviews with the pinned TypeScript adapter.",
        _ => return None,
    };
    Some(text.to_string())
}

fn subagents_settings(config: &codewhale_runtime::config::Config) -> (Value, Value) {
    let max_concurrent = config
        .subagents
        .as_ref()
        .and_then(|subagents| subagents.max_concurrent)
        .map_or_else(
            || config.max_subagents(),
            |max| max.min(codewhale_runtime::config::MAX_SUBAGENTS),
        );
    let schema = serde_json::json!({
        "fields": [{
            "key": "max_concurrent",
            "label": "Maximum concurrent subagents",
            "kind": "number",
            "default": max_concurrent,
        }]
    });
    let settings = serde_json::json!({ "max_concurrent": max_concurrent });
    (schema, settings)
}

fn catalog_feature_row(
    config: &codewhale_runtime::config::Config,
    spec: &codewhale_runtime::features::FeatureSpec,
    creator_reason: Option<&str>,
) -> CatalogRow {
    let (settings_schema, settings) = if spec.key == "subagents" {
        let (schema, settings) = subagents_settings(config);
        (Some(schema), Some(settings))
    } else {
        (None, None)
    };
    let (available, unavailable_reason) = if spec.key == "plugin_creator" {
        (creator_reason.is_none(), creator_reason.map(str::to_string))
    } else {
        (true, None)
    };
    CatalogRow {
        id: spec.key.to_string(),
        title: catalog_title(spec.key),
        description: catalog_description(spec.key),
        icon: Some(spec.key.to_string()),
        experimental: spec.stage == codewhale_runtime::features::Stage::Experimental,
        enabled: config.features().enabled(spec.id),
        available,
        unavailable_reason,
        settings_schema,
        settings,
        restart_required: spec.key == "extension_host",
        backing: "feature",
        dsh_package: None,
    }
}

fn agent_loop_row() -> CatalogRow {
    CatalogRow {
        id: AGENT_LOOP_ID.to_string(),
        title: "Agent loop".to_string(),
        description: Some(
            "The planning, tool-use and verification loop every turn runs in. Always on."
                .to_string(),
        ),
        icon: Some(AGENT_LOOP_ID.to_string()),
        experimental: false,
        enabled: true,
        available: true,
        unavailable_reason: None,
        settings_schema: None,
        settings: None,
        restart_required: false,
        backing: "native",
        dsh_package: None,
    }
}

fn build_catalog(
    config: &codewhale_runtime::config::Config,
    creator_reason: Option<&str>,
) -> CatalogResponse {
    let mut builtin = Vec::new();
    let mut experimental = Vec::new();
    let mut more = Vec::new();
    for spec in codewhale_runtime::features::FEATURES {
        let row = catalog_feature_row(config, spec, creator_reason);
        if CATALOG_BUILTIN_KEYS.contains(&spec.key) {
            builtin.push(row);
        } else if spec.stage == codewhale_runtime::features::Stage::Experimental {
            experimental.push(row);
        } else {
            more.push(row);
        }
    }
    builtin.sort_by_key(|row| {
        CATALOG_BUILTIN_KEYS
            .iter()
            .position(|key| *key == row.id)
            .unwrap_or(usize::MAX)
    });
    builtin.push(agent_loop_row());
    CatalogResponse {
        builtin,
        experimental,
        more,
    }
}

fn find_catalog_row(
    config: &codewhale_runtime::config::Config,
    creator_reason: Option<&str>,
    id: &str,
) -> Option<CatalogRow> {
    let catalog = build_catalog(config, creator_reason);
    catalog
        .builtin
        .into_iter()
        .chain(catalog.experimental)
        .chain(catalog.more)
        .find(|row| row.id == id)
}

async fn catalog_creator_reason_for(state: &RuntimeApiState, id: Option<&str>) -> Option<String> {
    if matches!(id, Some(other) if other != "plugin_creator") {
        return None;
    }
    let plugin_creator_enabled = state
        .config
        .read()
        .features()
        .enabled(codewhale_runtime::features::Feature::PluginCreator);
    codewhale_engine::conversation_modes::creator_unavailable_reason(
        state.runtime_threads.extension_host_options(),
        plugin_creator_enabled,
    )
    .await
}

/// `GET /v1/apps/plugins/catalog`
pub(super) async fn list_plugin_catalog(
    State(state): State<RuntimeApiState>,
) -> Result<Json<CatalogResponse>, ApiError> {
    let creator_reason = catalog_creator_reason_for(&state, None).await;
    let config = state.config.read();
    Ok(Json(build_catalog(&config, creator_reason.as_deref())))
}

/// The configuration on disk with the saved thinking level applied, as at
/// startup, keeping credentials that only this process holds.
pub(super) fn config_from_disk(
    state: &RuntimeApiState,
) -> anyhow::Result<codewhale_runtime::config::Config> {
    let mut config = codewhale_plugins::providers::load_config(
        state.config_path.clone(),
        state.config_profile.as_deref(),
    )?;
    if let Ok(settings) = codewhale_runtime::settings::Settings::load_read_only() {
        settings.apply_reasoning_preference(&mut config);
    }
    config.preserve_runtime_credentials(&state.config.read());
    Ok(config)
}

async fn reload_after_catalog_write(state: RuntimeApiState) -> Result<(), ApiError> {
    tokio::spawn(async move {
        let _credential_change = state.provider_switches.lock().await;
        let reloaded = config_from_disk(&state)
            .map_err(|e| ApiError::internal(format!("Failed to reload config: {e}")))?;
        state
            .runtime_threads
            .reload_config(reloaded.clone())
            .await
            .map_err(|err| ApiError::bad_request(format!("Config reload rejected: {err}")))?;
        *state.config.write() = reloaded;
        Ok(())
    })
    .await
    .map_err(|_| ApiError::internal("config reload task failed"))?
}

async fn set_catalog_enabled(
    state: RuntimeApiState,
    id: String,
    on: bool,
) -> Result<Json<CatalogRowEnvelope>, ApiError> {
    if id == AGENT_LOOP_ID {
        if !on {
            return Err(ApiError::conflict(
                "The agent loop is always on; it cannot be turned off.",
            ));
        }
        return Ok(Json(CatalogRowEnvelope {
            row: agent_loop_row(),
        }));
    }
    let Some(spec) = codewhale_runtime::features::FEATURES
        .iter()
        .find(|spec| spec.key == id)
    else {
        return Err(ApiError::not_found(format!(
            "catalog plugin '{id}' not found"
        )));
    };
    codewhale_runtime::config_persistence::persist_table_bool_key(
        state.config_path.as_deref(),
        "features",
        spec.key,
        on,
    )
    .map_err(|e| ApiError::internal(format!("Failed to persist setting: {e}")))?;
    reload_after_catalog_write(state.clone()).await?;
    let creator_reason = catalog_creator_reason_for(&state, Some(&id)).await;
    let config = state.config.read();
    let row = find_catalog_row(&config, creator_reason.as_deref(), &id).ok_or_else(|| {
        ApiError::internal(format!("catalog plugin '{id}' vanished after reload"))
    })?;
    Ok(Json(CatalogRowEnvelope { row }))
}

/// `POST /v1/apps/plugins/catalog/{id}/enable`
pub(super) async fn enable_catalog_plugin(
    State(state): State<RuntimeApiState>,
    Path(id): Path<String>,
) -> Result<Json<CatalogRowEnvelope>, ApiError> {
    set_catalog_enabled(state, id, true).await
}

/// `POST /v1/apps/plugins/catalog/{id}/disable`
pub(super) async fn disable_catalog_plugin(
    State(state): State<RuntimeApiState>,
    Path(id): Path<String>,
) -> Result<Json<CatalogRowEnvelope>, ApiError> {
    set_catalog_enabled(state, id, false).await
}

#[derive(Debug, Deserialize)]
pub(super) struct CatalogSettingsRequest {
    settings: Value,
}

/// `PUT /v1/apps/plugins/catalog/{id}/settings`
pub(super) async fn put_catalog_settings(
    State(state): State<RuntimeApiState>,
    Path(id): Path<String>,
    Json(req): Json<CatalogSettingsRequest>,
) -> Result<Json<CatalogRowEnvelope>, ApiError> {
    let creator_reason = catalog_creator_reason_for(&state, Some(&id)).await;
    {
        let config = state.config.read();
        if find_catalog_row(&config, creator_reason.as_deref(), &id).is_none() {
            return Err(ApiError::not_found(format!(
                "catalog plugin '{id}' not found"
            )));
        }
    }
    if id != "subagents" {
        return Err(ApiError::bad_request(format!(
            "catalog plugin '{id}' has no editable settings"
        )));
    }
    let Value::Object(settings) = &req.settings else {
        return Err(ApiError::bad_request("settings must be an object"));
    };
    for key in settings.keys() {
        if key != "max_concurrent" {
            return Err(ApiError::bad_request(format!(
                "unknown subagents setting '{key}'"
            )));
        }
    }
    if let Some(value) = settings.get("max_concurrent") {
        let Some(max) = value.as_u64() else {
            return Err(ApiError::bad_request(
                "max_concurrent must be a positive integer",
            ));
        };
        if max == 0 || max > codewhale_runtime::config::MAX_SUBAGENTS as u64 {
            return Err(ApiError::bad_request(format!(
                "max_concurrent must be between 1 and {}",
                codewhale_runtime::config::MAX_SUBAGENTS
            )));
        }
        codewhale_runtime::config_persistence::persist_subagents_integer_key(
            state.config_path.as_deref(),
            "max_concurrent",
            max,
        )
        .map_err(|e| ApiError::internal(format!("Failed to persist setting: {e}")))?;
        reload_after_catalog_write(state.clone()).await?;
    }
    let creator_reason = catalog_creator_reason_for(&state, Some(&id)).await;
    let config = state.config.read();
    let row = find_catalog_row(&config, creator_reason.as_deref(), &id).ok_or_else(|| {
        ApiError::internal(format!("catalog plugin '{id}' vanished after reload"))
    })?;
    Ok(Json(CatalogRowEnvelope { row }))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PluginSettingsPutRequest {
    value: serde_json::Map<String, Value>,
    #[serde(default)]
    expected_revision: Option<String>,
}

async fn admit_plugin_settings(
    state: &RuntimeApiState,
    selector: &str,
) -> Result<(String, PathBuf), ApiError> {
    let state_for_check = state.clone();
    let selector = selector.to_string();
    let policy = codewhale_plugins::activation::extension_host_policy_enabled();
    let plugin_name = tokio::task::spawn_blocking(move || {
        let _scope = codewhale_plugins::activation::PolicyScope::propagate(policy);
        let registry = registry_for_state(&state_for_check);
        let plugin = registry
            .get(&selector)
            .cloned()
            .ok_or_else(|| ApiError::not_found(format!("plugin '{selector}' not found")))?;
        if !plugin.active() {
            return Err(ApiError::forbidden(
                "plugin must be trusted and enabled to access settings",
            )
            .with_code("plugin_settings_not_admitted"));
        }
        let service = codewhale_plugins::host_services::HostService::Settings;
        let entry = offered(service)
            .then(|| {
                summary_host_services(&plugin, Some(&registry))
                    .into_iter()
                    .find(|entry| entry.service == service.name())
            })
            .flatten();
        match entry {
            Some(entry) if entry.state == HostServiceWireState::CanUse => {
                if !entry.withheld_by.is_empty() {
                    return Err(ApiError::forbidden(
                        "settings host service is withheld while another active plugin lacks that grant",
                    )
                    .with_code("plugin_settings_withheld"));
                }
            }
            _ => {
                return Err(ApiError::forbidden(
                    "plugin has not been granted the settings host service",
                )
                .with_code("plugin_settings_not_granted"));
            }
        }
        Ok(plugin.name().to_string())
    })
    .await
    .map_err(|_| ApiError::internal("plugin settings check failed"))??;

    let config_path = state
        .config_path
        .clone()
        .or_else(|| state.config.read().loaded_config_path.clone())
        .or_else(|| {
            codewhale_runtime::config::resolve_load_config_path(None)
                .ok()
                .flatten()
        })
        .or_else(|| {
            codewhale_config::codewhale_home()
                .ok()
                .map(|home| home.join("config.toml"))
        })
        .ok_or_else(|| ApiError::internal("cannot resolve config.toml path for plugin settings"))?;
    Ok((plugin_name, config_path))
}

/// `GET /v1/apps/plugins/{selector}/settings`
pub(super) async fn get_plugin_settings(
    State(state): State<RuntimeApiState>,
    Path(selector): Path<String>,
) -> Result<Json<codewhale_engine::extension_host::dsh_settings::PluginSettingsSnapshot>, ApiError>
{
    let (plugin_name, config_path) = admit_plugin_settings(&state, &selector).await?;
    let snapshot = codewhale_engine::extension_host::dsh_settings::read_plugin_config_settings(
        config_path,
        plugin_name,
    )
    .await
    .map_err(|error| match error {
        codewhale_engine::extension_host::dsh_settings::PluginSettingsError::Invalid(message) => {
            ApiError::bad_request(message).with_code("plugin_settings_invalid")
        }
        codewhale_engine::extension_host::dsh_settings::PluginSettingsError::Store => {
            ApiError::internal("the plugin settings could not be read")
        }
    })?;
    Ok(Json(snapshot))
}

/// `PUT /v1/apps/plugins/{selector}/settings`
pub(super) async fn put_plugin_settings(
    State(state): State<RuntimeApiState>,
    Path(selector): Path<String>,
    Json(req): Json<PluginSettingsPutRequest>,
) -> Result<
    Json<codewhale_engine::extension_host::dsh_settings::PluginSettingsWriteOutcome>,
    ApiError,
> {
    let (plugin_name, config_path) = admit_plugin_settings(&state, &selector).await?;
    let outcome = codewhale_engine::extension_host::dsh_settings::write_plugin_config_settings(
        config_path,
        plugin_name,
        req.value,
        req.expected_revision,
    )
    .await
    .map_err(|error| match error {
        codewhale_engine::extension_host::dsh_settings::PluginSettingsError::Invalid(message) => {
            ApiError::bad_request(message).with_code("plugin_settings_invalid")
        }
        codewhale_engine::extension_host::dsh_settings::PluginSettingsError::Store => {
            ApiError::internal("the plugin settings could not be saved")
        }
    })?;
    if outcome.written {
        reload_after_catalog_write(state).await?;
    }
    Ok(Json(outcome))
}

#[cfg(test)]
mod review_tests {
    use super::{
        DshSeat, PLUGIN_UI_SLOT, allowlisted_plugin_route_request_headers, declared_dsh_keys,
        dsh_bootstrap, dsh_client_closure, dsh_closure_unsupported,
        is_stripped_plugin_route_response_header, mcp_server_review,
    };
    use axum::http::{HeaderMap, HeaderName, HeaderValue, header};

    #[test]
    fn dsh_bootstrap_root_entry_closure_resolves_relative_requires_in_node() {
        let closure = dsh_client_closure(&serde_json::json!({
            "client_closures": [{
                "root": "",
                "entry": "client.js",
                "files": { "client.js": "h1", "util.js": "h2" },
                "imports": { "client.js": { "./util": "util.js" } }
            }]
        }))
        .expect("authored closure");
        let verified = vec![
            (
                "client.js".to_string(),
                b"var util = require(\"./util\");\nexports.apply = function apply() { return [util.v]; };\n".to_vec(),
            ),
            ("util.js".to_string(), b"exports.v = 1;\n".to_vec()),
        ];
        let bootstrap = dsh_bootstrap("rootentry", &closure, &verified)
            .unwrap_or_else(|_| panic!("dsh_bootstrap failed"));
        let source = String::from_utf8(bootstrap).unwrap();
        assert!(source.contains("\"client.js\""));
        if let Some(out) = crate::runtime_api::tests::bootstrap_loads_in_node(&source) {
            let out: serde_json::Value = serde_json::from_str(&out).unwrap();
            assert_eq!(out["apply"], "function");
            assert_eq!(out["out"][0], 1);
        }
    }

    #[test]
    fn dsh_bootstrap_uses_only_admitted_edges_for_cycles_json_packages_and_hosts() {
        for prefix in ["", "lib/"] {
            let entry = format!("{prefix}client.js");
            let helper = format!("{prefix}helper.cjs");
            let verified = vec![
                (
                    entry.clone(),
                    br#"exports.ready = 7;
var helper = require('./helper');
var data = require('./data.json');
var packageValue = require('mapped');
exports.apply = function () {
  var denied = 0;
  for (var id of ['./unlisted', 'unknown-service', './helper.cjs']) {
    try { require(id); } catch (_) { denied++; }
  }
  return [helper.ready, data.value, packageValue.value, require('react').id, denied];
};"#
                    .to_vec(),
                ),
                (
                    helper.clone(),
                    b"exports.ready = require('./client').ready;".to_vec(),
                ),
                ("data.json".into(), br#"{"value":2}"#.to_vec()),
                (
                    "node_modules/mapped/selected.cjs".into(),
                    b"exports.value = 3;".to_vec(),
                ),
                (
                    "unlisted.js".into(),
                    b"throw new Error('must not execute');".to_vec(),
                ),
            ];
            let files: std::collections::BTreeMap<_, _> = verified
                .iter()
                .map(|(path, _)| (path.clone(), "hash"))
                .collect();
            let conversion = serde_json::json!({"client_closures": [{
                "root": "", "entry": entry, "files": files, "host_provided": ["react"],
                "imports": {
                    (entry.clone()): {"./helper": helper, "./data.json": "data.json", "mapped": "node_modules/mapped/selected.cjs", "react": null},
                    (helper.clone()): {"./client": entry}
                }
            }]});
            let closure = dsh_client_closure(&conversion).unwrap();
            let source =
                String::from_utf8(dsh_bootstrap("mapped", &closure, &verified).unwrap()).unwrap();
            let out = crate::runtime_api::tests::bootstrap_loads_in_node(&source)
                .expect("node required for module map regression");
            let out: serde_json::Value = serde_json::from_str(&out).unwrap();
            assert_eq!(out["out"], serde_json::json!([7, 2, 3, "react", 3]));
            let mut missing = conversion.clone();
            missing["client_closures"][0]
                .as_object_mut()
                .unwrap()
                .remove("imports");
            assert!(dsh_client_closure(&missing).is_none());
            let mut outside = conversion;
            outside["client_closures"][0]["imports"][&entry]["./helper"] =
                serde_json::json!("outside.js");
            assert!(dsh_client_closure(&outside).is_none());
        }
    }

    #[test]
    fn plugin_mcp_review_omits_url_credentials_without_changing_the_bundle() {
        for (raw, expected) in [
            (
                "https://review-user:review-password@mcp.example.invalid:8443/review-path?arbitrary=review-query#review-fragment",
                "https://mcp.example.invalid:8443",
            ),
            (
                "http://[::1]:9000/mcp?token=review-query",
                "http://[::1]:9000",
            ),
            (
                "https://mcp.example.invalid/mcp",
                "https://mcp.example.invalid",
            ),
            (
                "not a URL review-secret",
                "unparseable (configured value omitted)",
            ),
            (
                "data:text/plain,review-secret",
                "unparseable (configured value omitted)",
            ),
        ] {
            let cfg: codewhale_mcp::config::McpServerConfig =
                serde_json::from_value(serde_json::json!({
                    "url": raw,
                    "env": { "REVIEW_ENV": "review-env-value" },
                    "headers": { "Authorization": "review-header-value" }
                }))
                .unwrap();
            let review = mcp_server_review("demo", &cfg);
            assert_eq!(review.url.as_deref(), Some(expected));
            assert_eq!(review.kind, "remote");
            assert_eq!(review.env_keys, ["REVIEW_ENV"]);
            assert_eq!(review.header_keys, ["Authorization"]);
            let payload = serde_json::to_string(&review).unwrap();
            for secret in [
                "review-user",
                "review-password",
                "review-path",
                "review-query",
                "review-fragment",
                "review-secret",
                "review-env-value",
                "review-header-value",
            ] {
                assert!(!payload.contains(secret), "review exposed {secret}");
            }
            // Display redaction must not change the endpoint used at execution
            // or the manifest from which the trust receipt is derived.
            assert_eq!(cfg.url.as_deref(), Some(raw));
        }
        let stdio: codewhale_mcp::config::McpServerConfig =
            serde_json::from_value(serde_json::json!({
                "command": "npx", "args": ["demo-server"]
            }))
            .unwrap();
        let review = mcp_server_review("stdio", &stdio);
        assert_eq!(review.kind, "stdio");
        assert_eq!(review.url, None);
        assert_eq!(review.command, stdio.command);
        assert_eq!(review.args, stdio.args);
    }

    #[test]
    fn dsh_closure_admits_client_store_and_ui_primitives_but_not_unknown_hosts() {
        let conversion = |hosts: &[&str]| {
            serde_json::json!({"client_closures": [{
                "root": "", "entry": "client.js", "files": {"client.js": "hash"},
                "host_provided": hosts,
                "imports": {"client.js": {}}
            }]})
        };
        let verified = vec![(
            "client.js".to_string(),
            b"exports.apply = function () { return [require('@deepseek-ai/dsh-client-store'), require('@deepseek-ai/dsh-client-ui-primitives')]; };".to_vec(),
        )];
        let admitted = dsh_client_closure(&conversion(&[
            "react",
            "@deepseek-ai/dsh-client-store",
            "@deepseek-ai/dsh-client-ui-primitives",
            "@deepseek-ai/dsh-settings",
            "@deepseek-ai/dsh-tools",
            "@deepseek-ai/dsh-credentials",
        ]))
        .unwrap();
        assert_eq!(dsh_closure_unsupported(&admitted, &verified), None);
        let refused = dsh_client_closure(&conversion(&["@deepseek-ai/dsh-client-api"])).unwrap();
        assert!(
            dsh_closure_unsupported(&refused, &verified)
                .is_some_and(|reason| reason.contains("@deepseek-ai/dsh-client-api"))
        );

        let seat_script = vec![(
            "client.js".to_string(),
            br#"exports.slots = ["shell.overlay", "main", "sidebar.channels", "conversation.session.header.actions", "conversation.session.header.lineage", "conversation.session.header.utilities", "settings.section.icon", "web-ui.plugin.item", "conversation.chat.commandview", "sidebar.right.pane.tab.title"];"#.to_vec(),
        )];
        let declared = declared_dsh_keys(&seat_script);
        for (slot, expected_seat) in [
            ("shell.overlay", "workpane.panel"),
            ("main", "workpane.panel"),
            ("sidebar.right.pane.tab.title", "workpane.panel"),
            ("sidebar.channels", "sidebar.section"),
            ("conversation.session.header.actions", "command.row"),
            ("conversation.session.header.lineage", "command.row"),
            ("conversation.session.header.utilities", "command.row"),
            ("settings.section.icon", PLUGIN_UI_SLOT),
            ("web-ui.plugin.item", PLUGIN_UI_SLOT),
            ("conversation.chat.commandview", "conversation.chat.node"),
        ] {
            assert!(
                declared.iter().any(|(key, seat)| *key == slot
                    && matches!(seat, DshSeat::Seat(s) if *s == expected_seat)),
                "expected '{slot}' to map to '{expected_seat}'"
            );
        }
    }

    #[test]
    fn dsh_slots_come_from_client_code_and_never_from_a_package_manifest() {
        let keys = |client: &str, manifests: &[&str]| -> Vec<&'static str> {
            let mut verified = vec![(
                "lib/client.js".to_string(),
                format!("exports.slots = [{client}];").into_bytes(),
            )];
            verified.extend(manifests.iter().map(|path| {
                (
                    (*path).to_string(),
                    br#"{"name":"demo","main":"lib/index.js"}"#.to_vec(),
                )
            }));
            declared_dsh_keys(&verified)
                .into_iter()
                .map(|(key, _)| *key)
                .collect()
        };
        let manifests = ["package.json", "node_modules/dep/package.json"];
        assert_eq!(keys("'settings.section'", &[]), ["settings.section"]);
        assert_eq!(keys("'settings.section'", &manifests), ["settings.section"]);
        assert_eq!(keys("'main'", &manifests), ["main"]);
    }

    #[test]
    fn plugin_route_header_allowlist_and_stripping() {
        for stripped in [
            "set-cookie",
            "Set-Cookie",
            "authorization",
            "cookie",
            "www-authenticate",
            "proxy-authenticate",
            "content-security-policy",
            "content-security-policy-report-only",
            "referrer-policy",
            "location",
            "access-control-allow-origin",
            "access-control-allow-credentials",
            "x-frame-options",
            "strict-transport-security",
        ] {
            assert!(
                is_stripped_plugin_route_response_header(stripped),
                "expected response header '{stripped}' to be stripped"
            );
        }
        assert!(!is_stripped_plugin_route_response_header("content-type"));
        assert!(!is_stripped_plugin_route_response_header("x-plugin-echo"));

        let mut req_headers = HeaderMap::new();
        req_headers.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/json"),
        );
        req_headers.insert(header::ACCEPT, HeaderValue::from_static("application/json"));
        req_headers.insert(
            header::AUTHORIZATION,
            HeaderValue::from_static("Bearer secret"),
        );
        req_headers.insert(header::COOKIE, HeaderValue::from_static("sid=secret"));
        req_headers.insert(
            HeaderName::from_static("x-codewhale-runtime-token"),
            HeaderValue::from_static("secret"),
        );
        req_headers.insert(
            HeaderName::from_static("x-plugin-trace"),
            HeaderValue::from_static("ok"),
        );
        let forwarded = allowlisted_plugin_route_request_headers(&req_headers);
        assert!(forwarded.contains(&("content-type".into(), "application/json".into())));
        assert!(forwarded.contains(&("accept".into(), "application/json".into())));
        assert!(forwarded.contains(&("x-plugin-trace".into(), "ok".into())));
        assert!(!forwarded.iter().any(|(k, _)| {
            k == "authorization" || k == "cookie" || k == "x-codewhale-runtime-token"
        }));
    }
}
