use super::*;

use crate::purge::{
    PREVIEW_REQUEST_ID_PREFIX, PurgePlan, apply_purge, emit_purge_cancelled, emit_purge_completed,
    emit_purge_failed, emit_purge_started, plan_purge, preview_confirmed, preview_request,
};

const PURGE_CANCELLED: &str = "Purge cancelled; conversation unchanged.";
const PURGE_CANNOT_ASK: &str = "Nothing was purged: this session cannot show the preview you confirm before /purge changes the conversation. Run /purge in the Codewhale terminal app, or switch this session to Full Access to apply a purge without a preview.";

impl Engine {
    pub(super) async fn handle_purge(&mut self) {
        let Some(client) = self.model_client.clone() else {
            let message = "Purge unavailable: API client not configured".to_string();
            let _ = self
                .send_event(Event::error(ErrorEnvelope::fatal_auth(message.clone())))
                .await;
            self.fail_purge(message).await;
            return;
        };
        let can_ask = self.config.user_input_responder
            && self.host_profile == EngineHostProfile::Normal
            && !self.is_acp_turn();
        if !can_ask && self.session.approval_mode != ApprovalMode::Bypass {
            self.fail_purge(PURGE_CANNOT_ASK.to_string()).await;
            return;
        }

        let _turn_control = self.begin_turn_control();
        emit_purge_started(
            &self.tx_event,
            if can_ask {
                "Agent preparing a purge preview\u{2026}"
            } else {
                "Agent context purge in progress\u{2026}"
            }
            .to_string(),
        )
        .await;
        let messages_snapshot: Vec<Message> = self.session.messages.to_vec();
        let origin = if let Some(origin) = self.turn_accounting_origin() {
            Some(origin)
        } else {
            let scope = crate::cost_status::scope_token();
            let session_id = self.session.id.clone();
            match codewhale_runtime::runtime_control::owner_work(move || {
                let manager = crate::session_manager::SessionManager::default_location()?;
                Ok(crate::cost_status::NativeUsageOrigin::session(
                    scope,
                    manager.sessions_dir().to_path_buf(),
                    session_id,
                ))
            })
            .await
            {
                Ok(origin) => Some(origin),
                Err(error) => {
                    tracing::warn!(%error, "purge accounting admission failed; continuing with unknown cost");
                    None
                }
            }
        };
        let cancel = self.cancel_token.clone();
        let planned = tokio::select! {
            biased;
            _ = cancel.cancelled() => None,
            planned = plan_purge(
                client.as_ref(),
                self.api_provider,
                &messages_snapshot,
                &self.session.model,
                self.session.reasoning_effort.clone(),
                client.effective_max_output_tokens_for_effort(
                    &self.session.model,
                    self.session.reasoning_effort.as_deref(),
                ),
                origin,
            ) => Some(planned),
        };
        let plan = match planned {
            Some(Ok(plan)) => plan,
            Some(Err(error)) => {
                self.fail_purge(error).await;
                return;
            }
            None => {
                self.cancel_purge(PURGE_CANCELLED.to_string()).await;
                return;
            }
        };

        if can_ask {
            let request_id = format!("{PREVIEW_REQUEST_ID_PREFIX}{}", uuid::Uuid::new_v4());
            let decision = self
                .await_user_input_withdrawal(
                    &request_id,
                    preview_request(plan.preview.clone()),
                    CancellationToken::new(),
                    None,
                    None,
                )
                .await;
            match decision {
                Ok(response) if preview_confirmed(&response) => {}
                Ok(_) | Err(ToolError::Cancelled { .. }) => {
                    self.cancel_purge(PURGE_CANCELLED.to_string()).await;
                    return;
                }
                Err(ToolError::Timeout { seconds }) => {
                    self.cancel_purge(format!(
                        "Purge preview expired after {seconds}s without an answer; conversation unchanged."
                    ))
                    .await;
                    return;
                }
                Err(error) => {
                    self.fail_purge(format!("Purge preview failed: {error}"))
                        .await;
                    return;
                }
            }
        }
        self.apply_purge_plan(&messages_snapshot, &plan).await;
    }

    pub(super) async fn apply_purge_plan(
        &mut self,
        messages_snapshot: &[Message],
        plan: &PurgePlan,
    ) {
        if self.session.messages.as_slice() != messages_snapshot {
            self.fail_purge(
                "Purge preview expired: the conversation changed before you confirmed, so nothing was applied. Run /purge again."
                    .to_string(),
            )
            .await;
            return;
        }
        if self.cancel_token.is_cancelled() {
            self.cancel_purge(PURGE_CANCELLED.to_string()).await;
            return;
        }
        let messages_before = messages_snapshot.len();
        let result = match apply_purge(messages_snapshot, plan, &self.session.id) {
            Ok(result) => result,
            Err(error) => {
                self.fail_purge(error).await;
                return;
            }
        };
        let changed = result.messages != messages_snapshot;
        let messages_after = result.messages.len();
        self.session.replace_messages(result.messages);
        if changed && let Some(pm) = self.session.prefix_stability.as_mut() {
            pm.note_history_reset("purge");
        }
        self.emit_session_updated().await;

        let summary = format!(
            "Purge complete: {messages_before} → {messages_after} messages \
                 ({} removed, {} condensed, {} offloaded)",
            result.removed_count, result.replaced_count, result.offloaded_count,
        );
        emit_purge_completed(
            &self.tx_event,
            messages_before,
            messages_after,
            result.removed_count,
            result.replaced_count,
            summary,
        )
        .await;
        let status = self.settle_turn_cancel_slot(TurnOutcomeStatus::Completed);
        self.emit_purge_turn_complete(status, None).await;
    }

    async fn fail_purge(&self, message: String) {
        emit_purge_failed(&self.tx_event, message.clone()).await;
        self.emit_purge_turn_complete(TurnOutcomeStatus::Failed, Some(message))
            .await;
    }

    async fn cancel_purge(&self, message: String) {
        emit_purge_cancelled(&self.tx_event, message).await;
        let status = self.settle_turn_cancel_slot(TurnOutcomeStatus::Completed);
        self.emit_purge_turn_complete(status, None).await;
    }

    async fn emit_purge_turn_complete(&self, status: TurnOutcomeStatus, error: Option<String>) {
        let _ = self
            .send_event(Event::TurnComplete {
                source_accounting: true,

                // Purge carries none of the turn, submission or compaction
                // identities: it never starts a model turn.
                turn_id: None,
                submission_id: None,
                compaction_id: None,
                usage: Usage::default(),
                parent_route_usage: Usage::default(),
                routed_usage_dropped_records: 0,
                status,
                error,
                // Purge is a local runtime operation.
                error_source: Some(TurnErrorSource::Runtime),
                tool_catalog: None,
                base_url: None,
            })
            .await;
    }
}
