use std::time::Duration;

use codewhale_engine::core::engine::mock_engine_handle;
use codewhale_palette::{ThemeId, render_user_theme_json};
use codewhale_runtime::config::Config;
use ratatui::style::Color;

use super::*;

fn test_app(workspace: &Path) -> (App, Config) {
    let config = Config::default();
    let app = App::new(
        crate::tui::test_support::test_tui_options(workspace),
        &config,
    );
    (app, config)
}

fn themed(accent: Color) -> UiTheme {
    let mut theme = ThemeId::Whale.ui_theme();
    theme.accent_primary = accent;
    theme
}

fn last_toast(app: &App) -> (String, StatusToastLevel) {
    let toast = app.status_toasts.back().expect("a toast was pushed");
    (toast.text.clone(), toast.level)
}

#[test]
fn reload_applies_only_while_the_selector_is_active() {
    let temp = tempfile::tempdir().unwrap();
    let (mut app, _) = test_app(temp.path());
    app.theme_name = "custom:reef".to_string();
    let accent = Color::Rgb(1, 2, 3);

    apply_reload(
        &mut app,
        "custom:other",
        Ok((ThemeId::Whale, themed(accent), Vec::new())),
    );
    assert_ne!(app.ui_theme.accent_primary, accent);

    app.force_next_full_repaint = false;
    apply_reload(
        &mut app,
        "custom:reef",
        Ok((ThemeId::Whale, themed(accent), Vec::new())),
    );
    assert_eq!(app.ui_theme.accent_primary, accent);
    assert!(app.force_next_full_repaint);
    let (text, level) = last_toast(&app);
    assert_eq!(level, StatusToastLevel::Info);
    assert!(text.contains("custom:reef"), "{text}");
}

#[test]
fn reload_keeps_background_override_and_reports_contrast() {
    let temp = tempfile::tempdir().unwrap();
    let (mut app, _) = test_app(temp.path());
    app.theme_name = "custom:reef".to_string();
    let background = Color::Rgb(9, 9, 9);
    app.background_color_override = Some(background);
    let mut theme = themed(Color::Rgb(4, 5, 6));
    theme.text_body = Color::Rgb(20, 20, 20);
    let violations = theme_contrast_violations(&theme.with_background_color(background));
    assert!(!violations.is_empty());

    apply_reload(
        &mut app,
        "custom:reef",
        Ok((ThemeId::Whale, theme, violations.clone())),
    );
    assert_eq!(app.ui_theme.surface_bg, background);
    let (text, level) = last_toast(&app);
    assert_eq!(level, StatusToastLevel::Warning);
    assert!(text.contains(&violations.len().to_string()), "{text}");
    assert!(text.contains(violations[0].pair), "{text}");
}

#[test]
fn reload_failure_keeps_current_colors() {
    let temp = tempfile::tempdir().unwrap();
    let (mut app, _) = test_app(temp.path());
    app.theme_name = "custom:reef".to_string();
    let before = app.ui_theme.accent_primary;
    apply_reload(
        &mut app,
        "custom:reef",
        Err("invalid user theme: EOF".to_string()),
    );
    assert_eq!(app.ui_theme.accent_primary, before);
    let (text, level) = last_toast(&app);
    assert_eq!(level, StatusToastLevel::Warning);
    assert!(text.contains("invalid user theme: EOF"), "{text}");
}

#[test]
fn failed_import_is_reported_in_the_transcript() {
    let temp = tempfile::tempdir().unwrap();
    let (mut app, _) = test_app(temp.path());
    let theme_before = app.theme_name.clone();
    finish_import(&mut app, Err("missing color 'background'".to_string()));
    assert_eq!(app.theme_name, theme_before);
    let Some(HistoryCell::System { content }) = app.history.last() else {
        panic!("expected a system message");
    };
    assert!(content.contains("missing color 'background'"), "{content}");
}

#[test]
fn import_sources_resolve_against_workspace_and_home() {
    let workspace = Path::new("/work/space");
    assert_eq!(
        resolve_source("themes/reef.yaml", workspace),
        workspace.join("themes/reef.yaml")
    );
    assert_eq!(
        resolve_source("/abs/reef.yaml", workspace),
        PathBuf::from("/abs/reef.yaml")
    );
    if let Some(home) = dirs::home_dir() {
        assert_eq!(
            resolve_source("~/reef.yaml", workspace),
            home.join("reef.yaml")
        );
    }
}

#[test]
fn import_without_a_mailbox_fails_fast() {
    let temp = tempfile::tempdir().unwrap();
    let (app, _) = test_app(temp.path());
    let error = start_import(&app, "reef.yaml", None, false).unwrap_err();
    assert!(error.contains("starting"), "{error}");
}

#[tokio::test]
async fn watcher_tracks_only_custom_selectors() {
    let temp = tempfile::tempdir().unwrap();
    let (mut app, _) = test_app(temp.path());
    let (mailbox, _receiver) = tokio::sync::mpsc::channel::<DispatchApplyFn>(2);
    app.theme_name = "custom:reef".to_string();
    install_dispatch_mailbox(&mut app, mailbox);
    assert_eq!(app.theme_reload.watching(), Some("custom:reef"));

    app.theme_name = "dark".to_string();
    sync(&mut app);
    assert_eq!(app.theme_reload.watching(), None);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn watcher_reloads_an_edited_theme_file_off_the_ui_thread() {
    let temp = tempfile::tempdir().unwrap();
    let themes = temp.path().join("themes");
    std::fs::create_dir(&themes).unwrap();
    let path = themes.join("reef.json");
    std::fs::write(
        &path,
        render_user_theme_json(ThemeId::Whale, &themed(Color::Rgb(1, 1, 1))),
    )
    .unwrap();

    let (mailbox, mut receiver) = tokio::sync::mpsc::channel::<DispatchApplyFn>(2);
    let task = tokio::spawn(watch("custom:reef".to_string(), path.clone(), mailbox));
    tokio::time::sleep(POLL_INTERVAL + Duration::from_millis(100)).await;
    let edited = render_user_theme_json(ThemeId::Whale, &themed(Color::Rgb(0x12, 0x34, 0x56)));
    tokio::fs::write(&path, format!("{edited}\n"))
        .await
        .unwrap();

    let apply = tokio::time::timeout(Duration::from_secs(10), receiver.recv())
        .await
        .expect("the watcher delivers a reload")
        .expect("mailbox open");
    task.abort();

    let (mut app, config) = test_app(temp.path());
    app.theme_name = "custom:reef".to_string();
    let engine = mock_engine_handle();
    apply(&mut app, &engine.handle, &config).unwrap();
    assert_eq!(app.ui_theme.accent_primary, Color::Rgb(0x12, 0x34, 0x56));
}
