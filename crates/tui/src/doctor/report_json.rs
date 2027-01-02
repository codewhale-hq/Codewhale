//! Machine-readable doctor reports and configuration failure output.

use crate::*;

/// Emit a bounded, secret-redacted JSON failure when configuration cannot be
/// loaded or validated. Invalid configuration must not be forced through the
/// normal doctor report because its route/capability facts would be misleading.
/// `codewhale doctor --repair-sessions [--dry-run]` (#6144).
pub(crate) fn run_doctor_repair_sessions(dry_run: bool) -> Result<()> {
    let manager = if dry_run {
        session_manager::SessionManager::open_read_only(codewhale_config::resolve_state_dir(
            "sessions",
        )?)?
    } else {
        Some(session_manager::SessionManager::default_location()?)
    };
    let summary = if let Some(manager) = manager {
        codewhale_engine::session_reconcile::reconcile(
            &manager,
            &codewhale_engine::session_reconcile::ReconcileOptions {
                dry_run,
                ..Default::default()
            },
        )?
    } else {
        codewhale_engine::session_reconcile::ReconcileSummary {
            dry_run,
            ..Default::default()
        }
    };
    let report = serde_json::to_string_pretty(&summary)?;
    if summary.skipped_concurrent {
        println!("Another Codewhale process is repairing the session store; try again shortly.");
    } else if dry_run {
        println!("Session repair (dry run — nothing changed):");
    } else {
        println!("Session repair:");
    }
    println!("{report}");
    Ok(())
}

pub(crate) const DOCTOR_CONFIG_ERROR_OMITTED: &str = "configuration validation failed; details omitted because configuration errors may contain credential material";

/// Human doctor text for a config load failure. Plain value/profile
/// validation errors are shown with their fix; anything else (parse errors,
/// credential fields) stays suppressed because it may echo secret material.
pub(crate) fn doctor_config_error_text(error: &anyhow::Error) -> String {
    let Some(diagnostic) = codewhale_runtime::config::SafeConfigDiagnostic::find_in(error) else {
        return format!("doctor {DOCTOR_CONFIG_ERROR_OMITTED}");
    };
    let mut text = format!(
        "doctor configuration validation failed: {}",
        diagnostic.display_message()
    );
    if let Some(fix) = diagnostic.fix() {
        text.push_str("\nfix: ");
        text.push_str(fix);
    }
    text
}

pub(crate) fn run_doctor_json_config_error(error: &anyhow::Error) -> Result<()> {
    let diagnostic = codewhale_runtime::config::SafeConfigDiagnostic::find_in(error);
    let safe_message =
        diagnostic.map(codewhale_runtime::config::SafeConfigDiagnostic::display_message);
    let report = serde_json::json!({
        "status": "error",
        "error": {
            "kind": "config_validation",
            "message": safe_message.as_deref().unwrap_or(DOCTOR_CONFIG_ERROR_OMITTED),
            "fix": diagnostic.and_then(codewhale_runtime::config::SafeConfigDiagnostic::fix),
        },
    });
    println!("{}", serde_json::to_string_pretty(&report)?);

    // Keep stderr generic: the actionable, redacted error is already on
    // stdout, and Rust's Result termination must never redisclose a secret.
    bail!("doctor configuration validation failed; see JSON output")
}

/// Machine-readable counterpart to `run_doctor`. This report is always
/// structural and offline; live probe flags conflict with `--json`.
pub(crate) fn run_doctor_json(
    config: &Config,
    cli: &Cli,
    (effective_runtime, effective_config): (crate::doctor::effective::EffectiveRuntime, Config),
    plugins: &codewhale_plugins::PluginRegistry,
) -> Result<()> {
    use serde_json::json;

    let workspace = &resolve_workspace(cli);
    let config_path_override = cli.config.as_deref();
    let doctor_paths = crate::doctor::DoctorPathReport::resolve(config_path_override)?;
    let config_path = &doctor_paths.config;
    let secret_backend = codewhale_secrets::diagnose_secret_backend();

    let credential = resolve_credential_diagnostic(config);

    let mcp_config_path = config.mcp_config_path();
    let project_mcp_config_path = codewhale_engine::mcp::workspace_mcp_config_path(workspace);
    let mcp_present = mcp_config_path.exists();
    let project_mcp_present = project_mcp_config_path.exists();
    let mcp_summary = match codewhale_engine::mcp::load_config_with_workspace_and_plugins(
        &mcp_config_path,
        workspace,
        plugins,
    ) {
        Ok(cfg) => {
            let servers: Vec<serde_json::Value> = cfg
                .servers
                .iter()
                .map(|(name, server)| doctor_mcp_server_json(name, server))
                .collect();
            let skipped = mcp_cli::skipped_mcp_servers(&mcp_config_path, workspace, plugins, &cfg);
            json!({
                "config_path": mcp_config_path.display().to_string(),
                "present": mcp_present,
                "project_config_path": project_mcp_config_path.display().to_string(),
                "project_present": project_mcp_present,
                "probe_scope": "configuration",
                "live_health_checked": false,
                "servers": servers,
                "skipped": skipped.into_iter().filter_map(|row| row.error).collect::<Vec<_>>(),
            })
        }
        Err(_) => json!({
            "config_path": mcp_config_path.display().to_string(),
            "present": mcp_present,
            "project_config_path": project_mcp_config_path.display().to_string(),
            "project_present": project_mcp_present,
            "probe_scope": "configuration",
            "live_health_checked": false,
            "servers": [],
            "error": "configuration_unavailable_details_omitted",
        }),
    };

    let global_skills_dir = config.skills_dir();
    let agents_skills_dir = workspace.join(".agents").join("skills");
    let local_skills_dir = workspace.join("skills");
    let agents_global_skills_dir = codewhale_skills::agents_global_skills_dir();
    // #432: cross-tool skill discovery dirs surface in the JSON
    // report so external dashboards can see whether any
    // `.opencode/skills/`, `.claude/skills/`, `.cursor/skills/`, or
    // global agentskills.io content is contributing to the merged catalogue.
    let opencode_skills_dir = workspace.join(".opencode").join("skills");
    let claude_skills_dir = workspace.join(".claude").join("skills");
    let selected_skills_dir =
        crate::tui::app::resolve_skills_dir(workspace, &global_skills_dir, config);
    let agents_global_summary = agents_global_skills_dir
        .as_ref()
        .map(|path| {
            json!({
                "path": path.display().to_string(),
                "present": path.exists(),
                "count": skills_count_for(path),
            })
        })
        .unwrap_or_else(|| {
            json!({
                "path": null,
                "present": false,
                "count": 0,
            })
        });

    let tools_dir = default_tools_dir();
    let plugins_dir = default_plugins_dir();

    let memory_path = config.memory_path();
    let memory_summary = json!({
        "enabled": config.memory_enabled(),
        "path": memory_path.display().to_string(),
        "file_present": memory_path.exists(),
    });
    let api_target = doctor_api_target(config);
    let strict_tool_mode = doctor_strict_tool_mode_status(config);
    let tls_status = doctor_tls_status(config);
    let (code_home, legacy_home) = doctor_state_roots();
    let legacy_state_report = doctor_legacy_state_report(&code_home, &legacy_home);
    let session_recovery = doctor_session_recovery_report(
        &code_home,
        &legacy_home,
        codewhale_config::codewhale_home_is_explicit(),
    );

    let stash = crate::composer_stash::diagnostic_stash_report();
    let journal_archives =
        match SessionManager::inspect_journal_archives_read_only(&doctor_paths.sessions) {
            Ok(inv) => json!({
                "path": inv.archive_dir.display().to_string(),
                "present": inv.present,
                "sessions": inv.sessions.len(),
                "total_bytes": inv.total_bytes,
                "raw_bytes": inv.raw_bytes,
                "compressed_bytes": inv.compressed_bytes,
                "compressed_segments": inv.compressed_segments,
                "orphaned_sessions": inv.orphaned_sessions,
                "orphaned_bytes": inv.orphaned_bytes,
                "unreadable": inv.unreadable,
                "error": serde_json::Value::Null,
            }),
            Err(error) => json!({
                "path": doctor_paths
                    .sessions
                    .join(session_manager::JOURNAL_ARCHIVE_DIR)
                    .display()
                    .to_string(),
                "present": false,
                "sessions": 0,
                "total_bytes": 0,
                "raw_bytes": 0,
                "compressed_bytes": 0,
                "compressed_segments": 0,
                "orphaned_sessions": 0,
                "orphaned_bytes": 0,
                "unreadable": [],
                "error": error.to_string(),
            }),
        };
    let env_overrides = crate::doctor::active_env_override_names();
    let permissions = crate::doctor::DoctorPermissionsReport::inspect(config_path);
    let report = json!({
        "version": env!("CARGO_PKG_VERSION"),
        "executable": crate::doctor::executable::DoctorExecutable::inspect().json(),
        "effective_runtime": effective_runtime,
        "config_path": config_path.display().to_string(),
        "config_present": config_path.exists(),
        "env_overrides": env_overrides,
        "permissions": permissions,
        "sessions": {
            "last_repair": codewhale_engine::session_reconcile::last_run(&doctor_paths.sessions),
            "counts": match crate::doctor::session_store_counts(&doctor_paths.sessions) {
                Ok(counts) => json!(counts),
                Err(error) => json!({ "error": error }),
            },
        },
        "paths": doctor_paths,
        "secret_backend": secret_backend,
        "workspace": workspace.display().to_string(),
        "legacy_state": doctor_legacy_state_json(
            &code_home,
            &legacy_home,
            &legacy_state_report,
            &session_recovery,
        ),
        "setup": doctor_setup_report_json(&effective_config, workspace),
        "api_key": {
            "source": doctor_api_key_source_label(credential.source),
            "availability": credential.availability.label(),
        },
        "external_credentials": doctor_external_credential_consent_json(config),
        "dsh_integration": doctor_dsh_integration_json(config, workspace),
        "base_url": codewhale_config::structural_url_authority(&api_target.base_url),
        "default_text_model": api_target.model,
        // DGF-01: this report describes the route a session launched now
        // would resolve; a running session keeps its launch-time route.
        "route_scope": "configured_at_launch",
        "model_resolution": match api_target.resolution {
            DoctorModelResolution::Resolved => "resolved",
            DoctorModelResolution::ConfiguredOnly => "configured_unresolved",
        },
        "route": doctor_route_report(config),
        "strict_tool_mode": doctor_strict_tool_mode_report_json(&strict_tool_mode),
        "tls": {
            "certificate_verification": tls_status.certificate_verification,
            "insecure_skip_tls_verify": tls_status.insecure_skip_tls_verify,
            "provider": tls_status.provider,
            "message": tls_status.message,
        },
        "search_provider": doctor_search_provider_json(config),
        "memory": memory_summary,
        "mcp": mcp_summary,
        "skills": {
            "bundled": codewhale_skills::bundled_skills_status(&config.skills_config(), &codewhale_skills::discover_for_workspace(workspace, Some(&selected_skills_dir), &config.skills_config(), None)),
            "selected": selected_skills_dir.display().to_string(),
            "unrecognized_system_skills": codewhale_runtime::config::owned_skills_dir().map(|dir| codewhale_skills::unrecognized_system_skills(&dir, &config.skills_config().bundled)).unwrap_or_default(),
            "global": {
                "path": global_skills_dir.display().to_string(),
                "present": global_skills_dir.exists(),
                "count": skills_count_for(&global_skills_dir),
            },
            "agents": {
                "path": agents_skills_dir.display().to_string(),
                "present": agents_skills_dir.exists(),
                "count": skills_count_for(&agents_skills_dir),
            },
            "agents_global": agents_global_summary,
            "local": {
                "path": local_skills_dir.display().to_string(),
                "present": local_skills_dir.exists(),
                "count": skills_count_for(&local_skills_dir),
            },
            "opencode": {
                "path": opencode_skills_dir.display().to_string(),
                "present": opencode_skills_dir.exists(),
                "count": skills_count_for(&opencode_skills_dir),
            },
            "claude": {
                "path": claude_skills_dir.display().to_string(),
                "present": claude_skills_dir.exists(),
                "count": skills_count_for(&claude_skills_dir),
            },
        },
        "tools": {
            "path": tools_dir.display().to_string(),
            "present": tools_dir.exists(),
            "count": if tools_dir.exists() { count_dir_entries(&tools_dir) } else { 0 },
        },
        "plugins": {
            "path": plugins_dir.display().to_string(),
            "present": plugins_dir.exists(),
            "bundles": plugins
                .list()
                .iter()
                .map(|plugin| plugin_cli_record(plugin))
                .collect::<Vec<_>>(),
        },
        "storage": {
            "spillover": {
                "path": codewhale_engine::tools::truncate::spillover_root()
                    .map(|p| p.display().to_string())
                    .unwrap_or_default(),
                "present": codewhale_engine::tools::truncate::spillover_root()
                    .is_some_and(|p| p.is_dir()),
                "count": codewhale_engine::tools::truncate::spillover_root()
                    .filter(|p| p.is_dir())
                    .map(|p| count_dir_entries(&p))
                    .unwrap_or(0),
            },
            "stash": {
                "path": stash
                    .path
                    .as_ref()
                    .map(|path| path.display().to_string())
                    .unwrap_or_default(),
                "present": stash.present,
                "count": stash.count,
                "error": stash.error,
            },
            "journal_archives": journal_archives,
        },
        "sandbox": match codewhale_sandbox::get_platform_sandbox_with_bwrap_preference(
            config.prefers_bwrap(),
        ) {
            Some(kind) => json!({"available": true, "kind": kind.to_string()}),
            None => json!({"available": false, "kind": null}),
        },
        "platform": {
            "os": std::env::consts::OS,
            "arch": std::env::consts::ARCH,
        },
        "api_connectivity": {
            "checked": false,
            "status": "not_probed",
            "note": "JSON doctor is offline; use `codewhale doctor --probe-api` or `--probe-local` for an explicit live check.",
        },
        "capability": provider_capability_report(config),
    });

    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}

pub(crate) fn run_doctor_context_json(config: &Config, workspace: &Path) -> Result<()> {
    let report = crate::context_report::build_headless_context_report(config, workspace);
    println!("{}", crate::context_report::context_report_json(&report));
    Ok(())
}
