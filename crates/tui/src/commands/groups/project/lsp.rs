//! `/lsp` command — approve, revoke and inspect language servers per folder.
//!
//! Bridges to the host LSP state through the portable project facet
//! (FEAT-021 D3): the handler composes byte-identical output from typed
//! status/set delegates; the TUI adapter owns all host-side LSP behavior.

use codewhale_command_contract::facets::CommandProjectContext;
use codewhale_command_contract::handler::{CommandContexts, CommandHandler};
use codewhale_command_contract::metadata::{CommandInfo, RegisterCommand};

use crate::commands::CommandResult;

pub(in crate::commands) const LSP_INFO: CommandInfo = CommandInfo {
    name: "lsp",
    aliases: &[],
    usage: "/lsp [status|approve <name>|revoke <name>]",
    description_key: "cmd_lsp_description",
};

pub(in crate::commands) struct LspCmd;

impl RegisterCommand<CommandResult> for LspCmd {
    fn info() -> &'static CommandInfo {
        &LSP_INFO
    }

    fn handler() -> CommandHandler<CommandResult> {
        CommandHandler::Contextual {
            capabilities: codewhale_command_contract::handler::CommandCapabilities::PROJECT,
            handler: lsp_contextual,
        }
    }
}

/// Contextual `/lsp` dispatch (FEAT-021 Phase 4).
///
/// Destructures the declared `PROJECT` facet with a safe missing-facet error;
/// the portable [`lsp`] handler never panics on absent capabilities.
fn lsp_contextual(contexts: CommandContexts<'_>, arg: Option<&str>) -> CommandResult {
    let mut parts = contexts.into_parts();
    let Some(project) = parts.project.as_deref_mut() else {
        return CommandResult::error("Command capability unavailable: project");
    };
    lsp(project, arg)
}

/// Portable `/lsp` dispatch. Approval is a typed slash command only: the
/// model has no route to it.
fn lsp(project: &mut dyn CommandProjectContext, arg: Option<&str>) -> CommandResult {
    let raw = arg.map(str::trim).unwrap_or("");
    let mut words = raw.split_whitespace();
    let verb = words.next().unwrap_or("");
    let names: Vec<&str> = words.collect();

    match verb {
        "" | "status" if names.is_empty() => CommandResult::message(project.lsp_status()),
        "approve" => match project.lsp_approve(&names) {
            Ok(message) => CommandResult::message(message),
            Err(error) => CommandResult::error(error),
        },
        "revoke" => match project.lsp_revoke(&names) {
            Ok(message) => CommandResult::message(message),
            Err(error) => CommandResult::error(error),
        },
        _ => CommandResult::error(format!(
            "Unknown /lsp argument `{raw}`. Use `/lsp status`, `/lsp approve <name>` or `/lsp revoke <name>`. `/lsp on` and `/lsp off` no longer exist: a language server starts only where you approved it."
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use codewhale_command_contract::facets::{ProjectGoalState, ProjectGoalStatus};

    #[derive(Default)]
    struct FakeProject {
        calls: Vec<String>,
    }

    impl CommandProjectContext for FakeProject {
        fn lsp_status(&self) -> String {
            "status report".to_owned()
        }

        fn lsp_approve(&mut self, names: &[&str]) -> Result<String, String> {
            self.calls.push(format!("approve {}", names.join(",")));
            if names == ["nope"] {
                return Err("No configured language server".to_owned());
            }
            Ok("approved".to_owned())
        }

        fn lsp_revoke(&mut self, names: &[&str]) -> Result<String, String> {
            self.calls.push(format!("revoke {}", names.join(",")));
            Ok("revoked".to_owned())
        }

        fn goal_state(&self) -> ProjectGoalState {
            ProjectGoalState {
                objective: None,
                status: ProjectGoalStatus::Active,
                pause_reason: None,
                started_at_elapsed_seconds: None,
                time_used_seconds: 0,
                token_budget: None,
                tokens_used: 0,
                session_total_tokens: 0,
                continuation_count: 0,
                pending_controls: false,
                last_known_objective: None,
                last_known_status: None,
                conversation_present: false,
                is_loading: false,
                goal_continuation_waiting: false,
            }
        }
    }

    #[test]
    fn bare_and_status_report_the_real_state() {
        for arg in [None, Some("status"), Some(" status ")] {
            let mut project = FakeProject::default();
            let result = lsp(&mut project, arg);
            assert_eq!(result.message.as_deref(), Some("status report"));
            assert!(project.calls.is_empty());
        }
    }

    #[test]
    fn approve_and_revoke_pass_every_named_server() {
        let mut project = FakeProject::default();
        assert_eq!(
            lsp(&mut project, Some("approve rust python"))
                .message
                .as_deref(),
            Some("approved")
        );
        assert_eq!(
            lsp(&mut project, Some("revoke rust")).message.as_deref(),
            Some("revoked")
        );
        assert_eq!(
            lsp(&mut project, Some("approve")).message.as_deref(),
            Some("approved")
        );
        assert_eq!(
            project.calls,
            ["approve rust,python", "revoke rust", "approve "]
        );
    }

    #[test]
    fn approval_failures_are_errors() {
        let mut project = FakeProject::default();
        let result = lsp(&mut project, Some("approve nope"));
        assert!(result.is_error);
    }

    #[test]
    fn on_and_off_are_gone_and_never_reach_the_host() {
        for arg in ["on", "off", "enable", "status extra", "bogus"] {
            let mut project = FakeProject::default();
            let result = lsp(&mut project, Some(arg));
            assert!(result.is_error, "{arg}");
            let message = result.message.expect("message");
            assert!(message.contains("`/lsp approve <name>`"), "{message}");
            assert!(project.calls.is_empty(), "{arg}");
        }
    }

    #[test]
    fn missing_project_facet_fails_safely() {
        let result = lsp_contextual(CommandContexts::empty(), Some("status"));
        assert!(result.is_error);
        assert!(
            result
                .message
                .unwrap()
                .contains("Command capability unavailable: project"),
            "missing project facet must fail safely"
        );
    }
}
