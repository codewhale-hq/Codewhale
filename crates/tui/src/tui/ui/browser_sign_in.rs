use super::*;

fn any_set(names: &[&str]) -> bool {
    names
        .iter()
        .any(|name| std::env::var_os(name).is_some_and(|value| !value.is_empty()))
}

pub(super) fn can_open_browser() -> bool {
    let has_screen = cfg!(any(target_os = "macos", target_os = "windows"))
        || any_set(&["DISPLAY", "WAYLAND_DISPLAY", "BROWSER", "WSL_DISTRO_NAME"]);
    has_screen && !any_set(&["SSH_CONNECTION", "SSH_TTY"])
}

pub(super) fn open_sign_in_page(app: &mut App, attempt: u64) {
    open_sign_in_page_with(app, attempt, |link| {
        can_open_browser() && open_external_url(link).is_ok()
    });
}

fn open_sign_in_page_with(app: &mut App, attempt: u64, open: impl FnOnce(&str) -> bool) {
    let Some(picker) = app.view_stack.top_provider_picker() else {
        return;
    };
    let Some((link, may_open)) = picker.sign_in_page(attempt) else {
        return;
    };
    let opened = may_open && open(&link);
    picker.note_sign_in_page(attempt, opened);
    app.needs_redraw = true;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{EnvVarGuard, lock_test_env};
    use crate::tui::provider_picker::ProviderPickerView;
    use ratatui::{buffer::Buffer, layout::Rect};

    fn screen(app: &App) -> String {
        let area = Rect::new(0, 0, 120, 32);
        let mut buf = Buffer::empty(area);
        app.view_stack.render(area, &mut buf);
        (0..area.height)
            .map(|y| {
                (0..area.width)
                    .map(|x| buf[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
            .replace('\u{2502}', " ")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn waiting_app() -> (App, u64) {
        let config = Config::default();
        let mut app = App::new(
            crate::tui::test_support::test_tui_options(PathBuf::from(".")),
            &config,
        );
        app.ui_locale = codewhale_localization::Locale::En;
        app.view_stack.push(
            ProviderPickerView::new_for_missing_auth(
                ProviderKind::Deepseek,
                &config.test_identity_for_kind(ProviderKind::Orcarouter),
                &config,
                None,
            )
            .expect("OrcaRouter has a row"),
        );
        let mut events = Vec::new();
        for code in [KeyCode::Char('2'), KeyCode::Enter] {
            events.extend(
                app.view_stack
                    .handle_key(KeyEvent::new(code, KeyModifiers::NONE)),
            );
        }
        let Some(ViewEvent::ProviderPickerBrowserSignInRequested { attempt }) = events.pop() else {
            panic!("the browser choice asks for the page");
        };
        (app, attempt)
    }

    #[test]
    fn the_paste_field_opens_when_no_browser_can() {
        let _lock = lock_test_env();
        let home = tempfile::tempdir().expect("home");
        let _home = EnvVarGuard::set("CODEWHALE_HOME", home.path());
        let _key = EnvVarGuard::remove("ORCAROUTER_API_KEY");
        let _switch = EnvVarGuard::remove("CODEWHALE_ORCAROUTER_OAUTH_NO_BROWSER");

        let (mut app, attempt) = waiting_app();
        open_sign_in_page_with(&mut app, attempt, |_| true);
        assert!(screen(&app).contains("come back here"));
        assert!(!screen(&app).contains("Page address:"));

        open_sign_in_page_with(&mut app, attempt + 1_000, |_| panic!("not this attempt"));
        assert!(!screen(&app).contains("Page address:"));

        open_sign_in_page_with(&mut app, attempt, |_| false);
        assert!(screen(&app).contains("Page address:"));

        let _switch = EnvVarGuard::set("CODEWHALE_ORCAROUTER_OAUTH_NO_BROWSER", "1");
        let (mut app, attempt) = waiting_app();
        open_sign_in_page_with(&mut app, attempt, |_| panic!("the switch keeps it closed"));
        assert!(screen(&app).contains("Page address:"));
    }

    #[test]
    fn a_remote_shell_never_opens_a_browser() {
        let _lock = lock_test_env();
        let _display = EnvVarGuard::set("DISPLAY", ":0");
        let _tty = EnvVarGuard::remove("SSH_TTY");
        let _connection = EnvVarGuard::remove("SSH_CONNECTION");
        assert!(can_open_browser());
        let _connection = EnvVarGuard::set("SSH_CONNECTION", "192.0.2.1 1 192.0.2.2 22");
        assert!(!can_open_browser());
    }
}
