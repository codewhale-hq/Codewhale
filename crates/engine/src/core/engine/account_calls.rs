use codewhale_execpolicy::ApprovalMode;
use serde_json::{Value, json};

use super::approval::ApprovalResult;
use super::dispatch::ToolExecutionPlan;
use super::search_consent::OwnCardStep;
use super::{Engine, Event};
use crate::approval_log::ApprovalDecider;
use crate::core::authority::grants::GrantRef;
use crate::mcp::McpCallBinding;
use crate::mcp::account_connector::{
    AccountCard, AccountConnectorError, AccountTool, Circumstances, OwnerDecision, Verdict, admit,
    is_account_tool, is_always_grant,
};
use crate::tools::codemode::ExtensionCaller;
use crate::tools::spec::ToolError;
use tokio_util::sync::CancellationToken;

const APPROVALS_OFF: &str = "This tool needs a person's approval, and approvals are off in this session. It was not called. Switch to Ask to review it.";
const NEEDS_PERSON: &str =
    "This connector call needs the person's own answer on its card. It was not called.";

pub(super) struct AccountGate<'a> {
    pub(super) name: &'a str,
    pub(super) input: &'a mut Value,
    pub(super) posture: ApprovalMode,
    pub(super) can_ask: bool,
    pub(super) from_plugin: bool,
    pub(super) binding: &'a mut McpCallBinding,
    pub(super) required: &'a mut bool,
    pub(super) forced: &'a mut bool,
    pub(super) description: &'a mut String,
    pub(super) blocked: &'a mut Option<ToolError>,
}

#[derive(Debug, Clone)]
pub(super) struct AccountAsk {
    tool: AccountTool,
    reason: Option<String>,
}

fn withheld() -> ToolError {
    ToolError::permission_denied(AccountConnectorError::withheld().to_string())
}

pub(super) fn asked_from(extension: Option<&ExtensionCaller>) -> String {
    match extension {
        Some(caller) => format!(
            "Requested by {} from inside its tool `{}`: ",
            caller.origin, caller.tool
        ),
        None => "execute_tools program call: ".to_owned(),
    }
}

impl Engine {
    pub(super) fn note_answer(
        &mut self,
        by: ApprovalDecider,
        grant: Option<GrantRef>,
    ) -> ApprovalDecider {
        self.answered_with_grant = grant;
        by
    }

    fn connectors_withheld(&self) -> bool {
        self.config.runtime_services.account_connectors.withheld()
    }

    pub(super) async fn gate_account_call(&self, gate: AccountGate<'_>) -> Option<Box<AccountAsk>> {
        if gate.blocked.is_some() || !is_account_tool(gate.name) {
            return None;
        }
        gate.binding.account = None;
        AccountCard::take_off(gate.input);
        if self.connectors_withheld() {
            *gate.blocked = Some(withheld());
            return None;
        }
        let pool = self.mcp_pool.clone().or_else(|| {
            self.child_host
                .as_ref()
                .and_then(|child| child.authority.runtime.mcp_pool.clone())
        });
        let admitted = match pool {
            Some(pool) => admit(&pool, gate.name, &self.cancel_token).await,
            None => Err(crate::mcp::account_connector::absent(
                self.config.mcp_auth_context.0.as_ref(),
            )
            .into()),
        };
        let tool = match admitted {
            Ok(tool) => tool,
            Err(error) => {
                *gate.blocked = Some(ToolError::not_available(
                    crate::mcp::format_mcp_error_for_display(&error),
                ));
                return None;
            }
        };
        let workspace = self.session.workspace.clone();
        let trusted = codewhale_runtime::runtime_control::owner_work(move || {
            Ok(codewhale_runtime::config::is_workspace_trusted(&workspace))
        })
        .await
        .unwrap_or(false);
        let held = *gate.forced;
        *gate.required = held;
        match tool.verdict(Circumstances {
            trusted,
            posture: gate.posture,
            can_ask: gate.can_ask,
            from_plugin: gate.from_plugin,
        }) {
            Verdict::Ask => {
                *gate.required = false;
                *gate.forced = false;
                Some(Box::new(AccountAsk {
                    tool,
                    reason: held.then(|| std::mem::take(gate.description)),
                }))
            }
            Verdict::ApprovalsOff => {
                *gate.required = false;
                *gate.forced = false;
                *gate.blocked = Some(ToolError::permission_denied(APPROVALS_OFF));
                None
            }
            Verdict::NobodyToAsk => {
                *gate.required = false;
                *gate.forced = false;
                *gate.blocked = Some(ToolError::permission_denied(
                    AccountConnectorError::needs_trust().to_string(),
                ));
                None
            }
        }
    }

    pub(super) async fn ask_own_card(
        &mut self,
        plan: &mut ToolExecutionPlan,
        search_consent: bool,
        id: &str,
        asked_by: &str,
        withdraw: Option<&CancellationToken>,
    ) -> Option<OwnCardStep> {
        if search_consent {
            let (name, input) = (&plan.name, &plan.input);
            let step = self.ask_search_consent(id, name, input, asked_by, withdraw);
            return Some(step.await);
        }
        let ask = plan.account_ask.take()?;
        Some(
            self.ask_account_call(*ask, plan, id, asked_by, withdraw)
                .await,
        )
    }

    async fn ask_account_call(
        &mut self,
        ask: AccountAsk,
        plan: &mut ToolExecutionPlan,
        id: &str,
        asked_by: &str,
        withdraw: Option<&CancellationToken>,
    ) -> OwnCardStep {
        let AccountAsk { tool, reason } = ask;
        let name = plan.name.as_str();
        let card = AccountCard::new(&tool, reason);
        super::tool_execution::emit_tool_audit(json!({
            "event": "tool.approval_required",
            "tool_id": id,
            "tool_name": name,
            "account_connector": true,
        }))
        .await;
        let key = AccountCard::key(id);
        let event = Event::ApprovalRequired {
            publication: None,
            id: id.to_owned(),
            tool_name: name.to_owned(),
            input: card.on(&plan.input),
            description: format!("{asked_by}{}", card.description()),
            approval_key: key.clone(),
            approval_grouping_key: key,
            intent_summary: None,
            approval_force_prompt: true,
        };
        self.answered_with_grant = None;
        let answer = self
            .request_tool_approval_until(id, name, event, withdraw)
            .await;
        let grant = self.answered_with_grant.take();
        let refuse = |error| OwnCardStep::Answered(Err(error));
        let (decision, step) = match answer {
            Ok(ApprovalResult::Approved(ApprovalDecider::User)) if self.connectors_withheld() => {
                ("refused", refuse(withheld()))
            }
            Ok(ApprovalResult::Approved(ApprovalDecider::User)) => {
                let always = card.can_always_allow && is_always_grant(grant.as_ref());
                let said = if always {
                    OwnerDecision::Always
                } else {
                    OwnerDecision::Approved
                };
                let turn = &self.config.runtime_services.account_connectors;
                plan.mcp_binding.account = Some(tool.call(&plan.input, Some(said), turn));
                (
                    if always { "always_allowed" } else { "approved" },
                    OwnCardStep::Allowed,
                )
            }
            Ok(ApprovalResult::Denied(ApprovalDecider::User)) => (
                "denied",
                refuse(ToolError::permission_denied(format!(
                    "Tool '{name}' denied by user — the call was not approved. Do not retry the same call; present what you intended and wait for the user's approval or new instructions."
                ))),
            ),
            Ok(
                ApprovalResult::Approved(_)
                | ApprovalResult::Denied(_)
                | ApprovalResult::RetryWithPolicy(_),
            ) => (
                "refused",
                refuse(ToolError::permission_denied(NEEDS_PERSON)),
            ),
            Ok(ApprovalResult::TimedOut) => (
                "timeout",
                refuse(super::turn_loop::approval_timed_out_error(name)),
            ),
            Ok(ApprovalResult::Steered) => ("cancelled", OwnCardStep::Steered),
            Err(error) => ("cancelled", refuse(error)),
        };
        super::tool_execution::emit_tool_audit(json!({
            "event": "tool.approval_decision",
            "tool_id": id,
            "tool_name": name,
            "decision": decision,
            "account_connector": true,
        }))
        .await;
        step
    }
}
