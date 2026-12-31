use super::*;
use crate::tui::app::{App, AppAction};
use codewhale_runtime::oauth::{
    OAuthProvider, credentials_valid, install_test_chatgpt_registration,
};
use std::path::Path;

fn connect(config: &Config, workspace: &Path) -> ProviderPickerView {
    let mut app = App::new(
        crate::tui::test_support::test_tui_options(workspace),
        config,
    );
    app.ui_locale = Locale::En;
    let result = crate::commands::execute_with_config("/connect openai-codex", &mut app, config);
    let Some(AppAction::OpenProviderSetup {
        provider: Some(target),
    }) = result.action
    else {
        panic!("expected ChatGPT setup from /connect openai-codex")
    };
    assert_eq!(target.as_str(), "openai-codex");
    let picker = ProviderPickerView::new_for_setup(&app, Some(target.clone()), config, None)
        .asking_how_to_connect(Some(&target))
        .with_locale(app.ui_locale)
        .with_provider_health(&app.provider_health);
    assert_eq!(picker.stage, Stage::ChatgptAuthChoice);
    assert_eq!(picker.selected_provider(), ProviderKind::OpenaiCodex);
    picker
}

fn signed_in(run: impl FnOnce(ProviderPickerView, &Config, &Path)) {
    let _lock = crate::test_support::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let root = home.path().canonicalize().unwrap();
    let _home = EnvVarGuard::set("CODEWHALE_HOME", &root);
    let _codex = EnvVarGuard::set("CODEX_HOME", root.join("codex"));
    let _external = EnvVarGuard::set("OPENAI_CODEX_AUTH_FILE", root.join("external.json"));
    let mut config = Config::default();
    install_test_chatgpt_registration(&mut config).unwrap();
    let picker = connect(&config, &root);
    run(picker, &config, &root);
    assert!(credentials_valid(OAuthProvider::Chatgpt, &config));
}

fn select(picker: &mut ProviderPickerView, code: KeyCode) {
    assert!(matches!(picker.handle_key(key(code)), ViewAction::None));
}

fn select_alt(picker: &mut ProviderPickerView, ch: char) {
    assert!(matches!(
        picker.handle_key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::ALT)),
        ViewAction::None
    ));
}

fn click(picker: &ProviderPickerView, choice: char) -> MouseEvent {
    let hit = picker
        .choice_row_hitboxes
        .borrow()
        .iter()
        .find(|(_, code)| *code == choice)
        .expect("visible account choice")
        .0;
    MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: hit.x,
        row: hit.y,
        modifiers: KeyModifiers::NONE,
    }
}

#[test]
fn signed_in_chatgpt_connect_opens_account_actions_and_confirms_sign_out() {
    signed_in(|mut picker, config, _| {
        let screen = render_text(&picker, 80, 24);
        for words in [
            "Use this ChatGPT sign-in",
            "Sign in with a different ChatGPT account",
            "Reauthorize the current ChatGPT account",
            "Sign out of ChatGPT",
            "1-4",
        ] {
            assert!(screen.contains(words), "{screen}");
        }
        assert_eq!(picker.choice_row_hitboxes.borrow().len(), 4);
        assert!(matches!(picker.handle_key(key(KeyCode::Enter)),
            ViewAction::EmitAndClose(ViewEvent::ProviderPickerOpenModels {identity})
                if identity.provider == ProviderKind::OpenaiCodex));
        select(&mut picker, KeyCode::Down);
        assert!(matches!(
            picker.handle_key(key(KeyCode::Enter)),
            ViewAction::EmitAndClose(ViewEvent::ProviderPickerChatgptOAuthRequested)
        ));
        select(&mut picker, KeyCode::Char('3'));
        assert!(matches!(
            picker.handle_key(key(KeyCode::Enter)),
            ViewAction::EmitAndClose(ViewEvent::ProviderPickerChatgptReauthRequested)
        ));

        select(&mut picker, KeyCode::Char('4'));
        select(&mut picker, KeyCode::Enter);
        assert_eq!(picker.stage, Stage::ChatgptSignOutConfirm);
        let confirm = render_text(&picker, 80, 24);
        assert!(confirm.contains("Keep sign-in"), "{confirm}");
        assert!(confirm.contains("Sign out of ChatGPT?"), "{confirm}");
        select(&mut picker, KeyCode::Up);
        select(&mut picker, KeyCode::Enter);
        assert_eq!(picker.stage, Stage::ChatgptAuthChoice);

        select(&mut picker, KeyCode::Enter);
        select(&mut picker, KeyCode::Down);
        select(&mut picker, KeyCode::Esc);
        assert_eq!(picker.stage, Stage::ChatgptAuthChoice);
        select(&mut picker, KeyCode::Enter);
        select(&mut picker, KeyCode::Enter);
        assert_eq!(picker.stage, Stage::ChatgptAuthChoice);
        select(&mut picker, KeyCode::Esc);
        assert_eq!(picker.stage, Stage::List);

        let mut list = ProviderPickerView::new(ProviderKind::OpenaiCodex, config);
        move_to_provider(&mut list, ProviderKind::OpenaiCodex);
        let screen = render_text(&list, 80, 24);
        assert!(
            screen.contains(
                crate::tui::shell_key_routing::display_chord("Alt+R switch account").as_ref()
            ),
            "{screen}"
        );
        assert!(screen.contains("signed in"), "{screen}");
        assert_eq!(
            list.list_key_rows()
                .iter()
                .filter(|row| row.words.eq_ignore_ascii_case("switch account"))
                .count(),
            1
        );
        select(&mut list, KeyCode::Char('R'));
        assert_eq!(list.stage, Stage::ChatgptAuthChoice);
        assert_eq!(list.chatgpt_choice, 0);
    });
}

#[test]
fn chatgpt_account_choices_open_while_searching_and_by_click() {
    signed_in(|_, config, _| {
        let switch = crate::tui::shell_key_routing::display_chord("Alt+R switch account");
        let mut by_key = ProviderPickerView::new(ProviderKind::OpenaiCodex, config);
        move_to_provider(&mut by_key, ProviderKind::OpenaiCodex);
        select(&mut by_key, KeyCode::Char('/'));
        for ch in "chatgpt".chars() {
            select(&mut by_key, KeyCode::Char(ch));
        }
        assert_eq!(by_key.query, "chatgpt");
        let screen = render_text(&by_key, 80, 24);
        assert!(screen.contains(switch.as_ref()), "{screen}");
        select_alt(&mut by_key, 'r');
        assert_eq!(by_key.stage, Stage::ChatgptAuthChoice);

        let mut by_click = ProviderPickerView::new(ProviderKind::OpenaiCodex, config);
        move_to_provider(&mut by_click, ProviderKind::OpenaiCodex);
        for ch in "chatgpt".chars() {
            select(&mut by_click, KeyCode::Char(ch));
        }
        let screen = render_text(&by_click, 80, 24);
        assert!(screen.contains(switch.as_ref()), "{screen}");
        let hint = by_click
            .list_screen
            .actions
            .borrow()
            .iter()
            .find(|(_, key)| key.code == KeyCode::Char('r') && key.modifiers == KeyModifiers::ALT)
            .map(|(rect, _)| *rect)
            .expect("clickable switch account hint");
        assert!(matches!(
            by_click.handle_mouse(MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                column: hint.x,
                row: hint.y,
                modifiers: KeyModifiers::NONE,
            }),
            ViewAction::None
        ));
        assert_eq!(by_click.stage, Stage::ChatgptAuthChoice);
        assert_eq!(by_click.query, "chatgpt");
    });
}

#[test]
fn chatgpt_mouse_actions_require_visible_choices_and_explicit_sign_out() {
    signed_in(|mut picker, _, _| {
        let idx = picker.selected_idx;
        picker.rows[idx].key_place =
            list_view::KeyPlace::SignedIn(Some("one@example.invalid".into()));
        let menu = render_text(&picker, 80, 24);
        assert!(menu.contains("one@example.invalid"), "{menu}");
        for choice in ['2', '3', '4'] {
            let event = click(&picker, choice);
            assert!(matches!(picker.handle_mouse(event), ViewAction::None));
            assert_eq!(picker.stage, Stage::ChatgptAuthChoice);
            let action = picker.handle_mouse(event);
            match choice {
                '2' => assert!(matches!(
                    action,
                    ViewAction::EmitAndClose(ViewEvent::ProviderPickerChatgptOAuthRequested)
                )),
                '3' => assert!(matches!(
                    action,
                    ViewAction::EmitAndClose(ViewEvent::ProviderPickerChatgptReauthRequested)
                )),
                _ => assert!(matches!(action, ViewAction::None)),
            }
        }
        assert_eq!(picker.stage, Stage::ChatgptSignOutConfirm);
        assert!(picker.choice_row_hitboxes.borrow().is_empty());
        let confirm = render_text(&picker, 80, 24);
        assert!(confirm.contains("one@example.invalid"), "{confirm}");
        let sign_out = click(&picker, '2');
        assert!(matches!(picker.handle_mouse(sign_out), ViewAction::None));
        select(&mut picker, KeyCode::Esc);
        assert!(matches!(picker.handle_mouse(sign_out), ViewAction::None));
        assert_eq!(picker.stage, Stage::ChatgptAuthChoice);
        select(&mut picker, KeyCode::Enter);
        render_text(&picker, 80, 24);
        assert!(matches!(picker.handle_mouse(sign_out), ViewAction::None));
        assert!(matches!(
            picker.handle_mouse(sign_out),
            ViewAction::EmitAndClose(ViewEvent::ProviderPickerChatgptRevokeRequested)
        ));
    });
}

#[test]
fn chatgpt_menu_keeps_its_snapshot_until_reopened() {
    signed_in(|mut picker, config, workspace| {
        let blank = tempfile::tempdir().unwrap();
        let _blank_home = EnvVarGuard::set("CODEWHALE_HOME", blank.path().canonicalize().unwrap());
        assert!(!credentials_valid(OAuthProvider::Chatgpt, config));
        let screen = render_text(&picker, 80, 24);
        assert!(
            screen.contains("Reauthorize the current ChatGPT account"),
            "{screen}"
        );
        select(&mut picker, KeyCode::Char('3'));
        assert!(matches!(
            picker.handle_key(key(KeyCode::Enter)),
            ViewAction::EmitAndClose(ViewEvent::ProviderPickerChatgptReauthRequested)
        ));

        let onboarding = ProviderPickerView::new_for_onboarding(
            ProviderKind::Deepseek,
            Some("openai-codex".into()),
            config,
            None,
        );
        let screen = render_text(&onboarding, 80, 24);
        assert!(screen.contains("Enter sign in"), "{screen}");
        assert!(!screen.contains("Enter set key"), "{screen}");
        let mut fresh = connect(config, workspace);
        let screen = render_text(&fresh, 80, 24);
        assert!(screen.contains("Sign in with ChatGPT"), "{screen}");
        assert!(!screen.contains("Sign out"), "{screen}");
        assert_eq!(fresh.choice_row_hitboxes.borrow().len(), 1);
        assert!(matches!(
            fresh.handle_key(key(KeyCode::Enter)),
            ViewAction::EmitAndClose(ViewEvent::ProviderPickerChatgptOAuthRequested)
        ));
    });
}

#[tokio::test]
async fn chatgpt_canceled_revoke_leaves_the_live_sign_in_intact() {
    let _lock = crate::test_support::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let root = home.path().canonicalize().unwrap();
    let _home = EnvVarGuard::set("CODEWHALE_HOME", &root);
    let path = root.join("config.toml");
    std::fs::write(&path, "").unwrap();
    let mut config = Config::default();
    install_test_chatgpt_registration(&mut config).unwrap();
    let mut options = crate::tui::test_support::test_tui_options(&root);
    options.config_path = Some(path.clone());
    let mut app = App::new(options, &config);

    crate::tui::ui::run_chatgpt_revoke_from_tui(&mut app, &mut config).await;

    assert!(credentials_valid(OAuthProvider::Chatgpt, &config));
    assert_eq!(std::fs::read_to_string(path).unwrap(), "");
}

#[test]
fn account_actions_from_provider_rows_work_with_and_without_search() {
    signed_in(|_, config, _| {
        for query in ["", "chatgpt"] {
            for mouse in [false, true] {
                for choice in ['2', '3', '4'] {
                    let mut picker = ProviderPickerView::new(ProviderKind::OpenaiCodex, config);
                    for ch in query.chars() {
                        select(&mut picker, KeyCode::Char(ch));
                    }
                    move_to_provider(&mut picker, ProviderKind::OpenaiCodex);
                    render_text(&picker, 80, 24);
                    let action = if mouse {
                        let hit = picker
                            .list_row_hitboxes
                            .borrow()
                            .iter()
                            .find(|(_, idx)| *idx == picker.selected_idx)
                            .unwrap()
                            .0;
                        let row = MouseEvent {
                            kind: MouseEventKind::Down(MouseButton::Left),
                            column: hit.x,
                            row: hit.y,
                            modifiers: KeyModifiers::NONE,
                        };
                        for _ in 0..2 {
                            assert!(matches!(picker.handle_mouse(row), ViewAction::None));
                        }
                        assert_eq!(picker.stage, Stage::ChatgptAuthChoice);
                        render_text(&picker, 80, 24);
                        let target = click(&picker, choice);
                        assert!(matches!(picker.handle_mouse(target), ViewAction::None));
                        picker.handle_mouse(target)
                    } else {
                        select(&mut picker, KeyCode::Enter);
                        assert_eq!(picker.stage, Stage::ChatgptAuthChoice);
                        for _ in '1'..choice {
                            select(&mut picker, KeyCode::Down);
                        }
                        picker.handle_key(key(KeyCode::Enter))
                    };
                    assert_eq!(picker.query, query);
                    match choice {
                        '2' => assert!(matches!(
                            action,
                            ViewAction::EmitAndClose(
                                ViewEvent::ProviderPickerChatgptOAuthRequested
                            )
                        )),
                        '3' => assert!(matches!(
                            action,
                            ViewAction::EmitAndClose(
                                ViewEvent::ProviderPickerChatgptReauthRequested
                            )
                        )),
                        _ => {
                            assert!(matches!(action, ViewAction::None));
                            assert_eq!(picker.stage, Stage::ChatgptSignOutConfirm);
                            assert!(!picker.chatgpt_sign_out_selected);
                        }
                    }
                }
            }
        }
    });
}

#[test]
fn advertised_provider_letters_dispatch_in_filtered_and_unfiltered_lists() {
    signed_in(|_, config, _| {
        for (provider, filter) in [
            (ProviderKind::OpenaiCodex, "chatgpt"),
            (ProviderKind::Xai, "xai"),
            (ProviderKind::Deepseek, "deep"),
        ] {
            for query in ["", filter] {
                let fresh = || {
                    let mut picker = ProviderPickerView::new(provider, config);
                    move_to_provider(&mut picker, provider);
                    if !query.is_empty() {
                        select(&mut picker, KeyCode::Char('/'));
                        for ch in query.chars() {
                            select(&mut picker, KeyCode::Char(ch));
                        }
                        move_to_provider(&mut picker, provider);
                    }
                    if provider == ProviderKind::Xai {
                        picker.rows[picker.selected_idx].credential_state =
                            CredentialState::ExternalConsent;
                    }
                    picker
                };
                let mut seen = String::new();
                for row in fresh().list_key_rows() {
                    let mut picker = fresh();
                    let old = picker.view;
                    let expanded = picker.show_all_providers;
                    let action = picker.handle_key(row.key);
                    let ch = match (row.key.modifiers, row.key.code) {
                        (KeyModifiers::ALT, KeyCode::Char(c)) => c.to_ascii_uppercase(),
                        (KeyModifiers::CONTROL, KeyCode::Char('t')) => {
                            assert!(
                                matches!(action, ViewAction::Emit(ViewEvent::ProviderPickerTestConnection { identity }) if identity.provider == provider)
                            );
                            assert_eq!(picker.query, query);
                            continue;
                        }
                        (KeyModifiers::CONTROL, KeyCode::Char('u')) => {
                            assert!(
                                matches!(action, ViewAction::EmitAndClose(ViewEvent::ProviderPickerApplied { identity }) if identity.provider == provider)
                            );
                            assert_eq!(picker.query, query);
                            continue;
                        }
                        (KeyModifiers::NONE, KeyCode::Char('/')) => {
                            assert!(picker.search_mode && picker.query.is_empty());
                            continue;
                        }
                        (KeyModifiers::NONE, KeyCode::Tab) => {
                            assert_ne!(picker.show_all_providers, expanded);
                            continue;
                        }
                        _ => panic!("unchecked provider shortcut {:?}", row.key),
                    };
                    seen.push(ch);
                    assert!(picker.query == query || ch == 'L');
                    match ch {
                        'V' => assert!(matches!(
                            action,
                            ViewAction::Emit(ViewEvent::OpenTextPager { .. })
                        )),
                        'M' => assert!(
                            matches!(action, ViewAction::EmitAndClose(ViewEvent::ProviderPickerOpenModels {identity}) if identity.provider == provider)
                        ),
                        'R' if provider == ProviderKind::OpenaiCodex => {
                            assert_eq!(picker.stage, Stage::ChatgptAuthChoice)
                        }
                        'R' => assert_ne!(picker.stage, Stage::List),
                        'E' => assert_eq!(picker.stage, Stage::ExternalConsentChoice),
                        'X' => assert_eq!(picker.stage, Stage::ExternalConsentRevokeConfirm),
                        'A' => assert_ne!(picker.view, old),
                        'L' => assert_eq!(picker.view, ProviderListView::Local),
                        'C' | 'I' | 'D' => {
                            assert_eq!(picker.stage, Stage::CustomForm);
                            assert_eq!(
                                picker.custom_provider_id,
                                match ch {
                                    'D' => DS4_PROVIDER_ID,
                                    'I' => LM_STUDIO_PROVIDER_ID,
                                    _ => "",
                                }
                            );
                        }
                        _ => panic!("unverified shortcut {ch}"),
                    }
                }
                for ch in "VMRALCID"
                    .chars()
                    .chain("EX".chars().filter(|_| provider == ProviderKind::Xai))
                {
                    assert!(seen.contains(ch), "{provider:?} {query} {seen}");
                }
            }
        }
    });
}
