use super::*;
use crate::tui::history::{NoticeCell, NoticeKind};
use crate::tui::notices;
use codewhale_command_contract::facets::{HistoryEntry, TranscriptProjection};
use codewhale_localization::{Locale, MessageId, tr};

fn last_notice(app: &App) -> &NoticeCell {
    app.history
        .iter()
        .rev()
        .find_map(|cell| match cell {
            HistoryCell::Notice(notice) => Some(notice),
            _ => None,
        })
        .expect("a notice in the transcript")
}

fn reject_key(app: &mut App) {
    let message = crate::tui::app::QueuedMessage::new("explain this repo".to_string(), None);
    reject_key_for(app, Some(message));
}

fn reject_key_for(app: &mut App, message: Option<crate::tui::app::QueuedMessage>) {
    app.is_loading = true;
    if let Some(message) = message {
        app.add_message(HistoryCell::User {
            content: message.display.clone(),
        });
        app.unanswered_submission = Some(crate::tui::app::UnansweredSubmission {
            message,
            history_cell: app.history.len() - 1,
        });
    }
    let mut envelope = ErrorEnvelope::fatal_auth("Authentication failed: invalid API key");
    envelope.code = codewhale_error_taxonomy::CREDENTIAL_REJECTED_UNSENT_CODE.to_string();
    apply_engine_error_to_app(app, envelope);
}

#[test]
fn a_missing_model_or_key_keeps_the_text_and_enter_only_sends_it() {
    let mut unconnected = create_test_app();
    keep_unsent_message_for_connect(
        &mut unconnected,
        crate::tui::app::QueuedMessage::new("explain this repo".to_string(), None),
        "DeepSeek API key not found",
    );
    let mut rejected = create_test_app();
    reject_key(&mut rejected);

    for app in [&unconnected, &rejected] {
        assert_eq!(app.input, "explain this repo");
        assert!(app.api_messages.is_empty());
        let notice = last_notice(app);
        assert_eq!(notice.kind, NoticeKind::NeedsAction);
        assert!(notice.hint.contains("/connect"), "{notice:?}");
        assert!(!notice.hint.contains("Enter"), "{notice:?}");
        assert!(notice.body.contains("press Enter to send"), "{notice:?}");
    }
}

#[test]
fn next_step_lines_never_name_enter_in_any_language() {
    for locale in Locale::shipped_complete() {
        for notice in [
            notices::no_model_connected(*locale, Some("codewhale auth set --provider deepseek")),
            notices::key_rejected(*locale, true),
            notices::key_rejected(*locale, false),
            notices::sign_in_failed(*locale, "xAI", Some("zai"), "timed out".to_string()),
            notices::provider_switch_failed(*locale, "xai", Some("zai"), "no key".to_string()),
        ] {
            assert!(notice.hint.contains("/connect"), "{}", locale.tag());
            assert!(!notice.hint.contains("Enter"), "{}", locale.tag());
            assert!(!notice.source_text().contains('{'), "{}", locale.tag());
        }
    }
}

fn plugin_command() -> codewhale_engine::extension_host::command::ExtensionCommandRef {
    codewhale_engine::extension_host::command::ExtensionCommandRef {
        handle: u64::MAX,
        plugin_id: "missing".to_string(),
        generation: 1,
        origin: "extension:missing".to_string(),
        workspace: PathBuf::from("."),
        selection: None,
        scope: None,
        content_hash: "0".repeat(64),
    }
}

#[test]
fn a_rejected_key_names_enter_only_when_the_message_is_back() {
    let mut draft = create_test_app();
    draft.input = "and the tests".to_string();
    reject_key(&mut draft);
    assert_eq!(draft.input, "and the tests");

    let mut plugin = create_test_app();
    let mut message = crate::tui::app::QueuedMessage::new("plugin prompt".to_string(), None);
    message.extension_command = Some((plugin_command(), "session".to_string()));
    reject_key_for(&mut plugin, Some(message));
    assert!(plugin.input.is_empty(), "{:?}", plugin.input);

    let mut unrecorded = create_test_app();
    unrecorded.last_submitted_prompt = Some("an older, answered prompt".to_string());
    reject_key_for(&mut unrecorded, None);
    assert!(unrecorded.input.is_empty(), "{:?}", unrecorded.input);

    for app in [&draft, &plugin, &unrecorded] {
        let notice = last_notice(app);
        assert_eq!(notice.kind, NoticeKind::NeedsAction);
        assert!(!notice.source_text().contains("Enter"), "{notice:?}");
        assert!(notice.body.contains("not put back"), "{notice:?}");
    }
    for locale in Locale::shipped_complete() {
        let restored = notices::key_rejected(*locale, true);
        assert!(restored.body.contains("Enter"), "{}", locale.tag());
        let kept = notices::key_rejected(*locale, false);
        assert!(!kept.source_text().contains("Enter"), "{}", locale.tag());
    }
}

#[test]
fn a_failure_names_the_current_provider_only_when_it_is_a_different_choice() {
    let body = |current: Option<&str>| {
        notices::provider_switch_failed(Locale::En, "openrouter", current, "no key".to_string())
            .body
    };
    assert_eq!(body(Some("zai")), "You are still using zai.");
    assert_eq!(
        body(Some("openrouter")),
        "Your model choice has not changed."
    );
    assert_eq!(body(None), "");
    let sign_in = notices::sign_in_failed(Locale::En, "xAI", None, "timed out".to_string());
    assert_eq!(sign_in.body, "");
}

fn keyed_config() -> Config {
    let mut config = Config::default();
    config.provider = Some("deepseek".to_string());
    for provider in [ProviderKind::Deepseek, ProviderKind::Openrouter] {
        config
            .set_provider_api_key_override(
                &config.test_identity_for_kind(provider),
                Some("fixture-key".into()),
            )
            .expect("fixture key");
    }
    config
}

fn connected_app(config: &Config) -> App {
    let mut app = create_test_app();
    app.set_provider_identity_record(config.active_provider_identity().unwrap());
    app.record_provider_choice();
    app.onboarding_needs_api_key = false;
    app
}

#[test]
fn only_a_chosen_and_usable_provider_counts_as_in_use() {
    let _home = SettingsHomeGuard::new();
    let _key = crate::test_support::EnvVarGuard::remove("DEEPSEEK_API_KEY");
    let config = keyed_config();
    let mut app = connected_app(&config);
    assert_eq!(chosen_provider(&app, &config).as_deref(), Some("deepseek"));
    assert_eq!(chosen_provider(&app, &Config::default()), None);

    app.set_provider_identity(ProviderKind::Openrouter, "openrouter");
    assert_eq!(chosen_provider(&app, &config), None);
    app.record_provider_choice();
    assert_eq!(
        chosen_provider(&app, &config).as_deref(),
        Some("openrouter")
    );

    app.onboarding_needs_api_key = true;
    assert_eq!(chosen_provider(&app, &config), None);

    let mut app = connected_app(&config);
    app.provider_identity = None;
    assert_eq!(chosen_provider(&app, &config), None);
}

fn choice_env_guards() -> Vec<crate::test_support::EnvVarGuard> {
    let mut guards = first_run_route_env_guards();
    guards.extend(
        [
            "ANTHROPIC_API_KEY",
            "OPENAI_API_KEY",
            "GEMINI_API_KEY",
            "OPENROUTER_API_KEY",
            "ZAI_API_KEY",
            "Z_AI_API_KEY",
            "ZHIPU_API_KEY",
        ]
        .into_iter()
        .map(crate::test_support::EnvVarGuard::remove),
    );
    guards.push(crate::test_support::EnvVarGuard::set(
        "CODEWHALE_SECRET_BACKEND",
        "file",
    ));
    guards
}

fn launch(document: &str) -> (App, Config) {
    let path = codewhale_runtime::config::home_config_path().unwrap();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, document).unwrap();
    let config = codewhale_plugins::providers::load_config(None, None).expect("load config");
    let mut options = create_test_options();
    options.model = config.default_model();
    let mut app = App::new(options, &config);
    app.launch.visible = false;
    app.onboarding = OnboardingState::None;
    app.ui_locale = Locale::En;
    (app, config)
}

const TEMPLATE_CONFIG: &str = "default_text_model = \"deepseek-flash\"\n";
const DEEPSEEK_CONFIG: &str = "provider = \"deepseek\"\n";
const REFUSED_ENDPOINT: &str = "http://models.example.com/v1";

#[test]
fn a_key_or_address_in_the_environment_is_not_a_choice_at_launch() {
    use crate::test_support::EnvVarGuard;
    for (document, variable, chosen) in [
        (TEMPLATE_CONFIG, None, false),
        (
            TEMPLATE_CONFIG,
            Some(("DEEPSEEK_API_KEY", "fixture-key")),
            false,
        ),
        ("", Some(("OPENAI_API_KEY", "fixture-key")), false),
        (
            "",
            Some(("DEEPSEEK_BASE_URL", "http://127.0.0.1:9/v1")),
            false,
        ),
        (DEEPSEEK_CONFIG, None, false),
        ("provider = \"openai\"\n", None, true),
        ("", Some(("CODEWHALE_PROVIDER", "deepseek")), true),
    ] {
        let _home = SettingsHomeGuard::new();
        let _env = choice_env_guards();
        let _variable = variable.map(|(name, value)| EnvVarGuard::set(name, value));
        let (app, config) = launch(document);
        assert_eq!(
            app.current_provider_is_chosen(),
            chosen,
            "{document:?} {variable:?} {:?}",
            config.provider
        );
    }
}

async fn save_another_key_and_fail_to_switch(
    app: &mut App,
    engine: &mut EngineHandle,
    config: &mut Config,
) {
    let identity = picker_provider_identity(config, ProviderKind::Zai, None).expect("Z.ai");
    let switched = apply_provider_picker_setup_confirmed(
        true,
        app,
        engine,
        config,
        identity,
        "fixture-zai-key".to_string(),
        "deepseek-v4-pro".to_string(),
        None,
        None,
    )
    .await;
    assert!(!switched);
    assert_eq!(last_notice(app).title, "Could not switch to zai");
}

fn on_a_large_stack<F>(body: impl FnOnce() -> F + Send + 'static)
where
    F: std::future::Future<Output = ()> + 'static,
{
    std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(move || {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("test runtime")
                .block_on(body());
        })
        .expect("spawn test thread")
        .join()
        .expect("test thread panicked");
}

#[test]
fn saving_another_providers_key_never_turns_an_environment_key_into_a_choice() {
    on_a_large_stack(|| async {
        for (document, variable, provider, body, sign_in_body) in [
            (
                TEMPLATE_CONFIG,
                "DEEPSEEK_API_KEY",
                ProviderKind::Deepseek,
                "",
                "",
            ),
            ("", "OPENAI_API_KEY", ProviderKind::Openai, "", ""),
            (
                DEEPSEEK_CONFIG,
                "DEEPSEEK_API_KEY",
                ProviderKind::Deepseek,
                "You are still using deepseek.",
                "Your model choice has not changed.",
            ),
        ] {
            let _home = SettingsHomeGuard::new();
            let _env = choice_env_guards();
            let _key = crate::test_support::EnvVarGuard::set(variable, "fixture-key");
            let (mut app, mut config) = launch(document);
            if document == DEEPSEEK_CONFIG {
                app.record_provider_choice();
            }
            assert_eq!(app.api_provider, provider);
            assert!(app.api_key_env_only);
            assert!(!app.onboarding_needs_api_key);
            let mut engine = mock_engine_handle();

            save_another_key_and_fail_to_switch(&mut app, &mut engine.handle, &mut config).await;
            assert_eq!(app.api_provider, provider);
            assert!(!app.api_key_env_only);
            assert_eq!(last_notice(&app).body, body, "{document:?}");

            super::super::event_loop::show_sign_in_failure(
                &mut app,
                &config,
                "xAI",
                "device code expired".to_string(),
            );
            assert_eq!(last_notice(&app).body, sign_in_body, "{document:?}");

            save_another_key_and_fail_to_switch(&mut app, &mut engine.handle, &mut config).await;
            assert_eq!(last_notice(&app).body, body, "{document:?}");
        }
    });
}

#[test]
fn a_saved_sign_in_that_cannot_switch_never_turns_an_environment_key_into_a_choice() {
    on_a_large_stack(|| async {
        let _home = SettingsHomeGuard::new();
        let _env = choice_env_guards();
        let _key = crate::test_support::EnvVarGuard::set("DEEPSEEK_API_KEY", "fixture-key");
        let (mut app, mut config) = launch(TEMPLATE_CONFIG);
        app.config_path = codewhale_runtime::config::home_config_path();
        let xai = config.test_identity_for_kind(ProviderKind::Xai);
        config
            .set_provider_base_url_override(&xai, Some(REFUSED_ENDPOINT.to_string()))
            .expect("xAI address");
        let mut engine = mock_engine_handle();
        let pending = codewhale_runtime::oauth::pending_login_for_test(
            codewhale_runtime::oauth::OAuthProvider::Xai,
            "fixture-access",
            "fixture-refresh",
        );
        let switched = apply_codewhale_owned_xai_login(
            &mut app,
            &mut engine.handle,
            &mut config,
            pending,
            "fixture xAI login complete",
        )
        .await;
        assert!(!switched);
        assert_eq!(app.api_provider, ProviderKind::Deepseek);
        assert!(!app.api_key_env_only);
        let notice = last_notice(&app);
        assert_eq!(notice.title, "Could not switch to xai");
        assert_eq!(notice.body, "");
    });
}

#[test]
fn a_setting_saved_before_any_choice_never_becomes_one() {
    on_a_large_stack(|| async {
        let _home = SettingsHomeGuard::new();
        let _env = choice_env_guards();
        let _key = crate::test_support::EnvVarGuard::set("DEEPSEEK_API_KEY", "fixture-key");
        let _ = launch(TEMPLATE_CONFIG);
        let path = codewhale_runtime::config::home_config_path().unwrap();
        let load = || codewhale_config::ConfigStore::load(Some(path.clone())).expect("config");
        load().save_telemetry(false).expect("save usage reporting");
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            format!("{TEMPLATE_CONFIG}telemetry = false\n")
        );
        let mut store = load();
        store
            .config
            .set_value("verbosity", "concise")
            .expect("value");
        store.save().expect("full save");

        let saved = std::fs::read_to_string(&path).unwrap();
        let (mut app, mut config) = launch(&saved);
        assert!(!app.current_provider_is_chosen(), "{saved}");
        let mut engine = mock_engine_handle();
        save_another_key_and_fail_to_switch(&mut app, &mut engine.handle, &mut config).await;
        assert_eq!(last_notice(&app).body, "");
    });
}

#[test]
fn a_switch_undone_by_a_rejected_key_names_only_a_chosen_provider() {
    on_a_large_stack(|| async {
        for (document, summary, receipt) in [
            (
                TEMPLATE_CONFIG,
                "Connected: OpenRouter",
                "Could not switch to openrouter",
            ),
            (
                DEEPSEEK_CONFIG,
                "Provider switched: deepseek → openrouter",
                "Could not switch to openrouter · You are still using deepseek.",
            ),
        ] {
            let _home = SettingsHomeGuard::new();
            let _env = choice_env_guards();
            let _key = crate::test_support::EnvVarGuard::set("DEEPSEEK_API_KEY", "fixture-key");
            let _other = crate::test_support::EnvVarGuard::set("OPENROUTER_API_KEY", "other-key");
            let (mut app, mut config) = launch(document);
            if document == DEEPSEEK_CONFIG {
                app.record_provider_choice();
            }
            let was_chosen = app.current_provider_is_chosen();
            let mut engine = mock_engine_handle();
            let target = config.test_identity_for_kind(ProviderKind::Openrouter);
            assert!(
                switch_provider(
                    &mut app,
                    &mut engine.handle,
                    &mut config,
                    target,
                    Some("deepseek/deepseek-v4-pro".to_string()),
                )
                .await
            );
            assert!(app.current_provider_is_chosen());
            let shown = app.history.iter().rev().find_map(|cell| match cell {
                HistoryCell::System { content } if content.contains("Endpoint:") => {
                    content.lines().next()
                }
                _ => None,
            });
            assert_eq!(shown, Some(summary));

            apply_engine_error_to_app(
                &mut app,
                ErrorEnvelope::fatal_auth("Authentication failed: invalid API key"),
            );
            let shown = rollback_provider_after_auth_failure(&mut app, &mut config);
            assert_eq!(shown.as_deref(), Some(receipt));
            assert_eq!(app.api_provider, ProviderKind::Deepseek);
            assert_eq!(app.current_provider_is_chosen(), was_chosen);
        }
    });
}

#[test]
fn a_refused_fallback_names_only_a_chosen_provider() {
    on_a_large_stack(|| async {
        for (document, receipt) in [
            (TEMPLATE_CONFIG, "Could not switch to zai"),
            (
                DEEPSEEK_CONFIG,
                "Could not switch to zai · You are still using deepseek.",
            ),
        ] {
            let _home = SettingsHomeGuard::new();
            let _env = choice_env_guards();
            let _key = crate::test_support::EnvVarGuard::set("DEEPSEEK_API_KEY", "fixture-key");
            let _other = crate::test_support::EnvVarGuard::set("ZAI_API_KEY", "other-key");
            let (mut app, mut config) = launch(document);
            if document == DEEPSEEK_CONFIG {
                app.record_provider_choice();
            }
            let zai = config.test_identity_for_kind(ProviderKind::Zai);
            config
                .set_provider_base_url_override(&zai, Some(REFUSED_ENDPOINT.to_string()))
                .expect("Z.ai address");
            let rollback = ProviderFallbackRollback {
                identity: app.provider_identity.clone().expect("launch identity"),
                chain: app.provider_chain.clone(),
            };
            app.set_provider_identity_record(zai);
            let mut engine = mock_engine_handle();
            apply_provider_fallback_switch(&mut app, &mut engine.handle, &mut config, rollback)
                .await;
            assert_eq!(app.api_provider, ProviderKind::Deepseek);
            let shown = app.route_receipt().expect("fallback receipt");
            assert_eq!(shown.text, receipt);
        }
    });
}

#[tokio::test]
async fn a_failed_first_switch_never_says_a_model_is_in_use() {
    let _home = SettingsHomeGuard::new();
    let _openrouter = crate::test_support::EnvVarGuard::remove("OPENROUTER_API_KEY");
    let _deepseek = crate::test_support::EnvVarGuard::remove("DEEPSEEK_API_KEY");
    for resolved in [true, false] {
        let mut app = create_test_app();
        app.onboarding_needs_api_key = true;
        if !resolved {
            app.provider_identity = None;
        }
        let mut engine = mock_engine_handle();
        let mut config = Config::default();
        let target = config.test_identity_for_kind(ProviderKind::Openrouter);
        let model =
            codewhale_config::catalog::reviewed::constants::OPENROUTER_NEMOTRON_3_ULTRA_MODEL;
        let switched = switch_provider(
            &mut app,
            &mut engine.handle,
            &mut config,
            target,
            Some(model.to_string()),
        )
        .await;
        assert!(!switched);
        let notice = last_notice(&app);
        assert_eq!(notice.title, "Could not switch to openrouter");
        assert_eq!(notice.body, "");
    }
}

#[test]
fn a_failed_sign_in_keeps_the_reason_in_the_conversation_and_a_short_toast() {
    let _home = SettingsHomeGuard::new();
    let _key = crate::test_support::EnvVarGuard::remove("DEEPSEEK_API_KEY");
    let config = keyed_config();
    let mut app = connected_app(&config);
    super::super::event_loop::show_sign_in_failure(
        &mut app,
        &config,
        "xAI",
        "device code expired".to_string(),
    );
    let toast = app.status_toasts.back().expect("sign-in toast");
    assert_eq!(toast.text, "xAI sign-in failed");
    assert_eq!(toast.level, StatusToastLevel::Error);
    let notice = last_notice(&app);
    assert_eq!(notice.kind, NoticeKind::Error);
    assert_eq!(notice.title, "xAI sign-in failed");
    assert_eq!(notice.body, "Your model choice has not changed.");
    assert_eq!(notice.detail, "device code expired");
}

#[tokio::test]
async fn a_sign_in_that_cannot_be_saved_is_an_error_notice() {
    let config_env = ConfigPathEnvGuard::new();
    let _key = crate::test_support::EnvVarGuard::remove("DEEPSEEK_API_KEY");
    let mut app = create_test_app();
    app.config_path = Some(config_env.config_path());
    app.onboarding_needs_api_key = true;
    let mut engine = mock_engine_handle();
    let mut config = Config::default();
    let pending = codewhale_runtime::oauth::pending_login_for_test(
        codewhale_runtime::oauth::OAuthProvider::Xai,
        "",
        "fixture-refresh",
    );
    let switched = apply_codewhale_owned_xai_login(
        &mut app,
        &mut engine.handle,
        &mut config,
        pending,
        "fixture xAI login complete",
    )
    .await;
    assert!(!switched);
    let notice = last_notice(&app);
    assert_eq!(notice.kind, NoticeKind::Error);
    assert_eq!(notice.title, "xAI sign-in failed");
    assert_eq!(notice.body, "");
    assert!(!notice.detail.is_empty());
    let receipt = app.route_receipt().expect("the setup screen says why");
    assert_eq!(receipt.text, format!("{}\n{}", notice.title, notice.detail));
}

#[tokio::test]
async fn disabling_prompt_suggestion_preserves_the_local_example() {
    let mut backend = ColorCompatBackend::new(
        std::io::stdout(),
        codewhale_palette::ColorDepth::Monochrome,
        codewhale_palette::PaletteMode::Dark,
    );
    backend.set_terminal_size(ratatui::layout::Size::new(80, 24));
    let mut terminal = Terminal::new(backend).unwrap();
    let mut engine = mock_engine_handle();
    let mut config = Config::default();
    let mut app = create_test_app();
    app.prediction.offer("/fleet Review these changes");
    apply_command_result(
        &mut terminal,
        &mut app,
        &mut engine.handle,
        &mut config,
        commands::CommandResult::action(AppAction::UpdatePromptSuggestion { enabled: false }),
    )
    .await
    .unwrap();
    assert!(!config.prompt_suggestion_enabled());
    assert_eq!(
        app.prediction.offered(),
        Some("/fleet Review these changes")
    );
}

#[tokio::test]
async fn command_results_reach_the_conversation_as_the_right_kind() {
    let mut backend = ColorCompatBackend::new(
        std::io::stdout(),
        codewhale_palette::ColorDepth::Monochrome,
        codewhale_palette::PaletteMode::Dark,
    );
    backend.set_terminal_size(ratatui::layout::Size::new(80, 24));
    let mut terminal = Terminal::new(backend).unwrap();
    let mut engine = mock_engine_handle();
    let mut config = Config::default();
    let plugin = AppAction::RunExtensionCommand {
        command: plugin_command(),
        name: "tidy".to_string(),
        input: String::new(),
    };
    for (result, title) in [
        (
            commands::CommandResult::error("No such file"),
            Some("No such file"),
        ),
        (
            commands::CommandResult::action(plugin),
            Some("/tidy (extension:missing): "),
        ),
        (commands::CommandResult::message("Saved"), None),
    ] {
        let mut app = create_test_app();
        app.history.clear();
        app.resync_history_revisions();
        apply_command_result(
            &mut terminal,
            &mut app,
            &mut engine.handle,
            &mut config,
            result,
        )
        .await
        .unwrap();
        assert_eq!(app.history.len(), 1, "{:?}", app.history);
        match title {
            Some(title) => {
                let notice = last_notice(&app);
                assert_eq!(notice.kind, NoticeKind::Error);
                assert!(notice.title.starts_with(title), "{notice:?}");
                assert!(!notice.source_text().contains("Error:"), "{notice:?}");
            }
            None => assert!(matches!(
                &app.history[0],
                HistoryCell::System { content } if content == "Saved"
            )),
        }
    }
}

#[tokio::test]
async fn slash_compact_leaves_only_the_completed_receipt() {
    let mut backend = ColorCompatBackend::new(
        std::io::stdout(),
        codewhale_palette::ColorDepth::Monochrome,
        codewhale_palette::PaletteMode::Dark,
    );
    backend.set_terminal_size(ratatui::layout::Size::new(80, 24));
    let mut terminal = Terminal::new(backend).unwrap();
    for (input, focus) in [("/compact", None), ("/compact tides", Some("tides"))] {
        let mut app = create_test_app();
        let mut engine = mock_engine_handle();
        let mut config = configure_manual_compaction_test_route(&mut app);
        let before = app.history.len();
        let result = commands::execute_with_config(input, &mut app, &config);
        apply_command_result(
            &mut terminal,
            &mut app,
            &mut engine.handle,
            &mut config,
            result,
        )
        .await
        .unwrap();
        let codewhale_engine::core::ops::Op::CompactContext { id, compaction, .. } =
            engine.rx_op.try_recv().expect("compact request")
        else {
            panic!("expected a compact request");
        };
        assert_eq!(compaction.focus.as_deref(), focus);
        apply_compaction_started(&mut app, id.clone(), false);
        assert_eq!(app.history.len(), before);
        apply_compaction_completed(
            &mut app,
            &id,
            false,
            "6 → 3 messages".into(),
            Some(6),
            Some(3),
            Some("tide observations".into()),
        );
        assert_eq!(app.history.len(), before + 1);
        assert_eq!(last_notice(&app).compaction_id(), Some(id.as_str()));
    }
}

#[test]
fn details_open_a_visible_tool_before_a_failure_notice() {
    let failure = |title: &str| HistoryCell::Notice(NoticeCell::new(NoticeKind::Error, title, ""));
    let tool = HistoryCell::Tool(ToolCell::Generic(GenericToolCell {
        name: "exec_shell".to_string(),
        status: ToolStatus::Success,
        input_summary: Some("command: true".to_string()),
        output: Some("ok".to_string()),
        prompts: None,
        spillover_path: None,
        output_summary: None,
        is_diff: false,
    }));
    for (history, expected) in [
        (vec![failure("first"), tool.clone()], 1),
        (vec![tool, failure("second")], 0),
        (vec![failure("only")], 0),
    ] {
        let mut app = create_test_app();
        app.history = history;
        app.resync_history_revisions();
        app.viewport.transcript_cache.ensure(
            &app.history,
            &app.history_revisions,
            80,
            app.transcript_render_options(),
        );
        app.viewport.last_transcript_top = 0;
        app.viewport.last_transcript_visible = app.viewport.transcript_cache.total_lines();
        assert_eq!(detail_target_cell_index(&app), Some(expected));
    }
}

#[test]
fn a_restored_queue_is_reviewed_with_its_command_not_enter() {
    let mut app = create_test_app();
    app.queued_messages
        .push_back(crate::tui::app::QueuedMessage::new(
            "from an earlier session".to_string(),
            None,
        ));
    app.held_restored_queue = 1;
    keep_unsent_message_for_connect(
        &mut app,
        crate::tui::app::QueuedMessage::new("new question".to_string(), None),
        "DeepSeek API key not found",
    );
    assert_eq!(app.input, "new question");
    assert_eq!(app.queued_messages.len(), 1);
    assert!(!last_notice(&app).hint.contains("Enter"));

    let restored = tr(Locale::En, MessageId::QueueRestoredFromPreviousSession);
    assert!(restored.contains("/queue"), "{restored}");
    assert!(
        restored.contains("Enter on an empty prompt sends"),
        "{restored}"
    );
}

#[test]
fn a_rejected_key_keeps_its_saved_code_and_its_exported_failure() {
    let mut app = create_test_app();
    reject_key(&mut app);
    super::super::event_loop::present_turn_failure(
        &mut app,
        codewhale_engine::core::events::TurnOutcomeStatus::Failed,
        Some("Authentication failed: invalid API key"),
    );

    assert_eq!(app.session_turn_outcomes.len(), 1);
    assert_eq!(
        app.session_turn_outcomes[0].code.as_deref(),
        Some(codewhale_error_taxonomy::CREDENTIAL_REJECTED_UNSENT_CODE)
    );
    assert!(app.api_messages.is_empty());

    let mut bundle = app.command_contexts();
    let mut parts = bundle.parts();
    let projection = parts
        .export
        .as_mut()
        .expect("export facet")
        .conversation_projection();
    let TranscriptProjection::HistoryFallback(entries) = &projection.transcript else {
        panic!("history fallback expected");
    };
    assert!(
        entries.iter().any(|entry| matches!(
            entry,
            HistoryEntry::Sanitized { body, .. } if body.contains("Authentication failed")
        )),
        "the failure is exported"
    );
    assert!(
        entries.iter().any(|entry| matches!(
            entry,
            HistoryEntry::Literal { body, .. } if body == "[internal context omitted]"
        )),
        "the notice is left out like other app notes"
    );
}

#[test]
fn dragging_over_a_wrapped_notice_copies_the_original_text() {
    let path = "/Users/someone/projects/a-very-long-folder-name/with/more/settings.toml";
    let mut app = create_test_app();
    app.history = vec![HistoryCell::Notice(NoticeCell::new(
        NoticeKind::Error,
        "Could not read the settings file",
        format!("This account cannot open {path} right now."),
    ))];
    app.resync_history_revisions();
    let width = 40u16;
    app.viewport.transcript_cache.ensure(
        &app.history,
        &app.history_revisions,
        width,
        app.transcript_render_options(),
    );
    let rows = app.viewport.transcript_cache.total_lines();
    assert!(rows > 3, "the notice wraps");
    app.viewport.transcript_selection.anchor = Some(TranscriptSelectionPoint {
        line_index: 0,
        column: 0,
    });
    app.viewport.transcript_selection.head = Some(TranscriptSelectionPoint {
        line_index: rows - 1,
        column: usize::from(width),
    });
    let copied = selection_to_text(&app).expect("selection yields text");
    assert_eq!(
        copied.trim_end(),
        format!("Could not read the settings file\nThis account cannot open {path} right now.")
    );
}
