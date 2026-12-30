use super::*;
use crate::commands::contract::{
    localized_plugin_approver, localized_plugin_description, localized_plugin_turned_on_by,
};
use crate::commands::groups::plugins::render::{ReviewTextContext, escape_review_text};

pub(super) fn inventory_summary(
    inventory: &codewhale_plugins::manifest::PluginInventory,
    locale: Locale,
) -> String {
    let mut parts = Vec::new();
    if inventory.skills > 0 {
        parts.push(localize(
            locale,
            MessageId::ExtensionsInventorySkills,
            &[("count", &inventory.skills.to_string())],
        ));
    }
    if inventory.mcp_servers > 0 {
        parts.push(localize(
            locale,
            MessageId::ExtensionsInventoryMcp,
            &[("count", &inventory.mcp_servers.to_string())],
        ));
    }
    if inventory.hooks > 0 {
        parts.push(localize(
            locale,
            MessageId::ExtensionsInventoryHooks,
            &[("count", &inventory.hooks.to_string())],
        ));
    }
    if inventory.commands > 0 {
        parts.push(localize(
            locale,
            MessageId::ExtensionsInventoryCommands,
            &[("count", &inventory.commands.to_string())],
        ));
    }
    if inventory.agents > 0 {
        parts.push(localize(
            locale,
            MessageId::ExtensionsInventoryAgents,
            &[("count", &inventory.agents.to_string())],
        ));
    }
    if parts.is_empty() {
        tr(locale, MessageId::ExtensionsInventoryNone).into_owned()
    } else {
        parts.join(", ")
    }
}

/// Say what the row *is*, in the words a person already uses for a switch.
///
/// "enabled, untrusted" named an internal pair of booleans and gave no hint
/// that anything could be done about it; a founder read the panel and said
/// "i don't know what untrusted means and i can't even do anything about
/// it". The switch now reads on/off and the review requirement reads
/// "needs review", which is both what it is and the verb `e`/Enter runs.
fn localized_plugin_state(locale: Locale, state: &str) -> String {
    let id = match state {
        "active" => MessageId::ExtensionsStateOn,
        "disabled" | "inactive" => MessageId::ExtensionsStateOff,
        "enabled-untrusted" => MessageId::ExtensionsStateNeedsReview,
        "unstaged" => MessageId::ExtensionsStateUnstaged,
        "inapplicable" => MessageId::ExtensionsStateInapplicable,
        "unsupported" => MessageId::ExtensionsStateUnsupported,
        _ => return state.to_string(),
    };
    tr(locale, id).into_owned()
}

/// The row's state line, which must answer both "is the switch on?" and
/// "is anything standing between this and running?" at once.
///
/// A bundle that is switched off *and* never reviewed reads `off · needs
/// review`, so turning it on is visibly a two-part step rather than a dead
/// `disabled` with no explanation — the exact row (`computer-use`) the
/// founder could not enable.
pub(crate) fn plugin_row_state(
    locale: Locale,
    plugin: &codewhale_plugins::types::LoadedPlugin,
) -> String {
    use codewhale_plugins::host_services::{PluginApprover, workspace_folder_name};
    if plugin.shipped_default() {
        let id = if plugin.active() {
            MessageId::CmdPluginAuditRowShippedOn
        } else if !plugin.enabled {
            MessageId::CmdPluginAuditRowShippedOff
        } else {
            MessageId::CmdPluginAuditRowShippedNotRunning
        };
        return tr(locale, id).into_owned();
    }
    let state = localized_plugin_state(locale, plugin.state_label());
    if !plugin.trusted() && plugin.approved_by.is_none() {
        if plugin.enabled {
            return state;
        }
        return format!(
            "{state} · {}",
            tr(locale, MessageId::ExtensionsStateNeedsReview)
        );
    }
    match plugin.approved_by.as_ref() {
        Some(PluginApprover::Agent(agent)) => {
            if plugin.outside_reach {
                let folder = escape_review_text(
                    workspace_folder_name(&agent.workspace),
                    ReviewTextContext::Plain,
                );
                let id = if plugin.enabled {
                    MessageId::CmdPluginAuditRowOnOnlyIn
                } else {
                    MessageId::CmdPluginAuditRowOffOnlyIn
                };
                return localize(locale, id, &[("folder", &folder)]);
            }
            if !plugin.enabled {
                return tr(locale, MessageId::CmdPluginAuditRowAgentOff).into_owned();
            }
            let id = if matches!(plugin.enabled_by, Some(PluginApprover::Person { .. })) {
                MessageId::CmdPluginAuditRowPersonEnabledAgentApproved
            } else {
                MessageId::CmdPluginAuditRowTurnedOnByAgent
            };
            tr(locale, id).into_owned()
        }
        Some(PluginApprover::CommandLine) => {
            let id = if plugin.enabled {
                MessageId::CmdPluginAuditRowCommandLineOn
            } else {
                MessageId::CmdPluginAuditRowCommandLineOff
            };
            tr(locale, id).into_owned()
        }
        None => {
            let id = if plugin.enabled {
                MessageId::CmdPluginAuditRowUnknownOn
            } else {
                MessageId::CmdPluginAuditRowUnknownOff
            };
            tr(locale, id).into_owned()
        }
        Some(PluginApprover::Person { .. }) => state,
    }
}

pub(crate) fn plugin_unavailable_reason(
    locale: Locale,
    plugin: &codewhale_plugins::types::LoadedPlugin,
) -> Option<String> {
    (plugin.inventory.native > 0
        && !codewhale_plugins::activation::extension_host_policy_enabled()
        && !plugin.inventory.can_activate_supported_components())
    .then(|| tr(locale, MessageId::CmdPluginAuditNeedsHost).into_owned())
}

pub(super) fn plugin_attribution_parts(
    locale: Locale,
    plugin: &codewhale_plugins::types::LoadedPlugin,
) -> Vec<String> {
    use codewhale_plugins::host_services::{
        PluginApprover, PluginCohort, cohort_of, short_review_date, workspace_folder_name,
    };
    let mut parts = Vec::new();
    if plugin.trusted() || plugin.approved_by.is_some() {
        let approver = localized_plugin_approver(locale, plugin);
        if let Some(ts) = plugin.reviewed_at.as_deref() {
            let date = escape_review_text(short_review_date(ts), ReviewTextContext::Plain);
            let approved_date = localize(
                locale,
                MessageId::CmdPluginAuditApprovedDate,
                &[("date", &date)],
            );
            parts.push(format!("{approver} ({approved_date})"));
        } else {
            parts.push(approver);
        }
    }
    if plugin.enabled {
        parts.push(localized_plugin_turned_on_by(locale, plugin));
    }
    if let Some(workspace) = plugin
        .approved_by
        .as_ref()
        .and_then(PluginApprover::agent_workspace)
    {
        let folder = escape_review_text(workspace_folder_name(workspace), ReviewTextContext::Plain);
        let id = if plugin.outside_reach {
            MessageId::CmdPluginAuditReachOnlyIn
        } else {
            MessageId::CmdPluginAuditReachHere
        };
        parts.push(localize(locale, id, &[("folder", &folder)]));
    }
    if plugin.trusted()
        && matches!(
            cohort_of(plugin.approved_by.as_ref()),
            PluginCohort::Agent { .. }
        )
    {
        parts.push(tr(locale, MessageId::CmdPluginAuditAgentProcessNote).into_owned());
    }
    parts
}

fn localized_trust(locale: Locale, trust: &str) -> String {
    let id = match trust {
        "trusted" => MessageId::ExtensionsTrustTrusted,
        "not-reviewed" => MessageId::ExtensionsTrustNotReviewed,
        "content-changed" => MessageId::ExtensionsTrustContentChanged,
        "capabilities-changed" => MessageId::ExtensionsTrustCapabilitiesChanged,
        _ => return trust.to_string(),
    };
    tr(locale, id).into_owned()
}

fn localized_compatibility(locale: Locale, compatibility: &str) -> String {
    let id = match compatibility {
        "full" => MessageId::ExtensionsCompatibilityFull,
        "partial" => MessageId::ExtensionsCompatibilityPartial,
        "unsupported" => MessageId::ExtensionsStateUnsupported,
        _ => return compatibility.to_string(),
    };
    tr(locale, id).into_owned()
}

/// The one action a plugin row offers, wherever that row is drawn.
///
/// The Plugins tab and the marketplace's first-party row both need "what does
/// this plugin want from me right now?", and a second copy of the ladder is
/// how the marketplace ends up offering `Enable` for something already active.
pub(super) fn plugin_row_action(
    locale: Locale,
    plugin: &codewhale_plugins::types::LoadedPlugin,
) -> ExtensionAction {
    let has_error_diagnostics = plugin.diagnostics.iter().any(|diagnostic| {
        diagnostic.level == codewhale_plugins::types::PluginDiagnosticLevel::Error
    });
    if has_error_diagnostics {
        ExtensionAction::Command {
            label: tr(locale, MessageId::ExtensionsActionDiagnose).into_owned(),
            command: format!("/plugin validate {}", plugin.name()),
            disposition: RowActionDisposition::InPlacePager,
        }
    } else if plugin.active()
        || (plugin.shipped_default()
            && (plugin.enabled || !plugin.inventory.can_activate_supported_components()))
    {
        ExtensionAction::Command {
            label: tr(locale, MessageId::LaunchHintOpen).into_owned(),
            command: format!("/plugin show {}", plugin.name()),
            disposition: RowActionDisposition::InPlacePager,
        }
    } else if plugin.trusted() && !plugin.enabled {
        ExtensionAction::Command {
            label: tr(locale, MessageId::ExtensionsActionEnable).into_owned(),
            command: format!("/plugin enable {}", plugin.name()),
            disposition: RowActionDisposition::InPlace,
        }
    } else {
        // The command opens the exact-content review with its confirmation
        // control stacked on this panel. Confirming the digest runs the
        // trust mutation and the host re-reads the inventory, so the row the
        // person just reviewed reports its new state instead of the stale
        // "not reviewed" it left with.
        ExtensionAction::Command {
            label: tr(locale, MessageId::ExtensionsActionReview).into_owned(),
            command: format!("/plugin trust {}", plugin.name()),
            disposition: RowActionDisposition::InPlace,
        }
    }
}

/// The reversible on/off control for a plugin row — offered on **every**
/// plugin, reviewed or not.
///
/// Withholding the switch from an unreviewed bundle left `computer-use`
/// reading `disabled` with no way to enable it: the panel said what was
/// wrong and then refused the only gesture that could fix it. Nothing about
/// the trust boundary required that. `/plugin enable` already routes an
/// unreviewed bundle into the exact-capability review
/// (`mutate_bundle` in `commands::groups::plugins`) and only flips the
/// switch once the digest is confirmed, so handing `e` to every row widens
/// the affordance without widening what runs unreviewed.
fn plugin_row_toggle(
    locale: Locale,
    plugin: &codewhale_plugins::types::LoadedPlugin,
) -> Option<ExtensionAction> {
    Some(if plugin.enabled {
        ExtensionAction::Command {
            label: tr(locale, MessageId::ExtensionsActionDisable).into_owned(),
            command: format!("/plugin disable {}", plugin.name()),
            disposition: RowActionDisposition::InPlace,
        }
    } else {
        ExtensionAction::Command {
            label: tr(locale, MessageId::ExtensionsActionEnable).into_owned(),
            command: format!("/plugin enable {}", plugin.name()),
            disposition: RowActionDisposition::InPlace,
        }
    })
}

/// How a plugin row reads, using the same ladder as [`plugin_row_action`].
pub(super) fn plugin_row_tone(plugin: &codewhale_plugins::types::LoadedPlugin) -> ExtensionTone {
    use codewhale_plugins::host_services::PluginApprover;

    let has_error_diagnostics = plugin.diagnostics.iter().any(|diagnostic| {
        diagnostic.level == codewhale_plugins::types::PluginDiagnosticLevel::Error
    });
    if has_error_diagnostics {
        ExtensionTone::Failure
    } else if plugin.active() {
        if matches!(
            plugin.approved_by,
            Some(PluginApprover::Agent(_) | PluginApprover::CommandLine)
        ) {
            ExtensionTone::Attention
        } else {
            ExtensionTone::Ready
        }
    } else if plugin.trusted() {
        ExtensionTone::Idle
    } else {
        ExtensionTone::Attention
    }
}

pub(super) fn plugin_row_label(plugin: &codewhale_plugins::types::LoadedPlugin) -> String {
    let name = plugin
        .manifest
        .plugin
        .display_name
        .as_deref()
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(|| plugin.name());
    escape_review_text(name, ReviewTextContext::Plain)
}

pub(super) fn plugin_row_description(
    locale: Locale,
    plugin: &codewhale_plugins::types::LoadedPlugin,
) -> String {
    localized_plugin_description(locale, plugin)
        .map(|description| escape_review_text(&description, ReviewTextContext::Plain))
        .unwrap_or_else(|| inventory_summary(&plugin.inventory, locale))
}

pub(super) fn plugin_row_detail(
    locale: Locale,
    plugin: &codewhale_plugins::types::LoadedPlugin,
) -> String {
    if !plugin.trusted() {
        return format!(
            "{} · {}",
            tr(locale, MessageId::ExtensionsReviewExplainer),
            inventory_summary(&plugin.inventory, locale)
        );
    }
    let trust_key = if matches!(
        plugin.approved_by,
        Some(
            codewhale_plugins::host_services::PluginApprover::Agent(_)
                | codewhale_plugins::host_services::PluginApprover::CommandLine
        )
    ) {
        "not-reviewed"
    } else {
        plugin.trust_status.as_str()
    };
    let mut parts = Vec::new();
    if let Some(reason) = plugin_unavailable_reason(locale, plugin) {
        parts.push(reason);
    }
    parts.push(localize(
        locale,
        MessageId::ExtensionsPluginDetail,
        &[
            ("inventory", &inventory_summary(&plugin.inventory, locale)),
            ("trust", &localized_trust(locale, trust_key)),
            (
                "compatibility",
                &localized_compatibility(locale, plugin.compatibility().as_str()),
            ),
            ("diagnostics", &plugin.diagnostics.len().to_string()),
        ],
    ));
    parts.extend(plugin_attribution_parts(locale, plugin));
    parts.join(" · ")
}

pub(super) fn plugins_model(app: &App, locale: Locale) -> ExtensionsTabModel {
    let installed = app.plugin_registry.get("computer-use");
    let source = installed.and_then(computer_use::source);
    let mut by_scope = [Vec::new(), Vec::new(), Vec::new()];
    for plugin in app.plugin_registry.list() {
        if source.is_some() && installed.is_some_and(|bundle| bundle.id == plugin.id) {
            continue;
        }
        let scope = match plugin.scope {
            codewhale_plugins::types::PluginScope::Builtin => 0,
            codewhale_plugins::types::PluginScope::User => 1,
            codewhale_plugins::types::PluginScope::Workspace => 2,
        };
        let action = plugin_row_action(locale, plugin);
        let toggle = plugin_row_toggle(locale, plugin);
        by_scope[scope].push(ExtensionItem {
            id: plugin.id.as_str().to_string(),
            tone: plugin_row_tone(plugin),
            label: plugin_row_label(plugin),
            description: plugin_row_description(locale, plugin),
            state: plugin_row_state(locale, plugin),
            detail: plugin_row_detail(locale, plugin),
            action: Some(action),
            toggle,
            update: None,
            remove: None,
        });
    }
    let labels = [
        (
            "builtin",
            tr(locale, MessageId::ExtensionsGroupBuiltIn).into_owned(),
        ),
        (
            "user",
            tr(locale, MessageId::ExtensionsGroupUser).into_owned(),
        ),
        (
            "workspace",
            tr(locale, MessageId::ExtensionsGroupWorkspace).into_owned(),
        ),
    ];
    let mut groups = labels
        .into_iter()
        .zip(by_scope)
        .filter(|(_, items)| !items.is_empty())
        .map(|((id, label), items)| ExtensionGroup {
            id: id.into(),
            label,
            items,
        })
        .collect::<Vec<_>>();
    groups.insert(
        0,
        ExtensionGroup {
            id: "codewhale".into(),
            label: "Codewhale".into(),
            items: vec![computer_use::row(
                locale,
                installed,
                source,
                codewhale_plugins::install::computer_use::SWITCH_SUPPORTED,
            )],
        },
    );
    let problems = app
        .plugin_registry
        .diagnostics()
        .iter()
        .enumerate()
        .map(|(index, diagnostic)| ExtensionItem {
            id: format!("plugin-diagnostic-{index}"),
            tone: ExtensionTone::Failure,
            label: diagnostic.code.to_string(),
            description: diagnostic.message.clone(),
            state: if diagnostic.level == codewhale_plugins::types::PluginDiagnosticLevel::Error {
                tr(locale, MessageId::ExtensionsStateInvalid)
            } else {
                tr(locale, MessageId::ExtensionsStateWarning)
            }
            .into_owned(),
            detail: diagnostic
                .path
                .as_ref()
                .map(|path| path.display().to_string())
                .unwrap_or_else(|| diagnostic.message.clone()),
            action: Some(ExtensionAction::Command {
                label: tr(locale, MessageId::ExtensionsActionDiagnose).into_owned(),
                command: "/plugin validate".into(),
                disposition: RowActionDisposition::InPlacePager,
            }),
            toggle: None,
            update: None,
            remove: None,
        })
        .collect::<Vec<_>>();
    if !problems.is_empty() {
        groups.push(ExtensionGroup {
            id: "problems".into(),
            label: tr(locale, MessageId::ExtensionsGroupProblems).into_owned(),
            items: problems,
        });
    }
    ExtensionsTabModel {
        groups,
        problem: app.plugin_registry.state_error().map(ToString::to_string),
    }
}
