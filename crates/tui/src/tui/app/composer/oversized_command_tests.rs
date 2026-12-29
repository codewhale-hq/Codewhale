use super::*;
use crate::tui::test_support::test_tui_options;
use codewhale_runtime::config::Config;

fn app_in(workspace: &std::path::Path) -> App {
    App::new(test_tui_options(workspace), &Config::default())
}

fn draft(lead: &str, filler: char, chars: usize) -> String {
    let fill = chars - char_count(lead);
    format!("{lead}{}", filler.to_string().repeat(fill))
}

fn paste_files(workspace: &std::path::Path) -> usize {
    std::fs::read_dir(workspace.join(".codewhale/pastes")).map_or(0, |entries| entries.count())
}

#[test]
fn oversized_commands_stay_in_the_composer_on_every_enter() {
    let tmp = tempfile::TempDir::new().expect("tempdir");
    for lead in [
        "!# ",
        "/help ",
        "/pet ",
        "/new ",
        "$new ",
        "/set ",
        "  /help ",
        "$demo-skill ",
        "/Demo-Skill ",
    ] {
        for typed in [false, true] {
            let mut app = app_in(tmp.path());
            app.cached_skills = vec![("demo-skill".to_string(), "Demo".to_string())];
            let text = draft(lead, 'z', MAX_SUBMITTED_INPUT_CHARS + 1);
            if typed {
                for ch in lead.chars() {
                    app.insert_char(ch);
                }
                app.insert_str(&text[lead.len()..]);
            } else {
                app.insert_paste_text(&text);
            }
            for _ in 0..2 {
                assert!(app.submit_input().is_none(), "{lead:?} typed={typed}");
                assert_eq!(app.input, text, "{lead:?} typed={typed}");
            }
            let limit = MAX_SUBMITTED_INPUT_CHARS.to_string();
            assert!(
                app.status_toasts
                    .back()
                    .is_some_and(|toast| toast.text.contains(&limit)),
                "{lead:?} typed={typed}: {:?}",
                app.status_toasts
            );
        }
    }
    assert_eq!(paste_files(tmp.path()), 0);
}

#[test]
fn the_command_limit_counts_characters_and_includes_the_limit_itself() {
    let tmp = tempfile::TempDir::new().expect("tempdir");
    for filler in ['z', '鲸'] {
        let mut app = app_in(tmp.path());
        app.input = draft("/help ", filler, MAX_SUBMITTED_INPUT_CHARS);
        assert!(!app.hold_oversized_command(), "{filler}");
        app.input.push(filler);
        assert!(app.hold_oversized_command(), "{filler}");
    }
}

#[test]
fn oversized_text_that_only_resembles_a_command_is_attached_once() {
    for lead in [
        "/opt/project/log.txt ",
        "/new/project/log.txt ",
        "/not-a-command ",
        "$5 is the price ",
        "please run /help ",
    ] {
        let tmp = tempfile::TempDir::new().expect("tempdir");
        let mut app = app_in(tmp.path());
        app.insert_paste_text(&draft(lead, 'z', MAX_SUBMITTED_INPUT_CHARS + 1));
        let sent = app
            .submit_input()
            .unwrap_or_else(|| panic!("{lead:?} held"));
        assert!(sent.starts_with("[Pasted content attached"), "{lead:?}");
        assert_eq!(paste_files(tmp.path()), 1, "{lead:?}");
    }
}

#[test]
fn editing_a_held_oversized_paste_sends_the_edit() {
    let tmp = tempfile::TempDir::new().expect("tempdir");
    let mut app = app_in(tmp.path());
    app.insert_paste_text(&draft("notes ", 'z', MAX_SUBMITTED_INPUT_CHARS + 1));
    assert!(app.consolidate_large_input_if_oversized());
    assert!(app.pending_paste_reference.is_some());
    app.select_all();
    app.insert_str("short question");
    assert_eq!(app.submit_input().as_deref(), Some("short question"));
}

#[test]
fn every_edit_of_a_held_oversized_paste_drops_the_original_file() {
    type Edit = fn(&mut App);
    let edits: [(&str, Edit); 8] = [
        ("word back", |app| app.delete_word_backward()),
        ("line start", |app| app.delete_to_start_of_line()),
        ("word forward", |app| app.delete_word_forward()),
        ("line end", |app| {
            app.kill_to_end_of_line();
        }),
        ("yank", |app| {
            app.kill_buffer = "yanked ".to_string();
            app.yank();
        }),
        ("vim line", |app| app.vim_delete_line()),
        ("selection", |app| {
            app.selection_anchor = Some(0);
            app.delete_selection();
        }),
        ("cut", |app| {
            app.selection_anchor = Some(0);
            crate::tui::mouse_ui::cut_selection(app);
        }),
    ];
    let tmp = tempfile::TempDir::new().expect("tempdir");
    let original = format!(
        "private words here\n{}",
        draft("notes ", 'z', MAX_SUBMITTED_INPUT_CHARS)
    );
    for (name, edit) in edits {
        let mut app = app_in(tmp.path());
        app.insert_paste_text(&original);
        assert!(app.consolidate_large_input_if_oversized(), "{name}");
        app.cursor_position = "private words".len();
        edit(&mut app);
        assert!(app.pending_paste_reference.is_none(), "{name}");
        assert!(app.oversized_paste_full_text.is_none(), "{name}");
        assert!(app.input.ends_with(&"z".repeat(5_000)), "{name}");
        if name != "cut" {
            assert_ne!(app.input, original, "{name}");
        }
    }
}

#[tokio::test]
async fn an_oversized_startup_prompt_is_attached_even_when_it_looks_like_a_command() {
    let tmp = tempfile::TempDir::new().expect("tempdir");
    for lead in ["![logo](logo.png) ", "/help "] {
        let mut app = app_in(tmp.path());
        app.onboarding = crate::tui::app::OnboardingState::None;
        app.input = draft(lead, 'z', MAX_SUBMITTED_INPUT_CHARS + 1);
        app.auto_submit_initial_input = true;
        let mut engine = codewhale_engine::core::engine::mock_engine_handle();
        crate::tui::ui::submit_initial_input_if_ready(&mut app, &Config::default(), &engine.handle)
            .await
            .expect("submit");
        assert!(app.input.is_empty(), "{lead:?}");
        assert!(engine.rx_op.try_recv().is_ok(), "{lead:?}");
    }
    assert_eq!(paste_files(tmp.path()), 2);
}
