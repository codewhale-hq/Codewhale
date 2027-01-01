use super::*;
use crate::tui::account_login::ConnectionChoice;

const QUESTION: &str = "How do you want to connect a model?";

fn app_with_nothing_chosen() -> App {
    let mut app = create_test_app();
    app.ui_locale = codewhale_localization::Locale::En;
    app.onboarding = OnboardingState::None;
    app.onboarding_needs_api_key = true;
    app.onboarding_missing_key_recovery = false;
    app.startup_route_configured = false;
    app.route_was_in_use = false;
    app.api_key_env_only = false;
    app.offline_mode = false;
    app
}

fn screen(app: &App) -> String {
    let area = ratatui::layout::Rect::new(0, 0, 120, 36);
    let mut buf = ratatui::buffer::Buffer::empty(area);
    app.view_stack.render(area, &mut buf);
    buf.content.iter().map(|cell| cell.symbol()).collect()
}

#[tokio::test]
async fn provider_and_f3_ask_how_to_connect_until_a_route_is_chosen() {
    let engine = mock_engine_handle();
    let config = Config::default();

    let mut app = app_with_nothing_chosen();
    open_provider_entry(&mut app, &config, &engine.handle).await;
    assert_eq!(app.view_stack.top_kind(), Some(ModalKind::AccountLogin));
    assert_eq!(app.onboarding, OnboardingState::Provider);
    let text = screen(&app);
    for expected in [
        QUESTION,
        "Sign in to Codewhale",
        "Sign in to ChatGPT / Codex",
        "Sign in to xAI / Grok",
        "Show more providers",
        "Other agents",
        "Use a model on this computer",
    ] {
        assert!(text.contains(expected), "{expected}: {text}");
    }

    let chosen: [fn(&mut App); 5] = [
        |app| app.route_was_in_use = true,
        |app| app.startup_route_configured = true,
        |app| app.api_key_env_only = true,
        |app| app.onboarding_needs_api_key = false,
        |app| app.offline_mode = true,
    ];
    for choose in chosen {
        let mut app = app_with_nothing_chosen();
        choose(&mut app);
        assert!(!ask_for_first_connection(&mut app));
        assert!(app.view_stack.is_empty());
        open_provider_entry(&mut app, &config, &engine.handle).await;
        assert_eq!(app.view_stack.top_kind(), Some(ModalKind::ProviderPicker));
    }
}

#[tokio::test]
async fn each_answer_opens_its_own_list_and_esc_goes_home() {
    let engine = mock_engine_handle();
    let config = Config::default();
    for (choice, title) in [
        (ConnectionChoice::Existing, "Choose your model provider"),
        (ConnectionChoice::Local, "Choose a model on this computer"),
    ] {
        let mut app = app_with_nothing_chosen();
        app.launch.visible = true;
        app.input = "explain this folder".to_string();
        apply_connection_choice(&mut app, &config, &engine.handle, Some(choice)).await;
        assert_eq!(app.view_stack.top_kind(), Some(ModalKind::ProviderPicker));
        assert_eq!(app.onboarding, OnboardingState::Provider);
        let text = screen(&app);
        assert!(text.contains(title), "{text}");

        app.view_stack.pop();
        apply_connection_choice(&mut app, &config, &engine.handle, None).await;
        assert_eq!(app.onboarding, OnboardingState::None);
        assert!(app.launch.visible);
        assert_eq!(app.input, "explain this folder");
    }

    let mut app = app_with_nothing_chosen();
    apply_connection_choice(
        &mut app,
        &config,
        &engine.handle,
        Some(ConnectionChoice::Offline),
    )
    .await;
    assert!(app.offline_mode);
    assert!(app.onboarding_explore_offline);
    assert!(app.view_stack.is_empty());
}

fn terminal() -> AppTerminal {
    Terminal::with_options(
        ColorCompatBackend::new(
            std::io::stdout(),
            codewhale_palette::ColorDepth::TrueColor,
            codewhale_palette::PaletteMode::Dark,
        ),
        ratatui::TerminalOptions {
            viewport: ratatui::Viewport::Fixed(ratatui::layout::Rect::new(0, 0, 120, 36)),
        },
    )
    .expect("fixed terminal")
}

async fn press(app: &mut App, config: &mut Config, engine: &mut EngineHandle, key: KeyEvent) {
    let events = app.view_stack.handle_key(key);
    Box::pin(handle_view_events(
        &mut terminal(),
        app,
        config,
        engine,
        events,
    ))
    .await
    .expect("view events");
}

fn plain(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn dissolved_home(mut app: App) -> App {
    app.launch.visible = true;
    app.launch.return_to_session = false;
    app.launch.dissolve_card(app.ambient_clock_ms);
    app.input = "explain this folder".to_string();
    app
}

fn assert_home_with_draft(app: &App, exit: &str) {
    assert!(app.view_stack.is_empty(), "{exit}");
    assert_eq!(app.onboarding, OnboardingState::None, "{exit}");
    assert!(app.launch.visible, "{exit}");
    assert_eq!(app.launch.dissolve_started_ms, None, "{exit}");
    assert_eq!(app.input, "explain this folder", "{exit}");
}

#[tokio::test]
async fn every_way_out_of_setup_paints_home_again_and_keeps_the_draft() {
    let _home = SettingsHomeGuard::new();
    let mut engine = mock_engine_handle();
    let mut config = Config::default();
    let offline = KeyEvent::new(KeyCode::Char('o'), KeyModifiers::CONTROL);

    for (exit, rows_down, last) in [
        ("Esc on the question", None, plain(KeyCode::Esc)),
        ("Ctrl+O on the question", None, offline),
        ("Esc on the provider list", Some(2), plain(KeyCode::Esc)),
        ("Esc on the local list", Some(4), plain(KeyCode::Esc)),
    ] {
        let mut app = dissolved_home(app_with_nothing_chosen());
        open_connection_question(&mut app);
        if let Some(rows) = rows_down {
            for _ in 0..rows {
                press(
                    &mut app,
                    &mut config,
                    &mut engine.handle,
                    plain(KeyCode::Down),
                )
                .await;
            }
            press(
                &mut app,
                &mut config,
                &mut engine.handle,
                plain(KeyCode::Enter),
            )
            .await;
            assert_eq!(
                app.view_stack.top_kind(),
                Some(ModalKind::ProviderPicker),
                "{exit}"
            );
        }
        press(&mut app, &mut config, &mut engine.handle, last).await;
        if app.offline_mode {
            app.finish_onboarding_without_feature_intro();
        }
        assert_home_with_draft(&app, exit);
    }

    let mut app = app_with_nothing_chosen();
    app.route_was_in_use = true;
    let mut app = dissolved_home(app);
    open_provider_entry(&mut app, &config, &engine.handle).await;
    press(
        &mut app,
        &mut config,
        &mut engine.handle,
        plain(KeyCode::Esc),
    )
    .await;
    assert_home_with_draft(&app, "Esc on the list of a route in use");
}

#[tokio::test]
async fn first_connection_shortcuts_never_apply_a_route_on_open() {
    let _home = SettingsHomeGuard::new();
    let mut engine = mock_engine_handle();
    let mut config = Config::default();
    for (index, title) in [
        (0, "ChatGPT"),
        (1, "xAI"),
        (2, "Choose your model provider"),
        (3, "Other agents"),
    ] {
        let mut app = dissolved_home(app_with_nothing_chosen());
        let before = (app.api_provider, app.model.clone());
        open_connection_question(&mut app);
        for _ in 0..index {
            press(
                &mut app,
                &mut config,
                &mut engine.handle,
                plain(KeyCode::Down),
            )
            .await;
        }
        press(
            &mut app,
            &mut config,
            &mut engine.handle,
            plain(KeyCode::Enter),
        )
        .await;
        let text = screen(&app);
        assert!(text.contains(title), "{text}");
        assert_eq!((app.api_provider, app.model.clone()), before);
        assert_eq!(app.input, "explain this folder");
        assert!(app.needs_first_connection());
        if index == 3 {
            assert!(app.view_stack.top_model_picker().unwrap().agents_only());
            press(
                &mut app,
                &mut config,
                &mut engine.handle,
                plain(KeyCode::Esc),
            )
            .await;
            assert_home_with_draft(&app, "Other agents");
        }
    }
}

#[tokio::test]
async fn esc_from_connect_goes_home_only_when_setup_began_there() {
    let _home = SettingsHomeGuard::new();
    let mut engine = mock_engine_handle();
    let mut config = Config::default();
    for (from_home, offline, returns) in [
        (true, false, true),
        (false, false, false),
        (true, true, false),
        (false, true, false),
    ] {
        let mut app = app_with_nothing_chosen();
        app.launch.visible = false;
        app.history.clear();
        app.offline_mode = offline;
        app.setup_opened_from_home = from_home;
        open_connection_question(&mut app);
        press(
            &mut app,
            &mut config,
            &mut engine.handle,
            plain(KeyCode::Esc),
        )
        .await;
        assert_eq!(
            app.launch.visible, returns,
            "from home: {from_home}, offline: {offline}"
        );
        assert!(!app.setup_opened_from_home);
    }
}

#[tokio::test]
async fn a_lost_deepseek_key_leads_back_to_deepseek() {
    let _home = SettingsHomeGuard::new();
    let _key = crate::test_support::EnvVarGuard::remove("DEEPSEEK_API_KEY");
    let mut engine = mock_engine_handle();
    let mut config: Config = toml::from_str(&format!(
        "default_text_model = \"{}\"\nauth_mode = \"api_key\"\n",
        codewhale_config::descriptors::defaults::DEFAULT_TEXT_MODEL
    ))
    .expect("old config with a saved key");
    let mut app = app_with_nothing_chosen();
    app.startup_route_configured =
        codewhale_engine::route_choice::startup_route_configured(&config);
    app.launch.visible = false;

    keep_unsent_message_for_connect(
        &mut app,
        crate::tui::app::QueuedMessage::new("hello".to_string(), None),
        "DeepSeek API key not found",
    );
    assert!(app.onboarding_recovers_configured_route());
    open_model_connection_setup(&mut app, &config, &engine.handle, true).await;
    assert_eq!(app.view_stack.top_kind(), Some(ModalKind::ProviderPicker));
    press(
        &mut app,
        &mut config,
        &mut engine.handle,
        plain(KeyCode::Esc),
    )
    .await;
    assert_eq!(
        app.provider_picker_memory
            .as_ref()
            .and_then(|memory| memory.selected_provider_id.as_deref()),
        Some("deepseek")
    );
    assert_eq!(app.input, "hello");
}

#[tokio::test]
async fn a_first_connection_never_names_the_built_in_default() {
    let _home = SettingsHomeGuard::new();
    let _live = codewhale_engine::provider_lake::lock_live_snapshot();
    codewhale_engine::provider_catalog_live::reset_cache_for_test();
    codewhale_engine::provider_lake::clear_live_snapshot();
    let mut engine = mock_engine_handle();
    let mut config = Config::default();
    let mut app = app_with_nothing_chosen();
    let ollama = config.test_identity_for_kind(ProviderKind::Ollama);
    let last_message = |app: &App| {
        app.history
            .iter()
            .rev()
            .find_map(|cell| match cell {
                HistoryCell::System { content } => Some(content.clone()),
                HistoryCell::Notice(notice) => Some(format!("{notice:?}")),
                _ => None,
            })
            .expect("message")
    };

    for on_home in [true, false] {
        app.launch.visible = on_home;
        app.launch.return_to_session = false;
        app.history.clear();
        assert!(
            !switch_provider(
                &mut app,
                &mut engine.handle,
                &mut config,
                ollama.clone(),
                None
            )
            .await
        );
        let failed = if on_home {
            assert!(app.history.is_empty(), "the first screen must come back");
            app.route_receipt().expect("notice").text.clone()
        } else {
            last_message(&app)
        };
        assert!(
            failed.contains(app.tr(MessageId::OllamaNotAnswering).as_ref()),
            "{failed}"
        );
        assert!(!failed.contains("deepseek"), "{failed}");
    }

    let base_url = config.base_url_for_route(&ollama);
    let ticket = codewhale_engine::provider_catalog_live::begin_refresh_for_identity(
        ProviderKind::Ollama,
        "ollama",
        &base_url,
    );
    codewhale_engine::provider_catalog_live::record_success_if_current(
        &ticket,
        codewhale_engine::client::ollama_catalog::ollama_catalog_delta(
            "ollama",
            &base_url,
            &["fixture-local:tag".to_string()],
            &std::collections::HashMap::new(),
            None,
        ),
    );
    assert!(switch_provider(&mut app, &mut engine.handle, &mut config, ollama, None).await);
    let connected = last_message(&app);
    assert!(connected.starts_with("Connected: Ollama"), "{connected}");
    assert!(
        connected.contains("Model: fixture-local:tag"),
        "{connected}"
    );
    assert!(!connected.contains("deepseek"), "{connected}");
    codewhale_engine::provider_catalog_live::reset_cache_for_test();
    codewhale_engine::provider_lake::clear_live_snapshot();
}
