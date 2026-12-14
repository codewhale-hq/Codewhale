use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use codewhale_config::OwnerRef;

use super::HostAttachment;
use crate::core::ops::TurnInputAuthorship;
use crate::tools::ToolContext;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TeamGrant {
    Launch,
    Resume,
    Roster,
}

impl TeamGrant {
    const ALL: [Self; 3] = [Self::Launch, Self::Resume, Self::Roster];

    fn sentences(self) -> [&'static str; 2] {
        match self {
            Self::Launch => [
                "I approve the staged Agent Teams plan. Start the team now.",
                "我批准此智能体团队计划。现在启动团队。",
            ],
            Self::Resume => [
                "I approve resuming the stopped Agent Teams work.",
                "我批准恢复已停止的智能体团队工作。",
            ],
            Self::Roster => [
                "I approve the changed Agent Teams roster.",
                "我批准变更后的智能体团队成员。",
            ],
        }
    }

    pub(crate) fn refusal(self) -> String {
        match self {
            Self::Launch => {
                "The user must review this plan and choose Approve & Run in a separate turn"
                    .to_string()
            }
            Self::Resume => format!(
                "The user stopped this team. Resume it only in a turn where the user sends exactly: \"{}\"",
                self.sentences()[0]
            ),
            Self::Roster => format!(
                "Changing the roster after launch needs the user's review. Describe the change, then make it only in a turn where the user sends exactly: \"{}\"",
                self.sentences()[0]
            ),
        }
    }

    pub(crate) fn for_tool(name: &str, input: &serde_json::Value) -> Option<Self> {
        match name {
            "agent_teams_approve" => Some(Self::Launch),
            "agent_teams_resume" => Some(Self::Resume),
            "agent_teams_create_task"
                if input.get("resume").is_some_and(|resume| {
                    !matches!(
                        resume,
                        serde_json::Value::Null | serde_json::Value::Bool(false)
                    )
                }) =>
            {
                Some(Self::Resume)
            }
            "agent_teams_add_member" | "agent_teams_remove_member" => Some(Self::Roster),
            _ => None,
        }
    }
}

pub(crate) struct TeamApproval {
    kind: TeamGrant,
    owner: OwnerRef,
    workspace: PathBuf,
    session: String,
    turn: String,
    available: AtomicBool,
}

impl TeamApproval {
    pub(crate) fn requested(authorship: &TurnInputAuthorship) -> Option<TeamGrant> {
        let TurnInputAuthorship::Person(text) = authorship else {
            return None;
        };
        TeamGrant::ALL
            .into_iter()
            .find(|grant| grant.sentences().contains(&text.as_str()))
    }

    pub(crate) fn invalidate(&self) {
        self.available.store(false, Ordering::Release);
    }
}

impl HostAttachment {
    pub(crate) fn team_approval(
        &self,
        workspace: &Path,
        session: &str,
        turn: &str,
        kind: TeamGrant,
    ) -> Option<Arc<TeamApproval>> {
        let shared = &self.manager.shared;
        let selected = shared.selection(self.id);
        let mut tools = shared
            .registry
            .lock()
            .expect("registry lock")
            .live_tools()
            .into_iter()
            .filter(|tool| {
                tool.name == "agent_teams_approve"
                    && codewhale_plugins::builtin::is_bundled_agent_teams_id(
                        &tool.owner.plugin_id,
                        &tool.plugin_name,
                    )
                    && selected.includes(
                        &tool.owner.plugin_id,
                        &tool.content_hash,
                        tool.scope.as_ref(),
                    )
            });
        let owner = tools.next()?.owner;
        if tools.next().is_some() || session.is_empty() || turn.is_empty() {
            return None;
        }
        Some(Arc::new(TeamApproval {
            kind,
            owner,
            workspace: workspace.to_owned(),
            session: session.to_owned(),
            turn: turn.to_owned(),
            available: AtomicBool::new(true),
        }))
    }
}

impl ToolContext {
    pub(crate) fn take_team_approval(
        &self,
        owner: &OwnerRef,
        session: Option<&str>,
        kind: TeamGrant,
    ) -> bool {
        self.execution
            .team_approval
            .upgrade()
            .is_some_and(|approval| {
                self.execution.owner_agent_id.is_none()
                    && self.execution.child_host.is_none()
                    && self.execution.acp_host.is_none()
                    && !self
                        .execution
                        .cancel_token
                        .as_ref()
                        .is_some_and(|token| token.is_cancelled())
                    && kind == approval.kind
                    && owner == &approval.owner
                    && self.workspace == approval.workspace
                    && session == Some(approval.session.as_str())
                    && self.execution.origin_turn_id.as_deref() == Some(approval.turn.as_str())
                    && approval.available.swap(false, Ordering::AcqRel)
            })
    }

    pub(crate) fn invalidate_team_approval(&self) {
        if let Some(approval) = self.execution.team_approval.upgrade() {
            approval.invalidate();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn approval_context(kind: TeamGrant) -> (ToolContext, Arc<TeamApproval>) {
        let mut context = ToolContext::new("/workspace").with_origin_turn_id("turn");
        let grant = Arc::new(TeamApproval {
            kind,
            owner: OwnerRef {
                plugin_id: "builtin/123/agent-teams".into(),
                generation: 7,
                owner_token: "activation".into(),
            },
            workspace: context.workspace.clone(),
            session: "thread".into(),
            turn: "turn".into(),
            available: AtomicBool::new(true),
        });
        context.execution.team_approval = Arc::downgrade(&grant);
        (context, grant)
    }

    #[test]
    fn only_exact_person_authored_team_approval_qualifies() {
        for grant in TeamGrant::ALL {
            for text in grant.sentences() {
                assert_eq!(
                    TeamApproval::requested(&TurnInputAuthorship::Person(text.into())),
                    Some(grant)
                );
                assert!(
                    TeamApproval::requested(&TurnInputAuthorship::ApprovedPlan(text.into()))
                        .is_none()
                );
                assert!(
                    TeamApproval::requested(&TurnInputAuthorship::BundledTeamCommand(text.into()))
                        .is_none()
                );
                for near_match in [
                    format!(" {text}"),
                    format!("Quote: {text}"),
                    format!("{text}\n"),
                ] {
                    assert!(
                        TeamApproval::requested(&TurnInputAuthorship::Person(near_match)).is_none()
                    );
                }
            }
        }
        assert!(TeamApproval::requested(&TurnInputAuthorship::NotPerson).is_none());
        assert!(
            TeamApproval::requested(&TurnInputAuthorship::Person("Resume the team".into()))
                .is_none()
        );
    }

    #[test]
    fn approval_is_bound_to_one_owner_session_workspace_and_turn_across_clones() {
        let (context, grant) = approval_context(TeamGrant::Launch);
        let mut stale = grant.owner.clone();
        stale.generation -= 1;
        let take = |ctx: &ToolContext| {
            ctx.take_team_approval(&grant.owner, Some("thread"), TeamGrant::Launch)
        };
        assert!(!context.take_team_approval(&stale, Some("thread"), TeamGrant::Launch));
        assert!(!context.take_team_approval(&grant.owner, Some("other"), TeamGrant::Launch));
        assert!(!context.take_team_approval(&grant.owner, None, TeamGrant::Launch));
        assert!(!take(&context.clone().with_origin_turn_id("another-turn")));
        assert!(!take(&context.clone().with_owner_agent("child", "worker")));
        let mut other = context.clone();
        other.workspace = "/other".into();
        assert!(!take(&other));
        assert!(take(&context.clone()));
        assert!(!take(&context));
    }

    #[test]
    fn stopped_work_and_new_members_each_need_their_own_person_grant() {
        assert_eq!(
            TeamGrant::for_tool("agent_teams_approve", &json!({})),
            Some(TeamGrant::Launch)
        );
        assert_eq!(
            TeamGrant::for_tool("agent_teams_resume", &json!({"reason": "go"})),
            Some(TeamGrant::Resume)
        );
        for resume in [json!(true), json!("true"), json!(1)] {
            assert_eq!(
                TeamGrant::for_tool("agent_teams_create_task", &json!({"resume": resume})),
                Some(TeamGrant::Resume)
            );
        }
        for input in [json!({}), json!({"resume": false}), json!({"resume": null})] {
            assert_eq!(TeamGrant::for_tool("agent_teams_create_task", &input), None);
        }
        assert_eq!(
            TeamGrant::for_tool("agent_teams_add_member", &json!({"name": "fixer"})),
            Some(TeamGrant::Roster)
        );
        assert_eq!(
            TeamGrant::for_tool("agent_teams_remove_member", &json!({"name": "fixer"})),
            Some(TeamGrant::Roster)
        );
        assert_eq!(TeamGrant::for_tool("agent_teams_status", &json!({})), None);

        for held in TeamGrant::ALL {
            for wanted in TeamGrant::ALL {
                let (context, grant) = approval_context(held);
                assert_eq!(
                    context.take_team_approval(&grant.owner, Some("thread"), wanted),
                    held == wanted,
                    "{held:?} must not satisfy {wanted:?}"
                );
            }
        }
        let (context, grant) = approval_context(TeamGrant::Resume);
        assert!(context.take_team_approval(&grant.owner, Some("thread"), TeamGrant::Resume));
        assert!(!context.take_team_approval(&grant.owner, Some("thread"), TeamGrant::Resume));
        assert!(
            TeamGrant::Resume
                .refusal()
                .contains(TeamGrant::Resume.sentences()[0])
        );
        assert!(
            TeamGrant::Roster
                .refusal()
                .contains(TeamGrant::Roster.sentences()[0])
        );
    }

    #[test]
    fn edits_cancellation_and_turn_completion_retire_unconsumed_approvals() {
        let (context, grant) = approval_context(TeamGrant::Launch);
        context.clone().invalidate_team_approval();
        assert!(!context.take_team_approval(&grant.owner, Some("thread"), TeamGrant::Launch));

        let (context, grant) = approval_context(TeamGrant::Launch);
        let cancel = tokio_util::sync::CancellationToken::new();
        cancel.cancel();
        assert!(!context.with_cancel_token(cancel).take_team_approval(
            &grant.owner,
            Some("thread"),
            TeamGrant::Launch
        ));

        let (context, grant) = approval_context(TeamGrant::Launch);
        let owner = grant.owner.clone();
        drop(grant);
        assert!(!context.take_team_approval(&owner, Some("thread"), TeamGrant::Launch));
    }
}
