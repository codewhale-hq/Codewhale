use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context, Result, anyhow, bail};
use codewhale_app_server::exec_agent::{
    ExecOutputFormat, ExecStreamEvent, ExecSummary, ONE_SHOT_DEFAULT_MAX_STEPS,
    emit_exec_stream_event, exec_max_steps, input_error, parse_exec_json_schema, run_exec_agent,
    validate_exec_tool_authority_resume, write_exec_failure_receipt, write_exec_json_receipt,
};
use codewhale_engine::fleet::executor::exec_stream_final_answer_excerpt;
use codewhale_error_taxonomy::ErrorCategory;
use codewhale_runtime::config::{Config, MAX_SUBAGENTS, initialize_cloud_facts};
use codewhale_runtime::logging;

use crate::{
    Cli, ExecArgs, NO_MODEL_CONNECTED, apply_exec_provider_override,
    apply_selected_fleet_operator_for_launch, exec_posture, exec_resume_route_overrides,
    exec_tool_flags_without_grant, exec_tool_surface_from_env, exit_refused,
    install_configured_system_skills, load_config_from_cli, load_exec_resume_session,
    merge_user_workspace_config, normalize_cli_reasoning_effort, normalize_exec_tool_names,
    parse_sandbox_policy, policy_current_registry, resolve_exec_allowed_tools, resolve_exec_model,
    resolve_exec_resume_route, resolve_exec_resume_session_id, should_force_configured_exec_route,
    spawn_parent_death_watch, tui,
};

pub(crate) fn exec_receipt_mode(args: &ExecArgs) -> &'static str {
    if args.no_tools { "one-shot" } else { "agent" }
}

struct ExecLaunchPrep {
    config: Config,
    workspace: PathBuf,
    explicit_provider: Option<String>,
    explicit_reasoning: Option<String>,
    posture: exec_posture::ExecPosture,
}

/// Read-only configuration preparation for `exec`, safe to overlap with the
/// prompt's stdin wait: it reads config/environment and canonicalizes paths
/// but creates no session, task, catalog snapshot or other side effect.
fn prepare_exec_launch(cli: &Cli, args: &ExecArgs) -> Result<ExecLaunchPrep> {
    let config = load_config_from_cli(cli)?;
    let workspace = cli
        .workspace
        .clone()
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
    let mut config = config.clone();
    // #4641: `--no-project-config` skips the workspace-specific
    // `[workspace]`/`[projects]` user-config overlay so a headless
    // launch (e.g. a future Verifiers harness) sees a reproducible
    // config surface that depends only on the explicit `--config`.
    if !cli.no_project_config {
        merge_user_workspace_config(&mut config, cli.config.clone(), &workspace);
    }
    if let Some(sandbox) = args.sandbox.as_deref() {
        let _ = parse_sandbox_policy(sandbox, true, Vec::new(), false, false)?;
    }
    let posture = exec_posture::resolve_exec_posture(
        &mut config,
        exec_posture::ExecPostureRequest::from_launch(cli, args),
    )?;
    // Honour CODEWHALE_BASE_URL (forwarded by the CLI dispatcher
    // from --base-url) or the user-set legacy DEEPSEEK_BASE_URL.
    if let Ok(env_url) =
        std::env::var("CODEWHALE_BASE_URL").or_else(|_| std::env::var("DEEPSEEK_BASE_URL"))
    {
        let trimmed = env_url.trim();
        if !trimmed.is_empty() {
            let identity = config
                .active_provider_identity()
                .map_err(anyhow::Error::msg)?;
            config
                .set_provider_base_url_override(&identity, Some(trimmed.to_string()))
                .map_err(anyhow::Error::msg)?;
        }
    }
    // Honour `--provider` (#4093): a Fleet worker whose profile pins
    // a provider launches on that provider even when the parent
    // session is on another one. This sets ONLY the non-secret
    // provider identity (`config.provider`); credentials/base URL
    // still resolve from the worker's own env/config, and the
    // endpoint above stays in the previously active provider's
    // own table, so a different pinned provider never reads it.
    // Must precede model
    // resolution so an `auto`/default model resolves to the
    // overridden provider's default.
    let explicit_provider = args
        .provider
        .as_deref()
        .map(str::trim)
        .filter(|provider| !provider.is_empty())
        .map(str::to_string);
    if let Some(provider_arg) = explicit_provider.as_deref() {
        apply_exec_provider_override(&mut config, provider_arg)?;
    }
    let explicit_reasoning = args
        .reasoning_effort
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    if let Some(reasoning_arg) = explicit_reasoning.as_deref() {
        config.reasoning_effort = normalize_cli_reasoning_effort(reasoning_arg)?;
        config.reasoning_effort_inferred_from_legacy_alias = false;
    }
    if !args.add_dir.is_empty() {
        let mut extra = Vec::with_capacity(args.add_dir.len());
        for path in &args.add_dir {
            let canonical = path
                .canonicalize()
                .with_context(|| format!("--add-dir {} does not exist", path.display()))?;
            if !canonical.is_dir() {
                bail!("--add-dir {} is not a directory", path.display());
            }
            extra.push(canonical);
        }
        config.extra_trusted_paths = extra;
    }
    Ok(ExecLaunchPrep {
        config,
        workspace,
        explicit_provider,
        explicit_reasoning,
        posture,
    })
}

/// Resolve the prompt on its own thread while read-only launch preparation
/// runs here, so an idle stdin wait (#7907 step 5) overlaps pure config work.
/// The prompt result is awaited before any side effect; a preparation error
/// returns immediately.
async fn resolve_exec_prompt_overlapped<T>(
    prompt: impl FnOnce() -> Result<String> + Send + 'static,
    prepare: impl FnOnce() -> Result<T>,
) -> Result<(String, T)> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    std::thread::Builder::new()
        .name("cw-exec-prompt".to_string())
        .spawn(move || {
            let _ = tx.send(prompt());
        })
        .map_err(|error| anyhow::anyhow!("exec prompt reader thread could not start: {error}"))?;
    let prepared = prepare()?;
    let prompt = rx
        .await
        .map_err(|_| anyhow::anyhow!("exec prompt reader stopped unexpectedly"))??;
    Ok((prompt, prepared))
}

pub(crate) async fn run_exec_command(
    cli: &Cli,
    args: ExecArgs,
    plugin_registry: Arc<codewhale_plugins::PluginRegistry>,
    receipt_written: &std::sync::atomic::AtomicBool,
) -> Result<()> {
    crate::sessions_storage::begin_exec_ephemeral(
        &args,
        args.agent.as_deref().or(cli.agent.as_deref()),
    )?;
    let (prompt, prep) = resolve_exec_prompt_overlapped(
        {
            let prompt_args = args.clone();
            move || crate::resolve_exec_prompt(&prompt_args)
        },
        || prepare_exec_launch(cli, &args).map_err(input_error),
    )
    .await?;
    let ExecLaunchPrep {
        mut config,
        workspace,
        explicit_provider,
        explicit_reasoning,
        posture,
    } = prep;
    let plugin_registry = policy_current_registry(plugin_registry);
    for notice in &posture.notices {
        eprintln!("codewhale exec: {notice}");
        if args.output_format == ExecOutputFormat::StreamJson {
            emit_exec_stream_event(&ExecStreamEvent::Status {
                message: notice.clone(),
            })?;
        }
    }
    initialize_cloud_facts(&config);
    // #6705: OpenCode Zen's per-model wire comes from its
    // Models.dev catalog. Seed the persisted snapshot (disk only,
    // no network) so exec routes the models the picker offers
    // instead of only the ones compiled into this build. This runs
    // unconditionally, as in the interactive path: the final route
    // is not known yet (a selected Fleet operator or `--resume` can
    // still move it onto Zen, and both resolve through the lake).
    // The read and JSON parse are blocking, so they leave the
    // runtime's worker threads.
    if let Err(error) =
        tokio::task::spawn_blocking(codewhale_engine::models_dev_live::maybe_load_persisted_cache)
            .await
    {
        tracing::warn!(
            target: "models_dev_live",
            %error,
            "persisted Models.dev cache load did not complete; keeping bundled"
        );
    }
    let requested_transport = tui::external_agent::validate_external_agent_transport(
        args.agent_transport
            .as_deref()
            .or(cli.agent_transport.as_deref()),
    )
    .map_err(input_error)?;
    let agent_id = args
        .agent
        .as_deref()
        .or(cli.agent.as_deref())
        .map(str::trim)
        .filter(|id| !id.is_empty());
    if agent_id.is_some() && args.json_schema.is_some() {
        return Err(input_error(anyhow!(
            "--json-schema cannot be used with --agent."
        )));
    }
    args.export.validate_agent(agent_id).map_err(input_error)?;
    let exec_json_schema = match args.json_schema.as_deref() {
        Some(raw) => Some(parse_exec_json_schema(raw).await.map_err(input_error)?),
        None => None,
    };
    if let Some(agent_id) = agent_id {
        if args.resume.is_some() || args.session_id.is_some() || args.continue_session {
            return Err(input_error(anyhow!(
                "--agent cannot be combined with --resume, --session-id, or --continue."
            )));
        }
        if args.role.is_some() || cli.role.is_some() {
            return Err(input_error(anyhow!(
                "{}",
                codewhale_engine::session_roles::RoleRefusal::WithExecutor
            )));
        }
        if args.parent_death_watch {
            spawn_parent_death_watch();
        }
        let auto_mode = posture.auto_mode;
        let (posture, mode) = tui::external_agent::resolve_external_agent_posture(
            posture.permission_mode,
            auto_mode,
            &config,
        );
        let launch_model_override = tui::external_agent::launch_model();
        let launch_options = tui::external_agent::ExternalAgentLaunchOptions {
            model: args
                .model
                .as_deref()
                .or(launch_model_override.as_deref())
                .map(str::trim)
                .filter(|m| !m.is_empty() && !m.eq_ignore_ascii_case("auto"))
                .map(str::to_string),
            thought_level: args
                .reasoning_effort
                .as_deref()
                .map(str::trim)
                .filter(|effort| !effort.is_empty())
                .map(str::to_string),
            transport: requested_transport,
        };
        return Box::pin(run_exec_external_agent(
            &config,
            agent_id,
            &prompt,
            workspace,
            posture,
            mode,
            auto_mode,
            args.json,
            args.output_format,
            launch_options,
            std::sync::Arc::clone(&plugin_registry),
            receipt_written,
        ))
        .await;
    } else if requested_transport.is_some() {
        return Err(input_error(anyhow!("--agent-transport requires --agent.")));
    }
    let resume_session_id =
        resolve_exec_resume_session_id(&args, &workspace).map_err(input_error)?;
    validate_exec_tool_authority_resume(
        args.tool_authority_json.as_deref(),
        resume_session_id.is_some(),
    )
    .map_err(input_error)?;
    let resume_session = resume_session_id
        .as_deref()
        .map(load_exec_resume_session)
        .transpose()?;
    let exec_conversation_mode = match tui::conversation_mode::launch_conversation_mode(
        &config,
        codewhale_localization::resolve_locale("auto"),
        args.conversation_mode.as_deref(),
        resume_session.as_ref(),
    )
    .await
    {
        Ok(mode) => mode,
        Err(message) => {
            if let Err(error) = write_exec_failure_receipt(
                receipt_written,
                args.json,
                args.output_format,
                exec_receipt_mode(&args),
                "",
                &message,
                Some(ErrorCategory::InvalidInput),
            ) {
                tracing::warn!(%error, "exec failure receipt could not be written");
            }
            exit_refused("codewhale exec", &message)
        }
    };
    let explicit_model = args
        .model
        .as_deref()
        .map(str::trim)
        .filter(|model| !model.is_empty());
    if resume_session.is_none() {
        let explicit_route_override = explicit_provider.is_some()
            || explicit_model.is_some()
            || codewhale_runtime::config::explicit_launch_provider_override().is_some()
            || codewhale_runtime::config::explicit_launch_model_override().is_some();
        let fleet_route_applied = apply_selected_fleet_operator_for_launch(
            &mut config,
            &workspace,
            explicit_route_override,
            explicit_reasoning.is_some(),
        )?;
        if !explicit_route_override
            && !fleet_route_applied
            && !codewhale_engine::route_choice::route_is_chosen(&config)
        {
            return Err(input_error(anyhow!(NO_MODEL_CONNECTED)));
        }
    }
    // The `codewhale` dispatcher refuses `--provider`/`--model`
    // after `exec` and forwards the top-level flags as
    // `CODEWHALE_PROVIDER` / `CODEWHALE_MODEL` instead, so a
    // resume must treat those launch overrides as explicit or it
    // silently restores the saved route (cloud-agent e2e,
    // 2026-08-30).
    let (resume_explicit_provider, resume_explicit_model) = exec_resume_route_overrides(
        explicit_provider.as_deref(),
        explicit_model,
        codewhale_runtime::config::explicit_launch_provider_override().as_deref(),
        codewhale_runtime::config::explicit_launch_model_override().as_deref(),
    );
    let model = if let Some(saved) = resume_session.as_ref() {
        resolve_exec_resume_route(
            &mut config,
            saved,
            resume_explicit_provider,
            resume_explicit_model.as_deref(),
        )
        .map_err(input_error)?
    } else {
        let selected = resolve_exec_model(&config, explicit_model);
        if selected.is_empty() {
            codewhale_engine::model_preference::try_launch_model(&config)
                .map_err(anyhow::Error::msg)?
        } else {
            selected
        }
    };
    let force_configured_route = should_force_configured_exec_route(
        resume_session.is_some(),
        explicit_provider.as_deref(),
        explicit_model,
    );
    let env_tool_surface = exec_tool_surface_from_env();
    // #6510: every exec runs on the Engine — one turn loop, one
    // prompt authority (BASE_PROMPT, AGENTS.md, skills). Without
    // a tool grant the run is a one-shot answer on a zero-tool
    // surface.
    let tool_surface_requested = !args.no_tools;
    {
        if args.parent_death_watch {
            spawn_parent_death_watch();
        }
        let identity = config
            .active_provider_identity()
            .map_err(anyhow::Error::msg)?;
        let max_subagents = cli.max_subagents.map_or_else(
            || config.max_subagents_for_provider(&identity),
            |value| value.clamp(1, MAX_SUBAGENTS),
        );
        // A zero-tool run only spends model steps on output-limit
        // continuations; without `--max-turns` those would run to
        // the turn wall clock, so it gets a small default ceiling.
        let max_turns = exec_max_steps(
            args.max_turns
                .or((!tool_surface_requested).then_some(ONE_SHOT_DEFAULT_MAX_STEPS)),
        );
        if !tool_surface_requested {
            let ignored = exec_tool_flags_without_grant(&args);
            if !ignored.is_empty() {
                eprintln!(
                    "codewhale exec: {} only apply when tools are offered; drop --no-tools to use them.",
                    ignored.join(", ")
                );
            }
        }
        let allowed_tools = if tool_surface_requested {
            resolve_exec_allowed_tools(args.allowed_tools.as_deref(), env_tool_surface)
        } else {
            Some(Vec::new())
        };
        let disallowed_tools = args
            .disallowed_tools
            .as_deref()
            .map(normalize_exec_tool_names);
        if config.bundled_skills_install_dir().is_some() {
            let install_config = config.clone();
            if let Err(error) = tokio::task::spawn_blocking(move || {
                install_configured_system_skills(&install_config);
            })
            .await
            {
                logging::warn(format!("System skills install task failed: {error}"));
            }
        }
        let exec_session_role = tui::session_role::launch_session_role(
            "codewhale exec",
            args.role.as_deref().or(cli.role.as_deref()),
            resume_session.is_some(),
            false,
            &workspace,
        )
        .await
        .unwrap_or_else(|message| {
            if let Err(error) = write_exec_failure_receipt(
                receipt_written,
                args.json,
                args.output_format,
                exec_receipt_mode(&args),
                "",
                &message,
                Some(ErrorCategory::InvalidInput),
            ) {
                tracing::warn!(%error, "exec failure receipt could not be written");
            }
            exit_refused("codewhale exec", &message)
        });
        run_exec_agent(
            &config,
            &model,
            &prompt,
            workspace,
            max_subagents,
            posture.auto_mode,
            posture.allow_sandbox_elevation,
            posture.sandbox.as_deref(),
            args.json,
            resume_session,
            resume_explicit_provider || resume_explicit_model.is_some(),
            force_configured_route,
            args.output_format,
            max_turns,
            args.max_tool_calls,
            allowed_tools,
            disallowed_tools,
            args.append_system_prompt.clone(),
            args.tool_authority_json.clone(),
            args.hooks,
            std::sync::Arc::clone(&plugin_registry),
            posture.permission_mode,
            !tool_surface_requested,
            exec_conversation_mode,
            exec_session_role,
            receipt_written,
            exec_json_schema,
            args.export.into_export(),
        )
        .await
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_exec_external_agent(
    config: &Config,
    agent_id: &str,
    prompt: &str,
    workspace: PathBuf,
    posture: &str,
    mode: &str,
    auto_mode: bool,
    json_output: bool,
    output_format: ExecOutputFormat,
    launch_options: tui::external_agent::ExternalAgentLaunchOptions,
    plugin_registry: std::sync::Arc<codewhale_plugins::PluginRegistry>,
    receipt_written: &std::sync::atomic::AtomicBool,
) -> Result<()> {
    let provider = format!("external:{agent_id}");
    let fail = |error: anyhow::Error| {
        if let Err(write_error) = write_exec_failure_receipt(
            receipt_written,
            json_output,
            output_format,
            "agent",
            &provider,
            &format!("{error:#}"),
            codewhale_app_server::exec_agent::exec_failure_category(&error),
        ) {
            tracing::warn!(error = %write_error, "exec failure receipt could not be written");
        }
        error
    };

    let discovered = tui::external_agent::validate_external_agent_for_cli(agent_id)
        .await
        .map_err(&fail)?;
    let mut session = tui::external_agent::create_external_agent_session_with_options(
        config,
        workspace,
        posture,
        mode,
        discovered.id.clone(),
        Some(discovered.name.clone()),
        launch_options,
        plugin_registry,
    )
    .await
    .map_err(&fail)?;
    let turn = match session
        .runtime
        .start_turn(
            &session.thread_id,
            codewhale_engine::runtime_threads::manager::StartTurnRequest {
                prompt: prompt.to_string(),
                permission_posture: Some(posture.to_string()),
                mode: Some(mode.to_string()),
                auto_approve: auto_mode.then_some(true),
                ..Default::default()
            },
        )
        .await
    {
        Ok(turn) => turn,
        Err(error) => {
            let _ = session.runtime.shutdown_and_wait().await;
            return Err(fail(error));
        }
    };
    let mut response_text = String::new();
    let mut terminal_status = codewhale_engine::core::events::TurnOutcomeStatus::Failed;
    let mut failure: Option<String> = None;
    let mut reported_usage: Option<codewhale_models::Usage> = None;
    loop {
        match session.events_rx.recv().await {
            Ok(record) if record.thread_id == session.thread_id => match record.event.as_str() {
                "item.delta" => {
                    let kind = record
                        .payload
                        .get("kind")
                        .and_then(|v| v.as_str())
                        .unwrap_or_default();
                    let delta = record
                        .payload
                        .get("delta")
                        .and_then(|v| v.as_str())
                        .unwrap_or_default();
                    if kind == "agent_message" && !delta.is_empty() {
                        response_text.push_str(delta);
                        if !json_output && output_format == ExecOutputFormat::Text {
                            print!("{delta}");
                            let _ = io::stdout().flush();
                        } else if output_format == ExecOutputFormat::StreamJson {
                            println!(
                                "{}",
                                serde_json::json!({
                                    "type": "content",
                                    "delta": delta,
                                    "text": delta,
                                    "agent_id": session.agent_id,
                                    "thread_id": session.thread_id,
                                    "turn_id": turn.id,
                                })
                            );
                        }
                    }
                }
                "item.started" => {
                    if output_format == ExecOutputFormat::StreamJson
                        && let Some(item) = record.payload.get("item")
                    {
                        let kind = item
                            .get("kind")
                            .and_then(|v| v.as_str())
                            .unwrap_or_default();
                        if matches!(kind, "command_execution" | "file_change" | "tool_call") {
                            let id = item
                                .get("id")
                                .and_then(|v| v.as_str())
                                .or(record.item_id.as_deref())
                                .unwrap_or_default();
                            let name = record
                                .payload
                                .pointer("/tool/name")
                                .or_else(|| item.get("name"))
                                .and_then(|v| v.as_str())
                                .filter(|s| !s.is_empty())
                                .unwrap_or(kind);
                            let summary = item
                                .get("summary")
                                .and_then(|v| v.as_str())
                                .unwrap_or_default();
                            println!(
                                "{}",
                                serde_json::json!({
                                    "type": "tool_use",
                                    "id": id,
                                    "name": name,
                                    "summary": summary,
                                    "agent_id": session.agent_id,
                                    "thread_id": session.thread_id,
                                    "turn_id": turn.id,
                                })
                            );
                        }
                    }
                }
                "item.completed" => {
                    if let Some(item) = record.payload.get("item") {
                        let kind = item
                            .get("kind")
                            .and_then(|v| v.as_str())
                            .unwrap_or_default();
                        if kind == "agent_message" && response_text.is_empty() {
                            let text = item
                                .get("detail")
                                .and_then(|v| v.as_str())
                                .or_else(|| item.get("summary").and_then(|v| v.as_str()))
                                .unwrap_or_default();
                            if !text.is_empty() {
                                response_text.push_str(text);
                                if !json_output && output_format == ExecOutputFormat::Text {
                                    print!("{text}");
                                    let _ = io::stdout().flush();
                                } else if output_format == ExecOutputFormat::StreamJson {
                                    println!(
                                        "{}",
                                        serde_json::json!({
                                            "type": "content",
                                            "delta": text,
                                            "text": text,
                                            "agent_id": session.agent_id,
                                            "thread_id": session.thread_id,
                                            "turn_id": turn.id,
                                        })
                                    );
                                }
                            }
                        } else if output_format == ExecOutputFormat::StreamJson
                            && matches!(kind, "command_execution" | "file_change" | "tool_call")
                        {
                            let id = item
                                .get("id")
                                .and_then(|v| v.as_str())
                                .or(record.item_id.as_deref())
                                .unwrap_or_default();
                            let name = record
                                .payload
                                .pointer("/tool/name")
                                .or_else(|| item.get("name"))
                                .and_then(|v| v.as_str())
                                .filter(|s| !s.is_empty())
                                .unwrap_or(kind);
                            let status = item
                                .get("status")
                                .and_then(|v| v.as_str())
                                .unwrap_or("completed");
                            let output = item
                                .get("detail")
                                .and_then(|v| v.as_str())
                                .or_else(|| item.get("summary").and_then(|v| v.as_str()))
                                .unwrap_or_default();
                            println!(
                                "{}",
                                serde_json::json!({
                                    "type": "tool_result",
                                    "id": id,
                                    "name": name,
                                    "status": status,
                                    "output": output,
                                    "agent_id": session.agent_id,
                                    "thread_id": session.thread_id,
                                    "turn_id": turn.id,
                                })
                            );
                        }
                    }
                }
                "turn.agent_usage" => {
                    if let Some(tokens) = record.payload.get("tokens").and_then(|v| v.as_object()) {
                        reported_usage = external_agent_usage(tokens);
                        if output_format == ExecOutputFormat::StreamJson
                            && let Some(usage) = reported_usage.as_ref()
                        {
                            println!(
                                "{}",
                                serde_json::json!({
                                    "type": "turn_usage",
                                    "input_tokens": usage.input_tokens,
                                    "output_tokens": usage.output_tokens,
                                    "agent_id": session.agent_id,
                                    "thread_id": session.thread_id,
                                    "turn_id": turn.id,
                                })
                            );
                        }
                    }
                }
                "approval.required" => {
                    if let Some(approval_id) = record
                        .payload
                        .get("approval_id")
                        .or_else(|| record.payload.get("id"))
                        .and_then(|v| v.as_str())
                    {
                        let decision = if auto_mode {
                            codewhale_engine::runtime_threads::manager::ExternalApprovalDecision::Allow {
                                remember: false,
                            }
                        } else {
                            codewhale_engine::runtime_threads::manager::ExternalApprovalDecision::Deny {
                                remember: false,
                            }
                        };
                        let _ = session
                            .runtime
                            .deliver_external_approval(approval_id, decision)
                            .await;
                    }
                }
                "turn.completed" => {
                    let status = record
                        .payload
                        .pointer("/turn/status")
                        .and_then(|v| v.as_str())
                        .unwrap_or("completed");
                    match status {
                        "failed" => {
                            failure = Some(
                                record
                                    .payload
                                    .pointer("/turn/error")
                                    .and_then(|v| v.as_str())
                                    .or_else(|| {
                                        record.payload.get("error").and_then(|v| v.as_str())
                                    })
                                    .unwrap_or("External agent turn failed")
                                    .to_string(),
                            );
                        }
                        "interrupted" => {
                            terminal_status =
                                codewhale_engine::core::events::TurnOutcomeStatus::Interrupted;
                            failure = Some("External agent turn interrupted".to_string());
                        }
                        _ => {
                            terminal_status =
                                codewhale_engine::core::events::TurnOutcomeStatus::Completed;
                        }
                    }
                    break;
                }
                _ => {}
            },
            Ok(_) => {}
            Err(tokio::sync::broadcast::error::RecvError::Lagged(skipped)) => {
                failure = Some(format!(
                    "the external agent event stream dropped {skipped} events before the turn completed"
                ));
                break;
            }
            Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                failure = Some(
                    "the external agent event stream closed before the turn completed".to_string(),
                );
                break;
            }
        }
    }
    let _ = session.runtime.shutdown_and_wait().await;
    let error = failure.map(|error| format!("{}: {error}", session.agent_name));
    let model = session.model.as_deref().unwrap_or("default");
    let mut summary = ExecSummary::new(
        "agent",
        format!("external:{}", session.agent_id),
        model.to_string(),
        prompt.to_string(),
    );
    summary.agent_id = Some(session.agent_id.clone());
    summary.thread_id = Some(session.thread_id.clone());
    summary.turn_id = Some(turn.id.clone());
    summary.record_turn_outcome(terminal_status, error.clone());
    summary.settle(reported_usage, 0, false);
    if json_output {
        summary.output = response_text;
        write_exec_json_receipt(&summary, receipt_written)?;
    } else if output_format == ExecOutputFormat::StreamJson {
        receipt_written.store(true, std::sync::atomic::Ordering::SeqCst);
        if let Some(message) = error.as_deref() {
            println!(
                "{}",
                serde_json::json!({
                    "type": "error",
                    "error": message,
                    "agent_id": session.agent_id,
                    "thread_id": session.thread_id,
                    "turn_id": turn.id,
                })
            );
            let _ = io::stdout().flush();
        } else {
            let mut meta = serde_json::json!({
                "receipt_kind": "terminal",
                "external_agent": session.agent_id,
                "model": model,
                "usage_status": summary.usage_status,
                "visible_final_answer_chars": response_text.chars().count(),
                "visible_final_answer_excerpt": exec_stream_final_answer_excerpt(&response_text),
            });
            if let Some(usage) = summary.usage.as_ref()
                && let (Some(fields), Ok(serde_json::Value::Object(tokens))) =
                    (meta.as_object_mut(), serde_json::to_value(usage))
            {
                fields.extend(tokens);
            }
            println!(
                "{}",
                serde_json::json!({ "type": "metadata", "meta": meta })
            );
            println!(
                "{}",
                serde_json::json!({
                    "type": "done",
                    "agent_id": session.agent_id,
                    "agent_name": session.agent_name,
                    "thread_id": session.thread_id,
                    "turn_id": turn.id,
                })
            );
        }
    } else if error.is_none() && !response_text.is_empty() && !response_text.ends_with('\n') {
        println!();
    }
    if let Some(message) = error {
        bail!("{message}");
    }
    Ok(())
}

fn external_agent_usage(
    tokens: &serde_json::Map<String, serde_json::Value>,
) -> Option<codewhale_models::Usage> {
    let count = |key: &str| {
        tokens
            .get(key)
            .and_then(serde_json::Value::as_u64)
            .map(|value| u32::try_from(value).unwrap_or(u32::MAX))
    };
    Some(codewhale_models::Usage {
        input_tokens: count("input_tokens")?,
        output_tokens: count("output_tokens")?,
        prompt_cache_hit_tokens: count("cached_read_tokens"),
        prompt_cache_write_tokens: count("cached_write_tokens"),
        reasoning_tokens: count("thought_tokens"),
        ..codewhale_models::Usage::default()
    })
}

#[cfg(test)]
mod prompt_overlap_tests {
    use super::resolve_exec_prompt_overlapped;
    use anyhow::Result;
    use std::sync::mpsc;
    use std::time::Duration;

    #[tokio::test]
    async fn read_only_preparation_overlaps_the_prompt_wait() {
        let (started_tx, started_rx) = mpsc::channel::<()>();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let prompt = move || -> Result<String> {
            started_tx.send(()).expect("signal prompt start");
            let _ = release_rx.recv_timeout(Duration::from_secs(5));
            Ok("piped prompt".to_string())
        };
        let prepared = move || -> Result<u32> {
            started_rx
                .recv_timeout(Duration::from_secs(5))
                .expect("prompt reader runs concurrently with preparation");
            Ok(7)
        };
        let handle = tokio::spawn(resolve_exec_prompt_overlapped(prompt, prepared));
        tokio::time::sleep(Duration::from_millis(40)).await;
        assert!(
            !handle.is_finished(),
            "launch waits for the prompt even after read-only preparation finished"
        );
        release_tx.send(()).expect("release prompt");
        let (text, value) = handle.await.expect("join").expect("overlap result");
        assert_eq!(text, "piped prompt");
        assert_eq!(value, 7);
    }

    #[test]
    fn preparation_error_returns_before_the_prompt_arrives() {
        let (_release_tx, release_rx) = mpsc::channel::<()>();
        let prompt = move || -> Result<String> {
            let _ = release_rx.recv_timeout(Duration::from_millis(50));
            Ok("never used".to_string())
        };
        let result = tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("runtime")
            .block_on(resolve_exec_prompt_overlapped(prompt, || -> Result<u32> {
                anyhow::bail!("bad provider")
            }));
        let error = result.expect_err("preparation error wins");
        assert!(error.to_string().contains("bad provider"));
    }
}
