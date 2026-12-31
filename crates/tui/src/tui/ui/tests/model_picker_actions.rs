//! #6500: the model picker's Ctrl+P / Ctrl+F / Shift+D after a search, driven through the
//! open view stack, the event handler, disk, and the rendered picker.

use super::*;
use crate::tui::model_picker::ModelPickerView;
use crate::tui::ui::handlers::{toggle_model_picker_fleet, toggle_model_picker_pin};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{buffer::Buffer, layout::Rect};

/// An app on a keyed DeepSeek route with `/model` open, under a temp home.
#[cfg(test)]
fn app_with_open_picker(root: &std::path::Path) -> (App, Config) {
    app_with_open_picker_on(root, ProviderKind::Deepseek)
}

fn app_with_open_picker_on(root: &std::path::Path, provider: ProviderKind) -> (App, Config) {
    let workspace = root.join("workspace");
    std::fs::create_dir_all(&workspace).unwrap();
    let mut config = Config::default();
    if provider != ProviderKind::Deepseek {
        config.provider = Some(provider.as_str().to_string());
    }
    config
        .set_provider_api_key_override(
            &config.test_identity_for_kind(provider),
            Some("fixture-key".into()),
        )
        .unwrap();
    let mut app = App::new(
        crate::tui::test_support::test_tui_options(&workspace),
        &config,
    );
    app.workspace = workspace;
    let picker = ModelPickerView::new(&app, &config);
    app.view_stack.push(picker);
    (app, config)
}

fn type_query(app: &mut App, query: &str) {
    for ch in query.chars() {
        let events = app
            .view_stack
            .handle_key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE));
        assert!(events.is_empty(), "typing {ch:?} emitted {events:?}");
    }
}

fn shifted(ch: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(ch), KeyModifiers::SHIFT)
}

fn ctrl(ch: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(ch), KeyModifiers::CONTROL)
}

fn render_picker(app: &mut App) -> String {
    assert_eq!(app.view_stack.top_kind(), Some(ModalKind::ModelPicker));
    let view = app.view_stack.pop().unwrap();
    let area = Rect::new(0, 0, 140, 40);
    let mut buf = Buffer::empty(area);
    view.render(area, &mut buf);
    app.view_stack.push_boxed(view);
    (0..area.height)
        .map(|y| {
            (0..area.width)
                .map(|x| buf[(x, y)].symbol())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The highlighted picker row, which must be the one that lists `model`.
fn row_line<'a>(screen: &'a str, model: &str) -> &'a str {
    screen
        .lines()
        .find(|line| line.contains(codewhale_ratatui::glyphs::USER) && line.contains(model))
        .unwrap_or_else(|| panic!("no row for {model}:\n{screen}"))
}

fn render_keys(app: &mut App) -> String {
    let question = KeyEvent::new(KeyCode::Char('?'), KeyModifiers::NONE);
    assert!(app.view_stack.handle_key(question).is_empty());
    let screen = render_picker(app);
    assert!(app.view_stack.handle_key(question).is_empty());
    screen
}

#[test]
fn ctrl_p_after_a_search_pins_the_highlighted_row_and_says_so_in_the_picker() {
    let _lock = crate::test_support::lock_test_env();
    let root = tempfile::tempdir().unwrap();
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path().join("home"));
    let (mut app, config) = app_with_open_picker(root.path());
    let model = app.model.clone();
    type_query(&mut app, &model);

    let events = app.view_stack.handle_key(ctrl('p'));
    let [
        ViewEvent::ModelPickerTogglePin {
            provider,
            provider_id,
            model: picked,
        },
    ] = events.as_slice()
    else {
        panic!("Ctrl+P while searching must pin the highlighted row, got {events:?}");
    };
    assert_eq!(picked, &model);
    let provider_key = provider_id
        .clone()
        .unwrap_or_else(|| provider.as_str().to_string());
    toggle_model_picker_pin(&mut app, &config, &provider_key, picked);

    let saved = codewhale_runtime::settings::Settings::load_persisted().unwrap();
    assert!(
        saved
            .pinned_models
            .iter()
            .any(|pin| pin.provider == provider_key && pin.model == model),
        "pin not persisted: {:?}",
        saved.pinned_models
    );
    let screen = render_picker(&mut app);
    assert!(
        screen.contains(&format!("Pinned {provider_key}/{model}")),
        "receipt must be visible inside the picker:\n{screen}"
    );
    assert!(
        row_line(&screen, &model).contains("In use · pinned"),
        "row must carry its pin:\n{screen}"
    );
    assert!(
        screen.contains(&format!("{model}▏")) && !screen.contains(&format!("{model}P")),
        "Ctrl+P must not become query text:\n{screen}"
    );

    // The same chord on the same row unpins it, on disk and on screen.
    let events = app.view_stack.handle_key(ctrl('p'));
    assert!(matches!(
        events.as_slice(),
        [ViewEvent::ModelPickerTogglePin { model: again, .. }] if again == &model
    ));
    toggle_model_picker_pin(&mut app, &config, &provider_key, &model);
    let saved = codewhale_runtime::settings::Settings::load_persisted().unwrap();
    assert!(saved.pinned_models.is_empty(), "{:?}", saved.pinned_models);
    let screen = render_picker(&mut app);
    assert!(
        screen.contains(&format!("Unpinned {provider_key}/{model}")),
        "{screen}"
    );
    assert!(!row_line(&screen, &model).contains("pinned"), "{screen}");
}

#[test]
fn ctrl_f_after_a_search_adds_the_highlighted_row_to_fleet_and_says_so_in_the_picker() {
    let _lock = crate::test_support::lock_test_env();
    let root = tempfile::tempdir().unwrap();
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path().join("home"));
    let (mut app, config) = app_with_open_picker(root.path());
    let model = app.model.clone();
    type_query(&mut app, &model);

    let events = app.view_stack.handle_key(ctrl('f'));
    let [
        ViewEvent::ModelPickerToggleFleet {
            provider,
            provider_id,
            model: picked,
        },
    ] = events.as_slice()
    else {
        panic!("Ctrl+F while searching must toggle Fleet for the highlighted row, got {events:?}");
    };
    assert_eq!(picked, &model);
    let provider_key = provider_id
        .clone()
        .unwrap_or_else(|| provider.as_str().to_string());
    toggle_model_picker_fleet(&mut app, &config, &provider_key, picked);

    let fleet = codewhale_engine::fleet::members::fleet_models(&app.workspace).unwrap();
    assert!(
        fleet
            .iter()
            .any(|member| member.matches(&provider_key, &model)),
        "route not in the selected fleet: {fleet:?}"
    );
    assert!(app.fleet_roster_stale, "the engine roster must be resynced");
    let screen = render_picker(&mut app);
    assert!(
        screen.contains(&format!("{provider_key}/{model}")),
        "receipt must be visible inside the picker:\n{screen}"
    );
    assert!(
        row_line(&screen, &model).contains("In use · fleet"),
        "row must carry its Fleet membership:\n{screen}"
    );

    // Toggling again removes the shortlist row it added.
    let events = app.view_stack.handle_key(ctrl('f'));
    assert!(matches!(
        events.as_slice(),
        [ViewEvent::ModelPickerToggleFleet { model: again, .. }] if again == &model
    ));
    toggle_model_picker_fleet(&mut app, &config, &provider_key, &model);
    let fleet = codewhale_engine::fleet::members::fleet_models(&app.workspace).unwrap();
    assert!(
        !fleet
            .iter()
            .any(|member| member.matches(&provider_key, &model)),
        "{fleet:?}"
    );
    let screen = render_picker(&mut app);
    assert!(!row_line(&screen, &model).contains("fleet"), "{screen}");
}

#[test]
fn shift_d_while_searching_is_query_text_not_a_provider_auth_detour() {
    let _lock = crate::test_support::lock_test_env();
    let root = tempfile::tempdir().unwrap();
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path().join("home"));
    let (mut app, _config) = app_with_open_picker(root.path());
    let model = app.model.clone();
    type_query(&mut app, &model);
    let keys = render_keys(&mut app);
    assert!(
        !keys.contains("Shift+D") && keys.contains("Alt+D") | keys.contains("⌥D"),
        "Shift+D is not listed while it would be query text:\n{keys}"
    );

    let events = app.view_stack.handle_key(shifted('D'));
    assert!(
        events.is_empty(),
        "⇧D mid-search used to emit a lock explanation / auth hand-off: {events:?}"
    );
    assert_eq!(app.view_stack.top_kind(), Some(ModalKind::ModelPicker));
    assert!(render_picker(&mut app).contains(&format!("{model}D▏")));
}

/// #6523 review: a failed mutation renders in the theme's failure slot, not
/// warning ink, and success in the outcome slot — the typed toast level is
/// carried into the picker's receipt.
#[test]
fn picker_receipt_renders_its_semantic_level_through_the_palette() {
    let _lock = crate::test_support::lock_test_env();
    let root = tempfile::tempdir().unwrap();
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path().join("home"));
    let (mut app, config) = app_with_open_picker(root.path());
    let theme = app.ui_theme;

    let receipt_fg = |app: &mut App, text: &str| {
        let view = app.view_stack.pop().unwrap();
        let area = Rect::new(0, 0, 140, 40);
        let mut buf = Buffer::empty(area);
        view.render(area, &mut buf);
        app.view_stack.push_boxed(view);
        let first = text.chars().next().unwrap().to_string();
        (0..area.height)
            .find_map(|y| {
                let line: String = (0..area.width).map(|x| buf[(x, y)].symbol()).collect();
                let col = line.find(text)?;
                let x = line[..col].chars().count() as u16;
                assert_eq!(buf[(x, y)].symbol(), first);
                Some(buf[(x, y)].fg)
            })
            .unwrap_or_else(|| panic!("receipt {text:?} not rendered"))
    };

    let failure = "reorder refused";
    super::super::handlers::refresh_open_model_picker(
        &mut app,
        &config,
        Some((
            failure.to_string(),
            crate::tui::app::StatusToastLevel::Error,
        )),
    );
    assert_eq!(receipt_fg(&mut app, failure), theme.error_fg);

    let success = "order saved";
    super::super::handlers::refresh_open_model_picker(
        &mut app,
        &config,
        Some((
            success.to_string(),
            crate::tui::app::StatusToastLevel::Success,
        )),
    );
    let shown = receipt_fg(&mut app, success);
    assert_ne!(shown, theme.error_fg);
    assert_ne!(shown, theme.status_warning);
}

/// #6523 review: while searching, Shift+P / Shift+F are query text and
/// Ctrl+P / Ctrl+F are listed for a highlighted catalog route; with no
/// highlighted route (a custom model id) neither is listed.
#[test]
fn pin_and_fleet_hints_hide_when_no_catalog_route_is_highlighted() {
    let _lock = crate::test_support::lock_test_env();
    let root = tempfile::tempdir().unwrap();
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path().join("home"));
    let (mut app, _config) = app_with_open_picker(root.path());
    let model = app.model.clone();
    type_query(&mut app, &model);
    let screen = render_keys(&mut app);
    assert!(
        screen.contains("Ctrl+P") && screen.contains("Ctrl+F"),
        "a highlighted route offers its verbs:\n{screen}"
    );
    assert!(
        !screen.contains("Shift+P") && !screen.contains("Shift+F"),
        "shifted letters are query text while searching:\n{screen}"
    );

    let mut app_custom = {
        let (app, _config) = app_with_open_picker(root.path());
        app
    };
    type_query(&mut app_custom, "zz-no-such-model-xyz");
    let screen = render_keys(&mut app_custom);
    assert!(
        !screen.contains("Ctrl+P") && !screen.contains("Ctrl+F"),
        "no highlighted route, no Pin/Fleet hints:\n{screen}"
    );
    let events = app_custom.view_stack.handle_key(ctrl('p'));
    assert!(events.is_empty(), "{events:?}");
}

fn publish_new_model(provider: &str, model: &str) {
    let list = serde_json::json!({
        "models": {},
        "providers": { provider: { "id": provider, "models": { model: {
            "id": model,
            "modalities": { "input": ["text"], "output": ["text"] }
        }}}}
    });
    codewhale_engine::provider_lake::set_live_snapshot(
        codewhale_config::catalog::CatalogSnapshot {
            offerings: codewhale_engine::models_dev_live::offerings_from_json_for_test(
                &list.to_string(),
            )
            .expect("model list"),
        },
        codewhale_engine::provider_lake::LiveSource::ModelsDev,
    );
}

#[test]
fn an_open_picker_gains_a_new_model_and_keeps_the_highlight_and_session_model() {
    let _lock = crate::test_support::lock_test_env();
    let _live = codewhale_engine::provider_lake::lock_live_snapshot();
    codewhale_engine::provider_lake::clear_live_snapshot();
    let root = tempfile::tempdir().unwrap();
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path().join("home"));
    let _offline = crate::test_support::EnvVarGuard::set(
        codewhale_engine::models_dev_live::ENV_DISABLE_FETCH,
        "1",
    );
    let (mut app, config) = app_with_open_picker(root.path());
    let session_model = app.model.clone();
    let new_model = "deepseek-fixture-99";
    type_query(&mut app, new_model);
    assert!(
        app.view_stack.handle_key(ctrl('p')).is_empty(),
        "an unlisted id has no catalog route to pin"
    );
    assert!(!model_list::poll_open_model_picker(&mut app, &config));
    assert!(!model_list::poll_open_model_picker(&mut app, &config));

    publish_new_model("deepseek", new_model);

    assert!(model_list::poll_open_model_picker(&mut app, &config));
    assert!(!model_list::poll_open_model_picker(&mut app, &config));
    let events = app.view_stack.handle_key(ctrl('p'));
    assert!(
        matches!(
            events.as_slice(),
            [ViewEvent::ModelPickerTogglePin { model, .. }] if model == new_model
        ),
        "the typed id must now be the highlighted catalog row, got {events:?}"
    );
    assert_eq!(app.model, session_model);
    codewhale_engine::provider_lake::clear_live_snapshot();
}

#[test]
fn a_model_list_update_leaves_an_untouched_picker_on_the_session_model() {
    let _lock = crate::test_support::lock_test_env();
    let _live = codewhale_engine::provider_lake::lock_live_snapshot();
    codewhale_engine::provider_lake::clear_live_snapshot();
    let root = tempfile::tempdir().unwrap();
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path().join("home"));
    let _offline = crate::test_support::EnvVarGuard::set(
        codewhale_engine::models_dev_live::ENV_DISABLE_FETCH,
        "1",
    );
    let (mut app, config) = app_with_open_picker(root.path());
    let session_model = app.model.clone();
    let identity = config.test_identity_for_kind(ProviderKind::Deepseek);
    let highlighted = |app: &mut App| {
        let mut view = app.view_stack.pop().unwrap();
        let model = view
            .as_any_mut()
            .downcast_mut::<ModelPickerView>()
            .unwrap()
            .intended_model(&identity);
        app.view_stack.push_boxed(view);
        model
    };
    let before = highlighted(&mut app);
    model_list::poll_open_model_picker(&mut app, &config);

    publish_new_model("deepseek", "deepseek-fixture-99");

    assert!(model_list::poll_open_model_picker(&mut app, &config));
    assert_eq!(highlighted(&mut app), before);
    assert_eq!(app.model, session_model);
    codewhale_engine::provider_lake::clear_live_snapshot();
}

#[test]
fn a_new_model_id_can_be_typed_but_words_and_other_providers_models_cannot() {
    let _lock = crate::test_support::lock_test_env();
    let _live = codewhale_engine::provider_lake::lock_live_snapshot();
    codewhale_engine::provider_lake::clear_live_snapshot();
    let root = tempfile::tempdir().unwrap();
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path().join("home"));
    let enter = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);

    let (mut app, _config) = app_with_open_picker_on(root.path(), ProviderKind::Anthropic);
    type_query(&mut app, "claude-fixture-99");
    let events = app.view_stack.handle_key(enter);
    assert!(
        matches!(
            events.as_slice(),
            [ViewEvent::ModelPickerApplied { model, .. }] if model == "claude-fixture-99"
        ),
        "a new model of the current provider must be usable, got {events:?}"
    );

    for (provider, query) in [
        (ProviderKind::Anthropic, "zz-no-such-model"),
        (ProviderKind::Deepseek, "gpt-fixture-99"),
    ] {
        let (mut app, _config) = app_with_open_picker_on(root.path(), provider);
        type_query(&mut app, query);
        let events = app.view_stack.handle_key(enter);
        assert!(
            !events
                .iter()
                .any(|event| matches!(event, ViewEvent::ModelPickerApplied { .. })),
            "{query} is not a model of {provider:?}: {events:?}"
        );
    }
}

#[test]
fn a_new_model_id_stays_available_below_longer_ids_that_contain_it() {
    let _lock = crate::test_support::lock_test_env();
    let _live = codewhale_engine::provider_lake::lock_live_snapshot();
    codewhale_engine::provider_lake::clear_live_snapshot();
    let root = tempfile::tempdir().unwrap();
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path().join("home"));
    publish_new_model("anthropic", "claude-fixture-99-mini");
    let mut picked = Vec::new();
    for downs in 0..2 {
        let (mut app, _config) = app_with_open_picker_on(root.path(), ProviderKind::Anthropic);
        type_query(&mut app, "claude-fixture-99");
        for _ in 0..downs {
            app.view_stack
                .handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        }
        for event in app
            .view_stack
            .handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE))
        {
            if let ViewEvent::ModelPickerApplied { model, .. } = event {
                picked.push(model);
            }
        }
    }
    assert_eq!(picked, ["claude-fixture-99-mini", "claude-fixture-99"]);
    codewhale_engine::provider_lake::clear_live_snapshot();
}

#[test]
fn model_refresh_says_what_happened() {
    use codewhale_engine::models_dev_live::{ModelsDevRefreshError, ModelsDevRefreshReport};
    let report = |changed| ModelsDevRefreshReport {
        offering_count: 1,
        source: "codewhale.net".into(),
        changed,
    };
    for locale in codewhale_localization::Locale::shipped() {
        let say = |result| model_list::model_list_refresh_message(*locale, &result);
        let updated = say(Ok(report(true)));
        let unchanged = say(Ok(report(false)));
        let failed = say(Err(ModelsDevRefreshError::HttpStatus(503)));
        let off = say(Err(ModelsDevRefreshError::Disabled));
        assert!(updated.contains("codewhale.net"), "{updated}");
        assert!(unchanged.contains("codewhale.net"), "{unchanged}");
        assert_ne!(updated, unchanged);
        assert!(failed.contains("HTTP 503"), "{failed}");
        assert!(
            off.contains(codewhale_engine::models_dev_live::ENV_DISABLE_FETCH),
            "{off}"
        );
        for message in [updated, unchanged, failed, off] {
            assert!(!message.contains(['{', '}']), "{message}");
        }
    }
}

#[tokio::test]
async fn opening_the_picker_finds_a_set_up_ollama_that_is_not_active() {
    use crate::test_support::EnvVarGuard;
    let _lock = crate::test_support::lock_test_env();
    let _live = codewhale_engine::provider_lake::lock_live_snapshot();
    let root = tempfile::tempdir().unwrap();
    let _home = EnvVarGuard::set("CODEWHALE_HOME", root.path().join("home"));
    let _offline = EnvVarGuard::set(codewhale_engine::models_dev_live::ENV_DISABLE_FETCH, "1");
    let _probe = EnvVarGuard::set("CODEWHALE_TEST_LOOPBACK_CATALOG_PROBE", "1");
    codewhale_engine::provider_catalog_live::reset_cache_for_test();
    codewhale_engine::provider_lake::clear_live_snapshot();
    let server = wiremock::MockServer::start().await;
    wiremock::Mock::given(wiremock::matchers::path("/api/tags"))
        .respond_with(
            wiremock::ResponseTemplate::new(200)
                .set_body_json(serde_json::json!({"models":[{"name":"fixture-local:tag"}]})),
        )
        .mount(&server)
        .await;
    let (mut app, mut config) = app_with_open_picker(root.path());
    config
        .providers
        .get_or_insert_with(Default::default)
        .ollama
        .base_url = Some(format!("{}/v1", server.uri()));
    let ollama = config.test_identity_for_kind(ProviderKind::Ollama);
    assert_ne!(config.active_provider_identity().unwrap(), ollama);
    codewhale_engine::client::CodewhaleClient::spawn_active_provider_catalog_refresh(&config);
    codewhale_engine::client::CodewhaleClient::spawn_configured_provider_catalog_refresh(&config);
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert!(server.received_requests().await.unwrap().is_empty());

    model_list::poll_open_model_picker(&mut app, &config);
    let mut refreshed = false;
    for _ in 0..400 {
        if model_list::poll_open_model_picker(&mut app, &config)
            && codewhale_engine::provider_lake::models_for_provider(&config, &ollama)
                .contains(&"fixture-local:tag".to_string())
        {
            refreshed = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    assert!(refreshed);
    codewhale_engine::provider_catalog_live::reset_cache_for_test();
    codewhale_engine::provider_lake::clear_live_snapshot();
}

#[test]
fn a_provider_opened_from_models_is_highlighted_and_the_route_is_unchanged() {
    let _lock = crate::test_support::lock_test_env();
    let root = tempfile::tempdir().unwrap();
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path().join("home"));
    let (mut app, config) = app_with_open_picker(root.path());
    let before = (app.api_provider, app.model.clone());
    let xai = config.test_identity_for_kind(ProviderKind::Xai);
    crate::tui::ui::handlers::show_provider_in_list(&mut app, &config, &xai);
    assert_eq!(app.view_stack.top_kind(), Some(ModalKind::ProviderPicker));
    assert_eq!((app.api_provider, app.model.clone()), before);
    app.view_stack
        .handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert_eq!(app.view_stack.top_kind(), Some(ModalKind::ModelPicker));
}

#[test]
fn connected_models_take_search_and_navigation_keys_during_onboarding() {
    let _lock = crate::test_support::lock_test_env();
    let root = tempfile::tempdir().unwrap();
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path().join("home"));
    let (mut app, config) = app_with_open_picker(root.path());
    app.onboarding = OnboardingState::Provider;
    let identity = config.test_identity_for_kind(ProviderKind::Deepseek);
    open_connected_models(&mut app, &config, &identity);
    let model = app.model.clone();
    for ch in model.chars() {
        let key = KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE);
        assert_eq!(
            onboarding_key_route(app.onboarding, app.view_stack.top_kind(), &key),
            OnboardingKeyRoute::Overlay
        );
        assert!(
            crate::tui::ui::trust_step::key_for_overlay(&mut app, key, std::time::Instant::now())
                .unwrap()
                .is_empty()
        );
    }
    assert_eq!(
        app.view_stack
            .top_model_picker()
            .unwrap()
            .intended_model(&identity)
            .as_deref(),
        Some(model.as_str())
    );
    for code in [KeyCode::Down, KeyCode::Enter, KeyCode::Esc] {
        let key = KeyEvent::new(code, KeyModifiers::NONE);
        assert_eq!(
            onboarding_key_route(app.onboarding, app.view_stack.top_kind(), &key),
            OnboardingKeyRoute::Overlay
        );
    }
    assert_eq!(
        onboarding_key_route(app.onboarding, app.view_stack.top_kind(), &ctrl('o')),
        OnboardingKeyRoute::ExploreOffline
    );
    assert_eq!(
        onboarding_key_route(app.onboarding, app.view_stack.top_kind(), &ctrl('c')),
        OnboardingKeyRoute::Quit
    );
    assert_eq!(app.onboarding, OnboardingState::Provider);
    assert_eq!(app.onboarding_model_choice.as_ref(), Some(&identity));
    app.view_stack.pop().unwrap();
    assert!(app.view_stack.is_empty());
}

#[test]
fn returning_to_connected_models_keeps_the_parked_selection_and_one_picker() {
    let _lock = crate::test_support::lock_test_env();
    let root = tempfile::tempdir().unwrap();
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path().join("home"));
    let (mut app, config) = app_with_open_picker(root.path());
    app.onboarding = OnboardingState::None;
    let identity = config.test_identity_for_kind(ProviderKind::Deepseek);
    let model = app.model.clone();
    type_query(&mut app, &model);
    open_connected_models(&mut app, &config, &identity);
    assert!(app.onboarding_model_choice.is_none());
    assert_eq!(
        app.view_stack
            .top_model_picker()
            .unwrap()
            .intended_model(&identity)
            .as_deref(),
        Some(model.as_str())
    );
    app.view_stack.pop().unwrap();
    assert!(app.view_stack.is_empty());
}

#[tokio::test]
async fn first_connection_follows_recommendations_and_reconnecting_preserves_the_pin() {
    let _home = SettingsHomeGuard::new();
    let path = codewhale_runtime::config::home_config_path().unwrap();
    for (model, pin_model, policy, expected) in [
        ("deepseek-v4-flash", false, "recommended", None),
        ("deepseek-v4-pro", true, "pinned", Some("deepseek-v4-pro")),
        (
            "deepseek-v4-flash",
            false,
            "pinned",
            Some("deepseek-v4-pro"),
        ),
    ] {
        let mut app = create_test_app();
        app.onboarding = OnboardingState::Provider;
        app.onboarding_needs_api_key = true;
        app.trust_mode = true;
        app.set_provider_identity(ProviderKind::Deepseek, "deepseek");
        app.set_model_selection(model.to_string());
        app.note_session_route_change("deepseek", model);
        complete_provider_choice(&mut app, ProviderKind::Deepseek, pin_model).await;
        assert_ne!(app.onboarding, OnboardingState::Provider);
        assert!(app.pending_route_save.is_none());
        assert_eq!(app.model, model);
        let saved: toml::Value = toml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(saved["provider"].as_str(), Some("deepseek"));
        let entry = &saved["providers"]["deepseek"];
        assert_eq!(entry["model_policy"].as_str(), Some(policy));
        assert_eq!(entry.get("model").and_then(toml::Value::as_str), expected);
    }
}
