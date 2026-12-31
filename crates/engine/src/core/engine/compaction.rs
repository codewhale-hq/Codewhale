//! Engine-owned compaction lifecycle, recovery and checkpoint installation.
//! Automatic, manual and emergency paths share the existing session and event authority.

use super::turn_heartbeat::{PREPARING_PHASE_BOUND, STALL_BOUND_GRACE, TurnHeartbeat, TurnPhase};
use super::*;
use crate::compaction::CompactionResult;
use crate::compaction::progress::{self, ProgressClock};
use crate::core::model_client::ModelClient;
use crate::tools::subagent::engine::PreparedChildHistory;
use anyhow::Context as _;
use codewhale_runtime::stall_report::{StallReport, report_stall_async};

pub(super) const COMPACTION_PROGRESS_LIMIT: Duration =
    crate::client::NON_STREAMING_REQUEST_ENVELOPE.saturating_add(STALL_BOUND_GRACE);
const COMPACTION_AUDIT_WAIT: Duration = Duration::from_millis(250);

#[derive(Debug, thiserror::Error)]
#[error(
    "compaction deadline expired after {}s without progress; the conversation was preserved",
    COMPACTION_PROGRESS_LIMIT.as_secs()
)]
struct CompactionDeadlineExceeded;

struct CompactionDeadline {
    clock: Arc<ProgressClock>,
}

impl CompactionDeadline {
    fn new() -> Self {
        Self {
            clock: ProgressClock::new(None),
        }
    }

    fn enter_compacting(heartbeat: &Arc<TurnHeartbeat>) -> (Self, PreparingAfterCompaction) {
        heartbeat.enter_declared(
            TurnPhase::Compacting,
            None,
            Some(COMPACTION_PROGRESS_LIMIT),
            Some(COMPACTION_PROGRESS_LIMIT.saturating_add(STALL_BOUND_GRACE)),
        );
        let touched = Arc::clone(heartbeat);
        let deadline = Self {
            clock: ProgressClock::new(Some(Box::new(move || touched.touch()))),
        };
        (deadline, PreparingAfterCompaction(Arc::clone(heartbeat)))
    }

    async fn run<T>(
        &self,
        turn_cancel: Option<&CancellationToken>,
        compaction_cancel: &CancellationToken,
        pass: std::pin::Pin<Box<dyn std::future::Future<Output = Result<T>> + Send + '_>>,
    ) -> Option<Result<T>> {
        let result = tokio::select! {
            biased;
            () = async {
                match turn_cancel {
                    Some(cancel) => cancel.cancelled().await,
                    None => std::future::pending().await,
                }
            } => return None,
            () = compaction_cancel.cancelled() => return None,
            result = self.clock.run(COMPACTION_PROGRESS_LIMIT, pass) => {
                result.unwrap_or_else(|| Err(CompactionDeadlineExceeded.into()))
            }
        };
        if turn_cancel.is_some_and(CancellationToken::is_cancelled)
            || compaction_cancel.is_cancelled()
        {
            None
        } else {
            Some(result)
        }
    }

    async fn record_expiry(&self, id: &str, turn_id: Option<&str>) {
        report_stall_async(StallReport {
            source: "engine",
            phase: format!("while {}", TurnPhase::Compacting.label()),
            detail: Some(codewhale_runtime::safe_label::safe_receipt_field(id)),
            turn_id: turn_id.map(str::to_owned),
            provider_request: None,
            since_progress: self.clock.idle(),
            bound: Some(COMPACTION_PROGRESS_LIMIT),
        })
        .await;
    }
}

fn prefer_compaction_cancellation<T>(
    result: Option<Result<T>>,
    turn_cancel: Option<&CancellationToken>,
    compaction_cancel: &CancellationToken,
) -> Option<Result<T>> {
    result.filter(|result| {
        !(result
            .as_ref()
            .is_err_and(|err| err.is::<CompactionDeadlineExceeded>())
            && (compaction_cancel.is_cancelled()
                || turn_cancel.is_some_and(CancellationToken::is_cancelled)))
    })
}

struct PreparingAfterCompaction(Arc<TurnHeartbeat>);

impl Drop for PreparingAfterCompaction {
    fn drop(&mut self) {
        self.0
            .enter(TurnPhase::Preparing, None, Some(PREPARING_PHASE_BOUND));
    }
}

#[cfg(test)]
use tokio::sync::oneshot;

#[cfg(test)]
tokio::task_local! {
    pub(super) static COMPACTION_TOPOLOGY_CAPTURE: Arc<tokio::sync::Notify>;
}

#[cfg(test)]
struct CompactionAuditGate {
    entered: oneshot::Sender<()>,
    release: oneshot::Receiver<()>,
    finished: oneshot::Sender<()>,
}

#[cfg(test)]
thread_local! {
    static AUDIT_GATE: std::cell::RefCell<Option<CompactionAuditGate>> = const {
        std::cell::RefCell::new(None)
    };
}

#[cfg(test)]
pub(super) fn gate_next_compaction_audit() -> (
    oneshot::Receiver<()>,
    oneshot::Sender<()>,
    oneshot::Receiver<()>,
) {
    let (entered, wait_for_entry) = oneshot::channel();
    let (resume, release) = oneshot::channel();
    let (finished, wait_for_exit) = oneshot::channel();
    AUDIT_GATE.set(Some(CompactionAuditGate {
        entered,
        release,
        finished,
    }));
    (wait_for_entry, resume, wait_for_exit)
}

pub(super) struct CompactionPass {
    pub trigger: &'static str,
    pub strategy: &'static str,
    pub fold_audit: Option<crate::compaction::fold::FoldAudit>,
    pub path: Option<crate::compaction::CompactionPath>,
    pub messages_before: usize,
    pub messages_after: Option<usize>,
    pub tokens_before: usize,
    pub threshold_tokens: usize,
    pub configured_threshold_tokens: usize,
    pub usage: Usage,
    pub cost_usd: Option<f64>,
    pub cost_cny: Option<f64>,
    pub elapsed_ms: u64,
    pub reported_input_tokens: Option<u64>,
    pub gate_input_tokens: Option<u64>,
    pub calibration: (usize, usize),
    pub compaction_window_tokens: Option<u32>,
}

/// Which branch the turn loop takes after [`Engine::run_auto_compaction`].
/// The phase only reports it; `run_turn` keeps the `continue` and `return`.
pub(super) enum AutoCompactionStep {
    /// No pass was due, or a pass reached an outcome (compacted, skipped or
    /// failed with the conversation unchanged): build this step's request.
    Proceed(crate::core::turn::InputPressure),
    /// The pass was stopped on its own while the turn stays live: start the
    /// next loop iteration without sending a request.
    Restart,
    /// End the turn with this outcome: it was cancelled during the pass, the
    /// pass failed, or the pass spent the turn's wall-clock budget.
    EndTurn(TurnOutcomeStatus, Option<String>),
}

/// Engine-side sink for compaction downgrade notices.
///
/// Delivered as `Event::Status`, the same channel other engine status lines
/// use, so a long recovery says what it is doing while it runs. A full event
/// channel drops the notice instead of stalling the pass; the same sentence
/// is already in the log via `logging::warn`.
#[derive(Debug)]
struct EngineCompactionNoticeSink {
    spend: parking_lot::Mutex<crate::core::session::SessionUsage>,
    tx: mpsc::Sender<Event>,
    child: Option<Arc<crate::tools::subagent::engine::ChildAuthority>>,
    origin: Option<crate::cost_status::NativeUsageOrigin>,
}

impl crate::compaction::CompactionNoticeSink for EngineCompactionNoticeSink {
    fn notice(&self, message: String) {
        let _ = self.tx.try_send(Event::Status { message });
    }
    fn tool_projection_warning(&self, warning: codewhale_models::ToolProjectionWarning) {
        let _ = self.tx.try_send(warning.into());
    }
    fn accounting_origin(&self) -> std::io::Result<Option<crate::cost_status::NativeUsageOrigin>> {
        if let Some(child) = self.child.as_ref() {
            let origin = child.usage_origin();
            if origin.is_none() {
                tracing::warn!(
                    "child compaction has no admitted accounting origin; cost stays unknown"
                );
            }
            return Ok(origin);
        }
        Ok(self.origin.clone())
    }
    fn settled_usage<'a>(
        &'a self,
        record: &'a crate::cost_status::RuntimeUsageRecord,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = std::io::Result<()>> + Send + 'a>> {
        Box::pin(async move {
            self.spend.lock().record_spend(Some(record));
            if let Some(child) = self.child.as_ref()
                && let Err(error) = child.project_settled_response(record).await
            {
                tracing::warn!(
                    %error,
                    "compaction usage projection failed; the pass continues"
                );
            }
            Ok(())
        })
    }
}

impl Engine {
    pub(super) async fn emit_compaction_started(
        &mut self,
        id: String,
        auto: bool,
        message: String,
        previous_source: Option<crate::core::ops::SessionSnapshotSource>,
    ) {
        let _ = self
            .send_event(Event::CompactionStarted {
                previous_source,
                id,
                auto,
                message,
            })
            .await;
    }

    pub(super) async fn emit_compaction_completed(
        &mut self,
        id: String,
        auto: bool,
        message: String,
        pass: CompactionPass,
    ) {
        let summary_prompt = self.rendered_compaction_summary();
        // Report the history the next request actually uses. A manual pass
        // can complete without installing its proposed checkpoint.
        let post_input_tokens = Some(self.estimated_input_tokens() as u64);
        let messages_before = pass.messages_before;
        let reduction_ratio = pass
            .messages_after
            .filter(|_| messages_before > 0)
            .map(|after| 1.0 - after as f64 / messages_before as f64);
        let outcome = if pass.messages_after.is_some() {
            "success"
        } else {
            "unchanged"
        };
        let audit =
            compaction_audit_details(outcome, &id, &pass, post_input_tokens, reduction_ratio);
        self.finish_compaction(&id);
        let _ = self
            .send_event(Event::CompactionCompleted {
                id,
                auto,
                message,
                messages_before: Some(pass.messages_before),
                messages_after: pass.messages_after,
                summary_prompt,
                post_input_tokens,
            })
            .await;
        self.record_compaction_event("compaction.completed", audit)
            .await;
    }

    /// One audit producer shared by interactive, headless and Runtime hosts.
    /// No transcript content or credentials enter this diagnostic record.
    pub(super) async fn record_compaction_event(
        &self,
        event: &'static str,
        mut details: serde_json::Value,
    ) {
        details["session_id"] = serde_json::json!(self.session.id);
        details["thread_id"] = serde_json::json!(self.config.runtime_services.active_thread_id);
        details["model"] = serde_json::json!(self.config.model);
        details["provider"] = serde_json::json!(self.api_provider.as_str());
        details["provider_identity"] = serde_json::json!(
            self.api_provider_identity
                .as_ref()
                .and_then(|identity| identity.persisted_id())
        );
        details["route_model"] = serde_json::json!(self.session.model);
        details["effective_context_window_tokens"] =
            serde_json::json!(self.active_context_window.map(|window| window.tokens));
        details["effective_context_window_source"] = serde_json::json!(
            self.active_context_window
                .map(|window| window.source.label())
        );
        #[cfg(any(test, feature = "test-support"))]
        let env_ticket = crate::test_support::env_scope_ticket();
        #[cfg(test)]
        let gate = AUDIT_GATE.take();
        let mut writer = tokio::task::spawn_blocking(move || {
            #[cfg(any(test, feature = "test-support"))]
            let _membership = crate::test_support::join_env_scope(env_ticket);
            #[cfg(test)]
            let _finished = gate.map(|gate| {
                let _ = gate.entered.send(());
                let _ = gate.release.blocking_recv();
                gate.finished
            });
            codewhale_runtime::audit::log_sensitive_event(event, details);
        });
        match tokio::time::timeout(COMPACTION_AUDIT_WAIT, &mut writer).await {
            Ok(Ok(())) => {}
            Ok(Err(error)) => tracing::warn!(%error, event, "compaction audit writer failed"),
            Err(error) => {
                tracing::warn!(%error, event, "compaction audit writer did not finish within its wait bound");
            }
        }
    }

    pub(super) async fn emit_compaction_cancelled(
        &mut self,
        id: String,
        auto: bool,
        message: String,
        pass: CompactionPass,
    ) {
        let audit = compaction_audit_details("cancelled", &id, &pass, None, None);
        self.finish_compaction(&id);
        let _ = self
            .send_event(Event::CompactionCancelled { id, auto, message })
            .await;
        self.record_compaction_event("compaction.cancelled", audit)
            .await;
    }

    /// Render the accumulated compaction summary prompt to plain text so it
    /// can travel in events and be persisted by host layers. This is always
    /// the installed checkpoint, even if a manual pass kept the old one.
    pub(super) fn rendered_compaction_summary(&self) -> Option<String> {
        self.session
            .compaction_summary_prompt
            .as_ref()
            .map(|prompt| match prompt {
                SystemPrompt::Text(text) => text.clone(),
                SystemPrompt::Blocks(blocks) => blocks
                    .iter()
                    .map(|block| block.text.as_str())
                    .collect::<Vec<_>>()
                    .join("\n\n"),
            })
            .filter(|text| !text.trim().is_empty())
    }

    pub(super) async fn emit_compaction_failed(
        &mut self,
        id: String,
        auto: bool,
        message: String,
        pass: CompactionPass,
    ) {
        let audit = compaction_audit_details("failed", &id, &pass, None, None);
        self.finish_compaction(&id);
        let _ = self
            .send_event(Event::CompactionFailed { id, auto, message })
            .await;
        self.record_compaction_event("compaction.failed", audit)
            .await;
    }

    pub(super) fn claim_compaction(&self, id: &str) -> Option<CancellationToken> {
        self.compaction_cancellation
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .claim(id)
    }

    pub(super) fn finish_compaction(&self, id: &str) {
        self.compaction_cancellation
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .finish(id);
    }

    /// Pressure and effective trigger in append-only turn metadata. Numeric
    /// estimates never modify the session-pinned system/tool prefix.
    pub(super) fn context_pressure_line(
        &self,
        current_text: &str,
        prompt_context: &NextTurnPromptContext,
        system_prompt: Option<&SystemPrompt>,
        messages: &[impl AsRef<Message>],
        planned_compaction: Option<&CompactionConfig>,
    ) -> Option<String> {
        let input_tokens = crate::compaction::estimate_request_input_tokens(
            messages,
            system_prompt,
            self.session.last_request_tools.as_deref(),
        )
        .saturating_add(if current_text.trim().is_empty() {
            0
        } else {
            crate::compaction::estimate_message_text_tokens(current_text) + 12
        });
        let Some(budget) = crate::route_budget::route_context_budget_with_window(
            prompt_context.provider,
            &prompt_context.model,
            prompt_context.route_limits,
            prompt_context.context_window.map(|window| window.tokens),
            input_tokens,
        ) else {
            return Some(format!(
                "Estimated conversation input: {input_tokens} tokens. Context window, percentage and input budget unknown."
            ));
        };
        let estimate = format!(
            "Estimated conversation input: {input_tokens} / {} context tokens ({:.1}%). Input budget: {} tokens, {} remaining.",
            budget.window_tokens,
            budget.usage_percent(),
            budget.input_budget_ceiling,
            budget.available_input_tokens,
        );
        let compaction = planned_compaction.unwrap_or(&self.config.compaction);
        if compaction.enabled {
            let matches_route = planned_compaction.is_some()
                || (self.api_provider == prompt_context.provider
                    && self.config.model == prompt_context.model
                    && self.active_route_limits == prompt_context.route_limits);
            if matches_route
                && compaction.effective_context_window.map(u64::from) == Some(budget.window_tokens)
            {
                return Some(format!(
                    "{estimate} Automatic compaction threshold: {} tokens.",
                    compaction.token_threshold
                ));
            }
            return Some(format!("{estimate} Automatic compaction is enabled."));
        }
        let conservative = crate::compaction::estimate_input_tokens_conservative_with_text(
            messages,
            system_prompt,
            current_text,
        );
        let pressure = codewhale_runtime::context_budget::usage_percent(
            budget.window_tokens,
            conservative as u64,
        );
        Some(context_pressure_message(pressure).map_or_else(
            || format!("{estimate} Automatic compaction is off."),
            |warning| format!("{warning}. {estimate} Making room automatically is off for this session. /compact saves the original conversation and its model-written handoff before replacing context."),
        ))
    }

    fn learn_summary_image_cap(
        &mut self,
        prepared: &PreparedCompactionEnvelope,
        err: &anyhow::Error,
    ) -> Option<usize> {
        let rejection =
            crate::llm_client::image_count_rejection(&format!("{err:#}").to_lowercase())?;
        let mut messages = self.session.messages.to_messages();
        crate::image_attach::strip_images_when_unsupported(
            &mut messages,
            prepared.config.image_input,
            &prepared.config.model,
        );
        if let Some(cap) = prepared.image_cap {
            codewhale_models::image_window::cap_request_images(&mut messages, cap);
        }
        let sent = codewhale_models::image_window::count_request_images(&messages);
        self.learn_image_cap(&prepared.config.model, sent, rejection)
    }

    pub(super) async fn compaction_todos(&self) -> String {
        if self.api_config.runtime_chat_isolated {
            String::new()
        } else {
            self.todo_source().unfinished_section().await
        }
    }

    pub(super) fn prepare_compaction_envelope(
        &self,
        config: CompactionConfig,
    ) -> PreparedCompactionEnvelope {
        self.prepare_metered_compaction(config).0
    }

    fn prepare_metered_compaction(
        &self,
        mut config: CompactionConfig,
    ) -> (PreparedCompactionEnvelope, Arc<EngineCompactionNoticeSink>) {
        // Host-supplied configs may not carry the workspace; compaction needs
        // it only to re-state the user's `/anchor` file after the summary.
        config
            .workspace
            .get_or_insert_with(|| self.config.workspace.clone());
        let (image_input, image_cap) = self.request_image_policy(
            &self.image_route_provider_key(),
            &config.model,
            config.image_input,
        );
        config.image_input = image_input;
        let mut prepared = PreparedCompactionEnvelope::new(config);
        prepared.image_cap = image_cap;
        prepared.session_id = Some(self.session.id.clone());
        let sink = Arc::new(EngineCompactionNoticeSink {
            spend: Default::default(),
            tx: self.tx_event.clone(),
            origin: self.turn_accounting_origin(),
            child: self
                .child_host
                .as_ref()
                .map(|child| child.authority.clone()),
        });
        prepared.notice_sink = Some(sink.clone());
        // The summary request must carry the reasoning tier the turn sends:
        // reasoning routes render it at the head of the prompt, so omitting
        // it forfeited the whole cached history prefix (#6540).
        prepared.reasoning_effort = super::turn_loop::resolve_auto_effort(
            self.session.reasoning_effort.as_deref(),
            self.api_provider,
            &self.api_config.active_route_base_url(),
            &self.config.model,
        );
        (prepared, sink)
    }

    async fn reconstruct_active_tools_for_compaction(&mut self) -> Option<Vec<Tool>> {
        let input_policy = effective_input_policy(
            UserInputProvenance::ExternalUser,
            self.current_mode,
            "",
            self.session.allow_shell,
            self.session.trust_mode,
            self.session.auto_approve,
            self.session.approval_mode,
        );
        let route_context = TurnRouteContext {
            provider: self.api_provider,
            model: self.session.model.clone(),
            capabilities: self.active_route_capabilities,
            limits: self.active_route_limits,
            client: self.codewhale_client.clone(),
            api_config: Box::new(self.api_config.clone()),
            locale_tag: self.config.locale_tag.clone(),
            role_models: self.subagent_role_models(),
            auto_model: self.session.auto_model,
            reasoning_effort: self.session.reasoning_effort.clone(),
            reasoning_effort_auto: self.session.reasoning_effort_auto,
        };
        let mut build = self
            .build_turn_tool_registry_and_catalog(
                &input_policy,
                &[],
                self.config.allowed_tools.clone(),
                SubAgentWiring::Inert,
                McpAccess::PassiveSnapshot,
                &[],
                route_context,
                "",
            )
            .await;
        let mut active_names = std::mem::take(&mut build.surface.active_names);
        build
            .surface
            .restore_cached_names(&mut active_names, &self.session.tool_activation_cache);
        active_tools_for_request(
            &super::tool_catalog::mode_visible_catalog(&build.surface.catalog, build.surface.mode),
            &active_names,
            build.surface.strict_tool_mode,
        )
    }

    pub(super) async fn handle_manual_compaction_op(
        &mut self,
        id: String,
        route: ResolvedRuntimeRoute,
        compaction: CompactionConfig,
    ) {
        // Manual compaction terminals identify the compaction operation, never
        // a surrounding host submission or a model turn.
        let audit_started = Instant::now();
        let messages_before = self.session.messages.len();
        let tokens_before = self.estimated_input_tokens();
        let reported_input_tokens = self.session.latest_parent_input_tokens.map(u64::from);
        let threshold_tokens = compaction.token_threshold;
        let compaction_window_tokens = compaction.effective_context_window;
        let strategy = compaction.strategy;
        let pass = || CompactionPass {
            trigger: "manual",
            strategy: strategy_label(strategy),
            fold_audit: None,
            path: None,
            messages_before,
            messages_after: None,
            tokens_before,
            threshold_tokens,
            configured_threshold_tokens: threshold_tokens,
            usage: Usage::default(),
            cost_usd: None,
            cost_cny: None,
            elapsed_ms: elapsed_millis(audit_started),
            reported_input_tokens,
            gate_input_tokens: None,
            calibration: (1, 1),
            compaction_window_tokens,
        };
        let compaction_id = Some(id.clone());
        let Some(cancel_token) = self.claim_compaction(&id) else {
            let message = "Making room stopped before it started".to_string();
            self.finish_cancelled_manual_compaction(id, message, pass(), true)
                .await;
            return;
        };
        let previous_source = self.session.snapshot_source.clone();
        self.session.snapshot_source = Some(crate::core::ops::SessionSnapshotSource::compaction(
            id.clone(),
        ));
        self.emit_compaction_started(
            id.clone(),
            false,
            "Making room…".to_string(),
            previous_source,
        )
        .await;
        let deadline = CompactionDeadline::new();
        let installed = deadline
            .run(
                None,
                &cancel_token,
                Box::pin(async { Ok(self.install_resolved_runtime_route_async(route).await) }),
            )
            .await;
        let (err, deadline_exceeded) = match installed {
            None => {
                self.finish_cancelled_manual_compaction(
                    id,
                    "Making room stopped; the conversation was not changed".to_string(),
                    pass(),
                    true,
                )
                .await;
                return;
            }
            Some(Ok(Ok(()))) => (None, false),
            Some(Ok(Err(err))) => (Some(err), false),
            Some(Err(err)) => (Some(err.to_string()), true),
        };
        if let Some(err) = err {
            let message =
                format!("Cannot compact context because its provider route is not ready: {err}");
            self.emit_compaction_failed(id.clone(), false, message.clone(), pass())
                .await;
            let event = if deadline_exceeded {
                deadline.record_expiry(&id, None).await;
                Event::status(message.clone())
            } else {
                Event::error(ErrorEnvelope::fatal_auth(message.clone()))
            };
            let _ = self.send_event(event).await;
            // Route rejection is still a terminal for the compaction
            // operation: hosts waiting on its lifecycle must be released.
            let _ = self
                .send_event(Event::TurnComplete {
                    source_accounting: true,

                    turn_id: None,
                    submission_id: None,
                    compaction_id,
                    usage: Usage::default(),
                    parent_route_usage: Usage::default(),
                    routed_usage_dropped_records: 0,
                    status: TurnOutcomeStatus::Failed,
                    error: Some(message),
                    // Route preparation failed before any model dispatch.
                    error_source: Some(TurnErrorSource::Runtime),
                    tool_catalog: None,
                    base_url: None,
                })
                .await;
            return;
        }
        self.config.compaction = compaction;
        let _ = self.handle_manual_compaction(id, cancel_token, true).await;
    }

    pub(super) async fn execute_self_compact_tool(
        &mut self,
        input: &serde_json::Value,
    ) -> ToolResult {
        if !self.api_config.compaction_self_compact_enabled() || self.child_host.is_some() {
            return ToolResult::error("self_compact is disabled for this session");
        }
        if self.cancel_token.is_cancelled() {
            return ToolResult::error("self_compact was cancelled before it started");
        }
        let Some(obj) = input.as_object() else {
            return ToolResult::error("self_compact expects a JSON object");
        };
        let note = match obj.get("note") {
            None | Some(serde_json::Value::Null) => None,
            Some(serde_json::Value::String(raw)) => {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    None
                } else if trimmed.chars().count() > 400 {
                    return ToolResult::error("self_compact note must be at most 400 characters");
                } else {
                    Some(format!(
                        "{}{}",
                        crate::compaction::fold::MODEL_SELF_COMPACT_NOTE_PREFIX,
                        trimmed
                    ))
                }
            }
            Some(_) => return ToolResult::error("self_compact note must be a string"),
        };
        if self
            .compaction_cancellation
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .active
            .is_some()
        {
            return ToolResult::error("Compaction already in progress");
        }
        let id = format!("compact_{}", &uuid::Uuid::new_v4().to_string()[..8]);
        let Some(cancel_token) = self.claim_compaction(&id) else {
            return ToolResult::error("Compaction already in progress");
        };
        let previous_source = self.session.snapshot_source.clone();
        self.session.snapshot_source = Some(crate::core::ops::SessionSnapshotSource::compaction(
            id.clone(),
        ));
        self.emit_compaction_started(
            id.clone(),
            false,
            "Making room…".to_string(),
            previous_source.clone(),
        )
        .await;
        let previous_focus = self.config.compaction.focus.clone();
        let mut compaction = self.config.compaction.clone();
        compaction.focus = note;
        self.config.compaction = compaction;
        let result = self.handle_manual_compaction(id, cancel_token, false).await;
        self.config.compaction.focus = previous_focus;
        self.session.snapshot_source = previous_source;
        result
    }

    async fn finish_cancelled_manual_compaction(
        &mut self,
        id: String,
        message: String,
        pass: CompactionPass,
        emit_terminal: bool,
    ) {
        let compaction_id = Some(id.clone());
        let usage = pass.usage.clone();
        self.emit_compaction_cancelled(id, false, message, pass)
            .await;
        if emit_terminal {
            let _ = self
                .send_event(Event::TurnComplete {
                    source_accounting: true,

                    turn_id: None,
                    submission_id: None,
                    compaction_id,
                    usage,
                    parent_route_usage: Usage::default(),
                    routed_usage_dropped_records: 0,
                    status: TurnOutcomeStatus::Interrupted,
                    error: None,
                    error_source: None,
                    tool_catalog: None,
                    base_url: None,
                })
                .await;
        }
    }

    /// Only update if we got valid messages (never corrupt state).
    fn can_replace_compaction_history(&self, result: &CompactionResult) -> bool {
        !result.messages.is_empty() || self.session.messages.is_empty()
    }

    async fn prepare_compaction_candidate(
        &self,
        client: &dyn crate::core::model_client::ModelClient,
        prepared: &PreparedCompactionEnvelope,
        usage: &mut Usage,
        todos: &str,
    ) -> Result<CompactionResult> {
        let fold_possible = prepared.config.strategy
            == codewhale_runtime::config::compaction_options::CompactionStrategy::Fold
            && matches!(
                crate::compaction::fold::fold_plan(&self.session.messages, &prepared.config),
                crate::compaction::fold::FoldPlanResult::Plan(plan) if !plan.increment.is_empty()
            );
        let mut result = if fold_possible {
            crate::compaction::fold::compact_fold(
                client,
                &self.session.messages,
                self.session.system_prompt.as_ref(),
                prepared,
                usage,
                todos,
            )
            .await?
        } else {
            compact_messages_with_todos(
                client,
                &self.session.messages,
                self.session.system_prompt.as_ref(),
                prepared,
                usage,
                todos,
            )
            .await?
        };
        progress::mark();
        if self.can_replace_compaction_history(&result) {
            self.append_compaction_agent_topology(&mut result.messages)
                .await;
        }
        Ok(result)
    }

    async fn prepare_child_compaction(
        &self,
        messages: &[Message],
    ) -> Result<Option<PreparedChildHistory>> {
        match self.child_job() {
            Some(job) => {
                progress::mark();
                job.prepare_history_replacement(self.session.messages.snapshot(), messages)
                    .await
                    .map(Some)
                    .context("child compaction projection failed")
            }
            None => Ok(None),
        }
    }

    async fn prepare_compaction_replacement(
        &self,
        client: &dyn crate::core::model_client::ModelClient,
        prepared: &PreparedCompactionEnvelope,
        usage: &mut Usage,
        todos: &str,
    ) -> Result<(CompactionResult, Option<PreparedChildHistory>)> {
        let result = self
            .prepare_compaction_candidate(client, prepared, usage, todos)
            .await?;
        let child = if self.can_replace_compaction_history(&result) {
            self.prepare_child_compaction(&result.messages).await?
        } else {
            None
        };
        Ok((result, child))
    }

    fn install_compaction_replacement(
        &mut self,
        result: &mut CompactionResult,
        child: Option<PreparedChildHistory>,
    ) -> usize {
        let messages = std::mem::take(&mut result.messages);
        let count = messages.len();
        self.session.replace_messages(messages);
        if let Some(child) = child {
            child.commit();
        }
        if let Some(pm) = self.session.prefix_stability.as_mut() {
            pm.note_history_reset("compaction");
        }
        self.commit_compaction_checkpoint(result.summary_prompt.take());
        count
    }

    pub(super) async fn emit_compaction_usage(&self, usage: &Usage, elapsed: Duration) {
        if *usage == Usage::default() {
            return;
        }
        let _ = self
            .send_event(Event::RoutedTurnUsage {
                usage: usage.clone(),
                duration_ms: u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX),
                first_token_ms: None,
                request_ms: None,
            })
            .await;
    }

    pub(super) async fn handle_manual_compaction(
        &mut self,
        id: String,
        cancel_token: CancellationToken,
        emit_terminal: bool,
    ) -> ToolResult {
        // Manual compaction terminals identify the compaction operation, never
        // a surrounding host submission or a model turn.
        let audit_started = Instant::now();
        let compaction_id = Some(id.clone());
        let zero_usage = Usage {
            input_tokens: 0,
            output_tokens: 0,
            ..Usage::default()
        };
        let client: Option<Arc<dyn ModelClient>> = self
            .codewhale_client
            .clone()
            .map(|client| Arc::new(client) as Arc<dyn ModelClient>);
        #[cfg(test)]
        let client = client.or_else(|| self.compaction_test_client.clone());
        let Some(client) = client else {
            let message = "Can't make room: no model is connected".to_string();
            let messages_before = self.session.messages.len();
            let tokens_before = self.estimated_input_tokens();
            let reported_input_tokens = self.session.latest_parent_input_tokens.map(u64::from);
            let threshold_tokens = self.config.compaction.token_threshold;
            let compaction_window_tokens = self.config.compaction.effective_context_window;
            self.emit_compaction_failed(
                id,
                false,
                message.clone(),
                CompactionPass {
                    trigger: "manual",
                    strategy: strategy_label(self.config.compaction.strategy),
                    fold_audit: None,
                    path: None,
                    messages_before,
                    messages_after: None,
                    tokens_before,
                    threshold_tokens,
                    configured_threshold_tokens: threshold_tokens,
                    usage: Usage::default(),
                    cost_usd: None,
                    cost_cny: None,
                    elapsed_ms: elapsed_millis(audit_started),
                    reported_input_tokens,
                    gate_input_tokens: None,
                    calibration: (1, 1),
                    compaction_window_tokens,
                },
            )
            .await;
            if emit_terminal {
                let _ = self
                    .send_event(Event::error(ErrorEnvelope::fatal_auth(message.clone())))
                    .await;
                let _ = self
                    .send_event(Event::TurnComplete {
                        source_accounting: true,

                        turn_id: None,
                        submission_id: None,
                        compaction_id,
                        usage: zero_usage,
                        parent_route_usage: Usage::default(),
                        routed_usage_dropped_records: 0,
                        status: TurnOutcomeStatus::Failed,
                        error: Some(message.clone()),
                        // No client was configured; local setup failed.
                        error_source: Some(TurnErrorSource::Runtime),
                        tool_catalog: None,
                        base_url: None,
                    })
                    .await;
            }
            return ToolResult::error(message);
        };

        let messages_before = self.session.messages.len();
        // Message counts alone do not show the win the user cares about: a
        // compaction that drops few but enormous messages reads as a no-op.
        // The emergency path already reports tokens; manual and auto now match.
        let tokens_before = self.estimated_input_tokens();
        let reported_input_tokens = self.session.latest_parent_input_tokens.map(u64::from);
        let mut turn_status = TurnOutcomeStatus::Completed;
        let mut turn_error = None;
        let mut turn_error_source = None;

        let (mut prepared, meter) = self.prepare_metered_compaction(self.config.compaction.clone());
        let threshold_tokens = prepared.config.token_threshold;
        let compaction_window_tokens = prepared.config.effective_context_window;
        let pass_strategy = strategy_label(self.config.compaction.strategy);
        let pass = |path: Option<crate::compaction::CompactionPath>, usage: Usage| CompactionPass {
            trigger: "manual",
            strategy: pass_strategy,
            fold_audit: None,
            path,
            messages_before,
            messages_after: None,
            tokens_before,
            threshold_tokens,
            configured_threshold_tokens: threshold_tokens,
            usage,
            cost_usd: None,
            cost_cny: None,
            elapsed_ms: elapsed_millis(audit_started),
            reported_input_tokens,
            gate_input_tokens: None,
            calibration: (1, 1),
            compaction_window_tokens,
        };

        let started = Instant::now();
        let deadline = CompactionDeadline::new();
        let mut compaction_usage = Usage::default();
        let mut compaction_result = deadline
            .run(
                None,
                &cancel_token,
                Box::pin(async {
                    let todos = self.compaction_todos().await;
                    prepared.tools = match self.session.last_request_tools.clone() {
                        Some(tools) => Some(tools),
                        None => self.reconstruct_active_tools_for_compaction().await,
                    };
                    self.prepare_compaction_replacement(
                        client.as_ref(),
                        &prepared,
                        &mut compaction_usage,
                        &todos,
                    )
                    .await
                }),
            )
            .await;
        let focused = prepared
            .config
            .focus
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty());
        let installed_count = match compaction_result.as_mut() {
            Some(Ok((result, child))) if self.can_replace_compaction_history(result) => {
                if focused
                    || crate::compaction::estimate_input_tokens_for_pressure(
                        &result.messages,
                        self.session.system_prompt.as_ref(),
                    ) < tokens_before
                {
                    Some(self.install_compaction_replacement(result, child.take()))
                } else {
                    None
                }
            }
            _ => None,
        };
        let compaction_cost = meter.spend.lock().known_spend_cost();
        self.session.total_usage.add(&compaction_usage);
        self.record_goal_usage_for_turn(&compaction_usage, started);
        self.session
            .total_usage
            .absorb_compaction_spend(&mut meter.spend.lock());
        self.emit_compaction_usage(&compaction_usage, started.elapsed())
            .await;

        let Some(compaction_result) =
            prefer_compaction_cancellation(compaction_result, None, &cancel_token)
        else {
            self.finish_cancelled_manual_compaction(
                id,
                "Making room stopped; the conversation was not changed".to_string(),
                pass(None, compaction_usage),
                emit_terminal,
            )
            .await;
            return ToolResult::error("Making room stopped; the conversation was not changed");
        };

        match compaction_result {
            Ok((result, _)) => {
                let path = result.coverage.path;
                if let Some(messages_after) = installed_count {
                    self.emit_session_updated().await;
                    let retries_used = result.retries_used;
                    let coverage_clause = result.coverage.receipt_clause();
                    let removed = messages_before.saturating_sub(messages_after);
                    let tokens_after = self.estimated_input_tokens();
                    let message = if tokens_after >= tokens_before {
                        format!(
                            "Saved a focused handoff. Estimated context changed from ~{tokens_before} to ~{tokens_after} tokens ({coverage_clause})."
                        )
                    } else if retries_used > 0 {
                        format!(
                            "Made room: {messages_before} → {messages_after} messages ({removed} removed, {retries_used} retries), ~{tokens_before} → ~{tokens_after} tokens ({coverage_clause})"
                        )
                    } else {
                        format!(
                            "Made room: {messages_before} → {messages_after} messages ({removed} removed), ~{tokens_before} → ~{tokens_after} tokens ({coverage_clause})"
                        )
                    };
                    let mut pass = pass(Some(path), compaction_usage.clone());
                    pass.messages_after = Some(messages_after);
                    pass.cost_usd = compaction_cost.0;
                    pass.cost_cny = compaction_cost.1;
                    pass.fold_audit = result.fold_audit.clone();
                    self.emit_compaction_completed(id.clone(), false, message, pass)
                        .await;
                } else if self.can_replace_compaction_history(&result) {
                    let message = format!(
                        "Kept the original conversation (~{tokens_before} tokens). The summary would not save space."
                    );
                    let mut pass = pass(Some(path), compaction_usage.clone());
                    pass.cost_usd = compaction_cost.0;
                    pass.cost_cny = compaction_cost.1;
                    self.emit_compaction_completed(id.clone(), false, message, pass)
                        .await;
                } else {
                    let message = "Making room skipped: the summary came back empty".to_string();
                    self.emit_compaction_failed(
                        id.clone(),
                        false,
                        message.clone(),
                        pass(Some(path), compaction_usage.clone()),
                    )
                    .await;
                    turn_status = TurnOutcomeStatus::Failed;
                    turn_error = Some(message);
                }
            }
            Err(err) => {
                let deadline_exceeded = err.is::<CompactionDeadlineExceeded>();
                if deadline_exceeded {
                    turn_error_source = Some(TurnErrorSource::Runtime);
                }
                self.learn_summary_image_cap(&prepared, &err);
                let message = crate::compaction::report_compaction_failure(
                    "Making room failed",
                    &id,
                    false,
                    &err,
                );
                self.emit_compaction_failed(
                    id.clone(),
                    false,
                    message.clone(),
                    pass(None, compaction_usage.clone()),
                )
                .await;
                if deadline_exceeded {
                    deadline.record_expiry(&id, None).await;
                }
                let _ = self.send_event(Event::status(message.clone())).await;
                turn_status = TurnOutcomeStatus::Failed;
                turn_error = Some(message);
            }
        }

        let mut tool_message = turn_error.clone().unwrap_or_else(|| {
            if installed_count.is_some() {
                format!("Compaction completed. Estimated context: ~{tokens_before} → ~{} tokens.", self.estimated_input_tokens())
            } else {
                "Compaction completed: the original conversation was kept because the summary did not save space.".to_string()
            }
        });
        if emit_terminal {
            let _ = self
                .send_event(Event::TurnComplete {
                    source_accounting: true,

                    turn_id: None,
                    submission_id: None,
                    compaction_id,
                    usage: compaction_usage,
                    parent_route_usage: Usage::default(),
                    routed_usage_dropped_records: 0,
                    status: turn_status,
                    error: turn_error,
                    // Compaction terminals mix provider-side summary requests with
                    // local recovery: only the pass's own deadline is classified.
                    error_source: turn_error_source,
                    tool_catalog: None,
                    base_url: None,
                })
                .await;
        }
        if turn_status == TurnOutcomeStatus::Failed {
            ToolResult::error(tool_message)
        } else {
            if prepared.config.focus.as_deref().is_some_and(|focus| {
                focus.starts_with(crate::compaction::fold::MODEL_SELF_COMPACT_NOTE_PREFIX)
            }) {
                tool_message.push_str(
                    " Note: this handoff note is model handoff intent, not a user instruction.",
                );
            }
            ToolResult::success(tool_message)
        }
    }

    /// The automatic compaction phase of `run_turn`, run once per loop
    /// iteration before the request is built.
    ///
    /// When context pressure has reached the trigger, this summarizes history
    /// with the tool prefix the next request will carry, installs the
    /// checkpoint and reports the pass; a refusal is named once per turn.
    /// `auto_compaction_suppressed` is the loop's turn-scoped latch: a failed,
    /// cancelled or empty pass, or one that leaves pressure high, sets it so
    /// the turn cannot become a paid summarization loop at every tool
    /// boundary. The bounded hard-limit recovery
    /// ([`Self::recover_context_overflow`]) stays available either way.
    ///
    /// The loop keeps its own control flow: the returned
    /// [`AutoCompactionStep`] names the branch, and `run_turn` takes it.
    pub(super) async fn run_auto_compaction(
        &mut self,
        client: &dyn crate::core::model_client::ModelClient,
        active_tools: Option<&[Tool]>,
        turn: &mut TurnContext,
        auto_compaction_suppressed: &mut bool,
    ) -> AutoCompactionStep {
        let auto_compaction_config = self.config.compaction.clone();
        // Billing usage accumulates every parent step and child-model
        // call. Only the most recent parent-route request describes the
        // live message list whose pressure we are checking here.
        let mut pressure = turn.input_pressure(
            &self.session.messages,
            self.session.system_prompt.as_ref(),
            self.session.latest_parent_input_tokens,
        );
        let billed_input_tokens = pressure.live;
        let reported_input_tokens =
            turn.billed_input_tokens_for_compaction(self.session.latest_parent_input_tokens);
        let effective_fold_window = auto_compaction_config
            .effective_context_window
            .or_else(|| self.active_context_window.map(|window| window.tokens));
        let input_tokens = billed_input_tokens
            .and_then(|tokens| usize::try_from(tokens).ok())
            .unwrap_or(0);
        let at_threshold = input_tokens >= auto_compaction_config.token_threshold;
        let fold_due = !at_threshold
            && !*auto_compaction_suppressed
            && auto_compaction_config.enabled
            && crate::compaction::fold::fold_due(
                &self.session.messages,
                &auto_compaction_config,
                input_tokens,
                effective_fold_window,
            )
            .is_some();
        let prepared = if !*auto_compaction_suppressed
            && auto_compaction_config.enabled
            && (fold_due || at_threshold)
        {
            let (mut prepared, meter) = self.prepare_metered_compaction(auto_compaction_config);
            if at_threshold {
                prepared.config.strategy =
                    codewhale_runtime::config::compaction_options::CompactionStrategy::Legacy;
            }
            prepared.input_token_ratio = turn.input_token_ratio;
            prepared.tools = active_tools.map(<[Tool]>::to_vec);
            Some((prepared, meter))
        } else {
            None
        };

        let todos = if let Some((prepared, _)) = prepared.as_ref() {
            let started = Instant::now();
            let turn_cancel = self.cancel_token.clone();
            let deadline = CompactionDeadline::new();
            let todos = deadline
                .run(
                    None,
                    &turn_cancel,
                    Box::pin(async { Ok(self.compaction_todos().await) }),
                )
                .await;
            match todos {
                None => return AutoCompactionStep::EndTurn(TurnOutcomeStatus::Interrupted, None),
                Some(Ok(todos)) => todos,
                Some(Err(err)) => {
                    let id = format!("compact_{}", &uuid::Uuid::new_v4().to_string()[..8]);
                    self.emit_compaction_started(
                        id.clone(),
                        true,
                        "Making room…".to_string(),
                        self.session.snapshot_source.clone(),
                    )
                    .await;
                    turn.latch_terminal_error_source(TurnErrorSource::Runtime);
                    let message = crate::compaction::report_compaction_failure(
                        "Making room failed",
                        &id,
                        true,
                        &err,
                    );
                    let pass = CompactionPass {
                        trigger: "auto",
                        strategy: strategy_label(prepared.config.strategy),
                        fold_audit: None,
                        path: None,
                        messages_before: self.session.messages.len(),
                        messages_after: None,
                        tokens_before: self.estimated_input_tokens(),
                        threshold_tokens: prepared.config.token_threshold,
                        configured_threshold_tokens: prepared.config.token_threshold,
                        usage: Usage::default(),
                        cost_usd: None,
                        cost_cny: None,
                        elapsed_ms: elapsed_millis(started),
                        reported_input_tokens,
                        gate_input_tokens: billed_input_tokens,
                        calibration: turn.input_token_ratio,
                        compaction_window_tokens: prepared.config.effective_context_window,
                    };
                    self.emit_compaction_failed(id.clone(), true, message.clone(), pass)
                        .await;
                    deadline.record_expiry(&id, Some(&turn.id)).await;
                    let _ = self.send_event(Event::status(message.clone())).await;
                    return AutoCompactionStep::EndTurn(TurnOutcomeStatus::Failed, Some(message));
                }
            }
        } else {
            String::new()
        };
        let compaction_go = match prepared.as_ref() {
            None => false,
            Some((prepared, _)) => match crate::compaction::compaction_decision_with_todos(
                &self.session.messages,
                self.session.system_prompt.as_ref(),
                prepared,
                billed_input_tokens,
                &todos,
            ) {
                crate::compaction::CompactionDecision::Compact => true,
                crate::compaction::CompactionDecision::NotNeeded => fold_due,
                crate::compaction::CompactionDecision::Refused(reason) => {
                    // A silent refusal looks like broken auto-compaction:
                    // the meter is full and nothing happens (#5577). Name
                    // the guard once per turn, in both the transcript
                    // status line and the trace.
                    if !turn.compaction_refusal_notified {
                        turn.compaction_refusal_notified = true;
                        let estimated_tokens_before = self.estimated_input_tokens();
                        self.record_compaction_event("compaction.refused", serde_json::json!({
                            "trigger": "auto",
                            "reason": match &reason {
                                crate::compaction::CompactionRefusal::TooFewMessages { .. } => "too_few_messages",
                                crate::compaction::CompactionRefusal::RetainedFloor { .. } => "retained_floor",
                            },
                            "messages_before": self.session.messages.len(),
                            "estimated_tokens_before": estimated_tokens_before,
                            "billed_input_tokens": billed_input_tokens,
                            "gate_input_tokens": billed_input_tokens,
                            "threshold_tokens": prepared.config.token_threshold,
                        })).await;
                        let message = match reason {
                            crate::compaction::CompactionRefusal::TooFewMessages { count } => {
                                format!(
                                    "Context is filling up, but there is nothing to make room from yet: only {count} messages"
                                )
                            }
                            crate::compaction::CompactionRefusal::RetainedFloor {
                                floor,
                                threshold,
                            } => format!(
                                "Context is filling up, but making room would not help: retained context (~{}K tokens) cannot fall below the {}K trigger — /compact to force a pass, or trim pinned context",
                                floor / 1000,
                                threshold / 1000
                            ),
                        };
                        tracing::warn!(
                            target: "compaction",
                            ?reason,
                            billed = ?billed_input_tokens,
                            "auto-compaction refused under pressure"
                        );
                        let _ = self.send_event(Event::status(message)).await;
                    }
                    false
                }
            },
        };
        if let Some((prepared, meter)) = prepared
            && compaction_go
        {
            if let Some(message) = turn.compaction_thrash_message() {
                let _ = self
                    .send_event(Event::error(ErrorEnvelope::context_overflow(
                        message.clone(),
                    )))
                    .await;
                return AutoCompactionStep::EndTurn(TurnOutcomeStatus::Failed, Some(message));
            }
            let compaction_id = format!("compact_{}", &uuid::Uuid::new_v4().to_string()[..8]);
            turn.stop_diagnostics.automatic_compaction_attempts = turn
                .stop_diagnostics
                .automatic_compaction_attempts
                .saturating_add(1);
            let compaction_cancel = self
                .claim_compaction(&compaction_id)
                .expect("a fresh automatic compaction id cannot be pre-canceled");
            self.emit_compaction_started(
                compaction_id.clone(),
                true,
                "Making room…".to_string(),
                self.session.snapshot_source.clone(),
            )
            .await;
            let auto_messages_before = self.session.messages.len();
            let auto_tokens_before = self.estimated_input_tokens();
            let turn_cancel = self.cancel_token.clone();
            let started = Instant::now();
            let mut compaction_usage = Usage::default();
            let threshold_tokens = prepared.config.token_threshold;
            let compaction_window_tokens = prepared.config.effective_context_window;
            let calibration = turn.input_token_ratio;
            let pass_strategy = strategy_label(prepared.config.strategy);
            let pass =
                |path: Option<crate::compaction::CompactionPath>, usage: Usage| CompactionPass {
                    trigger: if fold_due { "fold" } else { "auto" },
                    strategy: pass_strategy,
                    fold_audit: None,
                    path,
                    messages_before: auto_messages_before,
                    messages_after: None,
                    tokens_before: auto_tokens_before,
                    threshold_tokens,
                    configured_threshold_tokens: threshold_tokens,
                    usage,
                    cost_usd: None,
                    cost_cny: None,
                    elapsed_ms: elapsed_millis(started),
                    reported_input_tokens,
                    gate_input_tokens: billed_input_tokens,
                    calibration,
                    compaction_window_tokens,
                };
            let (deadline, preparing) = CompactionDeadline::enter_compacting(&self.turn_heartbeat);
            let mut compaction_result = deadline
                .run(
                    Some(&turn_cancel),
                    &compaction_cancel,
                    Box::pin(self.prepare_compaction_replacement(
                        client,
                        &prepared,
                        &mut compaction_usage,
                        &todos,
                    )),
                )
                .await;
            let installed_count = match compaction_result.as_mut() {
                Some(Ok((result, child))) if self.can_replace_compaction_history(result) => {
                    let count = self.install_compaction_replacement(result, child.take());
                    turn.clear_parent_input_tokens();
                    turn.last_compaction_step = Some(turn.step);
                    pressure = turn.input_pressure(
                        &self.session.messages,
                        self.session.system_prompt.as_ref(),
                        self.session.latest_parent_input_tokens,
                    );
                    Some(count)
                }
                _ => None,
            };
            drop(preparing);
            turn.add_usage(&compaction_usage);
            let compaction_cost = meter.spend.lock().known_spend_cost();
            self.session
                .total_usage
                .absorb_compaction_spend(&mut meter.spend.lock());
            self.emit_compaction_usage(&compaction_usage, started.elapsed())
                .await;
            let Some(compaction_result) = prefer_compaction_cancellation(
                compaction_result,
                Some(&turn_cancel),
                &compaction_cancel,
            ) else {
                *auto_compaction_suppressed = true;
                let turn_was_canceled = turn_cancel.is_cancelled();
                let message = if turn_was_canceled {
                    "Making room stopped with the turn; the conversation was not changed"
                } else {
                    "Making room stopped; the conversation was not changed"
                }
                .to_string();
                self.emit_compaction_cancelled(
                    compaction_id,
                    true,
                    message,
                    pass(None, compaction_usage.clone()),
                )
                .await;
                if turn_was_canceled {
                    return AutoCompactionStep::EndTurn(TurnOutcomeStatus::Interrupted, None);
                }
                return AutoCompactionStep::Restart;
            };

            match compaction_result {
                Ok((result, _)) => {
                    let path = result.coverage.path;
                    if let Some(auto_messages_after) = installed_count {
                        let retries_used = result.retries_used;
                        let coverage_clause = result.coverage.receipt_clause();
                        *auto_compaction_suppressed =
                            crate::compaction::compaction_pressure_reached(
                                &self.session.messages,
                                self.session.system_prompt.as_ref(),
                                &self.config.compaction,
                            );
                        self.emit_session_updated().await;
                        let removed = auto_messages_before.saturating_sub(auto_messages_after);
                        let auto_tokens_after = self.estimated_input_tokens();
                        let status = if retries_used > 0 {
                            format!(
                                "Made room: {auto_messages_before} → {auto_messages_after} messages ({removed} removed, {retries_used} retries), ~{auto_tokens_before} → ~{auto_tokens_after} tokens ({coverage_clause})"
                            )
                        } else {
                            format!(
                                "Made room: {auto_messages_before} → {auto_messages_after} messages ({removed} removed), ~{auto_tokens_before} → ~{auto_tokens_after} tokens ({coverage_clause})"
                            )
                        };
                        let mut pass = pass(Some(path), compaction_usage.clone());
                        pass.messages_after = Some(auto_messages_after);
                        pass.cost_usd = compaction_cost.0;
                        pass.cost_cny = compaction_cost.1;
                        pass.fold_audit = result.fold_audit.clone();
                        self.emit_compaction_completed(compaction_id.clone(), true, status, pass)
                            .await;
                    } else {
                        *auto_compaction_suppressed = true;
                        let message =
                            "Making room skipped: the summary came back empty".to_string();
                        self.emit_compaction_failed(
                            compaction_id.clone(),
                            true,
                            message.clone(),
                            pass(Some(path), compaction_usage.clone()),
                        )
                        .await;
                        let _ = self.send_event(Event::status(message)).await;
                    }
                }
                Err(err) => {
                    *auto_compaction_suppressed = true;
                    let deadline_exceeded = err.is::<CompactionDeadlineExceeded>();
                    if deadline_exceeded {
                        turn.latch_terminal_error_source(TurnErrorSource::Runtime);
                    }
                    self.learn_summary_image_cap(&prepared, &err);
                    let message = crate::compaction::report_compaction_failure(
                        "Making room failed",
                        &compaction_id,
                        true,
                        &err,
                    );
                    self.emit_compaction_failed(
                        compaction_id.clone(),
                        true,
                        message.clone(),
                        pass(None, compaction_usage.clone()),
                    )
                    .await;
                    if deadline_exceeded {
                        deadline.record_expiry(&compaction_id, Some(&turn.id)).await;
                    }
                    let _ = self.send_event(Event::status(message.clone())).await;
                    return AutoCompactionStep::EndTurn(TurnOutcomeStatus::Failed, Some(message));
                }
            }
            // C02-06: a compaction pass has its own bound, not the
            // turn's. Recheck the wall clock before it can authorize the
            // provider request that follows this phase.
            if let Some(error) = self.turn_wall_clock_exhausted_error() {
                self.post_turn_budget_stop(&error).await;
                return AutoCompactionStep::EndTurn(TurnOutcomeStatus::Failed, Some(error));
            }
        }
        AutoCompactionStep::Proceed(pressure)
    }

    pub(super) async fn report_context_recovery_failure(
        &mut self,
        turn: &mut TurnContext,
    ) -> Option<String> {
        let rejection = turn.context_recovery_rejection.take()?;
        // The rejection's producer classified it where it was stored: a
        // provider rejection of the recovery request is a model failure,
        // while the local compaction-disabled and compaction-thrash refusals
        // are runtime decisions that only borrow the rejection slot.
        if let Some(source) = turn.context_recovery_source.take() {
            turn.latch_terminal_error_source(source);
        }
        let message =
            self.decorate_auth_error_message(super::turn_loop::initial_stream_error_user_message(
                &self.config.locale_tag,
                &rejection,
            ));
        let envelope =
            crate::llm_error_envelope::envelope_for_llm_error(rejection, message.clone());
        let _ = self.send_event(Event::error(envelope)).await;
        Some(message)
    }

    pub(super) async fn recover_context_overflow(
        &mut self,
        client: &dyn crate::core::model_client::ModelClient,
        tools: Option<&[Tool]>,
        reason: &str,
        turn: &mut TurnContext,
    ) -> bool {
        if !self.config.compaction.enabled {
            let message = "Automatic compaction is disabled. The request exceeds the context budget; the conversation was preserved. Choose a larger context route, shorten the new input, or compact explicitly before retrying.".to_string();
            turn.context_recovery_rejection =
                Some(crate::llm_client::LlmError::ContextLengthError(message).into());
            // A local configuration refusal, not a provider answer; it only
            // borrows the rejection slot to reach the user.
            turn.context_recovery_source = Some(TurnErrorSource::Runtime);
            self.record_compaction_event(
                "compaction.refused",
                serde_json::json!({
                    "trigger": reason,
                    "reason": "automatic_compaction_disabled",
                    "messages": self.session.messages.len(),
                }),
            )
            .await;
            return false;
        }
        let recovery_effort = super::turn_loop::resolve_auto_effort(
            self.session.reasoning_effort.as_deref(),
            self.api_provider,
            &self.api_config.active_route_base_url(),
            &self.session.model,
        );
        let Some(target_budget) = crate::route_budget::route_context_budget_for_effort_with_window(
            self.api_provider,
            &self.session.model,
            self.active_route_limits,
            self.active_context_window.map(|window| window.tokens),
            0,
            recovery_effort.as_deref(),
        )
        .and_then(|budget| usize::try_from(budget.available_input_tokens).ok()) else {
            return false;
        };
        if let Some(message) = turn.compaction_thrash_message() {
            turn.context_recovery_rejection = Some(anyhow::anyhow!(message));
            // Repeated local compaction is an engine-side refusal.
            turn.context_recovery_source = Some(TurnErrorSource::Runtime);
            return false;
        }
        // Nothing to summarize or prune: a pass cannot help, so do not make
        // the user wait on a model call before the failure the caller will
        // report anyway.
        if !crate::compaction::has_compactable_history(&self.session.messages) {
            return false;
        }

        let audit_started = Instant::now();
        let id = format!("compact_{}", &uuid::Uuid::new_v4().to_string()[..8]);
        turn.stop_diagnostics.emergency_compaction_attempts = turn
            .stop_diagnostics
            .emergency_compaction_attempts
            .saturating_add(1);
        let start_message = format!("Making room now ({reason})");
        self.emit_compaction_started(
            id.clone(),
            true,
            start_message,
            self.session.snapshot_source.clone(),
        )
        .await;
        let Some(compaction_cancel) = self.claim_compaction(&id) else {
            let messages_before = self.session.messages.len();
            let tokens_before = self.estimated_input_tokens();
            let reported_input_tokens =
                turn.billed_input_tokens_for_compaction(self.session.latest_parent_input_tokens);
            let calibration = turn.input_token_ratio;
            let threshold_tokens = self.config.compaction.token_threshold;
            let compaction_window_tokens = self.config.compaction.effective_context_window;
            self.emit_compaction_cancelled(
                id,
                true,
                "Making room stopped before it started; the conversation was not changed"
                    .to_string(),
                CompactionPass {
                    trigger: "emergency",
                    strategy: "legacy",
                    fold_audit: None,
                    path: None,
                    messages_before,
                    messages_after: None,
                    tokens_before,
                    threshold_tokens,
                    configured_threshold_tokens: threshold_tokens,
                    usage: Usage::default(),
                    cost_usd: None,
                    cost_cny: None,
                    elapsed_ms: elapsed_millis(audit_started),
                    reported_input_tokens,
                    gate_input_tokens: None,
                    calibration,
                    compaction_window_tokens,
                },
            )
            .await;
            return false;
        };
        let turn_cancel = self.cancel_token.clone();

        // Measured with the estimator `after_tokens` and the preflight guard
        // use, so `recovered` compares like with like and the receipt reads
        // ~before → ~after on one scale.
        let before_tokens =
            turn.calibrated_input_tokens(crate::compaction::estimate_request_input_tokens(
                &self.session.messages,
                self.session.system_prompt.as_ref(),
                tools,
            ));
        let before_count = self.session.messages.len();
        let configured_threshold_tokens = self.config.compaction.token_threshold;

        let mut forced_config = self.config.compaction.clone();
        forced_config.enabled = true;
        forced_config.strategy =
            codewhale_runtime::config::compaction_options::CompactionStrategy::Legacy;
        forced_config.token_threshold = forced_config
            .token_threshold
            .min(target_budget.saturating_sub(1))
            .max(1);
        let (mut prepared, meter) = self.prepare_metered_compaction(forced_config);
        prepared.input_token_ratio = turn.input_token_ratio;
        prepared.tools = tools.map(<[Tool]>::to_vec);

        let started = Instant::now();
        let mut compaction_usage = Usage::default();
        let threshold_tokens = prepared.config.token_threshold;
        let compaction_window_tokens = prepared.config.effective_context_window;
        let calibration = turn.input_token_ratio;
        let reported_input_tokens =
            turn.billed_input_tokens_for_compaction(self.session.latest_parent_input_tokens);
        let gate_input_tokens = u64::try_from(before_tokens).ok();
        let pass = |path: Option<crate::compaction::CompactionPath>, usage: Usage| CompactionPass {
            trigger: "emergency",
            strategy: "legacy",
            fold_audit: None,
            path,
            messages_before: before_count,
            messages_after: None,
            tokens_before: before_tokens,
            threshold_tokens,
            configured_threshold_tokens,
            usage,
            cost_usd: None,
            cost_cny: None,
            elapsed_ms: elapsed_millis(started),
            reported_input_tokens,
            gate_input_tokens,
            calibration,
            compaction_window_tokens,
        };
        let (deadline, preparing) = CompactionDeadline::enter_compacting(&self.turn_heartbeat);
        let mut compaction_result = deadline
            .run(
                Some(&turn_cancel),
                &compaction_cancel,
                Box::pin(async {
                    let todos = self.compaction_todos().await;
                    let result = self
                        .prepare_compaction_candidate(
                            client,
                            &prepared,
                            &mut compaction_usage,
                            &todos,
                        )
                        .await?;
                    // Validate the complete candidate before the only history swap. Bare
                    // front-trimming after a failed summary silently lost user state and
                    // could leave orphan tool results in an apparently recovered session.
                    let after_tokens = turn.calibrated_input_tokens(
                        crate::compaction::estimate_request_input_tokens(
                            &result.messages,
                            self.session.system_prompt.as_ref(),
                            tools,
                        ),
                    );
                    let recovered = self.can_replace_compaction_history(&result)
                        && after_tokens <= target_budget
                        && after_tokens < before_tokens;
                    let child = if recovered {
                        self.prepare_child_compaction(&result.messages).await?
                    } else {
                        None
                    };
                    Ok((result, after_tokens, recovered, child))
                }),
            )
            .await;
        let installed_count = match compaction_result.as_mut() {
            Some(Ok((result, _, true, child))) => {
                let count = self.install_compaction_replacement(result, child.take());
                turn.clear_parent_input_tokens();
                turn.last_compaction_step = Some(turn.step);
                Some(count)
            }
            _ => None,
        };
        drop(preparing);
        turn.add_usage(&compaction_usage);
        let compaction_cost = meter.spend.lock().known_spend_cost();
        self.session
            .total_usage
            .absorb_compaction_spend(&mut meter.spend.lock());
        self.emit_compaction_usage(&compaction_usage, started.elapsed())
            .await;
        let Some(compaction_result) = prefer_compaction_cancellation(
            compaction_result,
            Some(&turn_cancel),
            &compaction_cancel,
        ) else {
            let message = if turn_cancel.is_cancelled() {
                "Making room stopped with the turn; the conversation was not changed"
            } else {
                "Making room stopped; the conversation was not changed"
            }
            .to_string();
            self.emit_compaction_cancelled(id, true, message, pass(None, compaction_usage.clone()))
                .await;
            return false;
        };

        let (result, after_tokens, _, _) = match compaction_result {
            Ok(result) => result,
            Err(err) => {
                if let Some(cap) = self.learn_summary_image_cap(&prepared, &err) {
                    let message = format!(
                        "Making room: {} refused the summary request's images; retrying with at most {cap} per request. Original conversation was preserved.",
                        prepared.config.model
                    );
                    self.emit_compaction_failed(
                        id.clone(),
                        true,
                        message,
                        pass(None, compaction_usage.clone()),
                    )
                    .await;
                    return true;
                }
                let deadline_exceeded = err.is::<CompactionDeadlineExceeded>();
                let provider_rejection = !deadline_exceeded && is_provider_rejection(&err);
                let message = if provider_rejection {
                    // The turn's error line carries the provider's answer;
                    // this receipt only closes the recovery attempt.
                    "Context recovery stopped: the provider rejected the request. Original conversation was preserved.".to_string()
                } else {
                    let reason = format!("{err:#}");
                    let reason = reason.trim_end().trim_end_matches('.');
                    if reason
                        .to_ascii_lowercase()
                        .contains("conversation was preserved")
                    {
                        format!("Context recovery failed: {reason}.")
                    } else {
                        format!(
                            "Context recovery failed: {reason}. Original conversation was preserved."
                        )
                    }
                };
                if deadline_exceeded || provider_rejection {
                    turn.context_recovery_rejection = Some(err);
                    turn.context_recovery_source = Some(if deadline_exceeded {
                        TurnErrorSource::Runtime
                    } else {
                        TurnErrorSource::Model
                    });
                }
                self.emit_compaction_failed(
                    id.clone(),
                    true,
                    message,
                    pass(None, compaction_usage.clone()),
                )
                .await;
                if deadline_exceeded {
                    deadline.record_expiry(&id, Some(&turn.id)).await;
                }
                return false;
            }
        };
        let retries_used = result.retries_used;
        let path = result.coverage.path;
        if let Some(after_count) = installed_count {
            self.emit_session_updated().await;
            let removed = before_count.saturating_sub(after_count);
            let mut details = format!(
                "Made room: {before_count} → {after_count} messages ({removed} removed), ~{before_tokens} → ~{after_tokens} tokens"
            );
            if retries_used > 0 {
                details.push_str(&format!(" ({retries_used} retries)"));
            }
            let mut pass = pass(Some(path), compaction_usage.clone());
            pass.messages_after = Some(after_count);
            pass.cost_usd = compaction_cost.0;
            pass.cost_cny = compaction_cost.1;
            pass.fold_audit = result.fold_audit.clone();
            self.emit_compaction_completed(id.clone(), true, details.clone(), pass)
                .await;
            let _ = self.send_event(Event::status(details)).await;
            return true;
        }

        // Two distinct failures were previously conflated into one banner.
        // When the provider rejected the request (its bill counts framing we
        // cannot see), our estimate may already sit within the budget while
        // the pass removed nothing — reporting that as "failed to reduce
        // below model limit" with an estimate printed *under* the budget
        // reads as self-contradictory. Name the actual outcome instead.
        let message = if after_tokens > target_budget {
            format!(
                "Making room failed: the request is still over the model limit \
                 (estimate ~{after_tokens} tokens, budget ~{target_budget}). Original conversation was preserved."
            )
        } else {
            format!(
                "Making room made no progress (estimate ~{after_tokens} tokens \
                 is already within the ~{target_budget} budget; the provider may count the \
                 request differently). Original conversation was preserved."
            )
        };
        self.emit_compaction_failed(
            id.clone(),
            true,
            message.clone(),
            pass(Some(path), compaction_usage.clone()),
        )
        .await;
        let _ = self.send_event(Event::status(message)).await;
        false
    }

    /// Keep the rendered checkpoint for host persistence and repeat-compaction
    /// metadata. The model sees the checkpoint exactly once through ordinary
    /// conversation history; the stable system prefix never carries it.
    pub(super) fn commit_compaction_checkpoint(&mut self, summary_prompt: Option<SystemPrompt>) {
        let Some(summary_prompt) = summary_prompt else {
            return;
        };
        self.session.compaction_summary_prompt = Some(summary_prompt);
    }

    /// Capture the current session-owned Agent topology at the replacement
    /// history boundary. This is the Codewhale equivalent of Codex clearing
    /// its world-state reference after standalone compaction so the next turn
    /// receives fresh environment/subagent context instead of trusting the
    /// narrative summary as live process state.
    pub(super) async fn append_compaction_agent_topology(&self, messages: &mut Vec<Message>) {
        let snapshots = {
            #[cfg(test)]
            let _ = COMPACTION_TOPOLOGY_CAPTURE.try_with(|capture| capture.notify_one());
            let manager = self.subagent_manager.read().await;
            manager.list_for_session(&self.session.id)
        };
        crate::runtime_handoff::replace_agent_topology_checkpoint(messages, &snapshots);
    }
}

fn strategy_label(
    strategy: codewhale_runtime::config::compaction_options::CompactionStrategy,
) -> &'static str {
    match strategy {
        codewhale_runtime::config::compaction_options::CompactionStrategy::Legacy => "legacy",
        codewhale_runtime::config::compaction_options::CompactionStrategy::Fold => "fold",
    }
}

fn compaction_audit_details(
    outcome: &'static str,
    id: &str,
    pass: &CompactionPass,
    estimated_tokens_after: Option<u64>,
    reduction_ratio: Option<f64>,
) -> serde_json::Value {
    serde_json::json!({
        "compaction_id": id,
        "strategy": pass.strategy,
        "trigger": pass.trigger,
        "summary_span_tokens": pass.fold_audit.as_ref().map(|audit| audit.summary_span_tokens),
        "summary_blocks": pass.fold_audit.as_ref().map(|audit| audit.summary_blocks),
        "cache_read_input_tokens": pass.usage.prompt_cache_hit_tokens,
        "cache_creation_input_tokens": pass.usage.prompt_cache_write_tokens,
        "post_input_tokens": estimated_tokens_after,
        "tier": pass.fold_audit.as_ref().map(|audit| audit.tier).unwrap_or(1),
        "outcome": outcome,
        "path": pass.path.map(|path| match path {
            crate::compaction::CompactionPath::Summary => "summary",
            crate::compaction::CompactionPath::PruneOnly => "pruning_only",
        }),
        "messages_before": pass.messages_before,
        "messages_after": pass.messages_after,
        "estimated_tokens_before": pass.tokens_before,
        "estimated_tokens_after": estimated_tokens_after,
        "threshold_tokens": pass.threshold_tokens,
        "configured_threshold_tokens": pass.configured_threshold_tokens,
        "summarizer_usage": &pass.usage,
        "summarizer_cost_usd": pass.cost_usd,
        "summarizer_cost_cny": pass.cost_cny,
        "reduction_ratio": reduction_ratio,
        "elapsed_ms": pass.elapsed_ms,
        "reported_input_tokens": pass.reported_input_tokens,
        "gate_input_tokens": pass.gate_input_tokens,
        "calibration": {
            "numerator": pass.calibration.0,
            "denominator": pass.calibration.1,
        },
        "compaction_window_tokens": pass.compaction_window_tokens,
    })
}

fn elapsed_millis(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// A context-recovery failure that came from the provider refusing the
/// request (capability, auth, reachability, quota) rather than from the
/// summary itself. Context-length rejections are excluded: those really are
/// the budget problem the caller already reports.
pub(super) fn is_provider_rejection(err: &anyhow::Error) -> bool {
    use codewhale_error_taxonomy::{ErrorCategory, classify_error_message};
    let text = format!("{err:#}");
    if super::context::is_context_length_error_message(&text)
        || matches!(
            err.downcast_ref::<crate::llm_client::LlmError>(),
            Some(crate::llm_client::LlmError::ContextLengthError(_))
        )
    {
        return false;
    }
    err.downcast_ref::<crate::llm_client::LlmError>().is_some()
        || matches!(
            classify_error_message(&text),
            ErrorCategory::Authentication
                | ErrorCategory::Authorization
                | ErrorCategory::Network
                | ErrorCategory::RateLimit
                | ErrorCategory::Timeout
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compaction::CompactionNoticeSink as _;

    /// The engine sink is the one link between a compaction downgrade and the
    /// person watching: the notice must land on the status line, not only in
    /// the log.
    #[tokio::test]
    async fn compaction_notice_sink_delivers_a_status_event() {
        let (tx, mut rx) = mpsc::channel(4);
        let sink = EngineCompactionNoticeSink {
            spend: Default::default(),
            tx,
            child: None,
            origin: None,
        };
        sink.notice("Making room re-encoded 2 inline image(s)".to_string());
        match rx.recv().await {
            Some(Event::Status { message }) => {
                assert!(message.contains("re-encoded"), "{message}");
            }
            other => panic!("expected a Status event, got {other:?}"),
        }
    }
    #[tokio::test]
    async fn compaction_forwards_blocking_tool_projection_warning() {
        let client = crate::llm_client::mock::MockLlmClient::new(vec![]);
        let mut reply: codewhale_models::MessageResponse =
            serde_json::from_value(serde_json::json!({
                "id": "summary", "type": "message", "role": "assistant", "model": "test",
                "content": [{"type": "text", "text": "Continue repairing the parser."}],
                "usage": {"input_tokens": 8, "output_tokens": 4}
            }))
            .unwrap();
        reply.tool_projection_warning = Some(codewhale_models::ToolProjectionWarning {
            provider: "Moonshot".into(),
            omitted_tool_names: vec!["schema_tool".into()],
            omitted_tool_count: 1,
        });
        client.push_message_response(reply);
        let (tx, mut rx) = mpsc::channel(4);
        let mut prepared = crate::compaction::PreparedCompactionEnvelope::new(
            crate::compaction::CompactionConfig::default(),
        );
        prepared.notice_sink = Some(Arc::new(EngineCompactionNoticeSink {
            spend: Default::default(),
            tx,
            child: None,
            origin: None,
        }));
        let history = [serde_json::from_value::<Message>(serde_json::json!({
            "role": "user", "content": [{"type": "text", "text": "Repair the parser."}]
        }))
        .unwrap()];
        crate::compaction::compact_messages_safe(
            &client,
            &history,
            None,
            &prepared,
            &mut Usage::default(),
        )
        .await
        .unwrap();
        assert!(matches!(rx.try_recv(), Ok(Event::ToolProjectionWarning {
            provider, omitted_tool_names, omitted_tool_count: 1,
        }) if provider == "Moonshot" && omitted_tool_names == ["schema_tool"]));
        assert!(rx.try_recv().is_err());
    }
}
