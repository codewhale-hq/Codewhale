use codewhale_command_contract::facets::PluginAbout;
use codewhale_command_contract::handler::CommandCapabilities;
use codewhale_localization::{Locale, MessageId, tr};
use codewhale_plugins::types::LoadedPlugin;

use crate::tui::app::App;
use crate::tui::views::extensions::{plugin_row_state, plugin_unavailable_reason};

pub(super) fn resolve_message(key: &str) -> Option<MessageId> {
    Some(match key {
        "cmd_plugin_page_by_author" => MessageId::ExtensionsByAuthor,
        "cmd_plugin_page_about_playwright" => MessageId::ExtensionsProductPlaywrightDescription,
        "cmd_plugin_page_about_chrome" => MessageId::ExtensionsProductChromeDescription,
        "cmd_plugin_page_what_it_does" => MessageId::CmdPluginPageWhatItDoes,
        "cmd_plugin_page_no_description" => MessageId::CmdPluginPageNoDescription,
        "cmd_plugin_page_what_it_adds" => MessageId::CmdPluginPageWhatItAdds,
        "cmd_plugin_page_adds_skills" => MessageId::CmdPluginPageAddsSkills,
        "cmd_plugin_page_adds_commands" => MessageId::CmdPluginPageAddsCommands,
        "cmd_plugin_page_adds_profiles" => MessageId::CmdPluginPageAddsProfiles,
        "cmd_plugin_page_adds_connectors" => MessageId::CmdPluginPageAddsConnectors,
        "cmd_plugin_page_what_it_can_access" => MessageId::CmdPluginPageWhatItCanAccess,
        "cmd_plugin_page_starts_program" => MessageId::CmdPluginPageStartsProgram,
        "cmd_plugin_page_server_off" => MessageId::CmdPluginPageServerOff,
        "cmd_plugin_page_connects_to" => MessageId::CmdPluginPageConnectsTo,
        "cmd_plugin_page_reads_env" => MessageId::CmdPluginPageReadsEnv,
        "cmd_plugin_page_sends_env" => MessageId::CmdPluginPageSendsEnv,
        "cmd_plugin_page_folders" => MessageId::CmdPluginPageFolders,
        "cmd_plugin_page_hooks" => MessageId::CmdPluginPageHooks,
        "cmd_plugin_page_own_code" => MessageId::CmdPluginPageOwnCode,
        "cmd_plugin_page_own_code_host_off" => MessageId::CmdPluginPageOwnCodeHostOff,
        "cmd_plugin_page_access_not_used" => MessageId::CmdPluginPageAccessNotUsed,
        "cmd_plugin_page_only_tools" => MessageId::CmdPluginPageOnlyTools,
        "cmd_plugin_page_not_tools" => MessageId::CmdPluginPageNotTools,
        "cmd_plugin_page_problems" => MessageId::CmdPluginPageProblems,
        "cmd_plugin_page_host_failed" => MessageId::SubagentsStatusFailed,
        "cmd_plugin_page_changes_plugins" => MessageId::CmdPluginPageChangesPlugins,
        "cmd_plugin_page_no_access" => MessageId::CmdPluginPageNoAccess,
        "cmd_plugin_page_tool_approval" => MessageId::CmdPluginPageToolApproval,
        "cmd_plugin_page_service_refused" => MessageId::CmdPluginPageServiceRefused,
        "cmd_plugin_page_server_invalid" => MessageId::CmdPluginPageServerInvalid,
        "cmd_plugin_page_changed_content" => MessageId::CmdPluginPageChangedContent,
        "cmd_plugin_page_changed_access" => MessageId::CmdPluginPageChangedAccess,
        "cmd_plugin_page_not_used" => MessageId::CmdPluginPageNotUsed,
        "cmd_plugin_page_part_lsp" => MessageId::CmdPluginPagePartLsp,
        "cmd_plugin_page_part_providers" => MessageId::CmdPluginPagePartProviders,
        "cmd_plugin_page_status_heading" => MessageId::CmdPluginPageStatusHeading,
        "cmd_plugin_page_details_title" => MessageId::CmdPluginPageDetailsTitle,
        "cmd_plugin_page_details_hint" => MessageId::CmdPluginPageDetailsHint,
        "cmd_plugin_page_after_download" => MessageId::CmdPluginPageAfterDownload,
        "cmd_plugin_page_version" => MessageId::CmdPluginPageVersion,
        "cmd_plugin_page_website" => MessageId::CmdPluginPageWebsite,
        "cmd_plugin_page_source" => MessageId::CmdPluginPageSource,
        "cmd_plugin_page_first_run_download" => MessageId::CmdPluginPageFirstRunDownload,
        "cmd_plugin_page_connector_browser" => MessageId::CmdPluginPageConnectorBrowser,
        "cmd_plugin_page_connector_fresh_browser" => MessageId::CmdPluginPageConnectorFreshBrowser,
        _ => return None,
    })
}

/// Localize who approved a plugin using the same English phrases as
/// `codewhale_plugins::host_services::approver_label`.
pub(super) fn localized_approver_label(
    locale: Locale,
    approver: Option<&codewhale_plugins::host_services::PluginApprover>,
) -> String {
    use codewhale_plugins::host_services::{AgentPosture, PluginApprover};
    let id = match approver {
        Some(PluginApprover::Person { .. }) => MessageId::CmdPluginAuditApprovedByYou,
        Some(PluginApprover::Agent(agent)) => match agent.posture {
            AgentPosture::FullAccess => MessageId::CmdPluginAuditApprovedByAgentFullAccess,
            AgentPosture::AutoReview => MessageId::CmdPluginAuditApprovedByAgentAutoReview,
            AgentPosture::CommandLine => MessageId::CmdPluginAuditApprovedByAgentShell,
        },
        Some(PluginApprover::CommandLine) => MessageId::CmdPluginAuditApprovedByCommandLine,
        None => MessageId::CmdPluginAuditApprovedByUnknown,
    };
    tr(locale, id).into_owned()
}

/// Localize who turned a plugin on.
fn localized_turned_on_by_label(
    locale: Locale,
    approver: Option<&codewhale_plugins::host_services::PluginApprover>,
) -> String {
    use codewhale_plugins::host_services::{AgentPosture, PluginApprover};
    let id = match approver {
        Some(PluginApprover::Person { .. }) => MessageId::CmdPluginAuditTurnedOnByYou,
        Some(PluginApprover::Agent(agent)) => match agent.posture {
            AgentPosture::FullAccess => MessageId::CmdPluginAuditTurnedOnByAgentFullAccess,
            AgentPosture::AutoReview => MessageId::CmdPluginAuditTurnedOnByAgentAutoReview,
            AgentPosture::CommandLine => MessageId::CmdPluginAuditTurnedOnByAgentShell,
        },
        Some(PluginApprover::CommandLine) => MessageId::CmdPluginAuditTurnedOnByCommandLine,
        None => MessageId::CmdPluginAuditTurnedOnByUnknown,
    };
    tr(locale, id).into_owned()
}

pub(crate) fn localized_plugin_approver(locale: Locale, plugin: &LoadedPlugin) -> String {
    if plugin.shipped_default() {
        tr(locale, MessageId::CmdPluginAuditShippedApproval).into_owned()
    } else {
        localized_approver_label(locale, plugin.approved_by.as_ref())
    }
}

pub(crate) fn localized_plugin_turned_on_by(locale: Locale, plugin: &LoadedPlugin) -> String {
    if plugin.shipped_default() && plugin.enabled_by.is_none() {
        tr(locale, MessageId::CmdPluginAuditShippedTurnedOn).into_owned()
    } else {
        localized_turned_on_by_label(locale, plugin.enabled_by.as_ref())
    }
}

pub(crate) fn localized_plugin_description(
    locale: Locale,
    plugin: &LoadedPlugin,
) -> Option<String> {
    if codewhale_plugins::builtin::is_bundled_agent_teams(plugin.scope, plugin.name()) {
        return Some(tr(locale, MessageId::CmdPluginAgentTeamsDescription).into_owned());
    }
    plugin
        .manifest
        .plugin
        .description
        .clone()
        .filter(|description| !description.trim().is_empty())
}

pub(super) fn enable_needs_review(
    registry: &codewhale_plugins::PluginRegistry,
    selector: &str,
) -> bool {
    registry.get(selector).is_some_and(|plugin| {
        plugin.shipped_default()
            && !plugin.enabled
            && plugin.inventory.can_activate_supported_components()
    })
}

pub(super) fn plugin_about(locale: Locale, plugin: &LoadedPlugin) -> PluginAbout {
    let present = |value: &String| !value.trim().is_empty();
    let meta = &plugin.manifest.plugin;
    PluginAbout {
        display_name: meta.display_name.clone().filter(present),
        description: localized_plugin_description(locale, plugin),
        author: meta.author.clone().filter(present),
        state: plugin_row_state(locale, plugin),
        unavailable_reason: plugin_unavailable_reason(locale, plugin),
        hooks: plugin.inventory.hooks,
        provider_hosts: plugin.manifest.provider_hosts(),
        refused_services: plugin
            .inventory
            .host_services
            .iter()
            .filter(|service| {
                codewhale_plugins::host_services::offered(**service)
                    && !plugin.host_services.contains(service)
            })
            .map(|service| format!("{} ({})", service.name(), service.label()))
            .collect(),
    }
}

pub(crate) fn plugin_review_pages(app: &mut App, selector: &str) -> Option<(String, String)> {
    let mut bundle = app.command_contexts_with_config(None);
    let mut parts = bundle
        .contexts(CommandCapabilities::PRESENTATION.union(CommandCapabilities::PLUGIN))
        .into_parts();
    let presentation = parts.presentation.as_deref_mut()?;
    let plugin = parts.plugin.as_deref()?;
    crate::commands::groups::plugins::overview::review_pages(presentation, plugin, selector)
}
