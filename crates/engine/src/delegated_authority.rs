use codewhale_execpolicy::ApprovalMode;
use codewhale_runtime::runtime_policy::RuntimePolicyProjection;

use crate::automation_manager::{AutomationRecord, UpdateAutomationRequest};
use crate::runtime_threads::ThreadRecord;
use crate::task_manager::NewTaskRequest;

/// The most a caller may hand to work it leaves behind (a durable task or a
/// scheduled automation). The model's tools and the Runtime API both decide
/// against this one type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DelegatedAuthority {
    pub allow_shell: bool,
    pub trust_mode: bool,
    pub approval: ApprovalMode,
}

impl DelegatedAuthority {
    pub const OWNER: Self = Self {
        allow_shell: true,
        trust_mode: true,
        approval: ApprovalMode::Bypass,
    };

    /// Keep each requested bit only when it is held.
    pub fn cap(
        self,
        allow_shell: Option<bool>,
        trust_mode: Option<bool>,
        auto_approve: Option<bool>,
    ) -> (Option<bool>, Option<bool>, Option<bool>) {
        (
            // An omitted flag falls back to the host's configured default, so
            // a caller without shell must say "no" for it rather than leave it
            // unset.
            match allow_shell {
                Some(requested) => Some(requested && self.allow_shell),
                None if self.allow_shell => None,
                None => Some(false),
            },
            trust_mode.map(|requested| requested && self.trust_mode),
            auto_approve.map(|requested| requested && self.approval == ApprovalMode::Bypass),
        )
    }

    /// The enabled bits that are not held, by wire name.
    pub fn exceeded_by(
        self,
        allow_shell: Option<bool>,
        trust_mode: Option<bool>,
        auto_approve: Option<bool>,
    ) -> Vec<&'static str> {
        [
            ("allow_shell", allow_shell, self.allow_shell),
            ("trust_mode", trust_mode, self.trust_mode),
            (
                "auto_approve",
                auto_approve,
                self.approval == ApprovalMode::Bypass,
            ),
        ]
        .into_iter()
        .filter(|(_, requested, held)| *requested == Some(true) && !held)
        .map(|(name, _, _)| name)
        .collect()
    }

    pub fn exceeded_by_automation(self, record: &AutomationRecord) -> Vec<&'static str> {
        self.exceeded_by(record.allow_shell, record.trust_mode, record.auto_approve)
    }

    /// Fields an edit leaves out keep their stored values, so the record that
    /// results is what counts, not only what the edit names.
    pub fn exceeded_by_update(
        self,
        record: &AutomationRecord,
        update: &UpdateAutomationRequest,
    ) -> Vec<&'static str> {
        self.exceeded_by(
            update.allow_shell.or(record.allow_shell),
            update.trust_mode.or(record.trust_mode),
            update.auto_approve.or(record.auto_approve),
        )
    }

    pub fn exceeded_by_thread(self, thread: &ThreadRecord) -> bool {
        let permission = RuntimePolicyProjection::from_persisted(
            &thread.mode,
            thread.permission_posture.as_deref(),
            thread.auto_approve,
        )
        .permission;
        permission.capped_at(self.approval) != permission
            || (thread.trust_mode && !self.trust_mode)
            || (thread.allow_shell && !self.allow_shell)
    }

    /// A task names its approval posture directly, through `auto_approve`, or
    /// through a legacy mode name. An unreadable one is left for admission to
    /// refuse.
    pub fn exceeded_by_task(self, request: &NewTaskRequest) -> Vec<&'static str> {
        let mut exceeded = self.exceeded_by(
            request.allow_shell,
            request.trust_mode,
            request.auto_approve,
        );
        let mode = request
            .mode
            .as_deref()
            .filter(|mode| !mode.trim().is_empty())
            .unwrap_or("agent");
        if let Ok(policy) = RuntimePolicyProjection::from_request(
            mode,
            request.permission_posture.as_deref(),
            request.auto_approve,
        ) && policy.permission.capped_at(self.approval) != policy.permission
        {
            if request.permission_posture.is_some() {
                exceeded.push("permission_posture");
            } else if exceeded.last() != Some(&"auto_approve") {
                exceeded.push("mode");
            }
        }
        exceeded
    }
}
