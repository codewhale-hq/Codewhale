//! Provider and route plumbing reached from the UI: switching providers,
//! MCP import/reload, balance and catalog fetches, and onboarding's
//! provider/trust steps.
//!
//! Moved verbatim out of `ui.rs`.

use super::*;
use codewhale_engine::file_scope::FileScope;

pub(crate) use crate::tui::provider_choice::{chosen_provider, switch_failed_receipt};

pub(crate) fn complete_trust_directory_onboarding(
    app: &mut App,
    config: &Config,
) -> Result<(), String> {
    onboarding::mark_trusted(&app.workspace).map_err(|err| err.to_string())?;
    app.set_file_scope(FileScope::Machine);
    // `rebind`, not `new`: trusting the directory can add project hooks, but
    // it does not start a new session. Hooks that already fired this session
    // reported a `DEEPSEEK_SESSION_ID`, and it has to keep meaning the same
    // session afterwards.
    app.hooks = app.hooks.rebind(
        codewhale_engine::hooks::config::load_with_project_and_plugins(
            config.hooks_config(),
            &app.workspace,
            Some(app.plugin_registry.as_ref()),
        ),
        app.workspace.clone(),
    );
    app.runtime_services.hook_executor = Some(std::sync::Arc::new(app.hooks.clone()));
    app.clear_setup_notice();
    advance_after_trust_directory_choice(app);
    Ok(())
}

/// Continue past the trust step without recording workspace trust.
///
/// Tools and hooks stay restricted for this session; the next launch will
/// re-prompt until the user trusts (or uses an explicit trust command).
pub(crate) fn continue_without_trusting_directory(app: &mut App) {
    app.set_file_scope(FileScope::Project);
    app.show_onboarding_notice(
        commands::trust_note::untrusted_notice(app),
        StatusToastLevel::Warning,
    );
    advance_after_trust_directory_choice(app);
}

pub(crate) fn advance_after_trust_directory_choice(app: &mut App) {
    app.trust_question = Default::default();
    if app.onboarding_workspace_trust_gate {
        app.finish_onboarding_without_feature_intro();
        if app.onboarding == OnboardingState::None {
            app.onboarding_workspace_trust_gate = false;
        }
    } else if !app.composer.input.trim().is_empty() && !app.onboarding_explore_offline {
        app.finish_onboarding_without_feature_intro();
    } else {
        app.onboarding = OnboardingState::Ready;
    }
}

/// Decide the onboarding route for one key press.
///
/// Three invariants this encodes, the first two reported in #4763:
/// Ctrl+C quits from *any* onboarding state — a modal on the stack must not
/// swallow it — and Escape is never intercepted on the picker's behalf, so
/// the picker can back out one stage at a time instead of the shell popping
/// the whole modal from a key/OAuth sub-stage. A view open over the trust
/// question takes every other key, so the covered question is never answered.
pub(crate) fn onboarding_key_route(
    onboarding: OnboardingState,
    top_kind: Option<ModalKind>,
    key: &KeyEvent,
) -> OnboardingKeyRoute {
    if onboarding == OnboardingState::None {
        return OnboardingKeyRoute::Legacy;
    }
    if top_kind == Some(ModalKind::AccountLogin) {
        return OnboardingKeyRoute::AccountLogin;
    }
    if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
        return OnboardingKeyRoute::Quit;
    }
    // Checked before the picker claim: the offline exit must stay reachable
    // from behind a modal the user cannot satisfy.
    if onboarding == OnboardingState::Provider && is_explore_offline_shortcut(key) {
        return OnboardingKeyRoute::ExploreOffline;
    }
    if onboarding == OnboardingState::Provider && top_kind == Some(ModalKind::ProviderPicker) {
        return OnboardingKeyRoute::ProviderPicker;
    }
    if matches!(
        onboarding,
        OnboardingState::Provider | OnboardingState::TrustDirectory
    ) && top_kind.is_some()
    {
        return OnboardingKeyRoute::Overlay;
    }
    OnboardingKeyRoute::Legacy
}

pub(crate) fn back_from_provider_onboarding(app: &mut App) {
    app.onboarding_key_rejected = None;
    if app.onboarding_missing_key_recovery {
        // The person closed setup: leave it without mutating the saved route.
        app.onboarding = OnboardingState::None;
        app.clear_setup_notice();
        return_home_after_setup(app);
        return;
    }
    // Esc walks back to the previous decision this run actually asked: the
    // language screen when it appeared, otherwise the welcome screen.
    app.onboarding = if app.onboarding_had_language_step {
        OnboardingState::Language
    } else {
        OnboardingState::Welcome
    };
    app.clear_setup_notice();
}

pub(crate) fn return_home_after_setup(app: &mut App) {
    let opened_from_home = std::mem::take(&mut app.setup_opened_from_home);
    let conversation_is_empty = app.api_messages.is_empty()
        && app
            .history
            .iter()
            .all(|cell| matches!(cell, HistoryCell::System { .. } | HistoryCell::Notice(_)));
    if app.launch.visible {
        if app.launch.dissolve_started_ms.is_some() {
            app.launch.restore_card();
        }
    } else if opened_from_home
        && app.onboarding_needs_api_key
        && conversation_is_empty
        && !app.offline_mode
        && app.external_agent.is_none()
    {
        app.launch.restore_card();
        app.launch.visible = true;
        app.launch.return_to_session = app.current_session_id.is_some() || !app.history.is_empty();
        app.clear_sticky_status();
    }
    app.needs_redraw = true;
}

pub(crate) fn hold_message_for_connection(app: &mut App, config: &Config) -> bool {
    let input = app.input.trim();
    let needs_model = !input.is_empty()
        && !looks_like_slash_command_input(input)
        && matches!(shell_command_from_bang_input(input), Ok(None))
        && !should_intercept_memory_quick_add(config, input);
    if !needs_model
        || !app.needs_first_connection()
        || !app.launch.visible
        || app.launch.return_to_session
        || app.pending_launch.is_some()
        || app.onboarding != OnboardingState::None
        || app.external_agent.is_some()
    {
        return false;
    }
    begin_first_connection_setup(app);
    app.show_onboarding_notice(
        app.tr(MessageId::ConnectionMessageHeld).into_owned(),
        StatusToastLevel::Info,
    );
    app.needs_redraw = true;
    true
}

pub(crate) fn begin_first_connection_setup(app: &mut App) {
    if app.onboarding == OnboardingState::None
        && app.onboarding_needs_api_key
        && !app.startup_route_configured
        && !app.route_was_in_use
    {
        app.onboarding = OnboardingState::Provider;
        app.onboarding_missing_key_recovery = true;
        app.onboarding_provider = app.api_provider;
    }
}

pub(crate) fn complete_provider_picker_onboarding(app: &mut App, provider: ProviderKind) {
    let saved = app.try_save_live_route_as_startup_default().map(|_| ());
    finish_provider_setup(app, provider, saved);
}

pub(crate) async fn complete_provider_choice(
    app: &mut App,
    provider: ProviderKind,
    pin_model: bool,
) {
    if pin_model {
        complete_provider_picker_onboarding(app, provider);
        return;
    }
    let identity = app.admitted_provider_identity().cloned();
    let selected = app.config_path.clone();
    #[cfg(test)]
    let ticket = crate::test_support::env_scope_ticket();
    let saved = tokio::task::spawn_blocking(move || -> anyhow::Result<()> {
        #[cfg(test)]
        let _membership = crate::test_support::join_env_scope(ticket);
        let path = codewhale_engine::model_preference::preference_path(selected.as_deref())?;
        codewhale_engine::model_preference::persist_recommended_if_unset(
            &path,
            &identity.map_err(anyhow::Error::msg)?,
        )
    })
    .await
    .map_err(anyhow::Error::from)
    .and_then(|result| result);
    finish_provider_setup(app, provider, saved);
}

fn finish_provider_setup(app: &mut App, provider: ProviderKind, saved: anyhow::Result<()>) {
    let earlier = app.route_receipt().cloned();
    if let Err(err) = saved {
        // Persistence is part of completing first-run provider setup. Keep
        // the provider step active on failure so the current session may
        // use the selected route, but onboarding cannot claim that the
        // next launch will restore it. The exact selected provider remains
        // focused for an immediate retry.
        app.onboarding_provider = provider;
        app.onboarding_needs_api_key = true;
        let failure = app
            .tr(MessageId::RouteSaveFailed)
            .replace("{error}", &err.to_string());
        app.show_route_receipt(
            match earlier {
                Some(receipt) if !receipt.text.trim().is_empty() => {
                    format!("{} · {failure}", receipt.text)
                }
                _ => failure,
            },
            StatusToastLevel::Error,
        );
        app.needs_redraw = true;
        return;
    }
    app.pending_route_save = None;
    app.onboarding_provider = provider;
    app.onboarding_needs_api_key = false;
    app.onboarding_key_rejected = None;
    app.onboarding_missing_key_recovery = false;
    app.api_key_env_only = false;
    app.route_was_in_use = true;
    app.offline_mode = false;
    onboarding::advance_onboarding_after_provider(app);
    // `advance_onboarding_after_provider` clears the previous switch status.
    // Restore what the person still needs to know last: what happened to their
    // key, or a problem. A plain route summary gives way to the saved default.
    let kept = earlier.filter(|receipt| {
        receipt.kind == StatusToastKind::ProviderKey
            || matches!(
                receipt.level,
                StatusToastLevel::Error | StatusToastLevel::Warning
            )
    });
    let (text, level) = match kept {
        Some(receipt) if !receipt.text.trim().is_empty() => (receipt.text, receipt.level),
        _ => (saved_default_receipt(app), StatusToastLevel::Success),
    };
    app.show_route_receipt(text, level);
}

fn saved_default_receipt(app: &App) -> String {
    let provider = app.admitted_provider_identity().map_or_else(
        |_| app.provider_identity_for_persistence().to_string(),
        super::provider_setup::provider_name,
    );
    let model = if app.auto_model {
        "auto"
    } else {
        app.model.as_str()
    };
    app.tr(MessageId::RouteSaveRememberedDefault)
        .replace("{route}", &format!("{provider} · {model}"))
}

pub(crate) fn complete_provider_picker_onboarding_if_switched(
    app: &mut App,
    provider: ProviderKind,
    switched: bool,
) {
    if switched && app.onboarding == OnboardingState::Provider {
        complete_provider_picker_onboarding(app, provider);
    }
}

/// How one prepaid provider publishes remaining credit. Each variant is a
/// distinct wire contract — do not send DeepSeek `/user/balance` to a
/// provider that does not speak it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BalanceApi {
    DeepSeekUserBalance,
    OpenRouterCredits,
    SiliconFlowUserInfo,
}

fn balance_api_for(provider: ProviderKind) -> Option<BalanceApi> {
    match provider {
        ProviderKind::Deepseek => Some(BalanceApi::DeepSeekUserBalance),
        ProviderKind::Openrouter => Some(BalanceApi::OpenRouterCredits),
        ProviderKind::Siliconflow | ProviderKind::SiliconflowCN => {
            Some(BalanceApi::SiliconFlowUserInfo)
        }
        _ => None,
    }
}

/// Fetch remaining credit for the active prepaid provider.
///
/// Returns the reason on any error (network, auth, parse) — callers treat that
/// as "balance unknown" and keep the previous value.
pub(crate) async fn fetch_provider_balance(
    provider: ProviderKind,
    api_key: &str,
    base_url: &str,
) -> Result<codewhale_engine::pricing::BalanceInfo, String> {
    let api_key = api_key.trim();
    if api_key.is_empty() {
        return Err("no API key".to_string());
    }
    match balance_api_for(provider).ok_or_else(|| "balance is not supported".to_string())? {
        BalanceApi::DeepSeekUserBalance => fetch_deepseek_user_balance(api_key, base_url).await,
        BalanceApi::OpenRouterCredits => fetch_openrouter_credits(api_key, base_url).await,
        BalanceApi::SiliconFlowUserInfo => {
            fetch_siliconflow_user_info(api_key, base_url, provider).await
        }
    }
}

async fn fetch_deepseek_user_balance(
    api_key: &str,
    base_url: &str,
) -> Result<codewhale_engine::pricing::BalanceInfo, String> {
    let origin = base_url.trim_end_matches('/');
    let origin = origin
        .strip_suffix("/beta")
        .or_else(|| origin.strip_suffix("/v1"))
        .unwrap_or(origin);
    let url = format!("{origin}/user/balance");
    let body: codewhale_engine::pricing::BalanceResponse = balance_get_json(api_key, &url).await?;
    body.balance_infos
        .into_iter()
        .next()
        .ok_or_else(|| "the response listed no balance".to_string())
}

#[derive(serde::Deserialize)]
struct OpenRouterCreditsResponse {
    data: OpenRouterCreditsData,
}

#[derive(serde::Deserialize)]
struct OpenRouterCreditsData {
    total_credits: f64,
    total_usage: f64,
}

fn openrouter_remaining_credits(total_credits: f64, total_usage: f64) -> f64 {
    (total_credits - total_usage).max(0.0)
}

async fn fetch_openrouter_credits(
    api_key: &str,
    base_url: &str,
) -> Result<codewhale_engine::pricing::BalanceInfo, String> {
    let url = format!("{}/credits", base_url.trim_end_matches('/'));
    let body: OpenRouterCreditsResponse = balance_get_json(api_key, &url).await?;
    let remaining = openrouter_remaining_credits(body.data.total_credits, body.data.total_usage);
    Ok(codewhale_engine::pricing::BalanceInfo {
        currency: "USD".to_string(),
        total_balance: format!("{remaining:.2}"),
        topped_up_balance: format!("{:.2}", body.data.total_credits),
        granted_balance: String::new(),
    })
}

#[derive(serde::Deserialize)]
struct SiliconFlowUserInfo {
    data: Option<SiliconFlowUserData>,
}

#[derive(serde::Deserialize)]
struct SiliconFlowUserData {
    #[serde(default, alias = "totalBalance")]
    total_balance: Option<String>,
    #[serde(default, alias = "chargeBalance")]
    charge_balance: Option<String>,
    #[serde(default)]
    balance: Option<String>,
}

async fn fetch_siliconflow_user_info(
    api_key: &str,
    base_url: &str,
    provider: ProviderKind,
) -> Result<codewhale_engine::pricing::BalanceInfo, String> {
    let url = format!("{}/user/info", base_url.trim_end_matches('/'));
    let body: SiliconFlowUserInfo = balance_get_json(api_key, &url).await?;
    let data = body
        .data
        .ok_or_else(|| "the response carried no account data".to_string())?;
    let total = data
        .total_balance
        .as_deref()
        .or(data.balance.as_deref())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "the response carried no balance".to_string())?;
    let currency = if provider == ProviderKind::SiliconflowCN {
        "CNY"
    } else {
        "USD"
    };
    Ok(codewhale_engine::pricing::BalanceInfo {
        currency: currency.to_string(),
        total_balance: total.to_string(),
        topped_up_balance: data.charge_balance.unwrap_or_default(),
        granted_balance: String::new(),
    })
}

async fn balance_get_json<T: serde::de::DeserializeOwned>(
    api_key: &str,
    url: &str,
) -> Result<T, String> {
    let client = &*BALANCE_CLIENT;
    let response = client
        .get(url)
        .header("Authorization", format!("Bearer {api_key}"))
        .send()
        .await
        .map_err(|error| {
            let error = error.without_url();
            tracing::warn!(%error, "provider balance request failed");
            if error.is_timeout() {
                format!("request timed out: {error}")
            } else if error.is_connect() {
                format!("could not connect to the balance service: {error}")
            } else {
                format!("request failed: {error}")
            }
        })?;
    let status = response.status();
    if !status.is_success() {
        tracing::debug!(
            "balance API returned {}: {}",
            status.as_u16(),
            response.text().await.unwrap_or_default()
        );
        return Err(format!("HTTP {status}"));
    }
    response.json().await.map_err(|error| {
        tracing::warn!(%error, "provider balance response was not readable");
        format!("the response was not readable: {error}")
    })
}

pub(crate) fn should_fetch_provider_balance(app: &App) -> bool {
    app.status_items.contains(&StatusItem::Balance)
        && codewhale_runtime::config::provider_has_balance_api(app.api_provider)
}

/// The balance cell for this route. A reading belongs to the route that
/// fetched it: when the provider, endpoint or key changes, a fresh cell
/// replaces the old one, so a response still in flight for the previous route
/// lands in a cell nothing reads (U03-08), and the new route is not held behind
/// the previous route's fetch cooldown.
pub(crate) fn balance_cell_for_route(
    app: &mut App,
    provider: ProviderKind,
    api_key: &str,
    base_url: &str,
) -> std::sync::Arc<std::sync::Mutex<Option<codewhale_engine::pricing::BalanceInfo>>> {
    use std::hash::{Hash, Hasher};
    let mut key_fingerprint = std::collections::hash_map::DefaultHasher::new();
    api_key.hash(&mut key_fingerprint);
    let route = format!(
        "{}\u{1f}{base_url}\u{1f}{:016x}",
        provider.as_str(),
        key_fingerprint.finish()
    );
    if app.balance_route.as_deref() != Some(route.as_str()) {
        app.balance_cell = std::sync::Arc::new(std::sync::Mutex::new(None));
        app.balance_route = Some(route);
        app.last_balance_fetch = None;
    }
    app.balance_cell.clone()
}

/// Kick a background remaining-credit fetch for the live route.
///
/// `force` skips the status-item gate (used by `/balance`). Providers without
/// a known endpoint clear the parked chip so a previous route cannot linger.
pub(crate) fn schedule_balance_fetch(app: &mut App, api_key: &str, base_url: &str, force: bool) {
    if !codewhale_runtime::config::provider_has_balance_api(app.api_provider) {
        // A fresh cell, not a cleared one: a fetch still in flight for the
        // previous route holds the old cell and cannot repaint the chip.
        app.balance_cell = std::sync::Arc::new(std::sync::Mutex::new(None));
        app.balance_route = None;
        return;
    }
    let provider = app.api_provider;
    let cell = balance_cell_for_route(app, provider, api_key, base_url);
    if !force && !should_fetch_provider_balance(app) {
        return;
    }
    if api_key.trim().is_empty() {
        return;
    }
    let cooldown_ok = force
        || app
            .last_balance_fetch
            .is_none_or(|t| t.elapsed() >= BALANCE_FETCH_COOLDOWN);
    if !cooldown_ok {
        return;
    }
    app.last_balance_fetch = Some(Instant::now());
    let api_key = api_key.to_string();
    let base_url = base_url.to_string();
    tokio::spawn(async move {
        if let Ok(info) = fetch_provider_balance(provider, &api_key, &base_url).await
            && let Ok(mut guard) = cell.lock()
        {
            *guard = Some(info);
        }
    });
}

#[cfg(test)]
pub(crate) fn openrouter_credits_from_json(
    json: &str,
) -> Option<codewhale_engine::pricing::BalanceInfo> {
    let body: OpenRouterCreditsResponse = serde_json::from_str(json).ok()?;
    let remaining = openrouter_remaining_credits(body.data.total_credits, body.data.total_usage);
    Some(codewhale_engine::pricing::BalanceInfo {
        currency: "USD".to_string(),
        total_balance: format!("{remaining:.2}"),
        topped_up_balance: format!("{:.2}", body.data.total_credits),
        granted_balance: String::new(),
    })
}

pub(crate) async fn fetch_available_models(config: &Config) -> Result<Vec<String>> {
    let client = crate::active_route_client(config).await?;
    let models = tokio::time::timeout(Duration::from_secs(20), client.list_models()).await??;
    let mut ids = models.into_iter().map(|model| model.id).collect::<Vec<_>>();
    ids.sort();
    ids.dedup();
    Ok(ids)
}

pub(crate) fn resolve_cache_replay_route(
    app: &App,
    config: &Config,
) -> Result<codewhale_engine::route_runtime::ResolvedRuntimeRoute> {
    let target = app.cache_replay_target().ok_or_else(|| {
        anyhow::anyhow!("Auto has no concrete route yet; send a turn before warming its cache")
    })?;
    let identity = config
        .resolve_persisted_provider_identity(
            Some(target.provider.as_str()),
            target.provider_id.as_deref(),
        )
        .map_err(anyhow::Error::msg)?;
    if identity.provider != target.provider || identity.key.as_str() != target.provider_identity {
        anyhow::bail!(
            "saved cache route identity `{}` now resolves as {}/{} instead of {}/{}; send a new turn before warming",
            target.provider_identity,
            identity.provider.as_str(),
            identity.key,
            target.provider.as_str(),
            target.provider_identity
        );
    }
    let route = resolve_runtime_route_for_identity(config, &identity, Some(&target.model))
        .map_err(anyhow::Error::msg)?;
    if let Some(previous_base_url) = target.base_url.as_deref() {
        let previous_endpoint =
            codewhale_engine::route_receipt::endpoint_identity(previous_base_url);
        let current_endpoint = codewhale_engine::route_receipt::endpoint_identity(
            &route.candidate.endpoint().base_url,
        );
        if previous_endpoint != current_endpoint {
            anyhow::bail!(
                "the cache route endpoint changed since the last turn; send a new turn before warming"
            );
        }
    }
    Ok(route)
}

pub(crate) fn error_health_route(app: &App) -> Option<(ProviderIdentity, String)> {
    let route = app.active_turn.as_ref()?.route.as_ref()?;
    let receipt = route.receipt.as_ref()?;
    Some((receipt.admitted_identity().clone(), route.model.clone()))
}

pub(crate) fn rollback_provider_after_auth_failure(
    app: &mut App,
    config: &mut Config,
) -> Option<String> {
    let pending = app.pending_provider_switch.take()?;
    let PendingProviderSwitch {
        previous_provider,
        previous_model,
        previous_model_ids_passthrough,
        previous_route_limits,
        previous_route_base_url,
        previous_context_window_source,
        previous_context_window,
        previous_context_window_override,
        previous_config,
        previous_onboarding,
        previous_onboarding_needs_api_key,
        previous_api_key_env_only,
        previous_provider_choice,
        previous_route_was_in_use,
    } = pending;
    let requested = app.provider_identity_for_persistence().to_string();

    *config = previous_config;

    app.refresh_notification_settings(config);
    app.provider_identity = config
        .active_provider_identity()
        .ok()
        .filter(|identity| identity.provider == previous_provider);
    app.api_provider = previous_provider;
    app.billing_presentation = app.provider_identity.as_ref().map_or(
        codewhale_engine::route_billing::BillingPresentation::Unknown,
        |identity| codewhale_engine::route_billing::for_route(config, identity),
    );

    app.set_model_selection(previous_model.clone());
    app.provider_models.insert(
        app.provider_identity_for_persistence().to_string(),
        previous_model,
    );
    // The rolled-back switch leaves the session where it started: any pending
    // route-save decision belongs to the failed provider and must not linger.
    app.pending_route_save = None;
    app.model_ids_passthrough = previous_model_ids_passthrough;
    app.active_context_window_override = previous_context_window_override;
    app.active_route_limits = previous_route_limits;
    app.active_route_base_url = previous_route_base_url;
    app.active_context_window_source = previous_context_window_source;
    app.active_context_window = previous_context_window;
    app.update_model_compaction_budget();
    app.clear_model_scoped_telemetry();
    maybe_warn_context_pressure(app);
    app.offline_mode = false;
    app.onboarding = previous_onboarding;
    app.onboarding_needs_api_key = previous_onboarding_needs_api_key;
    app.api_key_env_only = previous_api_key_env_only;
    app.provider_choice = previous_provider_choice;
    app.route_was_in_use = previous_route_was_in_use;

    // The failed switch never wrote config or settings, so the rollback has
    // nothing to undo on disk — and it must not leave a pending save decision
    // behind (cleared above). Only the on-screen setup-state receipt is
    // corrected so the record matches reality.
    let mut persistence_errors = Vec::new();
    if let Err(err) = crate::tui::setup::record_provider_model_setup_state_for_app(app, config) {
        persistence_errors.push(format!("setup state was not saved: {err}"));
    }
    let persistence_error = if persistence_errors.is_empty() {
        None
    } else {
        Some(format!(
            "provider rollback not fully persisted: {}",
            persistence_errors.join("; ")
        ))
    };

    let receipt = switch_failed_receipt(app, config, &requested);
    Some(match persistence_error {
        Some(warning) => format!("{receipt} · {warning}"),
        None => receipt,
    })
}

pub(crate) fn validated_app_runtime_route(
    app: &App,
    config: &Config,
) -> Result<codewhale_engine::route_runtime::ValidatedRuntimeRoute, String> {
    let (identity, scoped) = app_scoped_runtime_config(app, config)?;
    resolve_runtime_route_for_identity(&scoped, &identity, Some(&app.model))?.validate()
}

pub(crate) fn compaction_for_validated_route(
    app: &App,
    route: &codewhale_engine::route_runtime::ValidatedRuntimeRoute,
) -> codewhale_engine::compaction::CompactionConfig {
    let mut config = app.compaction_config_for_route(
        route.identity.provider,
        &route.model,
        codewhale_engine::route_budget::known_route_limits(route.candidate.limits()),
        Some(route.context_window),
    );
    config.image_input = route.candidate.capabilities().image_input;
    config
}

pub(crate) fn validated_profile_default_route(
    config: &Config,
) -> Result<codewhale_engine::route_runtime::ValidatedRuntimeRoute> {
    let identity = config
        .active_provider_identity()
        .map_err(anyhow::Error::msg)?;
    let model =
        codewhale_engine::model_preference::try_launch_model(config).map_err(anyhow::Error::msg)?;
    resolve_runtime_route_for_identity(config, &identity, Some(&model))
        .and_then(codewhale_engine::route_runtime::ResolvedRuntimeRoute::validate)
        .map_err(anyhow::Error::msg)
}

pub(crate) fn reasoning_effort_receipt_for_route(
    tier: ReasoningEffort,
    provider: ProviderKind,
    endpoint_identity: &str,
    model: &str,
) -> EffectiveReasoningEffort {
    codewhale_engine::work_graph::constrained_effective_reasoning_for_route(
        tier.into(),
        provider,
        endpoint_identity,
        model,
    )
    .map(Into::into)
    .unwrap_or(EffectiveReasoningEffort::Tier(tier))
}

pub(super) struct InteractivePosture {
    pub(super) mode: AppMode,
    pub(super) approval: ApprovalMode,
    pub(super) shell: bool,
    pub(super) sandbox: Option<String>,
    lowered: bool,
}

impl InteractivePosture {
    pub(super) fn trust_mode(&self, requested: bool) -> bool {
        requested && !self.lowered
    }
}

pub(super) async fn interactive_posture(
    config: Box<Config>,
    mode: AppMode,
    approval: ApprovalMode,
    shell: bool,
) -> anyhow::Result<InteractivePosture> {
    #[cfg(test)]
    let ticket = crate::test_support::env_scope_ticket();
    tokio::task::spawn_blocking(move || {
        #[cfg(test)]
        let _membership = crate::test_support::join_env_scope(ticket);
        let limits = config.policy_limits()?;
        let wanted = (mode == AppMode::Agent).then_some(approval);
        let held = limits.hold(&config, wanted, false);
        let lowered = limits.hold(&config, Some(approval), false).approval != Some(approval);
        Ok(InteractivePosture {
            lowered,
            mode: if held.approval.is_some() {
                mode
            } else {
                AppMode::Plan
            },
            approval: held.approval.unwrap_or(
                if mode == AppMode::Plan && !limits.manages_execution() {
                    approval
                } else {
                    ApprovalMode::Suggest
                },
            ),
            shell: shell && !limits.shell_is_off(),
            sandbox: held.sandbox_mode.or(config.sandbox_mode),
        })
    })
    .await?
}

pub(super) async fn current_interactive_posture(app: &mut App) -> InteractivePosture {
    let mut config = app.policy_source.policy_only();
    config.sandbox_mode.clone_from(&app.configured_sandbox_mode);
    interactive_posture(config, app.mode, app.approval_mode, app.allow_shell)
        .await
        .unwrap_or_else(|error| {
            app.show_command_result(error.to_string(), StatusToastLevel::Error);
            InteractivePosture {
                mode: AppMode::Plan,
                approval: ApprovalMode::Never,
                shell: false,
                sandbox: Some("read-only".to_string()),
                lowered: true,
            }
        })
}

pub(super) async fn shell_posture(app: &mut App) -> Option<InteractivePosture> {
    let held = current_interactive_posture(app).await;
    if held.sandbox != app.configured_sandbox_mode {
        let message = app
            .tr(MessageId::ManagedSandboxHeld)
            .replace("{mode}", held.sandbox.as_deref().unwrap_or("read-only"));
        app.show_command_result(message, StatusToastLevel::Warning);
        return None;
    }
    Some(held)
}

async fn mode_update(app: &mut App) -> Op {
    let held = current_interactive_posture(app).await;
    if held.mode != AppMode::Agent || held.approval != ApprovalMode::Auto {
        app.revoke_approvable_auto_review_receipts();
    }
    Op::ChangeMode {
        mode: held.mode,
        allow_shell: held.shell,
        trust_mode: held.trust_mode(app.trust_mode),
        auto_approve: held.approval == ApprovalMode::Bypass,
        approval_mode: held.approval,
        configured_sandbox_mode: held.sandbox,
    }
}

pub(super) async fn sync_worker_posture(app: &mut App, engine_handle: &EngineHandle) {
    if !app.is_loading {
        sync_mode_update(app, engine_handle).await;
        return;
    }
    let op = engine_handle.publish_without_raising(mode_update(app).await);
    if let Ok(permit) = engine_handle.tx_op.clone().try_reserve_owned() {
        engine_handle.send_reserved_op(permit, op);
    }
}

pub(crate) async fn sync_mode_update(app: &mut App, engine_handle: &EngineHandle) {
    let op = mode_update(app).await;
    // #6150: non-blocking send on the input path. ChangeMode is safe to drop
    // on a full channel — `try_send` still publishes the live authority
    // snapshot, which the drain applies before the next queued op.
    let _ = engine_handle.try_send(op);
    if app.is_loading {
        app.push_status_toast(
            format!(
                "{} · {} — applies at the agent's next step in this turn",
                crate::tui::app::AppModeUi::display_name_localized(app.mode, app.ui_locale),
                app.effective_permission_label(),
            ),
            StatusToastLevel::Info,
            Some(6_000),
        );
    }
}

/// Apply a `/provider` switch by resolving a complete route candidate before
/// mutating state, then respawning the engine so the API client picks up the
/// new base URL/key. When `model_override` is set, it replaces the active
/// model post-switch after provider-scoped normalization.
pub(crate) async fn switch_provider(
    app: &mut App,
    engine_handle: &mut EngineHandle,
    config: &mut Config,
    identity: codewhale_runtime::config::ProviderIdentity,
    model_override: Option<String>,
) -> bool {
    if crate::tui::external_agent::refuse_while_agent_busy(app) {
        return false;
    }
    let switched =
        switch_provider_inner(app, engine_handle, config, identity, model_override, false).await;
    if switched {
        app.record_provider_choice();
    }
    switched
}

fn saved_ollama_needs_model(app: &App) -> bool {
    app.api_provider == ProviderKind::Ollama
        && app.provider_identity_for_persistence() == "ollama"
        && codewhale_runtime::config::is_unresolved_local_ollama_model(&app.model)
}

pub(super) fn spawn_saved_ollama_lookup(
    app: &App,
    config: &Config,
) -> Option<tokio::task::JoinHandle<()>> {
    if !saved_ollama_needs_model(app) {
        return None;
    }
    let identity = config.active_provider_identity().ok()?;
    let config = config.clone();
    Some(tokio::spawn(async move {
        codewhale_engine::provider_lake::refresh_local_ollama_catalog(&config, &identity).await;
    }))
}

pub(super) async fn finish_saved_ollama_lookup(
    app: &mut App,
    engine_handle: &mut EngineHandle,
    config: &mut Config,
) {
    if saved_ollama_needs_model(app)
        && let Ok(identity) = config.active_provider_identity()
    {
        switch_provider_inner(app, engine_handle, config, identity, None, true).await;
    }
}

fn ollama_lookup_failure(app: &App, reason: &str) -> Option<String> {
    let id = match reason {
        codewhale_engine::local_ollama::NOT_ANSWERING => MessageId::OllamaNotAnswering,
        codewhale_engine::local_ollama::NO_CHAT_MODEL => MessageId::OllamaNoChatModel,
        _ => return None,
    };
    Some(app.tr(id).replace("{command}", "ollama pull <model>"))
}

const OLLAMA_LOOKUP_TIMEOUT: Duration = Duration::from_secs(3);

async fn switch_provider_inner(
    app: &mut App,
    engine_handle: &mut EngineHandle,
    config: &mut Config,
    identity: codewhale_runtime::config::ProviderIdentity,
    model_override: Option<String>,
    saved_lookup: bool,
) -> bool {
    app.clear_setup_notice();
    if app.is_loading {
        app.show_route_receipt(
            app.setting_locked_message(MessageId::SettingSubjectProvider),
            StatusToastLevel::Warning,
        );
        return false;
    }
    if let Err(reason) = config.verify_provider_identity(&identity) {
        app.show_route_receipt(reason, StatusToastLevel::Error);
        return false;
    }
    let target = identity.provider;
    let previous_provider = app.api_provider;
    let previous_was_chosen = app.current_provider_is_chosen();
    let quiet = saved_lookup || (app.launch.visible && app.nothing_chosen());
    let previous_identity = app.provider_identity_for_persistence().to_string();
    let requested_identity = identity.key.to_string();
    let previous_model = app.model.clone();
    let previous_model_ids_passthrough = app.model_ids_passthrough;
    let previous_config = config.clone();
    app.pending_provider_switch = Some(PendingProviderSwitch {
        previous_provider,
        previous_model: previous_model.clone(),
        previous_model_ids_passthrough,
        previous_route_limits: app.active_route_limits,
        previous_route_base_url: app.active_route_base_url.clone(),
        previous_context_window_source: app.active_context_window_source,
        previous_context_window: app.active_context_window,
        previous_context_window_override: app.active_context_window_override,
        previous_config: previous_config.clone(),
        previous_onboarding: app.onboarding,
        previous_onboarding_needs_api_key: app.onboarding_needs_api_key,
        previous_api_key_env_only: app.api_key_env_only,
        previous_provider_choice: app.provider_choice.clone(),
        previous_route_was_in_use: app.route_was_in_use,
    });

    // A session-local switch keeps the same ownership rule the persisted
    // writers apply (`reconcile_root_model_aliases`): the root alias the
    // outgoing route was using moves onto that route's own leaf, so coming
    // back lands on it instead of the catalog default. Every failure path
    // below restores `previous_config`.
    if let Some((outgoing, value)) = config.root_model_alias_owned_by_outgoing(&identity) {
        if let Err(reason) = config.set_provider_model_override(&outgoing, Some(value)) {
            app.pending_provider_switch = None;
            app.show_route_receipt(reason.to_string(), StatusToastLevel::Error);
            return false;
        }
        config.default_text_model = None;
    }

    let mut lookup_timed_out = false;
    if !saved_lookup {
        let lookup =
            codewhale_engine::provider_lake::refresh_local_ollama_catalog(config, &identity);
        lookup_timed_out = tokio::time::timeout(OLLAMA_LOOKUP_TIMEOUT, lookup)
            .await
            .is_err();
    }
    let resolution =
        resolve_runtime_route_for_identity(config, &identity, model_override.as_deref());
    let resolved_route = match resolution {
        Ok(route) => route,
        Err(reason) => {
            app.pending_provider_switch = None;
            // #3830: if the switch failed only because the target provider has
            // no key or local runtime, hand off to /provider already focused
            // on that provider's key prompt instead of dead-ending with an
            // error the user has to translate into an action.
            if !codewhale_engine::provider_readiness::has_api_key_for(config, &identity)
                && app.view_stack.top_kind() != Some(ModalKind::ProviderPicker)
            {
                let runtime_status = query_provider_runtime_status(engine_handle).await;
                if let Some(picker) =
                    crate::tui::provider_picker::ProviderPickerView::new_for_missing_auth(
                        &*app,
                        &identity,
                        config,
                        runtime_status,
                    )
                    .map(|picker| {
                        picker
                            .with_locale(app.ui_locale)
                            .with_provider_health(&app.provider_health)
                    })
                {
                    *config = previous_config;
                    app.refresh_notification_settings(config);
                    app.view_stack.push(picker);
                    app.show_route_receipt(
                        format!(
                            "{} needs a key or local runtime — enter one to switch.",
                            identity
                                .compatibility()
                                .map(|row| row.label)
                                .unwrap_or(identity.key.as_str())
                        ),
                        StatusToastLevel::Warning,
                    );
                    app.needs_redraw = true;
                    return false;
                }
            }
            *config = previous_config;
            app.refresh_notification_settings(config);
            let ollama_failure = ollama_lookup_failure(
                app,
                if lookup_timed_out && reason == codewhale_engine::local_ollama::NO_CHAT_MODEL {
                    codewhale_engine::local_ollama::NOT_ANSWERING
                } else {
                    &reason
                },
            );
            let receipt = ollama_failure.clone().unwrap_or_else(|| {
                if quiet {
                    format!(
                        "{} · {reason}",
                        switch_failed_receipt(app, config, &requested_identity)
                    )
                } else {
                    format!(
                        "Route rejected before provider switch: {}.",
                        target.as_str()
                    )
                }
            });
            if !quiet {
                app.add_message(HistoryCell::Notice(
                    crate::tui::notices::provider_switch_failed(
                        app.ui_locale,
                        &requested_identity,
                        chosen_provider(app, config).as_deref(),
                        ollama_failure.unwrap_or_else(|| reason.to_string()),
                    ),
                ));
            }
            app.show_route_receipt(receipt, StatusToastLevel::Error);
            return false;
        }
    };
    let validated_route = match resolved_route.validate_async().await {
        Ok(route) => route,
        Err(err) => {
            app.pending_provider_switch = None;
            *config = previous_config;
            app.refresh_notification_settings(config);
            if quiet {
                let receipt = format!(
                    "{} · {err}",
                    switch_failed_receipt(app, config, &requested_identity)
                );
                app.show_route_receipt(receipt, StatusToastLevel::Error);
            } else {
                app.add_message(HistoryCell::Notice(
                    crate::tui::notices::provider_switch_failed(
                        app.ui_locale,
                        &requested_identity,
                        chosen_provider(app, config).as_deref(),
                        err.to_string(),
                    ),
                ));
            }
            return false;
        }
    };
    if !saved_lookup {
        crate::tui::external_agent::leave_external_agent(app, &validated_route.model);
    }
    let engine_route = validated_route.clone().into_resolved();
    let target_identity_record = validated_route.identity.clone();
    let target_identity = target_identity_record.key.to_string();
    let new_base_url = validated_route.candidate.endpoint().base_url.clone();
    let route_limits = validated_route.candidate.limits();
    let context_window = validated_route.context_window;
    let new_model = validated_route.model.clone();
    *config = *validated_route.config;
    app.set_provider_identity_record(target_identity_record.clone());
    app.set_model_selection(new_model.clone());
    app.set_active_context_window_override(config, &target_identity_record);
    app.set_active_route_resolution(new_base_url.clone(), route_limits, context_window);
    app.refresh_notification_settings(config);
    let new_endpoint = display_base_url_host(&new_base_url);
    let cache_scope_changed = previous_provider != target
        || previous_identity != target_identity
        || previous_model != new_model;
    // Launch computed "needs a key" for the launch provider. A switch to a
    // route that has its credential answers that, even when the user left the
    // picker with Esc first; otherwise the stale flag keeps the info line on
    // "model not connected". An auth-failure rollback restores it.
    app.onboarding_needs_api_key = !codewhale_engine::provider_readiness::has_api_key(config);
    if !app.onboarding_needs_api_key {
        app.onboarding_missing_key_recovery = false;
        app.setup_opened_from_home = false;
        app.route_was_in_use = true;
    }
    app.billing_presentation =
        codewhale_engine::route_billing::for_route(config, &target_identity_record);
    app.max_subagents = config
        .max_subagents_for_provider(&target_identity_record)
        .clamp(1, codewhale_runtime::config::MAX_SUBAGENTS);
    app.provider_chain = (target_identity_record.key.as_str() == target.as_str()
        && target != ProviderKind::Antigravity)
        .then(|| codewhale_config::ProviderChain::new(target, &config.fallback_providers))
        .filter(|chain| chain.providers().len() > 1);
    app.last_fallback_reason = None;
    app.model_ids_passthrough = config.model_ids_pass_through();
    app.apply_provider_switch_reasoning_effort(target, &new_base_url, model_override.as_deref());
    if model_override.is_some() {
        app.provider_models
            .insert(target_identity.clone(), new_model.clone());
    }
    app.note_route_used(&target_identity, &new_model);
    app.update_model_compaction_budget();
    if cache_scope_changed {
        app.clear_model_scoped_telemetry();
    } else {
        app.session.last_prompt_tokens = None;
        app.session.last_completion_tokens = None;
    }
    maybe_warn_context_pressure(app);

    let _ = engine_handle
        .send(Op::SetRoute {
            route: Box::new(engine_route),
            mode: app.mode,
        })
        .await;
    // A successful in-session switch must refresh the same key-scoped live
    // catalog as startup. TelecomJS is currently the only provider using this
    // seam; failures preserve the existing/static rows.
    codewhale_engine::client::CodewhaleClient::spawn_active_provider_catalog_refresh(config);

    let _ = engine_handle
        .send(Op::SetCompaction {
            config: app.compaction_config(),
        })
        .await;

    // Route changes are temporary by default: nothing is written here. The
    // route-save prompt offers the explicit persistence choices, so a
    // workspace's config file can never be silently rewritten by a switch
    // made in another folder.
    if !saved_lookup {
        app.note_session_route_change(&target_identity, &new_model);
        if let Some(pending) = app.pending_route_save.as_mut() {
            pending.automatic = model_override.is_none();
        }
    }
    let persist_warning: Option<String> = None;

    // Re-selecting the same provider (the usual first-run key entry) is a
    // connection, not a switch: "deepseek → deepseek" read as a glitch (#6566).
    let mut switch_summary = if previous_identity == target_identity || !previous_was_chosen {
        format!(
            "Connected: {}",
            super::provider_setup::provider_name(&target_identity_record)
        )
    } else {
        format!("Provider switched: {previous_identity} → {target_identity}")
    };
    switch_summary.push(char::from(10));
    if previous_model == new_model || !previous_was_chosen {
        switch_summary.push_str(&format!("Model: {new_model}"));
    } else {
        switch_summary.push_str(&format!("Model: {previous_model} → {new_model}"));
    }
    switch_summary.push(char::from(10));
    switch_summary.push_str(&format!("Endpoint: {new_endpoint}"));
    if let Some(ref warning) = persist_warning {
        switch_summary.push(char::from(10));
        switch_summary.push_str(warning);
    }
    let returns_to_home = !previous_was_chosen && app.launch.visible && app.history.is_empty();
    if !saved_lookup && !returns_to_home {
        app.add_message(HistoryCell::System {
            content: switch_summary,
        });
    }

    let mut summary = format!("Provider: {target_identity} via {new_endpoint}");
    let persisted = persist_warning.is_none();
    if persist_warning.is_some() {
        summary.push_str(" (not fully persisted)");
    }
    app.show_route_receipt(
        summary,
        if persisted {
            StatusToastLevel::Info
        } else {
            StatusToastLevel::Warning
        },
    );
    // #3927: activating a route is the single event that retires the
    // explore-offline label. Nothing time-based or screen-based clears it.
    onboarding::clear_offline_explore_on_route_activation(app);
    if persisted {
        record_provider_model_setup_progress(app, config);
    }
    true
}

pub(crate) fn display_base_url_host(base_url: &str) -> String {
    let without_scheme = base_url
        .split_once("://")
        .map_or(base_url, |(_, rest)| rest);
    without_scheme
        .split('/')
        .next()
        .filter(|host| !host.is_empty())
        .unwrap_or(base_url)
        .to_string()
}

pub(crate) fn sync_config_provider_from_app(config: &mut Config, app: &App) {
    let identity = app.provider_identity_for_persistence();
    let only_the_built_in_default = app.nothing_chosen()
        && config.provider.is_none()
        && config
            .active_provider_identity()
            .is_ok_and(|active| active.key.as_str() == identity);
    if !only_the_built_in_default {
        config.provider = Some(identity.to_string());
    }
}

pub(crate) fn provider_picker_model_override(
    app: &App,
    config: &Config,
    identity: &codewhale_runtime::config::ProviderIdentity,
) -> Option<String> {
    config.verify_provider_identity(identity).ok()?;
    (app.admitted_provider_identity().ok() == Some(identity)).then(|| app.model.clone())
}

pub(crate) async fn query_provider_runtime_status(
    engine_handle: &EngineHandle,
) -> Option<ProviderRuntimeStatus> {
    tokio::time::timeout(
        Duration::from_millis(100),
        engine_handle.get_provider_runtime_status(),
    )
    .await
    .ok()
    .and_then(|result| result.ok())
}

pub(crate) fn mcp_reload_summary(snapshot: &codewhale_engine::mcp::McpManagerSnapshot) -> String {
    let connected = snapshot
        .servers
        .iter()
        .filter(|server| server.connected)
        .count();
    let failed = snapshot
        .servers
        .iter()
        .filter(|server| server.enabled && server.error.is_some())
        .count();
    let disabled = snapshot
        .servers
        .iter()
        .filter(|server| !server.enabled)
        .count();
    let idle = snapshot
        .servers
        .iter()
        .filter(|server| server.enabled && !server.connected && server.error.is_none())
        .count();
    format!(
        "MCP tool pool reloaded in process: {connected} connected, {failed} failed, {idle} not connected, {disabled} disabled of {} configured. The next model turn uses this catalog.",
        snapshot.servers.len()
    )
}

pub(crate) fn mcp_server_diagnosis(app: &App, name: &str) -> String {
    let Some(server) = app
        .mcp_snapshot
        .as_ref()
        .and_then(|snapshot| snapshot.servers.iter().find(|server| server.name == name))
    else {
        return app
            .tr(MessageId::McpDiagnosisUnobserved)
            .replace("{server}", name)
            .replace("{command}", "/mcp");
    };
    let state = if !server.enabled {
        MessageId::McpStateDisabled
    } else if server.connected {
        MessageId::ExtensionsStateConnected
    } else if server.auth_required {
        MessageId::McpStateAuthorizationRequired
    } else if server.error.is_some() {
        MessageId::McpStateFailed
    } else {
        MessageId::McpStateDisconnected
    };
    let mut receipt = app
        .tr(MessageId::McpDiagnosisSummary)
        .replace("{server}", name)
        .replace("{state}", &app.tr(state))
        .replace("{transport}", &server.transport)
        .replace("{tools}", &server.tools.len().to_string())
        .replace("{resources}", &server.resources.len().to_string())
        .replace("{prompts}", &server.prompts.len().to_string());
    if let Some(error) = &server.error {
        receipt.push(' ');
        receipt.push_str(&app.tr(MessageId::McpDiagnosisLastError).replace(
            "{error}",
            &codewhale_config::persistence::redact_secrets(error),
        ));
    }
    if codewhale_engine::mcp::mcp_name_is_command_safe(name) {
        let command = if !server.enabled {
            format!("/mcp enable {name}")
        } else if server.auth_required {
            format!("/mcp login {name}")
        } else {
            format!("/mcp retry {name}")
        };
        receipt.push(' ');
        receipt.push_str(
            &app.tr(MessageId::McpDiagnosisNext)
                .replace("{command}", &command),
        );
    } else {
        receipt.push(' ');
        receipt.push_str(
            &app.tr(MessageId::McpDiagnosisNext)
                .replace("{command}", "/mcp reload"),
        );
    }
    receipt
}

pub(crate) fn mcp_ui_action_refreshes_discovery(action: &crate::tui::app::McpUiAction) -> bool {
    matches!(
        action,
        crate::tui::app::McpUiAction::Logout { .. }
            | crate::tui::app::McpUiAction::ImportList
            | crate::tui::app::McpUiAction::ImportApprove { .. }
    )
}

pub(crate) fn mcp_external_import_status_text(
    workspace: &std::path::Path,
    mcp_path: &std::path::Path,
    plugins: &codewhale_plugins::PluginRegistry,
) -> String {
    use codewhale_engine::mcp::external_import::{ImportContext, preview_imports};
    let result = ImportContext::new(workspace, mcp_path, plugins)
        .and_then(|context| preview_imports(&context));
    match result {
        Err(error) => format!("Cannot review MCP imports: {error}"),
        Ok(preview) => {
            let mut lines = vec!["Review external connectors. Imports stay OFF; enable and test separately. Credential values and command arguments are hidden.".to_string()];
            for candidate in preview.candidates {
                lines.push(format!(
                    "\n{} — {} · {} arguments · {}\nSource: {}\nContent: {}",
                    candidate.name,
                    candidate.destination,
                    candidate.argument_count,
                    if candidate.hard_blocked {
                        "BLOCKED"
                    } else if candidate.conflict {
                        "NAME IN USE"
                    } else {
                        "Ready for review"
                    },
                    candidate.source_path.display(),
                    candidate.content_hash
                ));
                if !candidate.hard_blocked && !candidate.conflict {
                    lines.push(format!(
                        "Approve: /mcp import approve {}",
                        candidate.review_token
                    ));
                }
                lines.push(format!(
                    "Decline: /mcp import decline {}",
                    candidate.review_token
                ));
            }
            for problem in preview.problems {
                lines.push(format!(
                    "{}: {}",
                    problem.source_kind.as_str(),
                    problem.message
                ));
            }
            lines.join("\n")
        }
    }
}

pub(crate) fn mcp_import_apply(
    workspace: &std::path::Path,
    mcp_path: &std::path::Path,
    plugins: &codewhale_plugins::PluginRegistry,
    token: &str,
    approve: bool,
) -> anyhow::Result<String> {
    use codewhale_engine::mcp::external_import::{
        ImportContext, ImportDecision, apply_reviewed_import, parse_review_token,
    };
    let (id, hash, revision) = parse_review_token(token)?;
    let context = ImportContext::new(workspace, mcp_path, plugins)?;
    let receipt = apply_reviewed_import(
        &context,
        id,
        hash,
        revision,
        if approve {
            ImportDecision::Approve
        } else {
            ImportDecision::Decline
        },
    )?;
    let mut message = if receipt.imported {
        format!(
            "Imported '{}' with the connector OFF. Enable it explicitly, then test its connection.",
            receipt.name
        )
    } else {
        format!(
            "Declined '{}'; connector configuration was unchanged.",
            receipt.name
        )
    };
    if let Some(warning) = receipt.warning {
        message.push(' ');
        message.push_str(&warning);
    }
    Ok(message)
}

pub(crate) fn clear_active_provider_api_key_from_memory(
    app: &App,
    config: &mut Config,
) -> Result<(), String> {
    let identity = app.admitted_provider_identity()?;
    config.verify_provider_identity(identity)?;
    config
        .set_provider_api_key_override(identity, None)
        .map_err(|error| error.to_string())?;
    // Region presentation shares the intrinsic secret owner through D6.
    if identity.key.as_str() == codewhale_config::descriptors::LEGACY_DEEPSEEK_CN.id {
        let primary = config.builtin_provider_identity(ProviderKind::Deepseek)?;
        config
            .set_provider_api_key_override(&primary, None)
            .map_err(|error| error.to_string())?;
    }
    if identity.provider == ProviderKind::Xai {
        let entry = config
            .provider_config_for_mut(identity)
            .map_err(|error| error.to_string())?;
        entry.auth_mode = None;
        entry.oauth_credential_generation = None;
        entry.external_credentials = None;
    }
    Ok(())
}

pub(crate) fn record_provider_model_setup_progress(app: &mut App, config: &Config) {
    if let Err(err) = crate::tui::setup::record_provider_model_setup_state_for_app(app, config) {
        let note = format!("Setup provider/model state was not saved: {err:#}");
        let text = match app.route_receipt() {
            Some(receipt) => format!("{} · {note}", receipt.text),
            None => note.clone(),
        };
        app.show_route_receipt(text, StatusToastLevel::Warning);
        app.add_message(HistoryCell::System { content: note });
    }
}

#[cfg(test)]
pub(crate) fn picker_provider_identity(
    config: &Config,
    provider: ProviderKind,
    provider_id: Option<&str>,
) -> Result<codewhale_runtime::config::ProviderIdentity, String> {
    let identity = match provider_id {
        Some(provider_id) => config
            .resolve_persisted_provider_identity(Some(provider.as_str()), Some(provider_id))?,
        None if provider == ProviderKind::Custom => config.active_provider_identity()?,
        None => config.resolve_persisted_provider_identity(
            Some(provider.as_str()),
            Some(provider.as_str()),
        )?,
    };
    if identity.provider != provider {
        return Err(format!(
            "provider picker identity '{}' resolved as {}, not {}",
            identity.key,
            identity.provider.as_str(),
            provider.as_str()
        ));
    }
    Ok(identity)
}

pub(crate) fn provider_verification_error_category(
    reason: &str,
) -> codewhale_error_taxonomy::ErrorCategory {
    let lower = reason.to_ascii_lowercase();
    if lower.contains("http 401") || lower.contains("status 401") {
        codewhale_error_taxonomy::ErrorCategory::Authentication
    } else if lower.contains("http 403") || lower.contains("status 403") {
        codewhale_error_taxonomy::ErrorCategory::Authorization
    } else if ["500", "502", "503", "504"]
        .iter()
        .any(|status| lower.contains(&format!("http {status}")))
    {
        codewhale_error_taxonomy::ErrorCategory::Network
    } else {
        codewhale_error_taxonomy::classify_error_message(reason)
    }
}

#[cfg(test)]
#[tokio::test]
async fn interactive_posture_holds_the_shell_and_permission_together() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let managed = dir.path().join("managed.toml");
    std::fs::write(
        &managed,
        "allow_shell = false\napproval_policy = 'ask'\nsandbox_mode = 'read-only'\n",
    )?;
    let mut config = Config::default();
    config.managed_config_path = Some(managed.display().to_string());
    config.requirements_path = Some(dir.path().join("requirements.toml").display().to_string());
    let held = interactive_posture(
        config.policy_only(),
        AppMode::Agent,
        ApprovalMode::Bypass,
        true,
    )
    .await?;
    assert!(!held.shell);
    assert_eq!(held.approval, ApprovalMode::Suggest);
    assert_eq!(held.sandbox.as_deref(), Some("read-only"));
    assert!(!held.trust_mode(true), "a lowered permission loses trust");
    let open = dir.path().join("open.toml");
    std::fs::write(&open, "")?;
    let mut config = Config::default();
    config.managed_config_path = Some(open.display().to_string());
    config.requirements_path = Some(dir.path().join("requirements.toml").display().to_string());
    let held = interactive_posture(
        config.policy_only(),
        AppMode::Agent,
        ApprovalMode::Suggest,
        true,
    )
    .await?;
    assert!(
        held.trust_mode(true),
        "Ask keeps /trust on without a policy"
    );
    assert!(!held.trust_mode(false));
    Ok(())
}
