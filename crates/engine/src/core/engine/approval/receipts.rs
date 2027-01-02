use super::{ApprovalDecider, ApprovalOutcome, ApprovalReceipt, Engine, GrantRef, ToolError};
use crate::core::engine::NativeApprovalPublication;

impl Engine {
    pub(super) async fn commit_approval_receipt(
        &self,
        receipt: ApprovalReceipt,
    ) -> Result<(), ToolError> {
        let store = self.approval_receipt_store.clone().map_err(|error| {
            tracing::warn!(
                target: "approval",
                %error,
                "approval receipt store is unavailable"
            );
            ToolError::execution_failed(
                "Approval evidence could not be committed; tool execution was blocked.".to_string(),
            )
        })?;
        let session_id = self.session.id.clone();
        let log_path = store
            .log_path(&session_id)
            .map(|path| path.display().to_string())
            .unwrap_or_else(|_| "<unresolvable approval log path>".to_string());
        let write = tokio::task::spawn_blocking(move || store.append(&session_id, &receipt))
            .await
            .map_err(|error| {
                tracing::warn!(
                    target: "approval",
                    %error,
                    "approval receipt writer did not complete"
                );
                ToolError::execution_failed(
                    "Approval evidence could not be committed; tool execution was blocked."
                        .to_string(),
                )
            })?;
        write.map_err(|error| {
            // Name the file and the reason: an InvalidData here means the
            // on-disk approval log no longer replays (a half-written line or
            // a receipt for an unknown call), and the operator needs to know
            // which file to inspect or move aside (#5931).
            tracing::warn!(
                target: "approval",
                error_kind = ?error.kind(),
                %error,
                path = %log_path,
                "approval receipt write failed"
            );
            ToolError::execution_failed(format!(
                "Approval evidence could not be committed; tool execution was blocked. \
                 Approval log {log_path} refused the receipt ({kind:?}: {error}). \
                 If the log is corrupt, move it aside and retry; the session keeps running.",
                kind = error.kind(),
            ))
        })
    }

    /// Record the decision half. `decided_by` is `None` only for a timeout,
    /// whose outcome already names what ended the wait; a yes or a no always
    /// says who answered.
    pub(super) async fn commit_approval_outcome(
        &self,
        tool_id: &str,
        outcome: ApprovalOutcome,
        decided_by: Option<ApprovalDecider>,
    ) -> Result<(), ToolError> {
        self.commit_approval_decision(tool_id, outcome, decided_by, None)
            .await
    }

    async fn commit_approval_decision(
        &self,
        tool_id: &str,
        outcome: ApprovalOutcome,
        decided_by: Option<ApprovalDecider>,
        grant: Option<&GrantRef>,
    ) -> Result<(), ToolError> {
        self.commit_published_approval_decision(tool_id, outcome, decided_by, grant, None)
            .await
    }

    pub(super) async fn commit_published_approval_decision(
        &self,
        tool_id: &str,
        outcome: ApprovalOutcome,
        decided_by: Option<ApprovalDecider>,
        grant: Option<&GrantRef>,
        publication: Option<&NativeApprovalPublication>,
    ) -> Result<(), ToolError> {
        let mut receipt = ApprovalReceipt::decided_with(tool_id, outcome, decided_by);
        if let Some(grant) = grant {
            receipt = receipt.with_grant(grant);
        }
        if let Err(error) = self.commit_approval_receipt(receipt.clone()).await {
            if let Some(publication) = publication {
                publication
                    .fail_native(format!("Core decision receipt was not committed: {error}"));
            }
            return Err(error);
        }
        if let Some(publication) = publication {
            publication.commit(receipt).await.map_err(|error| {
                ToolError::execution_failed(format!("Core approval is durable but its Runtime publication is unconfirmed; tool execution blocked: {error}"))
            })?;
        }
        Ok(())
    }
}
