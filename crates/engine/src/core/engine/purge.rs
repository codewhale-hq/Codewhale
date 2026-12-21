use super::*;

use crate::purge::{
    PREVIEW_REQUEST_ID_PREFIX, apply_purge, emit_purge_completed, emit_purge_failed,
    emit_purge_started, plan_purge, preview_request,
};

pub(super) fn canonical_purge_response(
    request: &crate::tools::user_input::UserInputRequest,
    response: &crate::tools::user_input::UserInputResponse,
) -> crate::tools::user_input::UserInputResponse {
    use crate::purge::{PREVIEW_APPLY_LABEL, PREVIEW_CANCEL_LABEL, PREVIEW_QUESTION_ID};

    let mut response = response.clone();
    let Some(question) = request.questions.first() else {
        return response;
    };
    let (Some(apply), Some(cancel)) = (question.options.first(), question.options.get(1)) else {
        return response;
    };
    for answer in &mut response.answers {
        if answer.id != PREVIEW_QUESTION_ID {
            continue;
        }
        let canonical = if answer.label == apply.label || answer.value == apply.label {
            Some(PREVIEW_APPLY_LABEL)
        } else if answer.label == cancel.label || answer.value == cancel.label {
            Some(PREVIEW_CANCEL_LABEL)
        } else {
            None
        };
        if let Some(canonical) = canonical {
            answer.label = canonical.to_string();
            answer.value = canonical.to_string();
        }
    }
    response
}

impl Engine {
    pub(super) async fn handle_purge(&mut self) {
        let zero_usage = Usage {
            input_tokens: 0,
            output_tokens: 0,
            ..Usage::default()
        };
        let Some(client) = self.model_client.clone() else {
            let message = "Purge unavailable: API client not configured".to_string();
            emit_purge_failed(&self.tx_event, message.clone()).await;
            let _ = self
                .send_event(Event::error(ErrorEnvelope::fatal_auth(message.clone())))
                .await;
            self.emit_purge_turn_complete(zero_usage, TurnOutcomeStatus::Failed, Some(message))
                .await;
            return;
        };
        if !self.config.user_input_responder
            || self.host_profile != EngineHostProfile::Normal
            || self.is_acp_turn()
        {
            let message =
                "Purge preview requires an interactive host; the conversation was not changed"
                    .to_string();
            emit_purge_failed(&self.tx_event, message.clone()).await;
            self.emit_purge_turn_complete(zero_usage, TurnOutcomeStatus::Failed, Some(message))
                .await;
            return;
        }

        let _turn_control = self.begin_turn_control();
        emit_purge_started(
            &self.tx_event,
            "Agent preparing a purge preview\u{2026}".to_string(),
        )
        .await;
        let messages_before = self.session.messages.len();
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
        let plan = match plan_purge(
            client.as_ref(),
            self.api_provider,
            &messages_snapshot,
            &self.session.model,
            self.session.reasoning_effort.clone(),
            client.effective_max_output_tokens(&self.session.model),
            origin,
        )
        .await
        {
            Ok(plan) => plan,
            Err(error) => {
                emit_purge_failed(&self.tx_event, error.clone()).await;
                self.emit_purge_turn_complete(zero_usage, TurnOutcomeStatus::Failed, Some(error))
                    .await;
                return;
            }
        };

        let request_id = format!("{PREVIEW_REQUEST_ID_PREFIX}{}", uuid::Uuid::new_v4());
        let request = preview_request(&plan.preview);
        let decision = self
            .await_user_input_withdrawal(
                &request_id,
                request.clone(),
                CancellationToken::new(),
                None,
                None,
            )
            .await;
        let confirmed = match decision {
            Ok(response) => {
                let canonical = canonical_purge_response(&request, &response);
                crate::purge::preview_confirmed(&canonical)
            }
            Err(ToolError::Cancelled { .. }) => false,
            Err(error) => {
                let message = format!("Purge preview failed: {error}");
                emit_purge_failed(&self.tx_event, message.clone()).await;
                self.emit_purge_turn_complete(zero_usage, TurnOutcomeStatus::Failed, Some(message))
                    .await;
                return;
            }
        };
        if !confirmed {
            emit_purge_failed(
                &self.tx_event,
                "Purge cancelled; conversation unchanged.".to_string(),
            )
            .await;
            let status = self.settle_turn_cancel_slot(TurnOutcomeStatus::Completed);
            self.emit_purge_turn_complete(zero_usage, status, None)
                .await;
            return;
        }
        if self.session.messages.to_vec() != messages_snapshot {
            let message =
                "Purge preview expired: conversation changed before confirmation; nothing was applied."
                    .to_string();
            emit_purge_failed(&self.tx_event, message.clone()).await;
            self.emit_purge_turn_complete(zero_usage, TurnOutcomeStatus::Failed, Some(message))
                .await;
            return;
        }

        let result = match apply_purge(&messages_snapshot, &plan, &self.session.id) {
            Ok(result) => result,
            Err(error) => {
                emit_purge_failed(&self.tx_event, error.clone()).await;
                self.emit_purge_turn_complete(zero_usage, TurnOutcomeStatus::Failed, Some(error))
                    .await;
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
        self.emit_purge_turn_complete(zero_usage, status, None)
            .await;
    }

    async fn emit_purge_turn_complete(
        &self,
        usage: Usage,
        status: TurnOutcomeStatus,
        error: Option<String>,
    ) {
        let _ = self
            .send_event(Event::TurnComplete {
                source_accounting: true,
                turn_id: None,
                submission_id: None,
                compaction_id: None,
                usage,
                parent_route_usage: Usage::default(),
                routed_usage_dropped_records: 0,
                status,
                error,
                error_source: Some(TurnErrorSource::Runtime),
                tool_catalog: None,
                base_url: None,
            })
            .await;
    }
}
