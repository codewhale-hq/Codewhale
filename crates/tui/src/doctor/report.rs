use std::path::Path;

use anyhow::{Result, bail};
use codewhale_engine::session_manager::SessionManager;
use codewhale_runtime::config::Config;
use codewhale_runtime::features::Feature;

use super::endpoint::{
    DoctorApiTarget, DoctorModelResolution, doctor_api_key_source_label, doctor_api_target,
    doctor_route_report, doctor_route_source, doctor_search_provider_json,
    doctor_search_provider_line, doctor_setup_route_record_is_stale,
    doctor_strict_tool_mode_report_json, doctor_strict_tool_mode_status, doctor_tls_status,
    provider_capability_report,
};
use super::legacy_state::{
    doctor_legacy_state_json, doctor_legacy_state_report, doctor_session_recovery_report,
    doctor_state_roots, print_doctor_legacy_state_report,
};
use super::setup_state::{
    doctor_dsh_integration_json, doctor_dsh_integration_lines,
    doctor_external_credential_consent_json, doctor_external_credential_consent_lines,
    doctor_setup_report_json, doctor_setup_state, print_doctor_fleet_roster_layers,
    print_doctor_setup_report,
};
use super::{
    DoctorAccountListingError, doctor_live_probe_failure, doctor_probe_timed_out,
    test_api_connectivity,
};
use crate::{
    ApiKeySource, CredentialAvailability, McpServerDoctorStatus, count_dir_entries,
    default_plugins_dir, default_tools_dir, doctor_check_mcp_server, doctor_mcp_server_json,
    duplicate_computer_use_warning, mcp_cli, plugin_cli_record, print_doctor_stored_secrets_report,
    resolve_credential_diagnostic, rustc_version, session_manager, skills_count_for,
};

/// Live API checks are explicit. Local endpoints have a separate opt-in because
/// an HTTP request can wake a desktop-managed daemon (notably Ollama.app).
pub(crate) fn doctor_should_probe_api(
    provider: codewhale_config::ProviderKind,
    base_url: &str,
    probes: crate::doctor::DoctorProbeRequest,
) -> bool {
    let local =
        codewhale_runtime::config::provider_route_is_keyless_self_hosted(provider, base_url)
            || codewhale_runtime::config::base_url_uses_local_host(base_url);
    probes.should_probe_api(local)
}

/// Providers whose credential *presence* `codewhale doctor` reports.
///
/// The retired Antigravity identity is a non-runnable tombstone kept only so
/// legacy tables deserialize and clear; doctor never advertises it as a slot.
pub(crate) fn doctor_api_key_providers() -> impl Iterator<Item = codewhale_config::ProviderKind> {
    codewhale_config::ProviderKind::all()
        .iter()
        .copied()
        .filter(|provider| *provider != codewhale_config::ProviderKind::Antigravity)
}

/// Doctor must never turn credential inspection into a refresh/write path.
/// OAuth connectivity is exercised by an ordinary user request instead;
/// doctor limits itself to non-mutating readiness inspection.
pub(super) fn doctor_should_probe_auth(config: &Config) -> bool {
    let Ok(identity) = config.active_provider_identity() else {
        return false;
    };
    let provider = identity.provider;
    if provider == codewhale_config::ProviderKind::OpenaiCodex
        && !config.provider_uses_custom_endpoint(&identity)
    {
        return false;
    }
    let auth_mode = config.auth_mode_for_provider(&identity);
    if provider == codewhale_config::ProviderKind::Xai
        && auth_mode
            .as_deref()
            .is_some_and(codewhale_runtime::oauth::auth_mode_uses_xai_oauth)
    {
        return false;
    }
    !(provider == codewhale_config::ProviderKind::Moonshot
        && auth_mode
            .as_deref()
            .is_some_and(codewhale_config::auth_mode_uses_kimi_imported_token))
}

/// Run system diagnostics
pub(crate) async fn run_doctor(
    config: &Config,
    workspace: &Path,
    config_path_override: Option<&Path>,
    profile: Option<&str>,
    probes: crate::doctor::DoctorProbeRequest,
    plugins: &codewhale_plugins::PluginRegistry,
    detail: crate::doctor::DoctorDetail,
) {
    use codewhale_palette as palette;
    use colored::Colorize;

    let all = detail == crate::doctor::DoctorDetail::All;

    let (accent_r, accent_g, accent_b) = palette::WHALE_HUMAN_RGB;
    let (sky_r, sky_g, sky_b) = palette::WHALE_ACTION_RGB;
    let (aqua_r, aqua_g, aqua_b) = palette::WHALE_ACTION_RGB;
    let (red_r, red_g, red_b) = palette::WHALE_ERROR_RGB;

    println!(
        "{}",
        "codewhale Doctor"
            .truecolor(accent_r, accent_g, accent_b)
            .bold()
    );
    println!("{}", "==================".truecolor(sky_r, sky_g, sky_b));
    let local_route = if probes.probe_local {
        codewhale_engine::local_ollama::check_unchosen(config).await
    } else {
        None
    };
    let local_route = match local_route {
        Some(Ok((local, tag))) => {
            println!(
                "No model is connected. Ollama is running on this computer with {tag}, so this report checks it. Codewhale uses it only if you choose it."
            );
            Some(local)
        }
        Some(Err(reason)) => {
            println!("No model is connected. {reason}");
            None
        }
        None => None,
    };
    let config = local_route.as_ref().unwrap_or(config);
    // The answer comes before the detail (U7). A requested live probe runs
    // first so that answer can include it; the probe line is the only thing
    // printed while that check is in flight.
    let (verdict_state, _) = doctor_setup_state(config, workspace);
    let identity = config.active_provider_identity().ok();
    let api_target = doctor_api_target(config);
    let live_api_requested = identity.as_ref().is_some_and(|identity| {
        doctor_should_probe_api(identity.provider, &api_target.base_url, probes)
    });
    // The opt-in live check runs once, before the verdict, so the verdict,
    // the credential lines and API Connectivity all report the same result.
    let live_probe = if doctor_should_probe_auth(config) && live_api_requested {
        println!("{} Testing connection...", "·".dimmed());
        // Resolve a credential through the diagnostic-only store first, then
        // probe with an in-memory clone. Constructing the normal client from
        // the original config could otherwise trigger its legacy secret-store
        // migration while a user merely asks doctor to test connectivity.
        Some(match config.with_read_only_api_key_for_diagnostic() {
            Ok(diagnostic_config) => test_api_connectivity(&diagnostic_config).await,
            Err(error) => Err(error),
        })
    } else {
        None
    };
    // Presence and variable name only; the value is never held here.
    let env_key_source = codewhale_runtime::config::active_provider_env_api_key_source(config);
    let route_record_stale = verdict_state
        .steps
        .get(&codewhale_config::SetupStep::ProviderModel)
        .and_then(|entry| entry.result.as_deref())
        .is_some_and(|result| {
            doctor_setup_route_record_is_stale(result, &api_target.provider, &api_target.model)
        });
    let route_credential_unavailable =
        resolve_credential_diagnostic(config).availability == CredentialAvailability::Unavailable;
    let verdict = doctor_verdict(
        &verdict_state,
        identity
            .as_ref()
            .map_or("unavailable", |identity| identity.key.as_str()),
        &DoctorVerdictFacts {
            onboarded: crate::tui::onboarding::is_onboarded(),
            env_key_source: env_key_source.clone(),
            live_probe: live_probe.as_ref().map(Result::is_ok),
            live_probe_timed_out: live_probe
                .as_ref()
                .is_some_and(|result| result.as_ref().is_err_and(doctor_probe_timed_out)),
            live_probe_listing: live_probe
                .as_ref()
                .and_then(|result| result.as_ref().err())
                .and_then(|error| error.downcast_ref::<DoctorAccountListingError>())
                .copied(),
            route_record_stale,
            route_credential_unavailable,
        },
    );
    if detail == crate::doctor::DoctorDetail::Short {
        let mut checks = doctor_short_checks(
            config,
            config_path_override,
            &api_target,
            verdict.starts_with("Ready"),
            live_probe.as_ref(),
        )
        .await;
        let mcp_path = config.mcp_config_path();
        if let Ok(cfg) = codewhale_engine::mcp::load_config_with_workspace_and_plugins(
            &mcp_path, workspace, plugins,
        ) {
            checks.extend(
                mcp_cli::skipped_mcp_servers(&mcp_path, workspace, plugins, &cfg)
                    .into_iter()
                    .filter(|row| row.enabled)
                    .filter_map(|row| row.error)
                    .map(crate::doctor::DoctorShortCheck::NeedsAttention),
            );
        }
        for (index, line) in crate::doctor::short_report_lines(&verdict, &checks)
            .into_iter()
            .enumerate()
        {
            if index == 0 {
                println!("{}", line.truecolor(aqua_r, aqua_g, aqua_b).bold());
            } else {
                println!("{line}");
            }
        }
        return;
    }
    println!("{}", verdict.truecolor(aqua_r, aqua_g, aqua_b).bold());
    println!();

    // Version info
    println!("{}", "Version Information:".bold());
    println!("  codewhale: {}", env!("CODEWHALE_BUILD_VERSION"));
    // A release binary needs no Rust toolchain; this line describes the host,
    // not the build, so a missing rustc must not read as a fault.
    println!("  host rustc: {}", rustc_version());
    println!();

    println!("{}", "Updates:".bold());
    crate::doctor::print_update_report(probes, &config.update_config()).await;
    println!();

    println!("{}", "Installations:".bold());
    let installation_lines =
        tokio::task::spawn_blocking(|| crate::doctor::installation_lines(false))
            .await
            .unwrap_or_default();
    for line in installation_lines {
        println!("  {line}");
    }
    println!();

    // Configuration summary
    let doctor_paths = match crate::doctor::DoctorPathReport::resolve(config_path_override) {
        Ok(paths) => paths,
        Err(error) => {
            println!("{}", "Resolved User Paths:".bold());
            println!(
                "  {} unavailable: {error:#}",
                "✗".truecolor(red_r, red_g, red_b)
            );
            return;
        }
    };
    println!("{}", "Configuration:".bold());
    let config_path = &doctor_paths.config;

    if tokio::fs::try_exists(config_path).await.unwrap_or(false) {
        println!(
            "  {} config.toml found at {}",
            "✓".truecolor(aqua_r, aqua_g, aqua_b),
            codewhale_util::utils::display_path(config_path)
        );
        // Secret hygiene: name the keys, never the values. Plain-text config
        // is not a secret store.
        if let Ok(raw) = tokio::fs::read_to_string(config_path).await {
            let flagged = crate::doctor::config_credential_shaped_keys(&raw);
            if !flagged.is_empty() {
                println!(
                    "  {} credential-shaped value(s) in config.toml ({}): config.toml is plain text. `codewhale doctor --fix` moves provider `api_key` values into the secret store and removes them from the file; delete any other listed key by hand once it is unused",
                    "!".truecolor(sky_r, sky_g, sky_b),
                    flagged.join(", ")
                );
            }
        }
        // Legacy top-level `base_url` / `api_key` (#6394): which moves the
        // file still has pending, which pair disagrees and which side is in
        // use. Sources only, never values.
        for note in &config.legacy_root.notes {
            let pending = !matches!(
                note,
                codewhale_config::legacy_root::LegacyRootNote::Conflict { .. }
            );
            println!(
                "  {} {note}{}",
                "!".truecolor(sky_r, sky_g, sky_b),
                if pending {
                    " (read that way already; `codewhale config migrate` updates the file)"
                } else {
                    ""
                }
            );
        }
    } else {
        println!(
            "  {} config.toml not found at {} (using defaults/env)",
            "!".truecolor(sky_r, sky_g, sky_b),
            codewhale_util::utils::display_path(config_path)
        );
    }
    println!(
        "  workspace: {}",
        codewhale_util::utils::display_path(workspace)
    );
    println!("  {}", doctor_search_provider_line(config));
    let env_overrides = crate::doctor::active_env_override_names();
    if let Some(line) = crate::doctor::env_override_human_line(&env_overrides) {
        println!("  {} {line}", "!".truecolor(sky_r, sky_g, sky_b));
    }
    let permissions = crate::doctor::DoctorPermissionsReport::inspect(config_path);
    for line in crate::doctor::permissions_human_lines(&permissions) {
        println!("  {} {line}", "!".truecolor(sky_r, sky_g, sky_b));
    }

    println!();
    println!("{}", "Resolved User Paths (read-only):".bold());
    let entries = doctor_paths.entries();
    let shown = if all { entries.len() } else { 5 };
    for (label, path) in entries.iter().take(shown) {
        println!("  · {label}: {}", codewhale_util::utils::display_path(path));
    }

    let secret_backend = codewhale_secrets::diagnose_secret_backend();
    println!();
    println!("{}", "Secret Backend (structural only):".bold());
    let backend_lines = crate::doctor::secret_backend_human_lines(&secret_backend);
    let shown = if all { backend_lines.len() } else { 1 };
    for line in backend_lines.iter().take(shown) {
        println!("  · {line}");
    }
    if !all {
        println!("  · `codewhale doctor --all` shows every path and backend detail");
    }

    println!();
    println!("{}", "Sessions:".bold());
    println!(
        "  · {}",
        match crate::doctor::session_store_counts(&doctor_paths.sessions) {
            Ok(Some(counts)) => format!(
                "{} saved sessions, {} crash checkpoints",
                counts.saved, counts.checkpoints
            ),
            Ok(None) => "no sessions directory yet".to_string(),
            Err(error) => format!("could not count sessions: {error}"),
        }
    );
    println!(
        "  · {}",
        codewhale_engine::session_reconcile::last_run(&doctor_paths.sessions).map_or_else(
            || "no session repair has run yet (it runs at launch; `codewhale doctor --repair-sessions` runs it now)".to_string(),
            |summary| summary.doctor_detail()
        )
    );

    // State root (v0.8.44)
    println!();
    println!("{}", "State Root:".bold());
    let (code_home, legacy_home) = doctor_state_roots();
    let active_root = if code_home.exists() {
        &code_home
    } else if legacy_home.exists() {
        &legacy_home
    } else {
        &code_home
    };
    println!(
        "  active: {}",
        codewhale_util::utils::display_path(active_root)
    );
    if active_root != &code_home {
        println!(
            "  note: legacy {} found; start Codewhale once to trigger safe migration where available.",
            codewhale_util::utils::display_path(&legacy_home)
        );
    }
    if legacy_home.exists() && code_home.exists() {
        println!(
            "  dual roots: {} (primary) + {} (legacy)",
            codewhale_util::utils::display_path(&code_home),
            codewhale_util::utils::display_path(&legacy_home)
        );
    }
    let legacy_state_report = doctor_legacy_state_report(&code_home, &legacy_home);
    let session_recovery = doctor_session_recovery_report(
        &code_home,
        &legacy_home,
        codewhale_config::codewhale_home_is_explicit(),
    );
    print_doctor_legacy_state_report(
        &legacy_state_report,
        &session_recovery,
        (aqua_r, aqua_g, aqua_b),
        (sky_r, sky_g, sky_b),
    );
    print_doctor_stored_secrets_report(
        config_path_override.map(Path::to_path_buf),
        profile.map(str::to_owned),
    )
    .await;

    let (setup_state, setup_source) = doctor_setup_state(config, workspace);
    let route_source = doctor_route_source(config, profile, local_route.is_some());
    print_doctor_setup_report(
        config,
        workspace,
        &setup_state,
        setup_source,
        &api_target,
        &route_source,
        (aqua_r, aqua_g, aqua_b),
        (sky_r, sky_g, sky_b),
    );
    print_doctor_fleet_roster_layers(config, workspace);

    // Check API keys
    println!();
    println!("{}", "API Keys:".bold());

    // Per-provider state: env + config file only (no values printed).
    // Keep doctor/status prompt-free and credential-value-free even for
    // unsigned rebuilt binaries.
    for provider in doctor_api_key_providers() {
        let slot = provider.as_str();
        let provider_identity = config.builtin_provider_identity(provider).ok();
        let provider_config = provider_identity
            .as_ref()
            .and_then(|identity| config.provider_config_for(identity));
        let config_declared = provider_config.is_some_and(|entry| {
            entry.api_key.as_deref().is_some_and(|key| {
                codewhale_config::classify_config_api_key_value(key)
                    == codewhale_config::ConfigApiKeyValueKind::Literal
            })
        });
        let declared_env = provider_config
            .and_then(|entry| entry.api_key_env.as_deref())
            .map(str::trim)
            .filter(|name| !name.is_empty());
        let env_source_declared = declared_env.is_some();
        // Presence only: name the variable that holds a key, never its value.
        let env_set = declared_env
            .filter(|name| {
                std::env::var_os(name)
                    .is_some_and(|value| !value.to_string_lossy().trim().is_empty())
            })
            .or_else(|| codewhale_runtime::config::provider_env_api_key_var(provider));
        let icon = if config_declared || env_source_declared || env_set.is_some() {
            "·".truecolor(aqua_r, aqua_g, aqua_b)
        } else {
            "·".dimmed()
        };
        println!(
            "  {} {slot}: env_source={}, config_source={}",
            icon,
            match env_set {
                Some(var) => doctor_env_key_label(var),
                None if env_source_declared => "declared (value not inspected)".to_string(),
                None => "not inspected".to_string(),
            },
            if config_declared {
                "declared (value not inspected)"
            } else {
                "not declared"
            }
        );
    }
    println!("  · credential precedence is unchanged; doctor does not inspect credential values");
    println!();
    println!(
        "{}",
        "External credential consent (configuration only):".bold()
    );
    for line in doctor_external_credential_consent_lines(config) {
        println!("  {line}");
    }

    println!();
    println!(
        "{}",
        "DeepSeek Harness integration (read-only detection):".bold()
    );
    for line in doctor_dsh_integration_lines(config, workspace) {
        println!("  {line}");
    }

    let credential = resolve_credential_diagnostic(config);
    let source_label = match credential.source {
        ApiKeySource::ConfigDeclared => "literal config value structurally present",
        ApiKeySource::EnvDeclared => "environment source declared; value not inspected",
        ApiKeySource::ExternalAuthDeclared => {
            "external auth source declared; credential not resolved"
        }
        ApiKeySource::SecretStoreUnprobed => "secret store eligible; store not probed",
        ApiKeySource::SecretStoreUnavailable => {
            "secret-store sentinel declared, but this route cannot use that store"
        }
        ApiKeySource::OAuth => "OAuth route configured; token availability not probed",
        ApiKeySource::ExternalConsent => "external consent configured; token file not read",
        ApiKeySource::NoAuth => "no-auth route",
        ApiKeySource::LocalRuntime => "local runtime; credentials not required",
        ApiKeySource::Unknown => "unknown; credential environment and stores not inspected",
    };
    match env_key_source.as_deref() {
        Some(source) => println!(
            "  {} active provider credential source: {}",
            "·".dimmed(),
            doctor_env_key_label(source)
        ),
        None => println!(
            "  {} active provider credential source: {source_label}",
            "·".dimmed()
        ),
    }
    println!(
        "  · active provider credential availability: {}",
        credential.availability.label()
    );
    match &live_probe {
        Some(Ok(())) => println!(
            "  {} active provider credential: accepted by the live API check",
            "✓".truecolor(aqua_r, aqua_g, aqua_b)
        ),
        // #6889: no answer in time says nothing about the credential.
        Some(Err(error)) if doctor_probe_timed_out(error) => println!(
            "  {} active provider credential: not confirmed, the live API check got no answer in time (see API Connectivity)",
            "·".dimmed()
        ),
        Some(Err(_)) => println!(
            "  {} active provider credential: live API check failed (see API Connectivity)",
            "✗".truecolor(red_r, red_g, red_b)
        ),
        None => {}
    }

    // API connectivity test
    println!();
    println!("{}", "API Connectivity:".bold());
    println!(
        "  · scope: configured default route, the one a session launched now uses; /provider and /model change only the running session, whose TUI header shows its route"
    );
    println!(
        "  · provider: {} (from {})",
        api_target.provider, route_source.provider
    );
    let latest_session_route = {
        let sessions = doctor_paths.sessions.clone();
        let provider = api_target.provider.clone();
        let model = api_target.model.clone();
        tokio::task::spawn_blocking(move || {
            crate::doctor::latest_session_route_line(&sessions, &provider, &model)
        })
        .await
        .ok()
        .flatten()
    };
    if let Some(line) = latest_session_route {
        println!("  · {line}");
    }
    println!(
        "  · base_url: {}",
        codewhale_config::structural_url_authority(&api_target.base_url)
    );
    match api_target.resolution {
        DoctorModelResolution::Resolved => {
            println!(
                "  · model: {} (resolved; from {})",
                api_target.model, route_source.model
            );
        }
        DoctorModelResolution::ConfiguredOnly => {
            println!(
                "  · model: {} (from {}; route resolution unavailable)",
                api_target.model, route_source.model
            );
        }
    }
    let tls_status = doctor_tls_status(config);
    if !tls_status.certificate_verification {
        println!("  ! {}", tls_status.message);
        println!("    Prefer SSL_CERT_FILE with a trusted custom CA bundle when possible.");
    }
    let strict_tool_mode = doctor_strict_tool_mode_status(config);
    let strict_icon = match strict_tool_mode.status {
        "ready" => "✓".truecolor(aqua_r, aqua_g, aqua_b),
        "fallback_non_beta" | "custom_endpoint" => "!".truecolor(sky_r, sky_g, sky_b),
        _ => "·".dimmed(),
    };
    println!(
        "  {} strict_tool_mode: {}",
        strict_icon, strict_tool_mode.message
    );
    if let Some(recommended) = strict_tool_mode.recommended_base_url.as_deref() {
        println!(
            "    Use the {} endpoint for DeepSeek strict schemas.",
            codewhale_config::structural_url_authority(recommended)
        );
    }
    let capability = identity.as_ref().map(|identity| {
        codewhale_engine::provider_lake::provider_capability(identity.provider, &api_target.model)
    });
    if let Some(alias) = capability
        .as_ref()
        .and_then(|capability| capability.alias_deprecation.as_ref())
    {
        println!(
            "  ! model alias {} retires {}; switch to {}",
            alias.alias, alias.retirement_date, alias.replacement
        );
    }
    let endpoint_is_local = identity.as_ref().is_some_and(|identity| {
        codewhale_runtime::config::provider_route_is_keyless_self_hosted(
            identity.provider,
            &api_target.base_url,
        ) || codewhale_runtime::config::base_url_uses_local_host(&api_target.base_url)
    });
    if let Some(connectivity_result) = &live_probe {
        match connectivity_result {
            Ok(()) => {
                println!(
                    "  {} API connection successful",
                    "✓".truecolor(aqua_r, aqua_g, aqua_b)
                );
            }
            Err(e) => {
                let (headline, reasons) = doctor_live_probe_failure(config, e);
                println!("  {} {headline}", "✗".truecolor(red_r, red_g, red_b));
                for line in reasons {
                    println!("    {line}");
                }
            }
        }
    } else if !doctor_should_probe_auth(config) {
        println!(
            "  {} Live OAuth connectivity not checked by non-mutating doctor",
            "·".dimmed()
        );
        println!(
            "    Doctor never refreshes or rewrites credentials; exercise the route with a normal request."
        );
    } else {
        if endpoint_is_local {
            println!(
                "  {} Live connectivity not checked for this local endpoint",
                "·".dimmed()
            );
            println!(
                "    Run `codewhale doctor --probe-local` to opt in; the request may start a local service."
            );
        } else {
            println!(
                "  {} Live hosted connectivity not checked (offline default)",
                "·".dimmed()
            );
            println!("    Run `codewhale doctor --probe-api` to opt in.");
        }
    }

    println!();
    println!("{}", "Search Provider Reachability:".bold());
    let search_probe = crate::doctor::doctor_search_probe(config, probes).await;
    for line in crate::doctor::doctor_search_probe_lines(&search_probe) {
        println!("  {line}");
    }

    // MCP configuration
    println!();
    println!("{}", "MCP Servers (configuration only):".bold());
    println!("  · Static check only; no server process was started.");
    let features = config.features();
    if features.enabled(Feature::Mcp) {
        println!(
            "  {} MCP feature flag enabled",
            "✓".truecolor(aqua_r, aqua_g, aqua_b)
        );
    } else {
        println!(
            "  {} MCP feature flag disabled",
            "!".truecolor(sky_r, sky_g, sky_b)
        );
    }

    let mcp_config_path = config.mcp_config_path();
    let project_mcp_config_path = codewhale_engine::mcp::workspace_mcp_config_path(workspace);
    if mcp_config_path.exists() {
        println!(
            "  {} MCP config found at {}",
            "✓".truecolor(aqua_r, aqua_g, aqua_b),
            codewhale_util::utils::display_path(&mcp_config_path)
        );
    } else {
        println!(
            "  {} MCP config not found at {}",
            "·".dimmed(),
            codewhale_util::utils::display_path(&mcp_config_path)
        );
    }
    if project_mcp_config_path.exists() {
        println!(
            "  {} Project MCP config found at {}",
            "✓".truecolor(aqua_r, aqua_g, aqua_b),
            codewhale_util::utils::display_path(&project_mcp_config_path)
        );
        match codewhale_engine::mcp::project_authority::project_mcp_status(workspace) {
            codewhale_engine::mcp::project_authority::ProjectMcpStatus::Untrusted => {
                println!("    Not loaded: the workspace is not trusted.")
            }
            codewhale_engine::mcp::project_authority::ProjectMcpStatus::Unapproved { .. } => {
                println!(
                    "    Not loaded: its exact contents are not approved. Run /mcp review, then /mcp approve <digest>, in a session."
                )
            }
            codewhale_engine::mcp::project_authority::ProjectMcpStatus::Unreadable(error) => {
                println!("    Not loaded: {error}.")
            }
            _ => {}
        }
    } else {
        println!(
            "  {} Project MCP config not found at {}",
            "·".dimmed(),
            codewhale_util::utils::display_path(&project_mcp_config_path)
        );
    }

    let print_skipped_mcp = |cfg: &codewhale_mcp::config::McpConfig| {
        for row in mcp_cli::skipped_mcp_servers(&mcp_config_path, workspace, plugins, cfg) {
            if let Some(reason) = row.error {
                println!("  {} {reason}", "!".truecolor(sky_r, sky_g, sky_b));
            }
        }
    };
    match codewhale_engine::mcp::load_config_with_workspace_and_plugins(
        &mcp_config_path,
        workspace,
        plugins,
    ) {
        Ok(cfg) if cfg.servers.is_empty() => {
            println!("  {} 0 merged server(s) configured", "·".dimmed());
            print_skipped_mcp(&cfg);
            if !mcp_config_path.exists() && !project_mcp_config_path.exists() {
                println!("    Run `codewhale mcp init` or add `.codewhale/mcp.json`.");
            }
        }
        Ok(cfg) => {
            println!(
                "  {} {} merged server(s) configured",
                "·".dimmed(),
                cfg.servers.len()
            );
            print_skipped_mcp(&cfg);
            let duplicate_computer_use =
                codewhale_engine::mcp::duplicate_computer_use_servers(&cfg);
            for (name, server) in &cfg.servers {
                let status = doctor_check_mcp_server(server);
                let icon = match &status {
                    McpServerDoctorStatus::Ok(detail) => {
                        format!(
                            "  {} {name}: configuration valid; {}",
                            "✓".truecolor(aqua_r, aqua_g, aqua_b),
                            detail
                        )
                    }
                    McpServerDoctorStatus::Warning(detail) => {
                        format!(
                            "  {} {name}: configuration warning; {}",
                            "!".truecolor(sky_r, sky_g, sky_b),
                            detail
                        )
                    }
                    McpServerDoctorStatus::Error(detail) => {
                        format!(
                            "  {} {name}: configuration invalid; {}",
                            "✗".truecolor(red_r, red_g, red_b),
                            detail
                        )
                    }
                };
                println!("{icon}");
                if !server.is_enabled() {
                    println!("      disabled; live health not checked");
                } else {
                    println!(
                        "      process/protocol/backend: not checked; `codewhale mcp validate` explicitly starts and initializes configured servers"
                    );
                }
            }
            for (name, _) in &duplicate_computer_use {
                println!(
                    "  {} {}",
                    "!".truecolor(sky_r, sky_g, sky_b),
                    duplicate_computer_use_warning(name).trim_start()
                );
            }
            if probes.should_probe_mcp() {
                println!();
                println!(
                    "  {} Live MCP probe enabled: starting enabled servers; backend tool health remains untested.",
                    "!".truecolor(sky_r, sky_g, sky_b)
                );
                match codewhale_engine::mcp::McpPool::from_config_path_with_workspace_and_plugins(
                    &mcp_config_path,
                    workspace,
                    std::sync::Arc::new(plugins.clone()),
                ) {
                    Ok(pool) => {
                        let mut pool = pool.with_backend(config.mcp_backend());
                        let errors = pool.connect_all().await;
                        let failed = errors
                            .iter()
                            .map(|(name, _)| name.as_str())
                            .collect::<std::collections::BTreeSet<_>>();
                        for (name, server) in &cfg.servers {
                            if !server.is_enabled() {
                                continue;
                            }
                            if failed.contains(name.as_str()) {
                                println!(
                                    "      {} {name}: process/protocol unreachable; error details omitted",
                                    "✗".truecolor(red_r, red_g, red_b)
                                );
                            } else {
                                println!(
                                    "      {} {name}: process reachable and protocol initialized; backend tool health not checked",
                                    "✓".truecolor(aqua_r, aqua_g, aqua_b)
                                );
                            }
                        }
                    }
                    Err(_) => println!(
                        "      {} live MCP probe could not load merged configuration; details omitted",
                        "✗".truecolor(red_r, red_g, red_b)
                    ),
                }
            } else {
                println!(
                    "    Use codewhale doctor --probe-mcp to opt in to live process/protocol checks; it may start configured servers."
                );
            }
        }
        Err(_) => {
            println!(
                "  {} MCP configuration could not be loaded; details omitted",
                "✗".truecolor(red_r, red_g, red_b)
            );
        }
    }

    // Skills configuration
    println!();
    println!("{}", "Skills:".bold());
    let global_skills_dir = config.skills_dir();
    let skills_config = config.skills_config();
    let skill_registry = codewhale_skills::discover_for_workspace(
        workspace,
        Some(&global_skills_dir),
        &skills_config,
        None,
    );
    if let Some(status) = codewhale_skills::bundled_skills_status(&skills_config, &skill_registry) {
        println!("  {}", status.summary());
        if !status.unknown.is_empty() {
            println!("  ⚠ Unknown bundled names: {}", status.unknown.join(", "));
        }
        if !status.retired.is_empty() {
            println!(
                "  · No longer bundled (kept in [skills.bundled]): {}",
                status.retired.join(", ")
            );
        }
        if !status.ignored.is_empty() {
            println!(
                "  ⚠ Ignored explicit_only entries: {}",
                status.ignored.join(", ")
            );
        }
        if !status.selected_missing.is_empty() {
            println!(
                "  Selected but not installed: {}",
                status.selected_missing.join(", ")
            );
        }
    }

    let agents_skills_dir = workspace.join(".agents").join("skills");
    let local_skills_dir = workspace.join("skills");
    let agents_global_skills_dir = codewhale_skills::agents_global_skills_dir();
    // #432: cross-tool skill discovery dirs. Presence is reported here
    // even though they sit lower in the precedence chain so users can
    // see at a glance whether a `.opencode/skills/`, `.claude/skills/`,
    // `.cursor/skills/`, or global agentskills.io directory is contributing
    // to the merged catalogue.
    let opencode_skills_dir = workspace.join(".opencode").join("skills");
    let claude_skills_dir = workspace.join(".claude").join("skills");
    let selected_skills_dir =
        crate::tui::app::resolve_skills_dir(workspace, &global_skills_dir, config);

    let describe_dir = |dir: &Path| -> usize {
        std::fs::read_dir(dir)
            .map(|entries| entries.filter_map(std::result::Result::ok).count())
            .unwrap_or(0)
    };

    if local_skills_dir.exists() {
        println!(
            "  {} local skills dir found at {} ({} items)",
            "✓".truecolor(aqua_r, aqua_g, aqua_b),
            codewhale_util::utils::display_path(&local_skills_dir),
            describe_dir(&local_skills_dir)
        );
    } else {
        println!(
            "  {} local skills dir not found at {}",
            "·".dimmed(),
            codewhale_util::utils::display_path(&local_skills_dir)
        );
    }

    if agents_skills_dir.exists() {
        println!(
            "  {} .agents skills dir found at {} ({} items)",
            "✓".truecolor(aqua_r, aqua_g, aqua_b),
            codewhale_util::utils::display_path(&agents_skills_dir),
            describe_dir(&agents_skills_dir)
        );
    } else {
        println!(
            "  {} .agents skills dir not found at {}",
            "·".dimmed(),
            codewhale_util::utils::display_path(&agents_skills_dir)
        );
    }

    if let Some(agents_global_skills_dir) = agents_global_skills_dir.as_ref() {
        if agents_global_skills_dir.exists() {
            println!(
                "  {} global .agents skills dir found at {} ({} items)",
                "✓".truecolor(aqua_r, aqua_g, aqua_b),
                codewhale_util::utils::display_path(agents_global_skills_dir),
                describe_dir(agents_global_skills_dir)
            );
        } else {
            println!(
                "  {} global .agents skills dir not found at {}",
                "·".dimmed(),
                codewhale_util::utils::display_path(agents_global_skills_dir)
            );
        }
    }

    if global_skills_dir.exists() {
        println!(
            "  {} global skills dir found at {} ({} items)",
            "✓".truecolor(aqua_r, aqua_g, aqua_b),
            codewhale_util::utils::display_path(&global_skills_dir),
            describe_dir(&global_skills_dir)
        );
    } else {
        println!(
            "  {} global skills dir not found at {}",
            "·".dimmed(),
            codewhale_util::utils::display_path(&global_skills_dir)
        );
    }

    // #432: only print interop dirs when they're populated — empty
    // .opencode/.claude folders are common and would just clutter
    // the report with false-positive "absent" lines.
    if opencode_skills_dir.exists() {
        println!(
            "  {} .opencode skills dir found at {} ({} items)",
            "✓".truecolor(aqua_r, aqua_g, aqua_b),
            codewhale_util::utils::display_path(&opencode_skills_dir),
            describe_dir(&opencode_skills_dir)
        );
    }
    if claude_skills_dir.exists() {
        println!(
            "  {} .claude skills dir found at {} ({} items)",
            "✓".truecolor(aqua_r, aqua_g, aqua_b),
            codewhale_util::utils::display_path(&claude_skills_dir),
            describe_dir(&claude_skills_dir)
        );
    }

    println!(
        "  {} selected skills dir: {}",
        "·".dimmed(),
        codewhale_util::utils::display_path(&selected_skills_dir)
    );
    let unrecognized_system_skills = codewhale_runtime::config::owned_skills_dir()
        .map(|dir| {
            codewhale_skills::unrecognized_system_skills(&dir, &config.skills_config().bundled)
        })
        .unwrap_or_default();
    if !unrecognized_system_skills.is_empty() {
        println!(
            "  {} {} bundled skill(s) in the owned global root are customized or from an unknown generation and are never refreshed: {}",
            "!".truecolor(sky_r, sky_g, sky_b),
            unrecognized_system_skills.len(),
            unrecognized_system_skills.join(", ")
        );
    }
    if !workspace.join(".codewhale").join("skills").is_dir()
        && !agents_skills_dir.exists()
        && !local_skills_dir.exists()
        && !agents_global_skills_dir
            .as_ref()
            .is_some_and(|dir| dir.exists())
        && !global_skills_dir.exists()
    {
        println!("    Run `codewhale setup --skills` (or add --local for ./.codewhale/skills).");
    }

    // Tools directory
    println!();
    println!("{}", "Tools:".bold());
    let tools_dir = default_tools_dir();
    if tools_dir.exists() {
        let count = count_dir_entries(&tools_dir);
        println!(
            "  {} tools dir found at {} ({} items)",
            "✓".truecolor(aqua_r, aqua_g, aqua_b),
            codewhale_util::utils::display_path(&tools_dir),
            count
        );
    } else {
        println!(
            "  {} tools dir not found at {}",
            "·".dimmed(),
            codewhale_util::utils::display_path(&tools_dir)
        );
        println!("    Run `codewhale setup --tools` to scaffold a starter dir.");
    }

    // Plugins directory
    println!();
    println!("{}", "Plugins:".bold());
    let plugins_dir = default_plugins_dir();
    if plugins_dir.exists() {
        let count = count_dir_entries(&plugins_dir);
        println!(
            "  {} plugins dir found at {} ({} items)",
            "✓".truecolor(aqua_r, aqua_g, aqua_b),
            codewhale_util::utils::display_path(&plugins_dir),
            count
        );
    } else {
        println!(
            "  {} plugins dir not found at {}",
            "·".dimmed(),
            codewhale_util::utils::display_path(&plugins_dir)
        );
        println!("    Run `codewhale setup --plugins` to scaffold a starter dir.");
    }

    // Storage surfaces (#422 / #440 / #500)
    println!();
    println!("{}", "Storage:".bold());
    if let Some(spillover_root) = codewhale_engine::tools::truncate::spillover_root() {
        let (present, count) = if spillover_root.is_dir() {
            (true, count_dir_entries(&spillover_root))
        } else {
            (false, 0)
        };
        if present {
            println!(
                "  {} tool-output spillover at {} ({} file{})",
                "✓".truecolor(aqua_r, aqua_g, aqua_b),
                codewhale_util::utils::display_path(&spillover_root),
                count,
                if count == 1 { "" } else { "s" }
            );
        } else {
            println!(
                "  {} tool-output spillover dir not yet created at {}",
                "·".dimmed(),
                codewhale_util::utils::display_path(&spillover_root)
            );
        }
    }
    let stash = crate::composer_stash::diagnostic_stash_report();
    if let Some(stash_path) = stash.path.as_ref() {
        if let Some(error) = stash.error.as_deref() {
            println!(
                "  {} composer stash was not inspected at {}: {error}",
                "!".truecolor(sky_r, sky_g, sky_b),
                codewhale_util::utils::display_path(stash_path),
            );
        } else if stash.present {
            println!(
                "  {} composer stash at {} ({} parked draft{})",
                "✓".truecolor(aqua_r, aqua_g, aqua_b),
                codewhale_util::utils::display_path(stash_path),
                stash.count,
                if stash.count == 1 { "" } else { "s" }
            );
        } else {
            println!(
                "  {} composer stash empty (Ctrl+G or Ctrl+S in the composer to park a draft)",
                "·".dimmed()
            );
        }
    } else if let Some(error) = stash.error.as_deref() {
        println!(
            "  {} composer stash was not inspected: {error}",
            "!".truecolor(sky_r, sky_g, sky_b),
        );
    }

    // Tool dependencies — probe external binaries that individual
    // tools rely on (Python for code_execution, pdftotext for PDF
    // reading) so users see explicit ✓/✗ rather than the tool failing
    // at execution time with "program not found". New in v0.8.31.
    println!();
    println!("{}", "Tool Dependencies:".bold());

    match codewhale_dependencies::resolve_python_interpreter() {
        Some(name) => println!(
            "  {} Python: {} → code_execution tool registered",
            "✓".truecolor(aqua_r, aqua_g, aqua_b),
            name
        ),
        None => {
            println!(
                "  {} Python: not found (tried {:?})",
                "✗".truecolor(red_r, red_g, red_b),
                codewhale_dependencies::PYTHON_CANDIDATES,
            );
            println!("    code_execution tool is NOT advertised to the model on this install.");
            println!("    Install Python 3 and ensure one of those names is on PATH:");
            match std::env::consts::OS {
                "macos" => {
                    println!("      brew install python@3.12   (or download from python.org)")
                }
                "linux" => println!(
                    "      sudo apt install python3    (Debian/Ubuntu) — or your distro's equivalent"
                ),
                "windows" => {
                    println!("      winget install Python.Python.3   (or download from python.org)")
                }
                other => println!("      install Python 3 for {other} from python.org"),
            }
        }
    }

    {
        // The runtime the TypeScript extension host would use, resolved the
        // same way the host launcher does (`[extension_host] runtime`), and
        // with the host on, the OS sandbox it would get, planned (on Linux,
        // bwrap-probed) the way a launch plans it. Both run child processes,
        // so they stay off the async runtime. Known limit: the runtime probes
        // have no timeout, so a runtime binary that hangs on `--version`
        // stalls doctor here.
        let options = codewhale_engine::extension_host::ExtensionHostOptions::from_config(
            config.extension_host.as_ref(),
        );
        let native_enabled = config
            .features()
            .enabled(codewhale_runtime::features::Feature::ExtensionHost);
        let mcp_enabled = config.mcp_backend() == codewhale_config::McpBackend::Host;
        let enabled = native_enabled || mcp_enabled;
        let tier = if mcp_enabled {
            codewhale_engine::extension_host::tier::HostTier::Builtin
        } else {
            codewhale_engine::extension_host::tier::HostTier::Plugin
        };
        let resolution = tokio::task::spawn_blocking(move || {
            let resolution = codewhale_dependencies::resolve_extension_host_runtime(
                options.runtime,
                options.node_override.as_deref(),
                options.bun_override.as_deref(),
                codewhale_engine::extension_host::bundle_sha256(),
            );
            let sandbox = resolution
                .selected
                .as_ref()
                .filter(|_| enabled)
                .map(|runtime| {
                    codewhale_engine::extension_host::planned_sandbox(&options, runtime, tier)
                });
            (resolution, sandbox)
        })
        .await;
        let state = if enabled {
            ""
        } else {
            " (unused: Native plugins and Host MCP are off)"
        };
        let failed = if enabled {
            "✗".truecolor(red_r, red_g, red_b)
        } else {
            "·".dimmed()
        };
        match resolution {
            Ok((resolution, sandbox)) => {
                match &resolution.selected {
                    Some(runtime) => {
                        println!(
                            "  {} Plugin host runtime: {}{state}",
                            "✓".truecolor(aqua_r, aqua_g, aqua_b),
                            resolution.summary(),
                        );
                        println!(
                            "    Node remains the default; Bun default eligibility awaits measured runtime and platform isolation gates."
                        );
                        if native_enabled {
                            println!(
                                "    Native admission requires a verified OS sandbox; an unsandboxed pinned Builtin host does not qualify Native plugins."
                            );
                        }
                        println!(
                        "    {}",
                        codewhale_engine::extension_host::supervisor::MemoryEnforcement::planned(runtime.kind)
                            .describe(codewhale_engine::extension_host::supervisor::HOST_MEMORY_CAP)
                    );
                        match sandbox {
                            Some(Ok(sandbox)) => println!("    {sandbox}"),
                            Some(Err(error)) => {
                                println!("    host sandbox not determined: {error}")
                            }
                            None => {}
                        }
                    }
                    None => println!(
                        "  {failed} Plugin host runtime: {}{state}",
                        resolution.failure(),
                    ),
                }
            }
            Err(error) => println!(
                "  {failed} Plugin host runtime: the runtime probe did not finish ({error}){state}"
            ),
        }
    }

    match codewhale_dependencies::resolve_pandoc() {
        Some(_) => println!(
            "  {} pandoc: present → pandoc_convert tool registered",
            "✓".truecolor(aqua_r, aqua_g, aqua_b),
        ),
        None => {
            println!("  {} pandoc: not found (optional)", "·".dimmed(),);
            println!(
                "    pandoc_convert tool is NOT advertised to the model. Install pandoc 2.15+ to enable:"
            );
            match std::env::consts::OS {
                "macos" => println!("      brew install pandoc"),
                "linux" => println!(
                    "      release package from pandoc.org/installing.html (distro packages may predate 2.15)"
                ),
                "windows" => {
                    println!("      winget install JohnMacFarlane.Pandoc")
                }
                other => println!("      install pandoc for {other} from pandoc.org"),
            }
        }
    }

    match codewhale_dependencies::resolve_tesseract() {
        Some(_) => {
            if cfg!(target_os = "macos") {
                println!(
                    "  {} OCR: macOS Vision + tesseract available → image_ocr/read_file screenshot OCR enabled",
                    "✓".truecolor(aqua_r, aqua_g, aqua_b),
                );
            } else {
                println!(
                    "  {} tesseract: present → image_ocr/read_file screenshot OCR enabled",
                    "✓".truecolor(aqua_r, aqua_g, aqua_b),
                );
            }
        }
        None => {
            if cfg!(target_os = "macos") {
                println!(
                    "  {} OCR: macOS Vision available → image_ocr/read_file screenshot OCR enabled",
                    "✓".truecolor(aqua_r, aqua_g, aqua_b),
                );
                println!(
                    "    tesseract not found (optional; install only for alternate OCR packs)."
                );
            } else {
                println!("  {} tesseract: not found (optional)", "·".dimmed(),);
                println!(
                    "    image_ocr tool is NOT advertised to the model. Install tesseract to enable:"
                );
                match std::env::consts::OS {
                    "macos" => println!("      brew install tesseract"),
                    "linux" => println!(
                        "      sudo apt install tesseract-ocr    (Debian/Ubuntu) — or your distro's equivalent"
                    ),
                    "windows" => println!("      winget install UB-Mannheim.TesseractOCR"),
                    other => {
                        println!("      install tesseract for {other} from tesseract-ocr.github.io")
                    }
                }
            }
        }
    }

    // PDF text extraction is an optional integration. Codewhale itself stays
    // a single required executable; file and web tools report a typed
    // failed `binary_unavailable` result when Poppler is not installed.
    match codewhale_dependencies::resolve_pdftotext() {
        Some(_) => println!(
            "  {} pdftotext: available → PDF text extraction enabled",
            "✓".truecolor(aqua_r, aqua_g, aqua_b),
        ),
        None => {
            println!(
                "  {} pdftotext: not found (optional; PDF text reads fail as `binary_unavailable`)",
                "·".dimmed(),
            );
            match std::env::consts::OS {
                "macos" => println!("    Install via: brew install poppler"),
                "linux" => {
                    println!("    Install via: sudo apt install poppler-utils   (Debian/Ubuntu)")
                }
                "windows" => println!(
                    "    Install Poppler for Windows from https://blog.alivate.com.au/poppler-windows/"
                ),
                _ => {}
            }
        }
    }

    // Terminal-quirk overrides currently active. Mirrors the env
    // signals checked by `Settings::apply_env_overrides` so users
    // can see at a glance which a11y/compat overrides fired.
    println!();
    println!("{}", "Terminal Quirks:".bold());
    let term_program = std::env::var("TERM_PROGRAM").unwrap_or_default();
    let term_program_lc = term_program.to_ascii_lowercase();
    let mut any_quirk = false;
    if matches!(term_program.as_str(), "vscode" | "ghostty") {
        println!(
            "  {} TERM_PROGRAM={} → low_motion + fancy_animations=false (auto)",
            "•".truecolor(sky_r, sky_g, sky_b),
            term_program
        );
        any_quirk = true;
    }
    if term_program == "Termius"
        || std::env::var_os("SSH_CLIENT").is_some_and(|v| !v.is_empty())
        || std::env::var_os("SSH_TTY").is_some_and(|v| !v.is_empty())
    {
        println!(
            "  {} SSH/Termius session → low_motion + fancy_animations=false (auto, #1433)",
            "•".truecolor(sky_r, sky_g, sky_b)
        );
        any_quirk = true;
    }
    if term_program_lc.contains("ptyxis")
        || std::env::var_os("PTYXIS_VERSION").is_some_and(|v| !v.is_empty())
    {
        println!(
            "  {} Ptyxis detected → synchronized_output=off (auto, v0.8.31)",
            "•".truecolor(sky_r, sky_g, sky_b)
        );
        any_quirk = true;
    }
    if codewhale_runtime::settings::detected_legacy_windows_console_host() {
        println!(
            "  {} legacy Windows console host → low_motion + fancy_animations=false + bracketed_paste=false + synchronized_output=off (auto)",
            "•".truecolor(sky_r, sky_g, sky_b)
        );
        any_quirk = true;
    }
    if !any_quirk {
        println!(
            "  {} no env-driven terminal-quirk overrides active",
            "·".dimmed()
        );
    }

    // Platform and sandbox checks
    println!();
    println!("{}", "Platform:".bold());
    println!("  OS: {}", std::env::consts::OS);
    println!("  Arch: {}", std::env::consts::ARCH);

    let sandbox =
        codewhale_sandbox::get_platform_sandbox_with_bwrap_preference(config.prefers_bwrap());
    if let Some(kind) = sandbox {
        println!(
            "  {} sandbox available: {}",
            "✓".truecolor(aqua_r, aqua_g, aqua_b),
            kind
        );
    } else {
        println!(
            "  {} sandbox not available (commands run best-effort)",
            "!".truecolor(sky_r, sky_g, sky_b)
        );
    }

    println!();
    println!("{}", verdict.truecolor(aqua_r, aqua_g, aqua_b).bold());
}

async fn doctor_short_checks(
    config: &Config,
    config_path_override: Option<&Path>,
    api_target: &DoctorApiTarget,
    ready: bool,
    live_probe: Option<&Result<()>>,
) -> Vec<crate::doctor::DoctorShortCheck> {
    use crate::doctor::DoctorShortCheck::{NeedsAttention, Note, Works};

    let mut checks = Vec::new();
    let (install_attention, recovery) = tokio::task::spawn_blocking(|| {
        (
            crate::doctor::install_summary_lines(true),
            crate::doctor::recovery_lines(),
        )
    })
    .await
    .unwrap_or_default();
    if !recovery.is_empty() {
        checks.push(Note(
            "An earlier cleanup is kept in the recovery folder until it expires: `codewhale doctor --installs` shows it"
                .to_string(),
        ));
    }
    if install_attention.is_empty() {
        checks.push(Works(format!(
            "Codewhale {} is installed, with no leftover copies",
            env!("CODEWHALE_BUILD_VERSION")
        )));
    } else {
        checks.push(Works(format!(
            "Codewhale {} is installed",
            env!("CODEWHALE_BUILD_VERSION")
        )));
        checks.push(NeedsAttention(
            "Other Codewhale copies or old backups are on this machine: `codewhale doctor --installs` lists them"
                .to_string(),
        ));
    }
    match crate::doctor::DoctorPathReport::resolve(config_path_override) {
        Ok(paths) => {
            let shown = codewhale_util::utils::display_path(&paths.config);
            match tokio::fs::read_to_string(&paths.config).await {
                Ok(raw) => {
                    checks.push(Works(format!("Settings file: {shown}")));
                    if !crate::doctor::config_credential_shaped_keys(&raw).is_empty() {
                        checks.push(NeedsAttention(format!(
                            "{shown} holds a key in plain text: `codewhale doctor --fix` moves it to the secret store"
                        )));
                    }
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    checks.push(Note(format!(
                        "No settings file yet at {shown}; the built-in defaults are in use"
                    )));
                }
                Err(error) => checks.push(NeedsAttention(format!(
                    "Settings file {shown} could not be read: {error}"
                ))),
            }
            let permissions = crate::doctor::DoctorPermissionsReport::inspect(&paths.config);
            if let Some(line) = crate::doctor::permissions_short_attention(&permissions) {
                checks.push(NeedsAttention(line));
            }
        }
        Err(error) => checks.push(NeedsAttention(format!(
            "The Codewhale settings folder could not be found: {error:#}"
        ))),
    }
    let env_overrides = crate::doctor::active_env_override_names();
    if !env_overrides.is_empty() {
        checks.push(Note(format!(
            "Active env overrides (names only): {}",
            env_overrides.join(", ")
        )));
    }
    let route = format!("Model: {} / {}", api_target.provider, api_target.model);
    match live_probe {
        Some(Ok(())) => checks.push(Works(format!("{route} (live check passed)"))),
        Some(Err(error)) => {
            let (headline, reasons) = doctor_live_probe_failure(config, error);
            checks.push(NeedsAttention(format!(
                "{route}: {headline}. {}",
                reasons.join(" ")
            )));
        }
        None if ready => checks.push(Works(route)),
        None => checks.push(NeedsAttention(format!(
            "{route} is not confirmed to work yet"
        ))),
    }
    match codewhale_sandbox::get_platform_sandbox_with_bwrap_preference(config.prefers_bwrap()) {
        Some(kind) => checks.push(Works(format!("Command sandbox: {kind}"))),
        None => checks.push(NeedsAttention(
            "No command sandbox on this system, so commands run without one".to_string(),
        )),
    }
    checks
}

/// Human-facing facts the verdict uses beyond the setup-state record. None of
/// these change structural Setup/Fleet readiness (the JSON contract): a set
/// environment variable is reported, never certified, until a live probe.
#[derive(Debug, Clone, Default)]
pub(super) struct DoctorVerdictFacts {
    /// The TUI's own first-run receipt (`.onboarded`). TUI onboarding finishes
    /// after its key gate but never fills the `/setup` wizard's language and
    /// constitution steps, so `first_run_ready()` alone misreads it.
    pub(super) onboarded: bool,
    /// Name of the env place holding the active provider's key, from
    /// `config::active_provider_env_api_key_source`; never the value.
    pub(super) env_key_source: Option<String>,
    /// Outcome of the opt-in live API check; `None` when it did not run.
    pub(super) live_probe: Option<bool>,
    /// The live check failed by running out of time, not by being refused
    /// (#6889). A model the provider is still loading looks exactly like this.
    pub(super) live_probe_timed_out: bool,
    pub(super) live_probe_listing: Option<DoctorAccountListingError>,
    pub(super) route_record_stale: bool,
    pub(super) route_credential_unavailable: bool,
}

/// `set via <VAR> (value not shown; not checked offline)`.
pub(super) fn doctor_env_key_label(source: &str) -> String {
    format!("set via {source} (value not shown; not checked offline)")
}

/// Where a rejected key might live, named without reading it. A route that
/// binds `api_key_env` is named by that variable; otherwise the provider's
/// first ambient variable.
pub(super) fn doctor_provider_key_place(provider: codewhale_config::ProviderKind) -> String {
    provider
        .provider()
        .env_vars()
        .first()
        .copied()
        .unwrap_or("the provider environment variable")
        .to_string()
}

/// Doctor's one-line answer: ready, or the single next step (U7). Readiness
/// starts from the setup lane's record. Offline doctor never reads the secret
/// store, so a stored key is "not checked", not missing; "Not ready" is kept
/// for a missing route, a key nothing can account for, or a failed probe.
pub(super) fn doctor_verdict(
    state: &codewhale_config::SetupState,
    provider: &str,
    facts: &DoctorVerdictFacts,
) -> String {
    use codewhale_config::StepStatus;
    const PROBE_HINT: &str = "run `codewhale doctor --probe-api` to verify";
    if facts.live_probe == Some(false)
        && let Some(listing) = facts.live_probe_listing
    {
        return listing.verdict(provider);
    }
    match facts.live_probe {
        Some(false) if facts.live_probe_timed_out => {
            return format!(
                "Not confirmed: the live {provider} API check got no answer in time → the model may still be loading, so wait a minute and run `codewhale doctor --probe-api` again; see API Connectivity below."
            );
        }
        Some(false) => {
            return format!(
                "Not ready: the live {provider} API check failed → see API Connectivity below; `codewhale auth set --provider {provider}` replaces a rejected key."
            );
        }
        Some(true) => return format!("Ready: the live {provider} API check passed."),
        None => {}
    }
    let env_ready = facts.env_key_source.as_deref().map(|source| {
        format!("Ready: {provider} key is set via {source} (not checked offline; {PROBE_HINT}).")
    });
    // NeedsAction means a named route exists but its key is missing, unchecked
    // or failed. Configured routes can be used without a prior probe.
    // `first_run_ready` accepts NeedsAction (a failed key still reaches the
    // wizard's ready screen), so check the provider first.
    match state.status(codewhale_config::SetupStep::ProviderModel) {
        StepStatus::Verified
            if !facts.route_credential_unavailable
                && !facts.route_record_stale
                && (state.first_run_ready() || facts.onboarded) =>
        {
            "Ready: setup is complete.".to_string()
        }
        StepStatus::Configured | StepStatus::Verified
            if !facts.route_credential_unavailable
                && (state.first_run_ready() || facts.onboarded) =>
        {
            if facts.route_record_stale {
                format!(
                    "Ready: setup is complete (saved {provider} key not checked offline; {PROBE_HINT}; run /setup provider to refresh the recorded route)."
                )
            } else {
                format!("Ready: setup is complete (saved key not checked offline; {PROBE_HINT}).")
            }
        }
        StepStatus::Configured | StepStatus::Verified => env_ready.unwrap_or_else(|| {
            if facts.route_credential_unavailable {
                format!(
                    "Not ready: the {provider} route has no verified key → save one with /connect in Codewhale or `codewhale auth set --provider {provider}`; `codewhale doctor --probe-api` checks a key already saved."
                )
            } else {
                "Not ready: first-run setup is unfinished → run `codewhale setup`.".to_string()
            }
        }),
        StepStatus::NeedsAction => env_ready.unwrap_or_else(|| {
            // A derived NeedsAction only means offline doctor cannot see the
            // stored key; onboarding already gated on one. A NeedsAction the
            // setup lane persisted is a real missing or failed key.
            if state.inherited && facts.onboarded {
                format!(
                    "Ready: onboarding is complete (saved {provider} key not checked offline; {PROBE_HINT})."
                )
            } else {
                format!(
                    "Not ready: the {provider} route has no verified key → save one with /connect in Codewhale or `codewhale auth set --provider {provider}`; `codewhale doctor --probe-api` checks a key already saved."
                )
            }
        }),
        _ => env_ready.unwrap_or_else(|| {
            "Not ready: no model connected → run /connect in Codewhale, or `codewhale setup`."
                .to_string()
        }),
    }
}

/// Emit a bounded, secret-redacted JSON failure when configuration cannot be
/// loaded or validated. Invalid configuration must not be forced through the
/// normal doctor report because its route/capability facts would be misleading.
/// `codewhale doctor --repair-sessions [--dry-run]` (#6144).
pub(crate) fn run_doctor_repair_sessions(dry_run: bool) -> Result<()> {
    let manager = session_manager::SessionManager::default_location()?;
    let summary = codewhale_engine::session_reconcile::reconcile(
        &manager,
        &codewhale_engine::session_reconcile::ReconcileOptions {
            dry_run,
            ..Default::default()
        },
    )?;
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

const DOCTOR_CONFIG_ERROR_OMITTED: &str = "configuration validation failed; details omitted because configuration errors may contain credential material";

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
    workspace: &Path,
    config_path_override: Option<&Path>,
    plugins: &codewhale_plugins::PluginRegistry,
) -> Result<()> {
    use serde_json::json;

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
        "setup": doctor_setup_report_json(config, workspace),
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
