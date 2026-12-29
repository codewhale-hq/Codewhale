//! Provider-configuration support: runtime-preset file snapshots with
//! rollback, and the provider key verification seam
//! (docs/architecture/TUI_MODULARIZATION.md slice 8).

use super::*;

pub(crate) trait ProviderKeyVerifier {
    fn verify<'a>(
        &'a self,
        provider: ProviderKind,
        api_key: &'a str,
        base_url: &'a str,
    ) -> ProviderKeyVerification<'a>;
}

pub(crate) struct LiveProviderKeyVerifier;

impl ProviderKeyVerifier for LiveProviderKeyVerifier {
    fn verify<'a>(
        &'a self,
        provider: ProviderKind,
        api_key: &'a str,
        base_url: &'a str,
    ) -> ProviderKeyVerification<'a> {
        Box::pin(codewhale_engine::client::verify_provider_api_key(
            provider, api_key, base_url,
        ))
    }
}

/// Publish the `/models` roster a successful key probe already downloaded as
/// this exact route's live catalog (the #3385 cache and its provider-lake
/// partition). A route roster is authoritative for the ids it lists and for
/// its omissions, so the model pick that follows — and `/provider` and
/// `/model` — offer what this key can call today instead of bundled or
/// Models.dev rows the provider has retired. The probe scopes rows to the
/// provider kind; ownership here is the exact route identity, so a named or
/// regional table keeps its own partition.
///
/// The endpoint decides availability; the catalog still decides which listed
/// ids are chat models. Ollama publishes only through its capability-aware
/// native refresh. A first roster for another route keeps only the ids the
/// catalog already offers there (case-insensitively, in the provider's own
/// spelling), so an OpenAI-style `/models` that also lists embedding, speech
/// and image models does not flood setup. When the catalog knows none of the
/// ids, or the route already has a roster, the probe's roster is kept whole.
///
/// Does not: list a served chat model the catalog does not know yet (until
/// the catalog or `codewhale models --update` lists it — the same as before
/// this probe was read), refresh on its own schedule, or remove the roster if
/// the user abandons setup. The rows are secret-free facts about this
/// endpoint; account-scoped endpoints are re-fenced by
/// `begin_scoped_refresh`.
pub(crate) fn publish_verified_roster(
    config: &Config,
    identity: &codewhale_runtime::config::ProviderIdentity,
    base_url: &str,
    roster: Option<codewhale_config::catalog::ProviderCatalogDelta>,
) {
    if identity.provider == ProviderKind::Ollama {
        return;
    }
    let Some(mut roster) = roster else {
        return;
    };
    let Ok(ticket) =
        codewhale_engine::provider_catalog_live::begin_scoped_refresh(config, identity, base_url)
    else {
        return;
    };
    let key = identity.key.as_str();
    let has_route_roster = codewhale_engine::provider_catalog_live::cached_entry_for_route(
        identity.provider,
        key,
        base_url,
    )
    .ok()
    .flatten()
    .is_some_and(|entry| entry.fetched_at > 0);
    if !has_route_roster {
        // Without a route roster this is the catalog view: bundled, Models.dev
        // and signed rows for this provider.
        let offered = codewhale_engine::provider_lake::catalog_models_for_route(
            identity.provider,
            key,
            base_url,
        );
        let chat: Vec<_> = roster
            .offerings
            .iter()
            .filter(|row| {
                offered
                    .iter()
                    .any(|id| id.eq_ignore_ascii_case(&row.wire_model_id))
            })
            .cloned()
            .collect();
        if !chat.is_empty() {
            roster.offerings = chat;
        }
    }
    let owner = identity.key.to_string();
    for row in &mut roster.offerings {
        row.provider.clone_from(&owner);
    }
    roster.provider = owner;
    // `None` means a newer refresh for this route superseded the probe; its
    // rows win, which is the failure-preserving outcome we want.
    let _ = codewhale_engine::provider_catalog_live::record_success_if_current(&ticket, roster);
}

pub(crate) struct KeyCheck {
    identity: codewhale_runtime::config::ProviderIdentity,
    scoped_config: Config,
    api_key: String,
    base_url: String,
    base_url_override: Option<String>,
    preferred_model: Option<String>,
    picker: Option<u64>,
    from_browser: bool,
}

impl KeyCheck {
    fn proves_key(&self) -> bool {
        codewhale_engine::client::provider_api_key_verification_is_observed_for_route(
            self.identity.provider,
            &self.base_url,
        )
    }

    fn sends_request(&self) -> bool {
        codewhale_engine::client::provider_api_key_check_sends_request(
            self.identity.provider,
            &self.base_url,
        )
    }

    fn keeps_unchecked_key(&self, reason: &str) -> bool {
        use codewhale_error_taxonomy::ErrorCategory;
        self.from_browser
            && !matches!(
                provider_verification_error_category(reason),
                ErrorCategory::Authentication | ErrorCategory::Authorization
            )
    }
}

fn key_check_config(
    config: &Config,
    identity: &codewhale_runtime::config::ProviderIdentity,
    base_url_override: Option<&str>,
) -> std::result::Result<Config, String> {
    config.verify_provider_identity(identity)?;
    let mut scoped_config = config.clone();
    scoped_config.scope_to_provider_identity(identity)?;
    // #4526: a billing route chosen in the wizard is applied to the scoped
    // clone only, so the key is probed against the endpoint it will be saved
    // for without touching the on-disk config before the user confirms.
    if let Some(base_url) = base_url_override {
        scoped_config
            .set_provider_base_url_override(identity, Some(base_url.to_string()))
            .map_err(|reason| reason.to_string())?;
    }
    Ok(scoped_config)
}

fn refuse_key_check(app: &mut App, picker: Option<u64>, reason: String) {
    if let Some(id) = picker
        && let Some(picker) = app.view_stack.key_check_picker(id)
    {
        picker.fail_key_check(reason.clone(), true);
    }
    app.push_status_toast(reason, StatusToastLevel::Error, Some(8_000));
    app.needs_redraw = true;
}

fn prepare_key_check(
    app: &mut App,
    config: &Config,
    identity: codewhale_runtime::config::ProviderIdentity,
    api_key: String,
    base_url_override: Option<String>,
) -> Option<KeyCheck> {
    let picker = app.view_stack.running_key_check();
    if let Some(reason) = crate::tui::external_agent::agent_busy_reason(app) {
        refuse_key_check(app, picker, reason);
        return None;
    }
    let scoped_config = match key_check_config(config, &identity, base_url_override.as_deref()) {
        Ok(scoped_config) => scoped_config,
        Err(reason) => {
            refuse_key_check(app, picker, reason);
            return None;
        }
    };
    // Resolve the effective route, including compatibility routes whose
    // endpoint is selected by auth mode (notably a legacy Kimi CLI import).
    // This prevents a replacement Kimi Code API key from being probed against
    // the ordinary Moonshot endpoint.
    let base_url = scoped_config.active_route_base_url();
    let in_use = app
        .admitted_provider_identity()
        .is_ok_and(|active| *active == identity)
        .then(|| app.model.clone());
    let preferred_model = app.view_stack.intended_model(&identity).or(in_use);
    let from_browser = picker
        .and_then(|id| app.view_stack.key_check_picker(id))
        .is_some_and(|picker| picker.key_came_from_browser());
    Some(KeyCheck {
        identity,
        scoped_config,
        api_key,
        base_url,
        base_url_override,
        preferred_model,
        picker,
        from_browser,
    })
}

/// #3875: verify the key against the provider before opening the rest of the
/// guided flow. Nothing is persisted until the confirm stage.
pub(crate) async fn apply_provider_picker_api_key(
    app: &mut App,
    engine_handle: &mut EngineHandle,
    config: &mut Config,
    identity: codewhale_runtime::config::ProviderIdentity,
    api_key: String,
    base_url: Option<String>,
) {
    let Some(check) = prepare_key_check(app, config, identity, api_key, base_url) else {
        return;
    };
    let runtime_status = query_provider_runtime_status(engine_handle).await;
    start_key_check(
        app,
        config,
        check,
        runtime_status,
        std::sync::Arc::new(LiveProviderKeyVerifier),
    )
    .await;
}

async fn start_key_check(
    app: &mut App,
    config: &Config,
    check: KeyCheck,
    runtime_status: Option<ProviderRuntimeStatus>,
    verifier: std::sync::Arc<dyn ProviderKeyVerifier + Send + Sync>,
) {
    let mailbox = app
        .dispatch_completion_tx
        .clone()
        .filter(|_| check.sends_request());
    let (Some(mailbox), Some(id)) = (mailbox, check.picker) else {
        let outcome = verifier
            .verify(check.identity.provider, &check.api_key, &check.base_url)
            .await;
        finish_key_check(app, config, check, runtime_status, outcome);
        return;
    };
    let proves_key = check.proves_key();
    let task = tokio::spawn(async move {
        let outcome = verifier
            .verify(check.identity.provider, &check.api_key, &check.base_url)
            .await;
        let apply: crate::tui::app::DispatchApplyFn = Box::new(move |app, _, config| {
            if app.view_stack.key_check_picker(id).is_some() {
                finish_key_check(app, config, check, runtime_status, outcome);
            }
            Ok(())
        });
        let _ = mailbox.send(apply).await;
    });
    if let Some(picker) = app.view_stack.key_check_picker(id) {
        picker.watch_key_check(task.abort_handle(), proves_key);
    }
}

#[cfg(test)]
pub(crate) async fn apply_provider_picker_api_key_with_verifier(
    app: &mut App,
    engine_handle: &mut EngineHandle,
    config: &mut Config,
    identity: codewhale_runtime::config::ProviderIdentity,
    api_key: String,
    base_url_override: Option<String>,
    verifier: &dyn ProviderKeyVerifier,
) {
    let Some(check) = prepare_key_check(app, config, identity, api_key, base_url_override) else {
        return;
    };
    let runtime_status = query_provider_runtime_status(engine_handle).await;
    let outcome = verifier
        .verify(check.identity.provider, &check.api_key, &check.base_url)
        .await;
    finish_key_check(app, config, check, runtime_status, outcome);
}

fn finish_key_check(
    app: &mut App,
    config: &Config,
    check: KeyCheck,
    runtime_status: Option<ProviderRuntimeStatus>,
    outcome: std::result::Result<Option<codewhale_config::catalog::ProviderCatalogDelta>, String>,
) {
    if let Err(reason) = config.verify_provider_identity(&check.identity) {
        refuse_key_check(app, check.picker, reason);
        return;
    }
    match outcome {
        Ok(roster) => {
            let proven = check.proves_key();
            accept_checked_key(app, config, check, runtime_status, roster, proven);
        }
        Err(reason) if check.keeps_unchecked_key(&reason) => {
            record_unfinished_check(app, &check, &reason);
            accept_checked_key(app, config, check, runtime_status, None, false);
        }
        Err(reason) => reject_checked_key(app, check, runtime_status, &reason),
    }
    app.needs_redraw = true;
}

fn record_unfinished_check(app: &mut App, check: &KeyCheck, reason: &str) {
    app.provider_health.record_models_probe_failure(
        &check.scoped_config,
        &check.identity,
        &check.scoped_config.default_model(),
        codewhale_config::credentials::CredentialGeneration::derive(
            &check.base_url,
            &codewhale_secrets::normalize_api_key(&check.api_key),
        ),
        provider_verification_error_category(reason),
        &sanitize_probe_status(reason, &check.api_key),
    );
}

fn accept_checked_key(
    app: &mut App,
    saved_config: &Config,
    check: KeyCheck,
    runtime_status: Option<ProviderRuntimeStatus>,
    roster: Option<codewhale_config::catalog::ProviderCatalogDelta>,
    proven: bool,
) {
    let KeyCheck {
        identity,
        mut scoped_config,
        api_key,
        base_url,
        base_url_override,
        preferred_model,
        picker: check_id,
        from_browser: _,
    } = check;
    let verified = roster.as_ref().map(|list| {
        list.offerings
            .iter()
            .map(|row| row.wire_model_id.clone())
            .collect()
    });
    // Before the model pick reads the route roster: list what this
    // key can call today, not catalog rows the provider has retired.
    if scoped_config
        .set_provider_api_key_override(&identity, Some(api_key.clone()))
        .is_ok()
        && scoped_config
            .active_route_api_key_read_only()
            .is_ok_and(|current| current == codewhale_secrets::normalize_api_key(&api_key))
    {
        publish_verified_roster(&scoped_config, &identity, &base_url, roster);
    }
    // Keep the readiness row aligned with the live check the wizard
    // just completed. This probe only proves the endpoint and the
    // credential: the model is chosen after the probe, so record a
    // distinct connection-checked state rather than claiming the model
    // is ready. A key the provider did not prove stays unchecked.
    if proven {
        let verified_model = scoped_config.default_model();
        app.provider_health.record_models_probe_success(
            &scoped_config,
            &identity,
            &verified_model,
            codewhale_config::credentials::CredentialGeneration::derive(
                &base_url,
                &codewhale_secrets::normalize_api_key(&api_key),
            ),
        );
    }
    // Continue the guided flow at model pick without writing the secret
    // yet.
    let Some(mut picker) =
        crate::tui::provider_picker::ProviderPickerView::new_for_model_pick_after_validation(
            &*app,
            &identity,
            &scoped_config,
            runtime_status.clone(),
            api_key,
            base_url_override,
        )
    else {
        let reason = app.tr(MessageId::ProviderPickerNotReopened).into_owned();
        if let Some(id) = check_id
            && let Some(picker) = app.view_stack.key_check_picker(id)
        {
            picker.fail_key_check(reason.clone(), true);
        }
        app.show_route_receipt(reason, StatusToastLevel::Warning);
        return;
    };
    picker.select_verified_model(preferred_model.as_deref(), verified.as_ref(), proven);
    let picker = picker
        .with_saved_credentials(&*app, saved_config, runtime_status)
        .with_locale(app.ui_locale)
        .with_provider_health(&app.provider_health);
    let has_choices = picker.has_model_choices();
    app.view_stack.finish_key_check(check_id, picker);
    let (message, level) = if !has_choices {
        (
            app.tr(MessageId::ProviderNoCatalogModels).into_owned(),
            StatusToastLevel::Warning,
        )
    } else if proven {
        (
            app.tr(MessageId::ProviderConnectionCheckedPickModel)
                .into_owned(),
            StatusToastLevel::Success,
        )
    } else {
        (
            app.tr(MessageId::ProviderKeyNotCheckable)
                .replace("{provider}", &provider_name(&identity)),
            StatusToastLevel::Info,
        )
    };
    app.show_route_receipt(message, level);
}

fn reject_checked_key(
    app: &mut App,
    check: KeyCheck,
    runtime_status: Option<ProviderRuntimeStatus>,
    reason: &str,
) {
    // Verification failed - keep the picker open at the key-entry
    // stage with the provider's actual error so the user can fix
    // the key instead of dead-ending with a status toast. Name the
    // endpoint the probe actually used: a 401 from the wrong host
    // (a legacy root `base_url` leaking into this route, say) is
    // otherwise indistinguishable from a bad key. The provider's raw
    // reply (often truncated JSON) is not the message: say what went
    // wrong and what to do next in plain words (#6566).
    let refused = matches!(
        provider_verification_error_category(reason),
        codewhale_error_taxonomy::ErrorCategory::Authentication
            | codewhale_error_taxonomy::ErrorCategory::Authorization
    );
    let plain = if check.from_browser && refused {
        app.tr(MessageId::BrowserSignInKeyRefused)
            .replace("{provider}", &provider_name(&check.identity))
    } else {
        plain_key_verification_error(app, reason, &check.api_key, &provider_name(&check.identity))
    };
    let shown = match codewhale_engine::llm_client::base_url_authority(&check.base_url) {
        Some(authority) => format!("{plain} ({authority})"),
        None => plain.clone(),
    };
    let keep_key = provider_verification_error_category(reason)
        != codewhale_error_taxonomy::ErrorCategory::Authentication;
    if let Some(id) = check.picker
        && let Some(picker) = app.view_stack.key_check_picker(id)
    {
        picker.fail_key_check(shown, keep_key);
        app.show_route_receipt(plain, StatusToastLevel::Error);
        return;
    }
    let picker = crate::tui::provider_picker::ProviderPickerView::new_for_key_entry_with_error(
        &*app,
        &check.identity,
        &check.scoped_config,
        runtime_status,
        shown,
    );
    match picker {
        Some(picker) => {
            let picker = picker
                .with_key_to_retry(keep_key.then_some(check.api_key), check.base_url_override)
                .with_locale(app.ui_locale)
                .with_provider_health(&app.provider_health);
            app.view_stack.push(picker);
            app.show_route_receipt(plain, StatusToastLevel::Error);
        }
        None => {
            let message = format!("{plain} {}", app.tr(MessageId::ProviderPickerNotReopened));
            app.show_route_receipt(message, StatusToastLevel::Error);
        }
    }
}

/// One plain sentence for a key the provider did not accept, with the next
/// step, in place of the provider's raw reply (#6566). Only a failure with no
/// plain reading keeps a sanitized, bounded excerpt of that reply.
fn plain_key_verification_error(app: &App, reason: &str, api_key: &str, provider: &str) -> String {
    use codewhale_error_taxonomy::ErrorCategory;
    match provider_verification_error_category(reason) {
        ErrorCategory::Authentication => app
            .tr(MessageId::ProviderKeyRejected)
            .replace("{provider}", provider),
        ErrorCategory::Authorization => app.tr(MessageId::ProviderKeyForbidden).into_owned(),
        ErrorCategory::Network | ErrorCategory::Timeout => {
            app.tr(MessageId::ProviderKeyUnreachable).into_owned()
        }
        _ => app
            .tr(MessageId::ProviderKeyCheckFailed)
            .replace("{reason}", &sanitize_probe_status(reason, api_key)),
    }
}

pub(super) fn provider_name(identity: &codewhale_runtime::config::ProviderIdentity) -> String {
    if identity.provider == ProviderKind::Custom {
        identity.key.to_string()
    } else {
        identity.provider.provider().display_name().to_string()
    }
}

pub(super) fn key_stored_receipt(
    app: &App,
    config: &Config,
    identity: &codewhale_runtime::config::ProviderIdentity,
) -> (String, StatusToastLevel) {
    use codewhale_engine::provider_readiness::LastProviderCheck;
    use codewhale_runtime::credentials::CredentialSource;
    if let CredentialSource::AmbientEnv { var } | CredentialSource::ProviderConfigEnv { var } =
        codewhale_runtime::config::resolve_credential_source(config, identity).source
    {
        let text = app
            .tr(MessageId::ProviderKeyStoredEnvironmentWins)
            .replace("{provider}", &provider_name(identity))
            .replace("{var}", &var);
        return (text, StatusToastLevel::Info);
    }
    let check_failed = matches!(
        app.provider_health.last_for_provider(identity),
        Some(LastProviderCheck::Failed { .. })
    );
    let proven = !check_failed
        && key_check_config(config, identity, None).is_ok_and(|scoped| {
            codewhale_engine::client::provider_api_key_verification_is_observed_for_route(
                identity.provider,
                &scoped.active_route_base_url(),
            )
        });
    let (message, level) = if proven {
        (MessageId::ProviderReadyKeyStored, StatusToastLevel::Success)
    } else {
        (
            MessageId::ProviderKeyStoredUnchecked,
            StatusToastLevel::Info,
        )
    };
    let text = app
        .tr(message)
        .replace("{provider}", &provider_name(identity));
    (text, level)
}

pub(super) fn open_key_page(app: &mut App, url: &str) {
    open_key_page_with(app, url, |url| {
        browser_sign_in::can_open_browser() && open_external_url(url).is_ok()
    });
}

fn open_key_page_with(app: &mut App, url: &str, open: impl FnOnce(&str) -> bool) {
    let opened = open(url);
    if let Some(picker) = app.view_stack.top_provider_picker() {
        picker.note_key_page(opened);
    }
    app.needs_redraw = true;
}

pub(crate) struct RuntimePresetFileSnapshot {
    pub(crate) path: PathBuf,
    pub(crate) contents: Option<Vec<u8>>,
}

impl RuntimePresetFileSnapshot {
    pub(crate) fn capture(path: PathBuf) -> Result<Self> {
        let contents = match std::fs::read(&path) {
            Ok(contents) => Some(contents),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => {
                return Err(error)
                    .with_context(|| format!("failed to snapshot {}", path.display()));
            }
        };
        Ok(Self { path, contents })
    }

    fn restore(&self) -> Result<()> {
        match &self.contents {
            Some(contents) => codewhale_util::utils::write_atomic(&self.path, contents)
                .with_context(|| format!("failed to restore {}", self.path.display())),
            None => match std::fs::remove_file(&self.path) {
                Ok(()) => Ok(()),
                Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
                Err(error) => {
                    Err(error).with_context(|| format!("failed to remove {}", self.path.display()))
                }
            },
        }
    }
}

pub(crate) fn runtime_preset_error_with_rollback(
    error: anyhow::Error,
    snapshots: &[&RuntimePresetFileSnapshot],
) -> anyhow::Error {
    let rollback_errors = snapshots
        .iter()
        .filter_map(|snapshot| snapshot.restore().err())
        .map(|error| format!("{error:#}"))
        .collect::<Vec<_>>();
    if rollback_errors.is_empty() {
        error
    } else {
        anyhow::anyhow!(
            "{error:#}; runtime preset rollback also failed: {}",
            rollback_errors.join("; ")
        )
    }
}

#[cfg(test)]
mod key_check_tests {
    use super::*;
    use crate::test_support::{EnvVarGuard, TestEnvLock, lock_test_env};
    use crate::tui::app::DispatchApplyFn;
    use crate::tui::provider_picker::ProviderPickerView;
    use codewhale_engine::core::engine::mock_engine_handle;
    use ratatui::{buffer::Buffer, layout::Rect};
    use tokio::sync::mpsc::Receiver;

    const KEY: &str = "fixture-typed-key";

    struct HeldVerifier {
        release: tokio::sync::Notify,
        result: std::result::Result<(), String>,
    }

    impl HeldVerifier {
        fn new(result: std::result::Result<(), &str>) -> std::sync::Arc<Self> {
            std::sync::Arc::new(Self {
                release: tokio::sync::Notify::new(),
                result: result.map_err(str::to_string),
            })
        }
    }

    impl ProviderKeyVerifier for HeldVerifier {
        fn verify<'a>(
            &'a self,
            _provider: ProviderKind,
            _api_key: &'a str,
            _base_url: &'a str,
        ) -> ProviderKeyVerification<'a> {
            Box::pin(async move {
                self.release.notified().await;
                self.result.clone().map(|()| None)
            })
        }
    }

    struct Home {
        _vars: [EnvVarGuard; 3],
        _dir: tempfile::TempDir,
        _lock: TestEnvLock,
    }

    impl Home {
        fn new() -> Self {
            let lock = lock_test_env();
            let dir = tempfile::tempdir().expect("home");
            Self {
                _vars: [
                    EnvVarGuard::set("CODEWHALE_HOME", dir.path()),
                    EnvVarGuard::remove("OPENROUTER_API_KEY"),
                    EnvVarGuard::remove("ZENMUX_API_KEY"),
                ],
                _dir: dir,
                _lock: lock,
            }
        }
    }

    fn app_with_mailbox(config: &Config) -> (App, Receiver<DispatchApplyFn>) {
        let mut app = App::new(
            crate::tui::test_support::test_tui_options(PathBuf::from(".")),
            config,
        );
        app.ui_locale = codewhale_localization::Locale::En;
        let (tx, rx) = tokio::sync::mpsc::channel(2);
        app.dispatch_completion_tx = Some(tx);
        (app, rx)
    }

    fn submit_key(app: &mut App, config: &Config, provider: ProviderKind) -> KeyCheck {
        let picker = ProviderPickerView::new_for_missing_auth(
            ProviderKind::Deepseek,
            &config.test_identity_for_kind(provider),
            config,
            None,
        )
        .expect("the provider has a row");
        app.view_stack.push(picker);
        assert!(app.view_stack.handle_paste(KEY));
        let mut events = app
            .view_stack
            .handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        let Some(ViewEvent::ProviderPickerApiKeySubmitted {
            identity,
            api_key,
            base_url,
        }) = events.pop()
        else {
            panic!("Enter submits the key");
        };
        prepare_key_check(app, config, identity, api_key, base_url).expect("a usable route")
    }

    fn screen(app: &App) -> String {
        let area = Rect::new(0, 0, 100, 28);
        let mut buf = Buffer::empty(area);
        app.view_stack.render(area, &mut buf);
        let text = (0..area.height)
            .map(|y| {
                (0..area.width)
                    .map(|x| buf[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n");
        assert!(!text.contains(KEY), "{text}");
        text
    }

    fn receipt(app: &App) -> Option<&str> {
        app.setup_notice().map(|notice| notice.text.as_str())
    }

    #[tokio::test]
    async fn the_check_shows_on_screen_and_then_moves_on_in_place() {
        let _home = Home::new();
        let config = Config::default();
        let (mut app, mut rx) = app_with_mailbox(&config);
        let engine = mock_engine_handle();
        let check = submit_key(&mut app, &config, ProviderKind::Openrouter);
        let verifier = HeldVerifier::new(Ok(()));
        start_key_check(&mut app, &config, check, None, verifier.clone()).await;
        let text = screen(&app);
        assert!(text.contains("Checking your key with OpenRouter"), "{text}");

        verifier.release.notify_one();
        let apply = rx.recv().await.expect("a result");
        apply(&mut app, &engine.handle, &config).expect("applied");
        let text = screen(&app);
        assert!(text.contains("Step 2 of 2"), "{text}");
        assert!(text.contains("OpenRouter accepted your key."), "{text}");
        assert!(app.view_stack.pop().is_some());
        assert!(app.view_stack.is_empty(), "one picker, not two");
    }

    #[tokio::test]
    async fn a_result_that_arrives_after_esc_changes_nothing() {
        let _home = Home::new();
        let config = Config::default();
        let (mut app, mut rx) = app_with_mailbox(&config);
        let engine = mock_engine_handle();
        let check = submit_key(&mut app, &config, ProviderKind::Openrouter);
        let verifier = HeldVerifier::new(Ok(()));
        start_key_check(&mut app, &config, check, None, verifier.clone()).await;
        verifier.release.notify_one();
        let apply = rx.recv().await.expect("a result");

        app.view_stack
            .handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        apply(&mut app, &engine.handle, &config).expect("ignored");
        let text = screen(&app);
        assert!(text.contains("Step 1 of 2"), "{text}");
        assert!(text.contains('*'), "the typed key stays: {text}");
        assert!(!text.contains("Checking your key"), "{text}");
        assert_eq!(receipt(&app), None);
    }

    #[tokio::test]
    async fn only_a_refused_key_is_cleared() {
        let _home = Home::new();
        let config = Config::default();
        let engine = mock_engine_handle();
        for (reason, words, kept) in [
            ("HTTP 401: no", "did not accept this key", false),
            ("HTTP 403: no", "refused this key", true),
            ("HTTP 503: busy", "Could not reach the provider", true),
        ] {
            let (mut app, mut rx) = app_with_mailbox(&config);
            let check = submit_key(&mut app, &config, ProviderKind::Openrouter);
            let verifier = HeldVerifier::new(Err(reason));
            start_key_check(&mut app, &config, check, None, verifier.clone()).await;
            verifier.release.notify_one();
            let apply = rx.recv().await.expect("a result");
            apply(&mut app, &engine.handle, &config).expect("applied");
            let text = screen(&app);
            assert!(text.contains(words), "{reason}: {text}");
            assert_eq!(text.contains('*'), kept, "{reason}: {text}");
            assert!(receipt(&app).is_some_and(|text| !text.contains(KEY)));
            let again = app
                .view_stack
                .handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
            assert_eq!(
                matches!(
                    again.as_slice(),
                    [ViewEvent::ProviderPickerApiKeySubmitted { .. }]
                ),
                kept,
                "{reason}"
            );
        }
    }

    fn submit_browser_key(app: &mut App, config: &Config) -> KeyCheck {
        let picker = ProviderPickerView::new_for_missing_auth(
            ProviderKind::Deepseek,
            &config.test_identity_for_kind(ProviderKind::Openrouter),
            config,
            None,
        )
        .expect("OpenRouter has a row");
        app.view_stack.push(picker);
        let action = app
            .view_stack
            .top_provider_picker()
            .expect("the picker is open")
            .check_browser_key(KEY.to_string(), false);
        let crate::tui::views::ViewAction::Emit(ViewEvent::ProviderPickerApiKeySubmitted {
            identity,
            api_key,
            base_url,
        }) = action
        else {
            panic!("the key goes to the check");
        };
        prepare_key_check(app, config, identity, api_key, base_url).expect("a usable route")
    }

    #[tokio::test]
    async fn a_key_from_the_browser_is_dropped_only_when_the_provider_refuses_it() {
        let _home = Home::new();
        let config = Config::default();
        for (reply, kept) in [("HTTP 503: busy", true), ("HTTP 401: no", false)] {
            let (mut app, mut rx) = app_with_mailbox(&config);
            let engine = mock_engine_handle();
            let check = submit_browser_key(&mut app, &config);
            let identity = check.identity.clone();
            let verifier = HeldVerifier::new(Err(reply));
            verifier.release.notify_one();
            start_key_check(&mut app, &config, check, None, verifier).await;
            let apply = rx.recv().await.expect("a result");
            apply(&mut app, &engine.handle, &config).expect("applied");
            let text = screen(&app);
            assert_eq!(text.contains("Step 2 of 2"), kept, "{reply}: {text}");
            assert_eq!(text.contains("has not been checked yet"), kept, "{text}");
            assert!(!text.contains("accepted your key"), "{text}");
            if kept {
                let stored = key_stored_receipt(&app, &config, &identity);
                assert!(
                    stored.0.contains("has not been checked yet"),
                    "{}",
                    stored.0
                );
            } else {
                assert!(!text.contains("****"), "the refused key is gone: {text}");
            }
        }
    }

    #[tokio::test]
    async fn a_refused_browser_key_is_not_called_a_bad_copy() {
        let _home = Home::new();
        let config = Config::default();
        for (reply, kept) in [("HTTP 401: no", false), ("HTTP 403: no", true)] {
            let (mut app, mut rx) = app_with_mailbox(&config);
            let engine = mock_engine_handle();
            let check = submit_browser_key(&mut app, &config);
            let verifier = HeldVerifier::new(Err(reply));
            verifier.release.notify_one();
            start_key_check(&mut app, &config, check, None, verifier).await;
            let apply = rx.recv().await.expect("a result");
            apply(&mut app, &engine.handle, &config).expect("applied");
            let text = screen(&app);
            assert!(text.contains("OpenRouter did not accept the key"), "{text}");
            assert!(!text.contains("copied all of it"), "{text}");
            assert_eq!(text.contains("****"), kept, "{reply}: {text}");
            assert!(!text.contains(KEY), "{text}");
        }
    }

    #[test]
    fn a_new_key_for_the_provider_in_use_starts_on_the_model_in_use() {
        let _home = Home::new();
        let config = saved_key(ProviderKind::Openrouter);
        for (active, preferred) in [
            (ProviderKind::Openrouter, Some("vendor/in-use")),
            (ProviderKind::Zenmux, None),
        ] {
            let (mut app, _rx) = app_with_mailbox(&config);
            app.set_provider_identity_record(config.test_identity_for_kind(active));
            app.model = "vendor/in-use".to_string();
            let check = submit_browser_key(&mut app, &config);
            assert_eq!(check.preferred_model.as_deref(), preferred, "{active:?}");
            assert_eq!(app.model, "vendor/in-use");
        }
    }

    #[test]
    fn an_environment_key_is_never_replaced_in_words() {
        let _home = Home::new();
        let _key = EnvVarGuard::set("OPENROUTER_API_KEY", "fixture-environment-key");
        let config = saved_key(ProviderKind::Openrouter);
        let (app, _rx) = app_with_mailbox(&config);
        let stored = key_stored_receipt(
            &app,
            &config,
            &config.test_identity_for_kind(ProviderKind::Openrouter),
        );
        assert!(stored.0.contains("OPENROUTER_API_KEY"), "{}", stored.0);
        assert!(!stored.0.contains("is ready"), "{}", stored.0);
        assert_eq!(stored.1, StatusToastLevel::Info);
    }

    #[tokio::test]
    async fn a_key_that_cannot_be_checked_is_never_called_accepted() {
        let _home = Home::new();
        let config = Config::default();
        let (mut app, mut rx) = app_with_mailbox(&config);
        let engine = mock_engine_handle();
        let check = submit_key(&mut app, &config, ProviderKind::Zenmux);
        let identity = check.identity.clone();
        let verifier = HeldVerifier::new(Ok(()));
        start_key_check(&mut app, &config, check, None, verifier.clone()).await;
        let text = screen(&app);
        assert!(text.contains("Contacting ZenMux"), "{text}");
        assert!(!text.contains("Checking your key"), "{text}");

        verifier.release.notify_one();
        let apply = rx.recv().await.expect("a result");
        apply(&mut app, &engine.handle, &config).expect("applied");
        let text = screen(&app);
        assert!(text.contains("Step 2 of 2"), "{text}");
        assert!(text.contains("has not been checked yet"), "{text}");
        assert!(!text.contains("accepted"), "{text}");
        assert!(receipt(&app).is_some_and(|text| text.contains("has not been checked yet")));
        assert_eq!(app.provider_health.last_for_provider(&identity), None);
    }

    #[tokio::test]
    async fn going_back_from_the_models_shows_only_what_is_saved() {
        let _home = Home::new();
        for (config, field) in [
            (Config::default(), "Paste your key here"),
            (
                saved_key(ProviderKind::Openrouter),
                "A key is already set up",
            ),
        ] {
            let (mut app, mut rx) = app_with_mailbox(&config);
            let engine = mock_engine_handle();
            let check = submit_key(&mut app, &config, ProviderKind::Openrouter);
            let verifier = HeldVerifier::new(Ok(()));
            verifier.release.notify_one();
            start_key_check(&mut app, &config, check, None, verifier).await;
            let apply = rx.recv().await.expect("a result");
            apply(&mut app, &engine.handle, &config).expect("applied");
            assert!(screen(&app).contains("Step 2 of 2"));

            let press = |app: &mut App, code| {
                app.view_stack
                    .handle_key(KeyEvent::new(code, KeyModifiers::NONE));
            };
            press(&mut app, KeyCode::Esc);
            for _ in KEY.chars() {
                press(&mut app, KeyCode::Backspace);
            }
            let text = screen(&app);
            assert!(text.contains("Step 1 of 2"), "{text}");
            assert!(text.contains(field), "{text}");
        }
    }

    #[test]
    fn a_provider_that_changed_meanwhile_unlocks_the_key_screen() {
        let _home = Home::new();
        let mut config = Config::default();
        config.provider = Some("my_thing".to_string());
        config.providers = Some(codewhale_runtime::config::ProvidersConfig {
            custom: std::collections::HashMap::from([(
                "my_thing".to_string(),
                codewhale_runtime::config::ProviderConfig {
                    kind: Some("openai-compatible".to_string()),
                    base_url: Some("https://api.example.com/v1".to_string()),
                    model: Some("vendor/model".to_string()),
                    ..Default::default()
                },
            )]),
            ..Default::default()
        });
        let (mut app, _rx) = app_with_mailbox(&config);
        let check = submit_key(&mut app, &config, ProviderKind::Custom);
        assert!(app.view_stack.running_key_check().is_some());
        let refused = prepare_key_check(
            &mut app,
            &Config::default(),
            check.identity,
            check.api_key,
            None,
        );
        assert!(refused.is_none());
        assert_eq!(app.view_stack.running_key_check(), None);
        assert!(screen(&app).contains('*'), "the typed key stays");
    }

    struct NoVerifier;

    impl ProviderKeyVerifier for NoVerifier {
        fn verify<'a>(
            &'a self,
            _provider: ProviderKind,
            _api_key: &'a str,
            base_url: &'a str,
        ) -> ProviderKeyVerification<'a> {
            panic!("nothing can be asked at {base_url}");
        }
    }

    fn saved_key(provider: ProviderKind) -> Config {
        let entry = || codewhale_runtime::config::ProviderConfig {
            api_key: Some("fixture-saved-key".to_string()),
            ..Default::default()
        };
        let mut providers = codewhale_runtime::config::ProvidersConfig::default();
        match provider {
            ProviderKind::Openrouter => providers.openrouter = entry(),
            ProviderKind::Zenmux => providers.zenmux = entry(),
            other => panic!("no fixture for {other:?}"),
        }
        let mut config = Config::default();
        config.providers = Some(providers);
        config
    }

    fn toasts(app: &App) -> String {
        app.status_toasts
            .iter()
            .map(|toast| toast.text.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[tokio::test]
    async fn a_connection_test_reports_reach_and_key_apart() {
        use codewhale_engine::provider_readiness::LastProviderCheck;
        use codewhale_error_taxonomy::ErrorCategory;
        let _home = Home::new();
        let config = saved_key(ProviderKind::Zenmux);
        let identity = config.test_identity_for_kind(ProviderKind::Zenmux);
        let mut scoped = config.clone();
        scoped
            .scope_to_provider_identity(&identity)
            .expect("ZenMux route");
        let generation = codewhale_config::credentials::CredentialGeneration::derive(
            &scoped.active_route_base_url(),
            "fixture-saved-key",
        );
        for (earlier, kept) in [
            (ErrorCategory::Network, false),
            (ErrorCategory::Authentication, true),
        ] {
            let (mut app, _rx) = app_with_mailbox(&config);
            let engine = mock_engine_handle();
            app.provider_health.record_models_probe_failure(
                &scoped,
                &identity,
                &scoped.default_model(),
                generation.clone(),
                earlier,
                "earlier",
            );
            let verifier = HeldVerifier::new(Ok(()));
            verifier.release.notify_one();
            connection_test::test_connection_with_verifier(
                &mut app,
                &engine.handle,
                &config,
                identity.clone(),
                verifier,
            )
            .await;
            let text = toasts(&app);
            assert!(text.contains("is reachable"), "{text}");
            assert!(text.contains("has not been checked yet"), "{text}");
            assert!(!text.contains("accepted"), "{text}");
            assert_eq!(
                matches!(
                    app.provider_health.last_for_provider(&identity),
                    Some(LastProviderCheck::Failed { .. })
                ),
                kept,
                "{earlier:?}"
            );
        }

        let (mut app, _rx) = app_with_mailbox(&config);
        let engine = mock_engine_handle();
        let verifier = HeldVerifier::new(Err("HTTP 503: busy"));
        verifier.release.notify_one();
        connection_test::test_connection_with_verifier(
            &mut app,
            &engine.handle,
            &config,
            identity.clone(),
            verifier,
        )
        .await;
        assert!(!toasts(&app).contains("is reachable"));
        assert!(matches!(
            app.provider_health.last_for_provider(&identity),
            Some(LastProviderCheck::Failed { .. })
        ));
    }

    #[tokio::test]
    async fn a_connection_test_with_nothing_to_ask_says_so() {
        let _home = Home::new();
        let mut config = Config::default();
        config.providers = Some(codewhale_runtime::config::ProvidersConfig {
            deepseek_anthropic: codewhale_runtime::config::ProviderConfig {
                api_key: Some("fixture-saved-key".to_string()),
                base_url: Some("https://relay.example.com/anthropic".to_string()),
                ..Default::default()
            },
            ..Default::default()
        });
        let identity = config.test_identity_for_kind(ProviderKind::DeepseekAnthropic);
        let (mut app, _rx) = app_with_mailbox(&config);
        let engine = mock_engine_handle();
        connection_test::test_connection_with_verifier(
            &mut app,
            &engine.handle,
            &config,
            identity,
            std::sync::Arc::new(NoVerifier),
        )
        .await;
        let text = toasts(&app);
        assert!(text.contains("no /models endpoint"), "{text}");
        assert!(text.contains("has not been checked yet"), "{text}");
    }

    fn press_connection_test(
        app: &mut App,
        config: &Config,
        provider: ProviderKind,
    ) -> codewhale_runtime::config::ProviderIdentity {
        let picker = ProviderPickerView::new_showing(
            &*app,
            &config.test_identity_for_kind(provider),
            config,
            None,
        )
        .expect("the provider has a row");
        app.view_stack.push(picker);
        let mut events = app
            .view_stack
            .handle_key(KeyEvent::new(KeyCode::Char('t'), KeyModifiers::CONTROL));
        let Some(ViewEvent::ProviderPickerTestConnection { identity }) = events.pop() else {
            panic!("Ctrl+T tests the connection");
        };
        identity
    }

    #[tokio::test]
    async fn a_connection_test_runs_behind_the_open_list() {
        use codewhale_engine::provider_readiness::LastProviderCheck;
        let _home = Home::new();
        let config = saved_key(ProviderKind::Openrouter);
        let (mut app, mut rx) = app_with_mailbox(&config);
        let engine = mock_engine_handle();
        let identity = press_connection_test(&mut app, &config, ProviderKind::Openrouter);
        let verifier = HeldVerifier::new(Ok(()));
        connection_test::test_connection_with_verifier(
            &mut app,
            &engine.handle,
            &config,
            identity.clone(),
            verifier.clone(),
        )
        .await;
        let text = screen(&app);
        assert!(text.contains("Checking your key with OpenRouter"), "{text}");
        assert_eq!(app.provider_health.last_for_provider(&identity), None);
        let again = app
            .view_stack
            .handle_key(KeyEvent::new(KeyCode::Char('t'), KeyModifiers::CONTROL));
        assert!(again.is_empty(), "one check at a time: {again:?}");

        verifier.release.notify_one();
        let apply = rx.recv().await.expect("a result");
        apply(&mut app, &engine.handle, &config).expect("applied");
        assert!(!screen(&app).contains("Checking your key"));
        assert!(toasts(&app).contains("The provider accepted the key"));
        assert!(matches!(
            app.provider_health.last_for_provider(&identity),
            Some(LastProviderCheck::ModelsEndpointPassed)
        ));
        assert!(app.view_stack.pop().is_some());
        assert!(app.view_stack.is_empty(), "one picker, not two");
    }

    #[tokio::test]
    async fn a_late_connection_result_changes_nothing() {
        let _home = Home::new();
        let config = saved_key(ProviderKind::Openrouter);
        let mut other_key = config.clone();
        other_key
            .providers
            .as_mut()
            .expect("providers")
            .openrouter
            .api_key = Some("fixture-other-key".to_string());
        for (cancelled, now) in [(true, &config), (false, &other_key)] {
            let (mut app, mut rx) = app_with_mailbox(&config);
            let engine = mock_engine_handle();
            let identity = press_connection_test(&mut app, &config, ProviderKind::Openrouter);
            let verifier = HeldVerifier::new(Err("HTTP 401: no"));
            verifier.release.notify_one();
            connection_test::test_connection_with_verifier(
                &mut app,
                &engine.handle,
                &config,
                identity.clone(),
                verifier,
            )
            .await;
            let apply = rx.recv().await.expect("a result");
            let before = toasts(&app);
            if cancelled {
                let events = app
                    .view_stack
                    .handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
                assert!(events.is_empty(), "Esc only stops the check: {events:?}");
                assert_eq!(app.view_stack.top_kind(), Some(ModalKind::ProviderPicker));
            }
            apply(&mut app, &engine.handle, now).expect("ignored");
            assert!(!screen(&app).contains("Checking your key"));
            assert_eq!(app.provider_health.last_for_provider(&identity), None);
            if cancelled {
                assert_eq!(toasts(&app), before);
            } else {
                let text = toasts(&app);
                assert!(text.contains("changed during the check"), "{text}");
                assert!(!text.contains("connection check failed"), "{text}");
            }
        }
    }

    #[test]
    fn only_a_proven_key_makes_the_provider_ready() {
        let _home = Home::new();
        let config = Config::default();
        let (app, _rx) = app_with_mailbox(&config);
        let ready = key_stored_receipt(
            &app,
            &config,
            &config.test_identity_for_kind(ProviderKind::Openrouter),
        );
        assert!(ready.0.contains("OpenRouter is ready"), "{}", ready.0);
        assert_eq!(ready.1, StatusToastLevel::Success);
        let unchecked = key_stored_receipt(
            &app,
            &config,
            &config.test_identity_for_kind(ProviderKind::Zenmux),
        );
        assert!(!unchecked.0.contains("ready"), "{}", unchecked.0);
        assert!(
            unchecked.0.contains("has not been checked yet"),
            "{}",
            unchecked.0
        );
        assert_eq!(unchecked.1, StatusToastLevel::Info);
    }

    #[test]
    fn opening_the_page_reports_back_on_the_key_screen() {
        let _home = Home::new();
        let config = Config::default();
        let (mut app, _rx) = app_with_mailbox(&config);
        let picker = ProviderPickerView::new_for_missing_auth(
            ProviderKind::Deepseek,
            &config.test_identity_for_kind(ProviderKind::Openrouter),
            &config,
            None,
        )
        .expect("OpenRouter has a row");
        app.view_stack.push(picker);
        app.view_stack
            .handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        open_key_page_with(&mut app, "https://example.com/keys", |_| true);
        assert!(screen(&app).contains("in your browser"));
        open_key_page_with(&mut app, "https://example.com/keys", |_| false);
        assert!(screen(&app).contains("Can't open a browser here"));
    }
}
