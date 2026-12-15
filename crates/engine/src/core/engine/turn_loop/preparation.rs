//! One private phase of the existing Engine turn loop.

use super::*;

impl Engine {
    pub(super) async fn prepare_model_step(
        &mut self,
        turn: &mut TurnContext,
        tool_policy: &ToolSurfacePolicy,
        progress: &mut TurnLoopProgress,
        client: &SharedModelClient,
        inspection_surface: Option<&crate::tool_inspection::ToolSurfaceContext>,
    ) -> PhaseResult<PreparedModelStep> {
        let _timing = codewhale_runtime::logging::PhaseTimer::start("model_preparation");
        if self.rlm_host.is_some() {
            return self
                .prepare_rlm_model_step(turn, client, inspection_surface)
                .await;
        }
        let strict_tool_mode = tool_policy.strict_tool_mode;

        if self.cancel_token.is_cancelled() {
            let _ = self.send_event(Event::status("Request cancelled")).await;
            return PhaseResult::Return((TurnOutcomeStatus::Interrupted, None));
        }
        self.turn_heartbeat.enter(
            super::turn_heartbeat::TurnPhase::Preparing,
            None,
            Some(super::turn_heartbeat::PREPARING_PHASE_BOUND),
        );
        self.refresh_boot_mcp_catalog(
            tool_policy,
            &mut progress.tool_catalog,
            &mut progress.active_tool_names,
        )
        .await;
        self.record_mcp_runtime_context(tool_policy, &mut progress.tool_catalog)
            .await;
        self.record_current_constitution().await;
        self.record_current_extension_prompt_contributions().await;
        self.record_current_project_instructions().await;
        self.record_current_skills_context().await;

        // R1: the cumulative per-turn wall-clock budget. Checked at the
        // provider-request boundary so a turn that runs out of time stops
        // before authorizing another billable request, and every tool
        // result already produced stays in the transcript. Hitting it is
        // never a clean success — the turn ends `Failed` with the limit
        // named, matching how the step ceiling below reports.
        if let Some(error) = self.turn_wall_clock_exhausted_error() {
            self.post_turn_budget_stop(&error).await;
            // A local wall-clock budget stops the turn before another
            // billable request.
            turn.latch_terminal_error_source(TurnErrorSource::Runtime);
            return PhaseResult::Return((TurnOutcomeStatus::Failed, Some(error)));
        }

        if self.apply_pending_runtime_authority().await {
            if let Some(guard) = progress.fleet_denial_guard.as_mut() {
                guard.reset();
                turn.stop_diagnostics
                    .permission_denial_rounds_without_progress = 0;
            }
            progress.mode = self.current_mode;
        }
        if self.record_mode_context(self.current_mode) {
            self.emit_session_updated().await;
        }

        let mut accepted_steer = false;
        while let Some(pending) = self.next_turn_steer() {
            if pending.content.trim().is_empty() {
                // Nothing to deliver; dropping `pending` settles it.
                continue;
            }
            let (raw_steer, person_text) = self.commit_pending_steer_with_intent(pending);
            let steer = raw_steer.trim().to_string();
            accepted_steer = true;
            self.session
                .working_set
                .observe_user_message(&steer, &self.session.workspace);
            self.add_session_message(self.user_text_message_with_turn_metadata(steer))
                .await;
            if let Some(person_text) = person_text {
                let index = self.session.messages.len().saturating_sub(1);
                self.session.record_person_message(person_text, Some(index));
            }
        }
        if accepted_steer && let Some(guard) = progress.fleet_denial_guard.as_mut() {
            guard.reset();
            turn.stop_diagnostics
                .permission_denial_rounds_without_progress = 0;
        }
        if self.record_fleet_coordination_context(self.turn_fleet_coordination) {
            self.emit_session_updated().await;
        }

        // Child agents can finish while the parent model is still taking
        // tool steps. Surface queued completions before the next provider
        // request so the parent can use them immediately instead of
        // discovering them only when it eventually emits no more tools or
        // the idle handler starts a separate follow-up turn.
        if !self.is_acp_turn() {
            self.drain_subagent_completion_events("queued").await;
        }

        // The pinned system + tools prefix is frozen for the session:
        // recomposing it here from disk on every tool step is exactly what
        // kills DeepSeek's KV prefix cache once the agent writes a file
        // (the project pack listing changes -> the system hash changes ->
        // the next same-turn request is a full miss). Header changes come
        // only from explicit ops (`/model`, mode, goal, session sync),
        // which refresh under a declared reason. Volatile facts the model
        // must see mid-turn (LSP diagnostics, steer input, subagent
        // completions) are appended to history above, never spliced into
        // the frozen prefix.
        let zero_tool_turn = progress.tool_catalog.is_empty();
        if let Some(job) = self.child_job() {
            if job.authority.runtime.cancel_token.is_cancelled() {
                return PhaseResult::Return((TurnOutcomeStatus::Interrupted, None));
            }
            if job
                .deadline
                .is_some_and(|deadline| Instant::now() >= deadline)
            {
                job.stop_for_limit(codewhale_protocol::agent_run::AgentLimitKind::WallTime);
                return PhaseResult::Return((TurnOutcomeStatus::Interrupted, None));
            }
            if turn.at_max_steps() {
                job.stop_for_limit(codewhale_protocol::agent_run::AgentLimitKind::Step);
                turn.latch_terminal_error_source(TurnErrorSource::Runtime);
                return PhaseResult::Return((
                    TurnOutcomeStatus::Failed,
                    Some("child model-step work budget exhausted".into()),
                ));
            }
        }
        if turn.at_max_steps() {
            turn.stop_diagnostics.reason = Some(TurnStopReason::StepBudgetExhausted);
            if self.child_host.is_none()
                && progress.step_budget_exhaustion_is_terminal
                && !progress.final_report_sent
                && !zero_tool_turn
            {
                // A2 report-on-exhaustion: the budget died while the model
                // still owes work. Never finish silently — grant exactly
                // one final provider turn to write a bounded report, then
                // let the natural no-tool termination close the turn.
                progress.final_report_sent = true;
                turn.budget_exhausted_final_report = true;
                let notice = format!(
                    "Your model-step budget was exhausted (limit: {}, {}). You cannot continue working. Write your final report now: what you did, what you proved or found, what remains, and exact evidence. This is your last turn.",
                    turn.max_steps,
                    turn.budget_source.key_label(),
                );
                self.add_session_message(self.user_text_message_with_turn_metadata(notice))
                    .await;
                let _ = self
                    .send_event(Event::status(
                        "Model budget exhausted — final report requested",
                    ))
                    .await;
            } else if !progress.step_budget_exhaustion_is_terminal {
                return PhaseResult::Break;
            } else {
                let error = format!(
                    "Maximum model steps reached before completion (limit: {}, {})",
                    turn.max_steps,
                    turn.budget_source.key_label(),
                );
                self.post_turn_budget_stop(&error).await;
                // A configured step ceiling is local engine policy, not a
                // provider failure.
                turn.latch_terminal_error_source(TurnErrorSource::Runtime);
                return PhaseResult::Return((TurnOutcomeStatus::Failed, Some(error)));
            }
        }

        // A tool-producing response can spend the remaining goal budget
        // before this loop reaches the no-tool continuation check below.
        // Stop at the provider-request boundary so tool results remain in
        // the transcript, but no additional model request is authorized.
        // GoalState remains untouched here: the outer turn bookkeeping
        // records this usage once, then the normal cross-turn reconciler
        // publishes the terminal Blocked projection.
        // Token budget is advisory (unbounded) — surface telemetry but don't break.
        // Like grokbuild/kimicode, only verifier completion/block or backstop ends the run.
        if let Some(snapshot) = self.goal_snapshot_with_current_turn_usage(&turn.usage)
            && let Some(budget) = snapshot.token_budget
            && snapshot.tokens_used >= u64::from(budget)
        {
            let _ = self.send_event(Event::status(format!(
                        "Goal over token budget ({} / {budget} tokens) — continuing (unbounded); verify or /goal clear when done.",
                        snapshot.tokens_used
                    )))
                    .await;
        }

        let mut active_tools = active_tools_for_request(
            &super::super::tool_catalog::mode_visible_catalog(
                &progress.tool_catalog,
                progress.mode,
            ),
            &progress.active_tool_names,
            strict_tool_mode,
        );
        let guard_effort = resolve_auto_effort(
            self.session.reasoning_effort.as_deref(),
            self.api_provider,
            &self.api_config.active_route_base_url(),
            &self.config.model,
        );
        let mut output_tokens =
            crate::route_budget::effective_max_output_tokens_for_turn_with_window(
                self.api_provider,
                &self.session.model,
                self.active_route_limits,
                self.active_context_window.map(|window| window.tokens),
                turn.max_output_tokens,
                guard_effort.as_deref(),
            );
        if turn.max_output_tokens.is_some() {
            output_tokens =
                output_tokens.min(client.effective_max_output_tokens(&self.session.model));
        }
        if let Err(error) = self
            .apply_instruction_budget_notices(
                active_tools.as_deref().unwrap_or_default(),
                output_tokens,
            )
            .await
        {
            self.post_turn_budget_stop(&error).await;
            turn.latch_terminal_error_source(TurnErrorSource::Runtime);
            return PhaseResult::Return((TurnOutcomeStatus::Failed, Some(error)));
        }
        match self
            .run_auto_compaction(
                client.as_ref(),
                active_tools.as_deref(),
                turn,
                &mut progress.auto_compaction_suppressed,
            )
            .await
        {
            AutoCompactionStep::Proceed => {}
            AutoCompactionStep::Restart => return PhaseResult::Retry,
            AutoCompactionStep::EndTurn(status, error) => {
                return PhaseResult::Return((status, error));
            }
        }

        // Resolve `auto` reasoning_effort to a concrete tier (#663).
        let effective_reasoning_effort = resolve_auto_effort(
            self.session.reasoning_effort.as_deref(),
            self.api_provider,
            &self.api_config.active_route_base_url(),
            &self.config.model,
        );

        // The guard measures what the compaction gate measures: the honest
        // estimate, lifted to the provider's last bill plus the growth
        // since it. The ×1.5-inflated overflow estimate, compared against
        // the honest ceiling, refused at two
        // thirds of the budget, and emergency compaction — which targets
        // the honest budget — could never satisfy it (#6374). A request
        // the estimate still undercounts is rejected by the provider and
        // takes the bounded context-length recovery below.
        let estimated_input = turn
            .live_input_tokens_for_compaction(
                &self.session.messages,
                self.session.system_prompt.as_ref(),
                self.session.latest_parent_input_tokens,
            )
            .and_then(|tokens| usize::try_from(tokens).ok())
            .unwrap_or(0);
        let mut route_window_tokens = self
            .active_context_window
            .map(|window| u64::from(window.tokens));
        if let Some(budget) = crate::route_budget::route_context_budget_with_window(
            self.api_provider,
            &self.session.model,
            self.active_route_limits,
            self.active_context_window.map(|window| window.tokens),
            estimated_input,
        ) {
            route_window_tokens = Some(budget.window_tokens);
            let input_budget = usize::try_from(
                crate::route_budget::route_admission_input_ceiling_with_window(
                    self.api_provider,
                    &self.session.model,
                    self.active_route_limits,
                    self.active_context_window.map(|window| window.tokens),
                )
                .unwrap_or(budget.input_budget_ceiling),
            )
            .unwrap_or(usize::MAX);
            let triggered = estimated_input > input_budget;
            let output_ceiling =
                crate::route_budget::output_ceiling_source(self.api_provider, &self.session.model);
            let route_input_limit =
                crate::route_budget::route_input_limit_tokens(self.active_route_limits);
            let input_ceiling_source =
                route_input_limit.map_or("window-minus-output-headroom", |limit| {
                    if u64::from(limit) <= budget.input_budget_ceiling {
                        "route-declared-input-limit"
                    } else {
                        "window-minus-output-headroom"
                    }
                });
            tracing::debug!(
                target: "context_budget",
                provider = self.api_provider.as_str(),
                model = %self.session.model,
                resolved_route_window_tokens = budget.window_tokens,
                resolved_model_output_ceiling_tokens = ?output_ceiling.clamp_tokens(),
                resolved_model_output_ceiling_source = output_ceiling.as_str(),
                effective_request_output_cap_tokens = crate::route_budget::effective_max_output_tokens_for_turn_with_window(
                    self.api_provider,
                    &self.session.model,
                    self.active_route_limits,
                    self.active_context_window.map(|window| window.tokens),
                    turn.max_output_tokens,
                    effective_reasoning_effort.as_deref(),
                ),
                reserved_response_headroom_tokens = budget.output_cap_tokens,
                safety_headroom_tokens = codewhale_runtime::context_budget::CONTEXT_HEADROOM_TOKENS,
                resolved_route_input_limit_tokens = ?route_input_limit,
                estimated_input_tokens = estimated_input,
                input_budget_ceiling_tokens = budget.input_budget_ceiling,
                input_budget_ceiling_source = input_ceiling_source,
                remaining_input_budget_tokens = budget.available_input_tokens,
                compaction_trigger_tokens = budget.compaction_trigger_tokens,
                configured_compaction_trigger_tokens = self.config.compaction.token_threshold,
                trigger = if triggered { "preflight-token-budget" } else { "none" },
                "resolved route context budget"
            );
            if triggered {
                return self
                    .context_budget_overflow(
                        turn,
                        progress,
                        client,
                        active_tools.as_deref(),
                        estimated_input,
                        input_budget,
                    )
                    .await;
            }
        }

        if !zero_tool_turn
            && route_window_tokens.is_some_and(|window| {
                window > 0 && (estimated_input as u64).saturating_mul(100) / window >= 50
            })
            && tool_policy.allows_tool(codewhale_tools::names::PRUNE_CONTEXT_NAME)
            && progress
                .tool_catalog
                .iter()
                .any(|tool| tool.name == codewhale_tools::names::PRUNE_CONTEXT_NAME)
            && progress
                .active_tool_names
                .insert(codewhale_tools::names::PRUNE_CONTEXT_NAME.to_string())
        {
            self.session
                .pending_prefix_change_reason
                .get_or_insert_with(|| "tool_surface".to_string());
            active_tools = active_tools_for_request(
                &super::super::tool_catalog::mode_visible_catalog(
                    &progress.tool_catalog,
                    progress.mode,
                ),
                &progress.active_tool_names,
                strict_tool_mode,
            );
        }

        // #136: drain any LSP diagnostics collected since the last
        // request and inject them as a synthetic user message so the
        // model sees compile errors before its next reasoning step.
        self.flush_pending_lsp_diagnostics().await;

        // Check prefix-cache stability before building the request.
        // This detects system-prompt or tool-set drift that would
        // invalidate DeepSeek's KV prefix cache for this turn.
        // Sends an event on EVERY check so the TUI can maintain
        // its own counter for the stable-checks tally.
        let declared_change = self.session.pending_prefix_change_reason.take();
        let mut prefix_check = json!({"outcome": "unavailable"});
        if let Some(pm) = self.session.prefix_stability.as_mut() {
            let system_text = codewhale_core::prefix_cache::system_prompt_text(
                self.session.system_prompt.as_ref(),
            );
            let tools_ref: Option<&[codewhale_models::Tool]> = active_tools.as_deref();
            let outcome = pm.check(&system_text, tools_ref, declared_change.as_deref());
            prefix_check = match &outcome {
                codewhale_core::prefix_cache::PrefixCheck::Stable => json!({"outcome": "stable"}),
                codewhale_core::prefix_cache::PrefixCheck::Repinned { reason, change } => {
                    json!({"outcome": "repinned", "reason": reason, "system_changed": change.system_changed, "tools_changed": change.tools_changed})
                }
                codewhale_core::prefix_cache::PrefixCheck::Drift { change } => {
                    json!({"outcome": "drift", "component": change.label(), "system_changed": change.system_changed, "tools_changed": change.tools_changed})
                }
            };
            // C5: request N's prefix may only diverge from N-1 across a
            // DECLARED change. An undeclared drift means the pinned header
            // moved without stamping a context update — the failure that
            // silently kills the provider cache while stability claims
            // still read well. The first check initializes the pin, so it
            // is exempt.
            #[cfg(debug_assertions)]
            if pm.check_count() > 1
                && declared_change.is_none()
                && let codewhale_core::prefix_cache::PrefixCheck::Drift { change }
                | codewhale_core::prefix_cache::PrefixCheck::Repinned { change, .. } = &outcome
            {
                debug_assert!(
                    false,
                    "prefix drift without a declared change (C5): the {} changed but no context update was stamped",
                    change.label()
                );
            }
            let pinned_hash = pm
                .pinned_fingerprint()
                .map(|fp| fp.combined_sha256.clone())
                .unwrap_or_default();
            let stability_pct = (pm.stability_ratio() * 100.0).round() as u32;
            let pin_reason = pm.pin_reason().unwrap_or_default().to_string();
            let last_miss_reason = pm.last_miss_reason().unwrap_or_default().to_string();
            let context_updates = pm.context_update_count();
            let event = match outcome {
                codewhale_core::prefix_cache::PrefixCheck::Stable => Event::PrefixCacheChange {
                    description: String::new(),
                    system_prompt_changed: false,
                    tools_changed: false,
                    stability_pct,
                    changed: false,
                    pinned_combined_hash: pinned_hash,
                    pin_reason,
                    last_miss_reason,
                    context_updates,
                },
                codewhale_core::prefix_cache::PrefixCheck::Repinned { reason, change } => {
                    // A declared header change re-pins under a logged
                    // reason: the miss is expected and attributable.
                    tracing::debug!(
                        target: "prefix_cache",
                        reason = %reason,
                        "prefix re-pinned: {}",
                        change.description()
                    );
                    Event::PrefixCacheChange {
                        description: format!("{reason} — {}", change.description()),
                        system_prompt_changed: change.system_changed,
                        tools_changed: change.tools_changed,
                        stability_pct,
                        changed: true,
                        pinned_combined_hash: pinned_hash,
                        pin_reason,
                        last_miss_reason,
                        context_updates,
                    }
                }
                codewhale_core::prefix_cache::PrefixCheck::Drift { change } => {
                    // Undeclared drift: the pin is kept so the same prefix
                    // keeps counting as a miss until an explicit op moves
                    // it. This should not happen after the mid-loop
                    // refresh removal — if it does it is a real bug.
                    tracing::warn!(
                        target: "prefix_cache",
                        "undeclared prefix drift (pin held): {}",
                        change.description()
                    );
                    Event::PrefixCacheChange {
                        description: format!("drift — {}", change.description()),
                        system_prompt_changed: change.system_changed,
                        tools_changed: change.tools_changed,
                        stability_pct,
                        changed: true,
                        pinned_combined_hash: pinned_hash,
                        pin_reason,
                        last_miss_reason,
                        context_updates,
                    }
                }
            };
            let _ = self.send_event(event).await;
        }

        if prefix_check.get("tools_changed").and_then(Value::as_bool) == Some(true)
            || (self.session.prefix_stability.is_none() && declared_change.is_some())
        {
            let active_deferred_tools: Vec<&str> = active_tools
                .iter()
                .flatten()
                .filter(|tool| {
                    tool.defer_loading.unwrap_or(false)
                        && self
                            .session
                            .tool_activation_cache
                            .names()
                            .any(|cached| cached == tool.name)
                })
                .map(|tool| tool.name.as_str())
                .collect();
            let previous_deferred = self
                .session
                .messages
                .iter()
                .rev()
                .find_map(crate::runtime_handoff::deferred_toolbox_tools);
            let deferred_changed = match previous_deferred.as_deref() {
                None => !active_deferred_tools.is_empty(),
                Some(previous) => {
                    previous.len() != active_deferred_tools.len()
                        || previous
                            .iter()
                            .zip(active_deferred_tools.iter())
                            .any(|(left, right)| left != right)
                }
            };
            if deferred_changed {
                self.add_session_message(crate::runtime_handoff::deferred_toolbox_runtime_message(
                    &active_deferred_tools,
                ))
                .await;
            }
        }

        for notice in self.take_auto_review_retry_notices() {
            self.add_session_message(
                self.runtime_text_message_with_turn_metadata(notice, UserInputProvenance::Runtime),
            )
            .await;
        }

        // Three-zone prefix contract (#2264): freeze baseline on first
        // turn, verify against it on subsequent turns. Operates alongside
        // PrefixStabilityManager as an independent diagnostic layer.
        // Phase 3: emit a one-shot 'frozen' event on first turn.
        // Drift is logged (tracing::debug!) but not re-emitted —
        // PrefixStabilityManager already reports the change above.
        let system_text =
            codewhale_core::prefix_cache::system_prompt_text(self.session.system_prompt.as_ref());
        let current_tools: &[codewhale_models::Tool] = active_tools.as_deref().unwrap_or_default();

        match &self.session.frozen_prefix {
            Some(frozen) => {
                if let Err(drift) = frozen.verify(&system_text, current_tools) {
                    // Report drift; never replace the frozen baseline. The
                    // original freeze is the byte prefix the provider cache
                    // is keyed on — re-freezing here would make `/cache`
                    // look stable while the provider cache is already dead.
                    // A declared header change is re-pinned through the
                    // PrefixStabilityManager path above under a logged
                    // reason; the three-zone baseline stays put.
                    tracing::debug!(
                        target: "prefix_cache",
                        "three-zone drift (baseline held): {drift}"
                    );
                }
            }
            None => {
                let pinned =
                    PinnedPrefix::new(self.session.system_prompt.as_ref(), current_tools.to_vec());
                let frozen = pinned.freeze();
                let _ = self
                    .send_event(Event::PrefixCacheChange {
                        description: format!("frozen: {}", frozen.short_id()),
                        system_prompt_changed: false,
                        tools_changed: false,
                        stability_pct: 100,
                        changed: false,
                        pinned_combined_hash: frozen.hash().to_string(),
                        pin_reason: "initial".to_string(),
                        last_miss_reason: String::new(),
                        context_updates: 0,
                    })
                    .await;
                self.session.frozen_prefix = Some(frozen);
            }
        }

        let fleet_report_response = progress
            .fleet_denial_guard
            .as_ref()
            .is_some_and(FleetDenialGuard::report_only);
        // `take` is what keeps this request-scoped: the nudge is spent
        // here and never reaches `self.session.messages`.
        let request_nudge = progress.reasoning_only_nudge.take();
        // Build the request. Tool selection goes through the same
        // helper that seeded this turn and that `/preview-request`
        // reports, so a deferred tool activated mid-turn is reflected
        // identically in both places.
        let harness_meter = self.render_turn_harness_meter(
            turn,
            estimated_input,
            route_window_tokens,
            !zero_tool_turn && tool_policy.allows_tool(codewhale_tools::names::PRUNE_CONTEXT_NAME),
        );
        let mut request = prepare_primary_turn_request(PrimaryTurnRequest {
            model: self.session.model.clone(),
            messages: {
                let mut messages = self.messages_with_turn_metadata();
                if let Some(nudge) = request_nudge.as_ref() {
                    messages.push(self.runtime_text_message_with_turn_metadata(
                        nudge.clone(),
                        UserInputProvenance::Runtime,
                    ));
                }
                if let Some(meter) = &harness_meter {
                    append_harness_meter_to_messages(&mut messages, meter.clone());
                }
                messages
            },
            max_tokens: crate::route_budget::effective_max_output_tokens_for_turn_with_window(
                self.api_provider,
                &self.session.model,
                self.active_route_limits,
                self.active_context_window.map(|window| window.tokens),
                turn.max_output_tokens,
                effective_reasoning_effort.as_deref(),
            ),
            system: self.session.system_prompt.clone(),
            tools: active_tools.clone(),
            tool_choice: if active_tools.is_some() {
                if fleet_report_response || turn.budget_exhausted_final_report {
                    // Keep the pinned tool prefix; only this request's
                    // choice changes. Admission below also enforces this
                    // if a provider ignores the report-only request
                    // (C02-10: the step-budget final report included).
                    Some(json!("none"))
                } else {
                    Some(default_tool_choice(strict_tool_mode))
                }
            } else {
                None
            },
            reasoning_effort: effective_reasoning_effort,
        });
        if turn.max_output_tokens.is_some() {
            request.max_tokens = request
                .max_tokens
                .min(client.effective_max_output_tokens(&self.session.model));
        }
        // Normalize images against the route this request is actually
        // going to. Session history keeps the real image so that switching
        // to a vision-capable model later makes it visible again; only the
        // outbound copy is rewritten, and it is rewritten to text that says
        // why rather than being dropped.
        let fresh_images = crate::image_attach::images_since_last_user_prompt(&request.messages);
        let image_provider = self.image_route_provider_key();
        let (image_input, image_cap) = self.request_image_policy(
            &image_provider,
            &self.session.model,
            self.active_route_capabilities.image_input,
        );
        let stripped_images = crate::image_attach::strip_images_when_unsupported(
            &mut request.messages,
            image_input,
            &self.session.model,
        );
        if stripped_images > 0 {
            codewhale_runtime::logging::warn(format!(
                "{stripped_images} image block(s) withheld by the image policy for {}",
                self.session.model
            ));
            let fresh_images = fresh_images.saturating_sub(
                crate::image_attach::images_since_last_user_prompt(&request.messages),
            );
            if image_input == codewhale_config::route::CapabilityState::Unsupported
                && fresh_images > 0
                && !progress.image_omission_notified
            {
                progress.image_omission_notified = true;
                let status = codewhale_localization::tr(
                    codewhale_localization::resolve_locale(&self.config.locale_tag),
                    codewhale_localization::MessageId::ImageInputOmitted,
                )
                .replace("{model}", &self.session.model)
                .replace("{count}", &fresh_images.to_string());
                let _ = self.send_event(Event::status(status)).await;
            }
        }
        if let Some(cap) = image_cap {
            let window =
                codewhale_models::image_window::cap_request_images(&mut request.messages, cap);
            self.note_request_image_window(image_provider, window).await;
        }
        let request_input = crate::compaction::estimate_request_input_tokens(
            &request.messages,
            request.system.as_ref(),
            request.tools.as_deref(),
        );
        let request_input = turn
            .calibrated_input_tokens(request_input)
            .max(estimated_input);
        let output_cap = crate::route_budget::request_output_cap_for_input_with_window(
            self.api_provider,
            &self.session.model,
            self.active_route_limits,
            self.active_context_window.map(|window| window.tokens),
            request.max_tokens,
            u64::try_from(request_input).unwrap_or(u64::MAX),
        )
        .filter(|cap| {
            *cap == request.max_tokens
                || u64::from(*cap) >= crate::route_budget::MIN_REQUEST_OUTPUT_TOKENS
        });
        let Some(output_cap) = output_cap else {
            progress.reasoning_only_nudge = request_nudge;
            let input_budget = crate::route_budget::route_admission_input_ceiling_with_window(
                self.api_provider,
                &self.session.model,
                self.active_route_limits,
                self.active_context_window.map(|window| window.tokens),
            )
            .map_or(0, |ceiling| usize::try_from(ceiling).unwrap_or(usize::MAX));
            return self
                .context_budget_overflow(
                    turn,
                    progress,
                    client,
                    active_tools.as_deref(),
                    request_input,
                    input_budget,
                )
                .await;
        };
        request.max_tokens = output_cap;
        let tool_request_snapshot =
            crate::tool_inspection::ToolInspectionSnapshot::from_prepared_request_with_surface(
                &turn.id,
                turn.step,
                request.tools.as_deref(),
                inspection_surface,
            );
        turn.last_request_snapshot = Some(tool_request_snapshot.clone());
        turn.stop_diagnostics.route_context_window_tokens = self
            .active_route_limits
            .and_then(|limits| limits.context_tokens);

        turn.stop_diagnostics.last_prepared_output_limit_tokens = Some(request.max_tokens);
        self.session.last_request_tools.clone_from(&request.tools);

        // Stream the response. Keep the request around (cloned into the
        // first call) so we can resend it on a transparent retry below
        // when the wire dies before any content was streamed (#103).
        let stream_request = request;
        if turn.step == 0 {
            crate::superfast::warn_on_removed_env();
        }
        let _ = self
            .send_event(Event::ToolRequestSnapshot {
                snapshot: tool_request_snapshot,
            })
            .await;
        if let Some(mut route) = turn.pending_route.take() {
            if let Some(billing) = route.billing.as_mut() {
                // Freeze the exact provider-live row at CodeWhale's
                // pre-permit application-dispatch boundary. This is an
                // admission contract, not provider invoice-time evidence;
                // a later cancellation/preparation failure has no usage
                // and therefore contributes no usage cost.
                let dispatched_at = chrono::Utc::now();
                billing.dispatched_at = dispatched_at;
                billing.provider_live_pricing = u64::try_from(dispatched_at.timestamp())
                    .ok()
                    .and_then(|dispatched_at_unix| {
                        crate::client::main_turn_pricing_quote_at(
                            self.codewhale_client.as_ref(),
                            route.provider,
                            &route.provider_identity,
                            &route.model,
                            billing.endpoint_fingerprint.as_deref()?,
                            dispatched_at_unix,
                        )
                    });
            }
            let _ = self
                .send_event(Event::RouteDispatched {
                    turn_id: turn.id.clone(),
                    route,
                })
                .await;
        }

        PhaseResult::Ready(PreparedModelStep {
            request_nudge,
            harness_meter,
            prefix_check,
            request: stream_request,
            zero_tool_turn,
            fleet_report_response,
        })
    }
    async fn context_budget_overflow(
        &mut self,
        turn: &mut TurnContext,
        progress: &mut TurnLoopProgress,
        client: &SharedModelClient,
        tools: Option<&[codewhale_models::Tool]>,
        estimated_input: usize,
        input_budget: usize,
    ) -> PhaseResult<PreparedModelStep> {
        if let Some(message) = turn.compaction_thrash_message() {
            let _ = self
                .send_event(Event::error(ErrorEnvelope::context_overflow(
                    message.clone(),
                )))
                .await;
            // Repeated local compaction thrash is engine-side, not provider-side.
            turn.latch_terminal_error_source(TurnErrorSource::Runtime);
            return PhaseResult::Return((TurnOutcomeStatus::Failed, Some(message)));
        }
        if progress.context_recovery_attempts >= MAX_CONTEXT_RECOVERY_ATTEMPTS {
            let message = context_overflow_exhausted_message(
                self.config.terminal_chrome_enabled,
                turn.stop_diagnostics.emergency_compaction_attempts,
                estimated_input,
                input_budget,
            );
            progress.turn_error = Some(message.clone());
            turn.latch_terminal_error_source(TurnErrorSource::Runtime);
            let _ = self
                .send_event(Event::error(ErrorEnvelope::context_overflow(message)))
                .await;
            return PhaseResult::Return((TurnOutcomeStatus::Failed, progress.turn_error.take()));
        }

        if self
            .recover_context_overflow(client.as_ref(), tools, "preflight token budget", turn)
            .await
        {
            progress.context_recovery_attempts =
                progress.context_recovery_attempts.saturating_add(1);
            return PhaseResult::Retry;
        }
        if self.cancel_token.is_cancelled() {
            return PhaseResult::Return((TurnOutcomeStatus::Interrupted, None));
        }
        // One failure, one true sentence (experience mark 2): a
        // provider that refused the recovery request is the
        // cause, and a history with nothing to summarize is a
        // window problem, not a failed compaction.
        if let Some(message) = self.report_context_recovery_failure(turn).await {
            // The source was stored beside the rejection: Model for a
            // provider rejection, Runtime for the local disabled/thrash
            // refusals that borrow the same slot.
            return PhaseResult::Return((TurnOutcomeStatus::Failed, Some(message)));
        }
        let message = if crate::compaction::has_compactable_history(&self.session.messages) {
            "The request still exceeds this model's context budget and automatic recovery did not complete. The conversation is saved; retry or choose a larger context route.".to_string()
        } else {
            let prefix_tokens = crate::compaction::estimate_request_input_tokens(
                &[],
                self.session.system_prompt.as_ref(),
                tools,
            );
            super::context::context_does_not_fit_message(
                self.config.terminal_chrome_enabled,
                self.api_provider == codewhale_config::ProviderKind::Ollama,
                &self.session.model,
                estimated_input,
                input_budget,
                prefix_tokens,
            )
        };
        let _ = self
            .send_event(Event::error(ErrorEnvelope::context_overflow(
                message.clone(),
            )))
            .await;
        // The history cannot fit this route's context window; a local window
        // budget, not a provider failure.
        turn.latch_terminal_error_source(TurnErrorSource::Runtime);
        PhaseResult::Return((TurnOutcomeStatus::Failed, Some(message)))
    }

    /// The same pure primary request builder and the same dispatch phase,
    /// with a whole bounded RLM history and no autonomous recovery producer.
    async fn prepare_rlm_model_step(
        &mut self,
        turn: &mut TurnContext,
        client: &SharedModelClient,
        inspection_surface: Option<&crate::tool_inspection::ToolSurfaceContext>,
    ) -> PhaseResult<PreparedModelStep> {
        let state = self.rlm_host.as_ref().expect("RLM host");
        if let Err(error) = state.caller.validate_live() {
            // Local RLM caller validation, not a provider response.
            turn.latch_terminal_error_source(TurnErrorSource::Runtime);
            return PhaseResult::Return((TurnOutcomeStatus::Failed, Some(error.to_string())));
        }
        if self.cancel_token.is_cancelled() {
            return PhaseResult::Return((
                TurnOutcomeStatus::Interrupted,
                Some("RLM evaluation cancelled".into()),
            ));
        }
        if let Some(error) = self.turn_wall_clock_exhausted_error() {
            turn.latch_terminal_error_source(TurnErrorSource::Runtime);
            return PhaseResult::Return((TurnOutcomeStatus::Failed, Some(error)));
        }
        if turn.at_max_steps() {
            let state = self.rlm_host.as_mut().expect("RLM host");
            state.termination = Some(crate::rlm::turn::RlmTermination::Exhausted);
            turn.latch_terminal_error_source(TurnErrorSource::Runtime);
            return PhaseResult::Return((
                TurnOutcomeStatus::Failed,
                Some(format!(
                    "RLM exhausted {} iterations without FINAL",
                    turn.step_limit()
                        .expect("exhausted turn has an owner step limit")
                )),
            ));
        }
        self.record_current_constitution().await;
        self.record_current_extension_prompt_contributions().await;
        self.record_current_project_instructions().await;
        self.record_current_skills_context().await;
        let reasoning_effort = resolve_auto_effort(
            self.session.reasoning_effort.as_deref(),
            self.api_provider,
            &self.api_config.active_route_base_url(),
            &self.config.model,
        );
        let mut planned_output_tokens =
            crate::route_budget::effective_max_output_tokens_for_turn_with_window(
                self.api_provider,
                &self.session.model,
                self.active_route_limits,
                self.active_context_window.map(|window| window.tokens),
                turn.max_output_tokens,
                reasoning_effort.as_deref(),
            );
        if turn.max_output_tokens.is_some() {
            planned_output_tokens =
                planned_output_tokens.min(client.effective_max_output_tokens(&self.session.model));
        }
        if let Err(error) = self
            .apply_instruction_budget_notices(&[], planned_output_tokens)
            .await
        {
            turn.latch_terminal_error_source(TurnErrorSource::Runtime);
            return PhaseResult::Return((TurnOutcomeStatus::Failed, Some(error)));
        }
        let estimated = turn
            .live_input_tokens_for_compaction(
                &self.session.messages,
                self.session.system_prompt.as_ref(),
                self.session.latest_parent_input_tokens,
            )
            .unwrap_or(0);
        if crate::route_budget::route_context_budget_with_window(
            self.api_provider,
            &self.session.model,
            self.active_route_limits,
            self.active_context_window.map(|window| window.tokens),
            usize::try_from(estimated).unwrap_or(usize::MAX),
        )
        .is_some_and(|budget| {
            estimated
                > crate::route_budget::route_admission_input_ceiling_with_window(
                    self.api_provider,
                    &self.session.model,
                    self.active_route_limits,
                    self.active_context_window.map(|window| window.tokens),
                )
                .unwrap_or(budget.input_budget_ceiling)
        }) {
            turn.latch_terminal_error_source(TurnErrorSource::Runtime);
            return PhaseResult::Return((TurnOutcomeStatus::Failed, Some("RLM whole round history exceeds the captured route context budget; history was not truncated".into())));
        }
        let mut request = prepare_primary_turn_request(PrimaryTurnRequest {
            model: self.session.model.clone(),
            messages: self.messages_with_turn_metadata(),
            max_tokens: crate::route_budget::effective_max_output_tokens_for_turn_with_window(
                self.api_provider,
                &self.session.model,
                self.active_route_limits,
                self.active_context_window.map(|window| window.tokens),
                turn.max_output_tokens,
                reasoning_effort.as_deref(),
            ),
            system: self.session.system_prompt.clone(),
            tools: None,
            tool_choice: None,
            reasoning_effort,
        });
        let Some(output_cap) = crate::route_budget::request_output_cap_for_input_with_window(
            self.api_provider,
            &self.session.model,
            self.active_route_limits,
            self.active_context_window.map(|window| window.tokens),
            request.max_tokens,
            estimated,
        ) else {
            turn.latch_terminal_error_source(TurnErrorSource::Runtime);
            return PhaseResult::Return((TurnOutcomeStatus::Failed, Some("RLM whole round history leaves no output room in the captured route context window; history was not truncated".into())));
        };
        request.max_tokens =
            output_cap.min(client.effective_max_output_tokens(&self.session.model));
        let snapshot =
            crate::tool_inspection::ToolInspectionSnapshot::from_prepared_request_with_surface(
                &turn.id,
                turn.step,
                None,
                inspection_surface,
            );
        turn.last_request_snapshot = Some(snapshot.clone());
        turn.stop_diagnostics.last_prepared_output_limit_tokens = Some(request.max_tokens);
        self.session.last_request_tools.clone_from(&request.tools);
        let _ = self
            .send_event(Event::ToolRequestSnapshot { snapshot })
            .await;
        PhaseResult::Ready(PreparedModelStep {
            request_nudge: None,
            harness_meter: None,
            prefix_check: json!({"outcome": "unavailable", "surface": "rlm"}),
            request,
            zero_tool_turn: true,
            fleet_report_response: false,
        })
    }

    fn render_turn_harness_meter(
        &self,
        turn: &TurnContext,
        estimated_input: usize,
        window_tokens: Option<u64>,
        prune_eligible: bool,
    ) -> Option<String> {
        if harness_meter_disabled() {
            return None;
        }
        if turn.last_compaction_step == Some(turn.step) {
            return None;
        }
        let rate_limit_pressure = codewhale_runtime::retry_status::recent_rate_limit_pressure();
        if turn.step == 0
            && self.session.total_usage.input_tokens == 0
            && self.session.total_usage.output_tokens == 0
            && rate_limit_pressure.is_none()
        {
            return None;
        }

        let cumulative_input = self
            .session
            .total_usage
            .input_tokens
            .saturating_add(u64::from(turn.usage.input_tokens));
        let cumulative_output = self
            .session
            .total_usage
            .output_tokens
            .saturating_add(u64::from(turn.usage.output_tokens));
        let cumulative_cached = match (
            self.session.total_usage.cache_read_input_tokens,
            turn.usage.prompt_cache_hit_tokens,
        ) {
            (Some(a), Some(b)) => Some(a.saturating_add(u64::from(b))),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(u64::from(b)),
            (None, None) => None,
        };
        let cumulative_cache_write = match (
            self.session.total_usage.cache_creation_input_tokens,
            turn.usage.prompt_cache_write_tokens,
        ) {
            (Some(a), Some(b)) => Some(a.saturating_add(u64::from(b))),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(u64::from(b)),
            (None, None) => None,
        };

        let pricing_usage = codewhale_models::Usage {
            input_tokens: u32::try_from(cumulative_input).unwrap_or(u32::MAX),
            output_tokens: u32::try_from(cumulative_output).unwrap_or(u32::MAX),
            prompt_cache_hit_tokens: cumulative_cached
                .map(|v| u32::try_from(v).unwrap_or(u32::MAX)),
            prompt_cache_write_tokens: cumulative_cache_write
                .map(|v| u32::try_from(v).unwrap_or(u32::MAX)),
            ..Default::default()
        };
        let cost_usd = crate::pricing::calculate_turn_cost_estimate_for_provider(
            self.api_provider,
            &self.session.model,
            &pricing_usage,
        )
        .map(|estimate| estimate.usd);
        let pct = window_tokens
            .filter(|&w| w > 0)
            .map(|w| ((estimated_input as u64).saturating_mul(100) / w).min(100));
        let include_prune_tip = prune_eligible && pct.is_some_and(|p| p >= 50);

        Some(format_harness_meter_line(&HarnessMeterInput {
            step: turn.step,
            max_steps: turn.max_steps,
            estimated_input,
            window_tokens,
            cumulative_input,
            cumulative_cached,
            cumulative_output,
            cost_usd,
            elapsed_secs: turn.started_at.elapsed().as_secs(),
            include_prune_tip,
            rate_limit_pressure,
        }))
    }
}

struct HarnessMeterInput {
    step: u32,
    max_steps: u32,
    estimated_input: usize,
    window_tokens: Option<u64>,
    cumulative_input: u64,
    cumulative_cached: Option<u64>,
    cumulative_output: u64,
    cost_usd: Option<f64>,
    elapsed_secs: u64,
    include_prune_tip: bool,
    rate_limit_pressure: Option<(u32, Option<Duration>)>,
}

fn is_harness_meter_disabled_value(raw: &str) -> bool {
    matches!(
        raw.trim().to_ascii_lowercase().as_str(),
        "0" | "false" | "off" | "no"
    )
}

fn harness_meter_disabled() -> bool {
    std::env::var("CODEWHALE_HARNESS_METER")
        .ok()
        .is_some_and(|raw| is_harness_meter_disabled_value(&raw))
}

fn format_compact_tokens(tokens: u64) -> String {
    if tokens >= 1_000_000 {
        format!("{:.1}M", tokens as f64 / 1_000_000.0)
    } else if tokens >= 1_000 {
        format!("{:.1}k", tokens as f64 / 1_000.0)
    } else {
        tokens.to_string()
    }
}

fn format_harness_meter_line(input: &HarnessMeterInput) -> String {
    let mut parts = Vec::with_capacity(6);
    if input.max_steps == u32::MAX {
        parts.push(format!("step {}", input.step.saturating_add(1)));
    } else {
        parts.push(format!(
            "step {}/{}",
            input.step.saturating_add(1),
            input.max_steps
        ));
    }
    if let Some(window) = input.window_tokens.filter(|&w| w > 0) {
        let pct = ((input.estimated_input as u64).saturating_mul(100) / window).min(100);
        parts.push(format!(
            "ctx {}/{} ({pct}%)",
            format_compact_tokens(input.estimated_input as u64),
            format_compact_tokens(window),
        ));
    } else if input.estimated_input > 0 {
        parts.push(format!(
            "ctx {}",
            format_compact_tokens(input.estimated_input as u64)
        ));
    }
    if let Some(cached) = input.cumulative_cached.filter(|&c| c > 0) {
        parts.push(format!(
            "in {} ({} cached) out {}",
            format_compact_tokens(input.cumulative_input),
            format_compact_tokens(cached),
            format_compact_tokens(input.cumulative_output),
        ));
    } else {
        parts.push(format!(
            "in {} out {}",
            format_compact_tokens(input.cumulative_input),
            format_compact_tokens(input.cumulative_output),
        ));
    }
    if let Some(cost) = input.cost_usd.filter(|c| c.is_finite() && *c > 0.0) {
        if cost >= 1.0 {
            parts.push(format!("${cost:.2}"));
        } else {
            parts.push(format!("${cost:.3}"));
        }
    }
    if input.elapsed_secs >= 60 {
        parts.push(format!(
            "{}m{:02}s",
            input.elapsed_secs / 60,
            input.elapsed_secs % 60
        ));
    } else {
        parts.push(format!("{}s", input.elapsed_secs));
    }
    if input.include_prune_tip {
        parts.push(
            "tip: load prune_context if deferred, then call it to drop stale outputs".to_string(),
        );
    }
    if let Some((hits, active_backoff)) = input.rate_limit_pressure {
        let hit_label = if hits == 1 { "429" } else { "429s" };
        match active_backoff.map(|d| d.as_secs().max(1)) {
            Some(secs) => parts.push(format!(
                "rate-limited ({hits} recent {hit_label}, {secs}s backoff; throttle parallel spawns)"
            )),
            None => parts.push(format!(
                "rate-limited ({hits} recent {hit_label}; throttle parallel spawns)"
            )),
        }
    }
    format!("[harness] {}", parts.join(" | "))
}

fn append_harness_meter_to_messages(messages: &mut Vec<Message>, meter: String) {
    if let Some(last) = messages.last_mut()
        && last.role == codewhale_models::Role::User
        && !last
            .content
            .iter()
            .any(|block| matches!(block, ContentBlock::ToolResult { .. }))
    {
        last.content.push(ContentBlock::Text {
            text: format!("\n{meter}"),
            cache_control: None,
        });
        return;
    }
    messages.push(Message {
        role: codewhale_models::Role::User,
        content: vec![ContentBlock::Text {
            text: meter,
            cache_control: None,
        }],
    });
}

#[cfg(test)]
mod harness_meter_tests {
    use super::*;

    #[test]
    fn harness_meter_formats_step_context_usage_cost_and_elapsed() {
        let line = format_harness_meter_line(&HarnessMeterInput {
            step: 3,
            max_steps: 25,
            estimated_input: 64_000,
            window_tokens: Some(200_000),
            cumulative_input: 120_000,
            cumulative_cached: Some(90_000),
            cumulative_output: 4_500,
            cost_usd: Some(0.142),
            elapsed_secs: 125,
            include_prune_tip: false,
            rate_limit_pressure: None,
        });
        assert_eq!(
            line,
            "[harness] step 4/25 | ctx 64.0k/200.0k (32%) | in 120.0k (90.0k cached) out 4.5k | $0.142 | 2m05s"
        );
    }

    #[test]
    fn harness_meter_includes_prune_tip_when_enabled() {
        let line = format_harness_meter_line(&HarnessMeterInput {
            step: 5,
            max_steps: u32::MAX,
            estimated_input: 110_000,
            window_tokens: Some(200_000),
            cumulative_input: 220_000,
            cumulative_cached: None,
            cumulative_output: 8_000,
            cost_usd: Some(1.25),
            elapsed_secs: 42,
            include_prune_tip: true,
            rate_limit_pressure: None,
        });
        assert!(line.starts_with("[harness] step 6 | ctx 110.0k/200.0k (55%)"));
        assert!(line.contains("$1.25 | 42s"));
        assert!(
            line.ends_with(
                "tip: load prune_context if deferred, then call it to drop stale outputs"
            )
        );
    }

    #[test]
    fn harness_meter_appends_to_trailing_user_message_without_breaking_alternation() {
        let mut messages = vec![
            Message {
                role: codewhale_models::Role::Assistant,
                content: vec![ContentBlock::Text {
                    text: "previous reply".to_string(),
                    cache_control: None,
                }],
            },
            Message {
                role: codewhale_models::Role::User,
                content: vec![ContentBlock::Text {
                    text: "follow up".to_string(),
                    cache_control: None,
                }],
            },
        ];

        append_harness_meter_to_messages(&mut messages, "[harness] step 2/10".to_string());

        assert_eq!(messages.len(), 2);
        assert_eq!(messages[1].role, codewhale_models::Role::User);
        assert_eq!(messages[1].content.len(), 2);
        assert!(matches!(
            &messages[1].content[1],
            ContentBlock::Text { text, .. } if text == "\n[harness] step 2/10"
        ));
    }

    #[test]
    fn harness_meter_pushes_separate_user_message_after_tool_result() {
        let mut messages = vec![
            Message {
                role: codewhale_models::Role::Assistant,
                content: vec![ContentBlock::Text {
                    text: "running tool".to_string(),
                    cache_control: None,
                }],
            },
            Message {
                role: codewhale_models::Role::User,
                content: vec![ContentBlock::ToolResult {
                    execution: None,
                    tool_use_id: "call_1".to_string(),
                    content: "ok".to_string(),
                    execution_id: None,
                    is_error: None,
                    content_blocks: None,
                }],
            },
        ];

        append_harness_meter_to_messages(&mut messages, "[harness] step 2/10".to_string());

        assert_eq!(messages.len(), 3);
        assert_eq!(messages[1].role, codewhale_models::Role::User);
        assert_eq!(messages[1].content.len(), 1);
        assert_eq!(messages[2].role, codewhale_models::Role::User);
        assert!(matches!(
            &messages[2].content[0],
            ContentBlock::Text { text, .. } if text == "[harness] step 2/10"
        ));
    }

    #[test]
    fn harness_meter_pushes_user_message_when_last_role_is_assistant() {
        let mut messages = vec![Message {
            role: codewhale_models::Role::Assistant,
            content: vec![ContentBlock::Text {
                text: "done".to_string(),
                cache_control: None,
            }],
        }];

        append_harness_meter_to_messages(&mut messages, "[harness] step 2/10".to_string());

        assert_eq!(messages.len(), 2);
        assert_eq!(messages[1].role, codewhale_models::Role::User);
        assert!(matches!(
            &messages[1].content[0],
            ContentBlock::Text { text, .. } if text == "[harness] step 2/10"
        ));
    }

    #[test]
    fn harness_meter_opt_out_values_are_case_insensitive() {
        for raw in ["0", "false", "OFF", " No ", "False"] {
            assert!(is_harness_meter_disabled_value(raw));
        }
        for raw in ["", "1", "true", "on", "yes"] {
            assert!(!is_harness_meter_disabled_value(raw));
        }
    }

    #[test]
    fn harness_meter_reports_rate_limit_pressure() {
        let with_backoff = format_harness_meter_line(&HarnessMeterInput {
            step: 1,
            max_steps: 20,
            estimated_input: 12_000,
            window_tokens: Some(200_000),
            cumulative_input: 20_000,
            cumulative_cached: None,
            cumulative_output: 1_000,
            cost_usd: None,
            elapsed_secs: 14,
            include_prune_tip: false,
            rate_limit_pressure: Some((3, Some(Duration::from_secs(8)))),
        });
        assert!(
            with_backoff
                .ends_with("| rate-limited (3 recent 429s, 8s backoff; throttle parallel spawns)"),
            "{with_backoff}"
        );

        let recent_only = format_harness_meter_line(&HarnessMeterInput {
            step: 2,
            max_steps: 20,
            estimated_input: 12_000,
            window_tokens: Some(200_000),
            cumulative_input: 20_000,
            cumulative_cached: None,
            cumulative_output: 1_000,
            cost_usd: None,
            elapsed_secs: 24,
            include_prune_tip: false,
            rate_limit_pressure: Some((1, None)),
        });
        assert!(
            recent_only.ends_with("| rate-limited (1 recent 429; throttle parallel spawns)"),
            "{recent_only}"
        );
    }
}
