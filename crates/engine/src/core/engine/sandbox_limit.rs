use super::Engine;
use crate::approval_log::ApprovalDecider;
use crate::tools::spec::ToolError;
use codewhale_runtime::config::{PostureLimit, RunPosture};
use codewhale_sandbox::SandboxPolicy;

impl Engine {
    pub(super) async fn sandbox_beyond_managed_policy(
        &self,
        policy: &SandboxPolicy,
        by: ApprovalDecider,
    ) -> Option<ToolError> {
        let config = self.api_config.clone();
        let approval = self.session.approval_mode;
        let requested = policy.config_value();
        let automatic = by != ApprovalDecider::User && *policy == SandboxPolicy::DangerFullAccess;
        #[cfg(any(test, feature = "test-support"))]
        let env_ticket = crate::test_support::env_scope_ticket();
        let limit = tokio::task::spawn_blocking(move || {
            #[cfg(any(test, feature = "test-support"))]
            let _membership = crate::test_support::join_env_scope(env_ticket);
            config.posture_limit(RunPosture {
                approval: Some(approval),
                sandbox_mode: Some(requested),
                unsandboxed_retry: automatic,
                external_agent: false,
            })
        })
        .await;
        let reason = match limit {
            Ok(Ok(Some(PostureLimit::Sandbox { allowed }))) => {
                format!("allowed sandbox modes: {allowed}")
            }
            Ok(Ok(Some(PostureLimit::Approval { allowed }))) if automatic => {
                format!("allowed approval policies: {allowed}")
            }
            Ok(Ok(_)) => return None,
            Ok(Err(error)) => format!("its policy could not be read: {error}"),
            Err(error) => format!("its policy could not be checked: {error}"),
        };
        Some(ToolError::permission_denied(format!(
            "Your organization doesn't allow the '{requested}' sandbox here ({reason}). Continue inside the current sandbox."
        )))
    }
}
