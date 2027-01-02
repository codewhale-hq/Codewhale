//! Setup and runtime posture sections of the doctor report.

use crate::*;

pub(crate) fn doctor_setup_state(
    config: &Config,
    workspace: &Path,
) -> (codewhale_config::SetupState, &'static str) {
    if let Ok(Some(state)) = codewhale_config::SetupState::load() {
        return (state, "persisted");
    }

    (
        codewhale_config::SetupState::derive_inherited(&doctor_inherited_setup_facts(
            config, workspace,
        )),
        "derived",
    )
}

pub(crate) fn doctor_inherited_setup_facts(
    config: &Config,
    workspace: &Path,
) -> codewhale_config::InheritedConfigFacts {
    let user_constitution = codewhale_config::UserConstitution::load().ok();
    let user_constitution_validity = user_constitution.as_ref().map_or(
        codewhale_config::ConstitutionValidity::Unknown,
        codewhale_config::UserConstitutionLoad::validity,
    );
    let has_user_constitution = user_constitution
        .as_ref()
        .is_some_and(|loaded| !matches!(loaded, codewhale_config::UserConstitutionLoad::Missing));
    let has_expert_override = codewhale_config::codewhale_home()
        .ok()
        .map(|home| {
            home.join(Path::new(
                codewhale_engine::prompts::CONSTITUTION_OVERRIDE_FILE,
            ))
        })
        .is_some_and(|path| path.exists());

    codewhale_config::InheritedConfigFacts {
        language: None,
        has_provider_route: !config.default_model().trim().is_empty(),
        has_credentials_or_local_runtime: doctor_has_credentials_or_local_runtime(config),
        trust_chosen: !codewhale_runtime::config::needs_trust(workspace),
        has_expert_override,
        has_user_constitution,
        user_constitution_validity,
    }
}

pub(crate) fn doctor_has_credentials_or_local_runtime(config: &Config) -> bool {
    resolve_credential_diagnostic(config)
        .availability
        .certifies_ready()
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn print_doctor_setup_report(
    config: &Config,
    workspace: &Path,
    state: &codewhale_config::SetupState,
    source: &str,
    api_target: &DoctorApiTarget,
    route_source: &DoctorRouteSource,
    live_check: Option<bool>,
    ok_rgb: (u8, u8, u8),
    warn_rgb: (u8, u8, u8),
) {
    use colored::Colorize;

    let credential = resolve_credential_diagnostic(config);
    // Setup completion is persisted independently from credential probing.
    // Ordinary doctor deliberately does not read environment values or the
    // durable secret store, so `not_probed` must not erase a completed lane.
    let first_run_ready = state.first_run_ready();
    let update_ready =
        state.update_ready(codewhale_engine::prompts::CONSTITUTION_CHECKPOINT_VERSION);
    let fleet = doctor_operate_fleet_report(config, workspace, live_check);
    let first_run_icon = if first_run_ready {
        "✓".truecolor(ok_rgb.0, ok_rgb.1, ok_rgb.2)
    } else {
        "!".truecolor(warn_rgb.0, warn_rgb.1, warn_rgb.2)
    };
    let update_icon = if update_ready {
        "✓".truecolor(ok_rgb.0, ok_rgb.1, ok_rgb.2)
    } else {
        "!".truecolor(warn_rgb.0, warn_rgb.1, warn_rgb.2)
    };
    let operate_icon = match fleet["status"].as_str() {
        Some("ready") => "✓".truecolor(ok_rgb.0, ok_rgb.1, ok_rgb.2),
        Some("unverified") => "·".dimmed(),
        Some("broken") => {
            let (r, g, b) = codewhale_palette::WHALE_ERROR_RGB;
            "✗".truecolor(r, g, b)
        }
        _ => "!".truecolor(warn_rgb.0, warn_rgb.1, warn_rgb.2),
    };

    println!();
    println!("{}", "Setup State:".bold());
    println!("  · source: {source}");
    println!(
        "  · configured default route: {} / {} (provider from {}, model from {}; API Connectivity checks this same route)",
        api_target.provider, api_target.model, route_source.provider, route_source.model
    );
    println!(
        "  · credential: source={}, availability={}",
        doctor_api_key_source_label(credential.source),
        credential.availability.label()
    );
    println!(
        "  {first_run_icon} first-run: {}",
        doctor_ready_label(first_run_ready)
    );
    // An update checkpoint only means something once a prior setup exists;
    // on a fresh home it is a stale version number with nothing to update.
    if first_run_ready {
        println!(
            "  {update_icon} update checkpoint {}: {}",
            codewhale_engine::prompts::CONSTITUTION_CHECKPOINT_VERSION,
            doctor_ready_label(update_ready)
        );
    }
    println!(
        "  {operate_icon} operate/fleet: {} ({})",
        fleet["status_label"].as_str().unwrap_or("broken"),
        fleet["status_reason"].as_str().unwrap_or_default()
    );
    println!(
        "  · constitution autonomy: {} (choice: {}; guidance only; account profile: not probed)",
        doctor_constitution_autonomy_preference_id(state),
        constitution_choice_id(state.constitution_choice)
    );
    println!(
        "  · runtime posture: {}",
        doctor_runtime_posture_line(config, workspace)
    );
    println!(
        "  · control socket: {}",
        doctor_control_socket_posture_line(config)
    );
    let consistency = doctor_setup_consistency(state, source);
    if consistency["status"] == "inconsistent" {
        let issues = consistency["issues"]
            .as_array()
            .map(|issues| {
                issues
                    .iter()
                    .filter_map(serde_json::Value::as_str)
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .unwrap_or_default();
        println!(
            "  {} consistency: half-applied setup detected ({issues}) — {}",
            "!".truecolor(warn_rgb.0, warn_rgb.1, warn_rgb.2),
            consistency["repair"].as_str().unwrap_or("/setup"),
        );
    }
    println!(
        "  · next actions: /constitution (standing law), /setup report (readiness), /connect or /connect <name> (connect a model), /model (route), /config (runtime posture), /setup fleet (Operate/Fleet readiness), /fleet setup (explicit profile authoring), /setup hotbar (optional shortcuts), /setup tools (Tools/MCP readiness), /setup remote (remote runtime on-ramp), /setup persistence (path review)"
    );
    for step in codewhale_config::SetupStep::ALL {
        let entry = state.steps.get(&step);
        let required = entry.is_some_and(|entry| entry.required);
        let version = entry.and_then(|entry| entry.version.as_deref());
        let result = entry.and_then(|entry| entry.result.as_deref());
        let required_label = if required { "required" } else { "optional" };
        let version_label = version.unwrap_or("unversioned");
        let result_label = match result {
            Some(result)
                if step == codewhale_config::SetupStep::ProviderModel
                    && doctor_setup_route_record_is_stale(
                        result,
                        &api_target.provider,
                        &api_target.model,
                    ) =>
            {
                format!(
                    "recorded at setup: {result}; the configured default route has changed since, run /setup provider to refresh this record"
                )
            }
            Some(result) => format!("recorded at setup: {result}"),
            None => "no result".to_string(),
        };
        println!(
            "    · {}: {} ({required_label}, {version_label}, {result_label})",
            setup_step_id(step),
            setup_status_id(state.status(step))
        );
    }
}

/// #5098: print every profile id that exists in more than one roster layer
/// so a personal/config edit that loses to project is visible without
/// opening `/fleet`.
pub(crate) fn print_doctor_fleet_roster_layers(config: &Config, workspace: &Path) {
    use colored::Colorize;

    let roster = codewhale_engine::fleet::identity::load_effective_roster(
        &config.fleet_config(),
        workspace,
        None,
    );
    println!();
    println!("{}", "Fleet roster layers:".bold());
    if codewhale_engine::fleet::roster::untrusted_folder_has_agent_profiles(workspace) {
        println!(
            "  ! this folder's agent profiles are not used because the folder is not trusted; `/trust on --save` trusts it"
        );
    }
    if let Some(error) = roster.load_error() {
        println!("  ! {error}");
        return;
    }
    let lines = roster.doctor_layer_lines();
    if lines.is_empty() {
        println!("  · no profile id is defined in more than one layer");
        return;
    }
    for line in lines {
        if let Some(layer) = line.strip_prefix("  ") {
            println!("      {layer}");
        } else {
            println!("  · {line}");
        }
    }
}

pub(crate) fn doctor_ready_label(ready: bool) -> &'static str {
    if ready { "ready" } else { "needs action" }
}

/// Detect half-applied setup persistence (#3410).
///
/// The setup transaction writes `constitution.json` and `setup_state.json`
/// together, so a persisted state that points at a user-global constitution
/// which is missing or unusable on disk means a write was interrupted or a
/// file was removed out-of-band. Stale `.tmp*` files in `$CODEWHALE_HOME`
/// are the other fingerprint of an interrupted atomic write.
pub(crate) fn doctor_setup_consistency(
    state: &codewhale_config::SetupState,
    source: &str,
) -> serde_json::Value {
    use serde_json::json;

    let mut issues: Vec<&'static str> = Vec::new();

    if source == "persisted"
        && matches!(
            state.constitution_source,
            codewhale_config::ConstitutionSource::UserGlobal
        )
    {
        match codewhale_config::UserConstitution::load() {
            Ok(codewhale_config::UserConstitutionLoad::Missing) => {
                issues.push("setup_state_points_at_missing_user_constitution");
            }
            Ok(codewhale_config::UserConstitutionLoad::Empty) => {
                issues.push("user_constitution_empty");
            }
            Ok(codewhale_config::UserConstitutionLoad::Invalid(_)) => {
                issues.push("user_constitution_invalid");
            }
            Ok(codewhale_config::UserConstitutionLoad::Unreadable(_)) | Err(_) => {
                issues.push("user_constitution_unreadable");
            }
            Ok(codewhale_config::UserConstitutionLoad::Loaded(_)) => {}
        }
    }

    if doctor_home_has_stale_setup_temp_files() {
        issues.push("stale_setup_temp_files_in_codewhale_home");
    }

    json!({
        "status": if issues.is_empty() { "consistent" } else { "inconsistent" },
        "issues": issues,
        "repair": "/constitution to rebuild standing law, /setup to re-run the checkpoint",
    })
}

pub(crate) fn doctor_home_has_stale_setup_temp_files() -> bool {
    let Ok(home) = codewhale_config::codewhale_home() else {
        return false;
    };
    let Ok(entries) = std::fs::read_dir(&home) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            return false;
        };
        // `tempfile` stages a write as `.tmpXXXXXX` beside its target: no dot
        // after the prefix because it is not an extension. Requiring that keeps
        // a user's own `.tmp-build.log`-style scratch files out of the verdict,
        // so only a staged write that never landed matches.
        name.starts_with(".tmp")
            && !name[4..].contains('.')
            && entry.file_type().is_ok_and(|kind| kind.is_file())
    })
}

pub(crate) fn doctor_constitution_autonomy_preference() -> codewhale_config::AutonomyPreference {
    codewhale_config::UserConstitution::load()
        .ok()
        .and_then(|load| {
            load.constitution()
                .map(|constitution| constitution.autonomy_preference)
        })
        .unwrap_or(codewhale_config::AutonomyPreference::Unspecified)
}

pub(crate) fn doctor_constitution_autonomy_preference_id(
    state: &codewhale_config::SetupState,
) -> &'static str {
    if !state.constitution_choice.applies_user_global() {
        return "inactive";
    }
    autonomy_preference_id(doctor_constitution_autonomy_preference())
}

pub(crate) fn autonomy_preference_id(
    preference: codewhale_config::AutonomyPreference,
) -> &'static str {
    match preference {
        codewhale_config::AutonomyPreference::Unspecified => "unspecified",
        codewhale_config::AutonomyPreference::Cautious => "cautious",
        codewhale_config::AutonomyPreference::Balanced => "balanced",
        codewhale_config::AutonomyPreference::Autonomous => "autonomous",
    }
}

pub(crate) fn doctor_runtime_default_mode() -> (String, &'static str) {
    match codewhale_runtime::settings::Settings::load_read_only() {
        Ok(settings) => (settings.default_mode, "settings"),
        Err(_) => (
            codewhale_runtime::settings::Settings::default().default_mode,
            "default",
        ),
    }
}

/// TUI settings posture used when `config.approval_policy` is unset.
/// Doctor must surface this separately so a saved Full Access baseline is not
/// misreported as the config default `approval_policy=on-request`.
pub(crate) fn doctor_runtime_permission_posture() -> (String, &'static str) {
    match codewhale_runtime::settings::Settings::load_read_only() {
        Ok(settings) => match settings.permission_posture {
            Some(posture) => (posture, "settings"),
            None => ("unset".to_string(), "default"),
        },
        Err(_) => ("unset".to_string(), "default"),
    }
}

pub(crate) fn doctor_runtime_posture_line(config: &Config, workspace: &Path) -> String {
    let (default_mode, default_mode_source) = doctor_runtime_default_mode();
    let (permission_posture, permission_posture_source) = doctor_runtime_permission_posture();
    let approval = config.approval_policy.as_deref().unwrap_or("on-request");
    let approval_source = if config.approval_policy.is_some() {
        "config"
    } else {
        "default"
    };
    let allow_shell = config.interactive_allow_shell();
    let allow_shell_source = if config.allow_shell.is_some() {
        "config"
    } else {
        "interactive default"
    };
    let sandbox = config.sandbox_mode.as_deref().unwrap_or("mode-derived");
    let sandbox_source = if config.sandbox_mode.is_some() {
        "config"
    } else {
        "default"
    };
    let network = config
        .network
        .as_ref()
        .map_or("prompt", |policy| policy.default.as_str());
    let network_source = if config.network.is_some() {
        "config"
    } else {
        "default"
    };
    let trust = if codewhale_runtime::config::needs_trust(workspace) {
        "workspace not elevated"
    } else {
        "workspace trusted"
    };
    let (telemetry_on, telemetry_source) = doctor_runtime_telemetry(config);
    let telemetry = if telemetry_on { "on" } else { "off" };

    format!(
        "default_mode={default_mode} ({default_mode_source}), permission_posture={permission_posture} ({permission_posture_source}), approval_policy={approval} ({approval_source}), allow_shell={allow_shell} ({allow_shell_source}), sandbox={sandbox} ({sandbox_source}), network.default={network} ({network_source}), telemetry={telemetry} ({telemetry_source}), trust={trust}"
    )
}

/// Doctor posture for the per-session control socket, enabled via
/// `[control_socket].enabled` (false = off, the default). Report the
/// resolved state and, when enabled, where the socket appears for the
/// running session.
pub(crate) fn doctor_control_socket_posture_line(config: &Config) -> String {
    let enabled = config
        .control_socket
        .as_ref()
        .is_some_and(|socket| socket.enabled);
    if enabled {
        "control_socket=on (sessions/<id>/control.sock per running session)".to_string()
    } else {
        "control_socket=off (default)".to_string()
    }
}

/// Resolved telemetry consent and where it came from (#5441).
///
/// Report the durable opt-out and environment preference without arming or
/// touching telemetry state. Notice presentation is not a permission gate.
pub(crate) fn doctor_runtime_telemetry(config: &Config) -> (bool, &'static str) {
    let (on, source) = codewhale_config::dispatched_telemetry_consent(config.telemetry);
    if !on {
        return (false, source.as_str());
    }
    match codewhale_telemetry::load_setup_state_for_decision() {
        Some(state) if state.telemetry_opted_out() => (false, "recorded_opt_out"),
        Some(_) => (true, source.as_str()),
        None => (false, "privacy_state_unreadable"),
    }
}

pub(crate) fn doctor_operate_fleet_report_json(
    config: &Config,
    workspace: &Path,
) -> serde_json::Value {
    doctor_operate_fleet_report(config, workspace, None)
}

pub(crate) fn doctor_operate_fleet_report(
    config: &Config,
    workspace: &Path,
    live_check: Option<bool>,
) -> serde_json::Value {
    use crate::doctor::fleet_readiness::{FleetFacts, FleetReadiness};
    use serde_json::json;

    let identity = match config.active_provider_identity() {
        Ok(identity) => identity,
        Err(_) => {
            return json!({"provider": config.provider, "ready": false, "status": FleetReadiness::Broken.id(), "status_label": FleetReadiness::Broken.label(), "status_reason": "the selected provider could not be resolved; choose one with /model", "route_error": "provider_identity_unavailable", "auth": {"availability": "unavailable", "source": "unknown"}});
        }
    };
    // Doctor reports configured routing posture only. In particular it must
    // never consume an external-file grant merely to label Fleet readiness.
    let credential = resolve_credential_diagnostic(config);
    let has_credentials_or_local = credential.availability.certifies_ready();
    let subagents_enabled = config.subagents_enabled_for_provider(&identity);
    let disabled_reason = if subagents_enabled {
        None
    } else {
        Some(
            config
                .subagents_disabled_reason()
                .unwrap_or("disabled for active provider"),
        )
    };
    let max_subagents = config.max_subagents_for_provider(&identity);
    let launch_concurrency = config.launch_concurrency_for_provider(&identity);
    let max_admitted = config.max_admitted_subagents_for_provider(&identity);
    let max_spawn_depth = config.subagent_max_spawn_depth_for_provider(&identity);
    let roster = codewhale_engine::fleet::identity::load_effective_roster(
        &config.fleet_config(),
        workspace,
        None,
    );
    let mut built_in_members = 0usize;
    let mut plugin_members = 0usize;
    let mut config_members = 0usize;
    let mut personal_members = 0usize;
    let mut workspace_members = 0usize;
    let mut claude_members = 0usize;
    for member in roster.members() {
        match member.origin {
            codewhale_engine::fleet::roster::ProfileOrigin::BuiltIn => built_in_members += 1,
            codewhale_engine::fleet::roster::ProfileOrigin::Plugin => plugin_members += 1,
            codewhale_engine::fleet::roster::ProfileOrigin::Config => config_members += 1,
            codewhale_engine::fleet::roster::ProfileOrigin::Personal => personal_members += 1,
            codewhale_engine::fleet::roster::ProfileOrigin::Workspace => workspace_members += 1,
            codewhale_engine::fleet::roster::ProfileOrigin::ClaudeCode => claude_members += 1,
        }
    }
    let roster_members = roster.members().len();
    let custom_members =
        plugin_members + config_members + personal_members + workspace_members + claude_members;
    let roster_ready = roster.load_error().is_none() && roster_members > 0;
    let runtime_ready =
        subagents_enabled && max_subagents > 0 && launch_concurrency > 0 && max_spawn_depth > 0;
    let multi_layer: Vec<serde_json::Value> = roster
        .multi_layer_report()
        .into_iter()
        .map(|entry| {
            json!({
                "id": entry.id,
                "effective": entry.effective.to_string(),
                "effective_path": entry.effective_path.display().to_string(),
                "layers": entry
                    .layers
                    .iter()
                    .map(|layer| {
                        json!({
                            "origin": layer.origin.to_string(),
                            "path": layer.source.display().to_string(),
                            "wins": layer.wins,
                        })
                    })
                    .collect::<Vec<_>>(),
            })
        })
        .collect();

    let model_pin_drift = doctor_model_pin_drift(config, workspace, &roster);
    let (status, status_reason) = FleetReadiness::assess(&FleetFacts {
        credential: credential.availability,
        live_check,
        runtime_ready,
        roster_loaded: roster_ready,
        disabled_reason,
    });

    json!({
        "ready": has_credentials_or_local && runtime_ready && roster_ready,
        "status": status.id(),
        "status_label": status.label(),
        "status_reason": status_reason,
        "model_pin_drift": model_pin_drift,
        "provider": {
            "id": identity.key.as_str(),
            "auth": {
                "present_or_local": has_credentials_or_local,
                "source": doctor_api_key_source_label(credential.source),
                "availability": credential.availability.label(),
            },
        },
        "worker_runtime": {
            "ready": runtime_ready,
            "enabled": subagents_enabled,
            "disabled_reason": disabled_reason,
            "max_subagents": max_subagents,
            "launch_concurrency": launch_concurrency,
            "max_admitted": max_admitted,
            "max_spawn_depth": max_spawn_depth,
            "host_enforced_workflow_receipts": true,
        },
        "roster": {
            "ready": roster_ready,
            "error": roster.load_error(),
            "total": roster_members,
            "built_in": built_in_members,
            "config": config_members,
            "personal": personal_members,
            "workspace": workspace_members,
            "claude": claude_members,
            "custom": custom_members,
            "starter_roster_available": built_in_members > 0,
            "readiness_rule": "built-in starter roster or custom roster",
            "multi_layer": multi_layer,
        },
        "concurrency": {
            "launch_concurrency": launch_concurrency,
            "max_subagents": max_subagents,
            "max_admitted": max_admitted,
            "plan_limit_probed": false,
        },
    })
}

/// Warning-only model-pin drift surfacing (#6035). A pin is flagged only
/// when a FRESH cached live roster for that provider route exists and does
/// not list the pinned wire id — stale, failed, or absent rosters cannot
/// prove drift, and bundled catalog rows say nothing about what the account
/// currently serves. The id may still answer (soft deprecation) or be served
/// by other providers on their own routes, so this never rewrites the pin.
pub(crate) fn doctor_model_pin_drift(
    config: &Config,
    workspace: &Path,
    roster: &codewhale_engine::fleet::roster::FleetRoster,
) -> serde_json::Value {
    use serde_json::json;
    use std::collections::BTreeMap;

    // One row per affected route: (provider, model) -> pin owners.
    let mut pins: BTreeMap<(String, String), Vec<String>> = BTreeMap::new();

    for entry in codewhale_engine::fleet::store::list_fleets(workspace) {
        if entry.parse_error.is_some() {
            continue;
        }
        let Ok((fleet, scope)) = codewhale_engine::fleet::store::load_fleet_at(&entry.path) else {
            continue;
        };
        let owner = format!("fleet:{} ({})", fleet.name, scope.label());
        if let Some(operator) = fleet.operator.as_ref() {
            pins.entry((operator.provider.clone(), operator.model.clone()))
                .or_default()
                .push(format!("{owner} operator"));
        }
        for member in &fleet.members {
            if let (Some(provider), Some(model)) = (member.provider.as_ref(), member.model.as_ref())
            {
                pins.entry((provider.clone(), model.clone()))
                    .or_default()
                    .push(format!("{owner} member:{}", member.id));
            }
        }
    }
    for member in roster.members() {
        if let (Some(provider), Some(model)) = (
            member.profile.provider.as_ref(),
            member.profile.model.as_ref(),
        ) {
            pins.entry((provider.clone(), model.clone()))
                .or_default()
                .push(format!("agent:{}", member.id));
        }
    }

    let mut unverifiable = 0usize;
    let drifted = pins
        .iter()
        .filter_map(|((provider, model), owners)| {
            let Some(missing) =
                codewhale_engine::provider_catalog_live::pin_missing_from_fresh_roster(
                    config, provider, model,
                )
            else {
                unverifiable += 1;
                return None;
            };
            missing.then(|| {
                json!({
                    "provider": provider,
                    "model": model,
                    "owners": owners,
                    "message": format!(
                        "pinned id `{model}` is absent from {provider}'s current live roster; \
                         the id may still answer (soft deprecation) or be served by other \
                         providers on their own routes — the pin is left unchanged"
                    ),
                })
            })
        })
        .collect::<Vec<_>>();

    json!({
        "checked": pins.len(),
        "unverifiable": unverifiable,
        "drifted": drifted,
    })
}

pub(crate) fn doctor_provider_model_report_json(config: &Config) -> serde_json::Value {
    use serde_json::json;

    let identity = match config.active_provider_identity() {
        Ok(identity) => identity,
        Err(_) => {
            return json!({"provider": config.provider, "ready": false, "route_error": "provider_identity_unavailable", "auth": {"availability": "unavailable", "source": "unknown"}});
        }
    };
    let provider = identity.provider;
    let credential = resolve_credential_diagnostic(config);
    let auth_present_or_local = credential.availability.certifies_ready();
    let credential_help = provider.provider().credential_help();
    let credential_url = credential_help
        .credential_url
        .map(codewhale_config::structural_url_authority);
    let credential_docs_url = credential_help
        .docs_url
        .map(codewhale_config::structural_url_authority);

    json!({
        "provider": {
            "id": identity.key.as_str(),
            "display": identity.compatibility().map_or(identity.key.as_str(), |row| row.label),
        },
        "model": {
            "resolved": config.default_model(),
        },
        "auth": {
            "present_or_local": auth_present_or_local,
            "source": doctor_api_key_source_label(credential.source),
            "availability": credential.availability.label(),
            "env_vars": provider.provider().env_vars(),
            "credential_mode": credential_help.acquisition.as_str(),
            "credential_url": credential_url,
            "credential_docs_url": credential_docs_url,
            "credential_guidance": credential_help.guidance,
            "oauth_only": credential_help.acquisition
                == codewhale_config::provider::CredentialAcquisition::OAuth,
        },
        "health": {
            "live_validation": false,
            "next_action": if auth_present_or_local {
                "/model"
            } else {
                "/connect or /connect <name>"
            },
        },
    })
}

pub(crate) fn doctor_dsh_integration_report(
    config: &Config,
    workspace: &Path,
) -> anyhow::Result<codewhale_integrations::dsh::DshStatusReport> {
    use codewhale_integrations::dsh;
    let paths = dsh::DshPaths::from_process()?;
    let detection = dsh::detect::detect(&dsh::DetectEnv::from_process(), &dsh::ProcessRunner);
    let identity = dsh::codewhale_route_identity(config, workspace);
    dsh::compute_status(
        &paths,
        detection,
        identity,
        false,
        dsh::bundle_availability_now(),
    )
}

pub(crate) fn doctor_dsh_integration_lines(config: &Config, workspace: &Path) -> Vec<String> {
    match doctor_dsh_integration_report(config, workspace) {
        Ok(report) => {
            let mut lines = vec![
                format!("state: {}", report.state.label()),
                codewhale_integrations::dsh::status_line(&report),
                format!(
                    "owned files: {} (overlay {})",
                    codewhale_util::utils::display_path(&report.paths_root),
                    if report.overlay_present {
                        "present"
                    } else {
                        "absent"
                    }
                ),
            ];
            if !report.shadowing_namespaces.is_empty() {
                lines.push(format!(
                    "dsh settings.yaml sections that can shadow the overlay: {}",
                    report.shadowing_namespaces.join(", ")
                ));
            }
            lines
        }
        Err(error) => vec![format!("unavailable: {error}")],
    }
}

pub(crate) fn doctor_dsh_integration_json(config: &Config, workspace: &Path) -> serde_json::Value {
    match doctor_dsh_integration_report(config, workspace) {
        Ok(report) => serde_json::json!({
            "state": report.state.label(),
            "summary": codewhale_integrations::dsh::status_line(&report),
            "dsh_version": report.detection.version,
            "compatibility": report.detection.compatibility.label(),
            "overlay_present": report.overlay_present,
            "shadowing_namespaces": report.shadowing_namespaces,
        }),
        Err(error) => serde_json::json!({ "state": "unavailable", "error": error.to_string() }),
    }
}

pub(crate) fn doctor_external_credential_consent_statuses(
    config: &Config,
) -> Vec<codewhale_config::ExternalCredentialConsentStatus> {
    [
        codewhale_config::ProviderKind::OpenaiCodex,
        codewhale_config::ProviderKind::Xai,
        codewhale_config::ProviderKind::Deepseek,
    ]
    .into_iter()
    .filter_map(|provider| {
        let identity = config.builtin_provider_identity(provider).ok()?;
        config.external_credential_consent_status(&identity)
    })
    .collect()
}

pub(crate) fn doctor_external_credential_consent_lines(config: &Config) -> Vec<String> {
    doctor_external_credential_consent_statuses(config)
        .into_iter()
        .flat_map(|status| {
            let mut lines = vec![
                format!(
                    "{}: access={}, provider={}, source={}, owner={}, path={}, version={}, state={}, ambient_path_changed={}",
                    status.provider,
                    status.access.as_str(),
                    status.provider,
                    status.source.as_str(),
                    status.owner,
                    codewhale_config::quote_os_path(&status.path),
                    status.consent_version,
                    status.route_state,
                    status.ambient_path_changed,
                ),
                format!("  semantics: {}", status.semantics),
                format!("  revoke: {}", status.revoke_command),
            ];
            if let Some(warning) = status.ambient_path_warning() {
                lines.push(format!("  {warning}"));
            }
            lines
        })
        .collect()
}

pub(crate) fn doctor_external_credential_consent_json(config: &Config) -> serde_json::Value {
    serde_json::Value::Array(
        doctor_external_credential_consent_statuses(config)
            .into_iter()
            .map(|status| {
                serde_json::json!({
                    "provider": status.provider,
                    "access": status.access.as_str(),
                    "source": status.source.as_str(),
                    "owner": status.owner,
                    "path": codewhale_config::quote_os_path(&status.path),
                    "consent_version": status.consent_version,
                    "scope_valid": status.scope_valid,
                    "ambient_path_changed": status.ambient_path_changed,
                    "ambient_path_warning": status.ambient_path_warning(),
                    "route_state": status.route_state,
                    "semantics": status.semantics,
                    "revoke_command": status.revoke_command,
                })
            })
            .collect(),
    )
}

pub(crate) fn doctor_setup_report_json(config: &Config, workspace: &Path) -> serde_json::Value {
    use serde_json::json;

    let (state, source) = doctor_setup_state(config, workspace);
    let (default_mode, default_mode_source) = doctor_runtime_default_mode();
    let (permission_posture, permission_posture_source) = doctor_runtime_permission_posture();
    let approval_policy = config.approval_policy.as_deref().unwrap_or("on-request");
    let approval_policy_source = if config.approval_policy.is_some() {
        "config"
    } else {
        "default"
    };
    let allow_shell = config.interactive_allow_shell();
    let allow_shell_source = if config.allow_shell.is_some() {
        "config"
    } else {
        "interactive_default"
    };
    let sandbox_mode = config.sandbox_mode.as_deref().unwrap_or("mode-derived");
    let sandbox_mode_source = if config.sandbox_mode.is_some() {
        "config"
    } else {
        "default"
    };
    let network_default = config
        .network
        .as_ref()
        .map_or("prompt", |policy| policy.default.as_str());
    let network_source = if config.network.is_some() {
        "config"
    } else {
        "default"
    };
    let (telemetry_value, telemetry_source) = doctor_runtime_telemetry(config);
    let workspace_trusted = !codewhale_runtime::config::needs_trust(workspace);
    let credential = resolve_credential_diagnostic(config);
    let credential_ready = credential.availability.certifies_ready();
    let steps: Vec<_> = codewhale_config::SetupStep::ALL
        .into_iter()
        .map(|step| {
            let entry = state.steps.get(&step);
            json!({
                "step": setup_step_id(step),
                "status": setup_status_id(state.status(step)),
                "required": entry.is_some_and(|entry| entry.required),
                "version": entry.and_then(|entry| entry.version.clone()),
                "result": entry.and_then(|entry| entry.result.clone()),
            })
        })
        .collect();

    json!({
        "source": source,
        "schema_version": state.schema_version,
        "inherited": state.inherited,
        "checkpoint_version": codewhale_engine::prompts::CONSTITUTION_CHECKPOINT_VERSION,
        "first_run_ready": state.first_run_ready(),
        "update_ready": state.update_ready(codewhale_engine::prompts::CONSTITUTION_CHECKPOINT_VERSION),
        "operate_ready": state.operate_ready(),
        "credential": {
            "ready": credential_ready,
            "source": doctor_api_key_source_label(credential.source),
            "availability": credential.availability.label(),
        },
        "constitution": {
            "choice": constitution_choice_id(state.constitution_choice),
            "source": constitution_source_id(state.constitution_source),
            "validity": constitution_validity_id(state.constitution_validity),
            "checkpoint_completed_for": state.constitution_checkpoint_completed_for.clone(),
            "language": state.constitution_language.clone(),
            "preview_hash_present": state.constitution_preview_hash.is_some(),
            "preview_version": state.constitution_preview_version,
            "autonomy_preference": doctor_constitution_autonomy_preference_id(&state),
            "account_profile": "not_probed",
        },
        "runtime_posture_source": runtime_posture_source_id(state.runtime_posture_source),
        "runtime_posture": {
            "source": runtime_posture_source_id(state.runtime_posture_source),
            "default_mode": {
                "value": default_mode,
                "source": default_mode_source,
            },
            "permission_posture": {
                "value": permission_posture,
                "source": permission_posture_source,
            },
            "approval_policy": {
                "value": approval_policy,
                "source": approval_policy_source,
            },
            "allow_shell": {
                "value": allow_shell,
                "source": allow_shell_source,
            },
            "sandbox_mode": {
                "value": sandbox_mode,
                "source": sandbox_mode_source,
            },
            "network_default": {
                "value": network_default,
                "source": network_source,
            },
            "telemetry": {
                "value": telemetry_value,
                "source": telemetry_source,
            },
            "workspace_trust": {
                "trusted": workspace_trusted,
                "source": "workspace",
            },
        },
        "provider_model": doctor_provider_model_report_json(config),
        "operate_fleet": doctor_operate_fleet_report_json(config, workspace),
        "consistency": doctor_setup_consistency(&state, source),
        "next_actions": {
            "constitution": "/constitution",
            "setup_report": "/setup report",
            "provider_model": "/connect, /connect <name>, or /model",
            "runtime_posture": "/config",
            "operate_fleet": "/setup fleet (readiness), /fleet setup (explicit profile authoring)",
            "hotbar": "/setup hotbar",
            "tools_mcp": "/setup tools",
            "remote_runtime": "/setup remote",
            "persistence": "/setup persistence",
        },
        "steps": steps,
    })
}

pub(crate) fn setup_step_id(step: codewhale_config::SetupStep) -> &'static str {
    match step {
        codewhale_config::SetupStep::Language => "language",
        codewhale_config::SetupStep::ProviderModel => "provider_model",
        codewhale_config::SetupStep::TrustSandbox => "trust_sandbox",
        codewhale_config::SetupStep::ToolsMcp => "tools_mcp",
        codewhale_config::SetupStep::Hotbar => "hotbar",
        codewhale_config::SetupStep::RemoteRuntime => "remote_runtime",
        codewhale_config::SetupStep::Persistence => "persistence",
        codewhale_config::SetupStep::Constitution => "constitution",
        codewhale_config::SetupStep::OperateFleet => "operate_fleet",
        codewhale_config::SetupStep::Verification => "verification",
    }
}

pub(crate) fn setup_status_id(status: codewhale_config::StepStatus) -> &'static str {
    match status {
        codewhale_config::StepStatus::NotStarted => "not_started",
        codewhale_config::StepStatus::Recommended => "recommended",
        codewhale_config::StepStatus::Optional => "optional",
        codewhale_config::StepStatus::Deferred => "deferred",
        codewhale_config::StepStatus::InProgress => "in_progress",
        codewhale_config::StepStatus::Configured => "configured",
        codewhale_config::StepStatus::Verified => "verified",
        codewhale_config::StepStatus::NeedsAction => "needs_action",
        codewhale_config::StepStatus::Failed => "failed",
        codewhale_config::StepStatus::Skipped => "skipped",
    }
}

pub(crate) fn constitution_choice_id(choice: codewhale_config::ConstitutionChoice) -> &'static str {
    match choice {
        codewhale_config::ConstitutionChoice::Unset => "unset",
        codewhale_config::ConstitutionChoice::Bundled => "bundled",
        codewhale_config::ConstitutionChoice::GuidedCustom => "guided_custom",
        codewhale_config::ConstitutionChoice::ExpertOverride => "expert_override",
        codewhale_config::ConstitutionChoice::Deferred => "deferred",
    }
}

pub(crate) fn constitution_source_id(source: codewhale_config::ConstitutionSource) -> &'static str {
    match source {
        codewhale_config::ConstitutionSource::Bundled => "bundled",
        codewhale_config::ConstitutionSource::UserGlobal => "user_global",
        codewhale_config::ConstitutionSource::ExpertOverride => "expert_override",
    }
}

pub(crate) fn constitution_validity_id(
    validity: codewhale_config::ConstitutionValidity,
) -> &'static str {
    match validity {
        codewhale_config::ConstitutionValidity::Unknown => "unknown",
        codewhale_config::ConstitutionValidity::Valid => "valid",
        codewhale_config::ConstitutionValidity::Invalid => "invalid",
        codewhale_config::ConstitutionValidity::Empty => "empty",
        codewhale_config::ConstitutionValidity::Unreadable => "unreadable",
    }
}

pub(crate) fn runtime_posture_source_id(
    source: codewhale_config::RuntimePostureSource,
) -> &'static str {
    match source {
        codewhale_config::RuntimePostureSource::Unset => "unset",
        codewhale_config::RuntimePostureSource::Inherited => "inherited",
        codewhale_config::RuntimePostureSource::Confirmed => "confirmed",
    }
}
