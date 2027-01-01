use super::model::{AgentViewMarks, ConversationGroup, group_for};
use super::*;
use crate::tui::agent_board::BoardItem;
use crate::tui::history_dates::HistoryDate;
use codewhale_ratatui::testing::Profile;
use std::path::PathBuf;

const NOW: i64 = 1_800_000_000;

fn item(id: &str, state: BoardState, title: &str, target: BoardItemTarget) -> BoardItem {
    BoardItem {
        id: id.to_string(),
        state,
        title: title.to_string(),
        subtitle: String::new(),
        detail_summary: format!("{title} summary"),
        model: Some("deepseek-v4-flash".to_string()),
        branch: None,
        workspace: Some(PathBuf::from("/tmp/repo")),
        tokens: 0,
        steps: None,
        elapsed_label: None,
        peek_lines: Vec::new(),
        meter: None,
        target,
        sort_ts: 0,
    }
}

fn session_row(id: &str, state: BoardState, title: &str, updated_ts: i64) -> ConversationRow {
    ConversationRow {
        item: item(
            &format!("session:{id}"),
            state,
            title,
            BoardItemTarget::Session {
                session_id: id.to_string(),
                workspace: PathBuf::from("/tmp/repo"),
            },
        ),
        kind: ConversationKind::Session,
        role: None,
        parent_run: None,
        updated_ts,
        is_current: false,
        decisions: Vec::new(),
    }
}

fn agent_row(
    id: &str,
    state: BoardState,
    title: &str,
    parent_run: Option<&str>,
) -> ConversationRow {
    ConversationRow {
        item: item(
            &format!("subagent:{id}"),
            state,
            title,
            BoardItemTarget::SubAgent {
                agent_id: id.to_string(),
            },
        ),
        kind: if parent_run.is_some() {
            ConversationKind::FleetWorker
        } else {
            ConversationKind::SubAgent
        },
        role: Some("scout".to_string()),
        parent_run: parent_run.map(str::to_string),
        updated_ts: NOW,
        is_current: false,
        decisions: Vec::new(),
    }
}

fn fleet_row(run_id: &str, title: &str) -> ConversationRow {
    ConversationRow {
        item: item(
            &format!("fleet:{run_id}"),
            BoardState::Working,
            title,
            BoardItemTarget::FleetRun {
                run_id: run_id.to_string(),
            },
        ),
        kind: ConversationKind::FleetRun,
        role: None,
        parent_run: None,
        updated_ts: NOW,
        is_current: false,
        decisions: Vec::new(),
    }
}

fn decision(id: &str, summary: &str) -> PendingDecision {
    PendingDecision {
        id: id.to_string(),
        tool_name: "exec_shell".to_string(),
        summary: summary.to_string(),
        approval_key: format!("key:{id}"),
        approval_grouping_key: format!("group:{id}"),
    }
}

fn view_with(rows: Vec<ConversationRow>) -> AgentView {
    AgentView::new(
        AgentViewSnapshot {
            rows,
            live_panes: HashMap::new(),
            sessions_included: true,
        },
        Locale::En,
        Profile::DarkTrue.caps(),
        None,
        None,
        NOW,
    )
}

fn sample_rows() -> Vec<ConversationRow> {
    let mut waiting = agent_row("ag-wait", BoardState::Working, "Needs a shell", None);
    waiting.decisions.push(decision("tool-1", "run cargo test"));
    vec![
        session_row("old", BoardState::Idle, "Older notes", NOW - 3 * 86_400),
        session_row("recent", BoardState::Idle, "Recent refactor", NOW),
        agent_row("ag-run", BoardState::Working, "Audit parser", None),
        waiting,
        fleet_row("run-7", "Release sweep"),
        agent_row(
            "ag-fleet",
            BoardState::Working,
            "Sweep worker",
            Some("run-7"),
        ),
    ]
}

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn press(view: &mut AgentView, code: KeyCode) -> ViewAction {
    view.handle_key(key(code))
}

fn type_text(view: &mut AgentView, text: &str) {
    for ch in text.chars() {
        press(view, KeyCode::Char(ch));
    }
}

fn select(view: &mut AgentView, id: &str) {
    view.select_id(id.to_string());
}

fn ordered_titles(view: &AgentView) -> Vec<String> {
    view.ordered()
        .iter()
        .map(|entry| view.rows()[entry.row_index].item.title.clone())
        .collect()
}

fn render_text(view: &AgentView, width: u16, height: u16) -> String {
    let area = Rect::new(0, 0, width, height);
    let mut buf = Buffer::empty(area);
    view.render(area, &mut buf);
    (0..height)
        .map(|y| {
            (0..width)
                .map(|x| buf[(x, y)].symbol().to_string())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn groups_follow_pinned_needs_you_working_unread_and_calendar_dates() {
    let marks = AgentViewMarks::default();
    let mut pinned = HashSet::new();
    let pinned_row = session_row("pin", BoardState::Idle, "Pinned", NOW - 10 * 86_400);
    pinned.insert(pinned_row.id().to_string());
    let mut needs = session_row("needs", BoardState::Working, "Needs", NOW);
    needs.decisions.push(decision("t", "edit file"));
    let working = agent_row("work", BoardState::Working, "Working", None);
    let done = agent_row("done", BoardState::Completed, "Done", None);
    let recent = session_row("recent", BoardState::Idle, "Recent", NOW);
    let older = session_row("older", BoardState::Idle, "Older", NOW - 2 * 86_400);

    assert_eq!(
        group_for(&pinned_row, &pinned, &marks, NOW),
        ConversationGroup::Pinned
    );
    assert_eq!(
        group_for(&needs, &pinned, &marks, NOW),
        ConversationGroup::NeedsYou
    );
    assert_eq!(
        group_for(&working, &pinned, &marks, NOW),
        ConversationGroup::Working
    );
    assert_eq!(
        group_for(&done, &pinned, &marks, NOW),
        ConversationGroup::Unread
    );
    assert_eq!(
        group_for(&recent, &pinned, &marks, NOW),
        ConversationGroup::Date(HistoryDate::Today)
    );
    assert_eq!(
        group_for(&older, &pinned, &marks, NOW),
        ConversationGroup::Date(HistoryDate::Week)
    );

    let mut current = older.clone();
    current.is_current = true;
    assert_eq!(
        group_for(&current, &pinned, &marks, NOW),
        ConversationGroup::Date(HistoryDate::Week)
    );
}

#[test]
fn ordering_puts_groups_in_order_and_nests_fleet_workers_under_their_run() {
    let view = view_with(sample_rows());
    let titles = ordered_titles(&view);
    assert_eq!(
        titles,
        vec![
            "Needs a shell",
            "Release sweep",
            "Sweep worker",
            "Audit parser",
            "Recent refactor",
            "Older notes",
        ]
    );
    let nested: Vec<bool> = view.ordered().iter().map(|entry| entry.nested).collect();
    assert_eq!(nested, vec![false, false, true, false, false, false]);
}

#[test]
fn opening_selects_the_first_conversation_that_needs_you() {
    let view = view_with(sample_rows());
    assert_eq!(view.selected_id(), Some("subagent:ag-wait"));
}

#[test]
fn needs_you_counts_each_waiting_decision_and_waiting_conversation() {
    let mut rows = sample_rows();
    rows[0].item.state = BoardState::NeedsYou;
    rows[3].decisions.push(decision("tool-2", "write docs"));
    assert_eq!(needs_you_total(&rows), 3);
    let view = view_with(rows);
    assert_eq!(view.needs_you(), 3);
}

#[test]
fn unread_marks_follow_activity_and_toggle() {
    let mut marks = AgentViewMarks::default();
    let mut done = agent_row("done", BoardState::Completed, "Done", None);
    assert!(marks.is_unread(&done));
    assert!(marks.mark_seen(&done));
    assert!(!marks.is_unread(&done));
    done.updated_ts += 5;
    assert!(marks.is_unread(&done));
    assert!(!marks.toggle_unread(&done));
    assert!(!marks.is_unread(&done));
    assert!(marks.toggle_unread(&done));
    assert!(marks.is_unread(&done));

    let mut current = session_row("cur", BoardState::Idle, "Here", NOW);
    current.is_current = true;
    marks.unread.insert(current.id().to_string());
    assert!(!marks.is_unread(&current));
}

#[test]
fn search_filters_by_title_model_role_and_waiting_decision() {
    let rows = sample_rows();
    assert!(matches_query(&rows[2], "PARSER"));
    assert!(matches_query(&rows[2], "deepseek"));
    assert!(matches_query(&rows[2], "scout"));
    assert!(matches_query(&rows[3], "cargo test"));
    assert!(!matches_query(&rows[0], "cargo test"));
    assert!(matches_query(&rows[0], "   "));

    let mut view = view_with(rows);
    press(&mut view, KeyCode::Char('/'));
    type_text(&mut view, "sweep");
    assert_eq!(ordered_titles(&view), vec!["Release sweep", "Sweep worker"]);
    assert_eq!(view.selected_id(), Some("fleet:run-7"));
    press(&mut view, KeyCode::Backspace);
    assert_eq!(view.query, "swee");
    assert!(matches!(
        press(&mut view, KeyCode::Enter),
        ViewAction::Redraw
    ));
    assert_eq!(view.mode, InputMode::Normal);
    assert_eq!(view.query, "swee");

    press(&mut view, KeyCode::Char('/'));
    press(&mut view, KeyCode::Esc);
    assert!(view.query.is_empty());
    assert_eq!(ordered_titles(&view).len(), 6);
}

#[test]
fn paste_starts_a_search_without_control_characters() {
    let mut view = view_with(sample_rows());
    assert!(view.handle_paste("Older\n"));
    assert_eq!(view.mode, InputMode::Search);
    assert_eq!(view.query, "Older");
    assert_eq!(ordered_titles(&view), vec!["Older notes"]);
    assert!(!view.handle_paste("\n\t"));
}

#[test]
fn approve_and_deny_answer_the_oldest_waiting_decision_inline() {
    let mut rows = sample_rows();
    rows[3].decisions.push(decision("tool-2", "write docs"));
    let mut view = view_with(rows);
    select(&mut view, "subagent:ag-wait");

    let ViewAction::Emit(ViewEvent::ApprovalDecision {
        tool_id,
        decision,
        timed_out,
        approval_key,
        subject,
        ..
    }) = press(&mut view, KeyCode::Char('a'))
    else {
        panic!("approve should emit a decision");
    };
    assert_eq!(tool_id, "tool-1");
    assert_eq!(decision, ReviewDecision::Approved);
    assert!(!timed_out);
    assert_eq!(approval_key, "key:tool-1");
    assert_eq!(subject.as_deref(), Some("run cargo test"));
    assert_eq!(view.needs_you(), 1);

    let ViewAction::Emit(ViewEvent::ApprovalDecision {
        tool_id, decision, ..
    }) = press(&mut view, KeyCode::Char('d'))
    else {
        panic!("deny should emit a decision");
    };
    assert_eq!(tool_id, "tool-2");
    assert_eq!(decision, ReviewDecision::Denied);
    assert_eq!(view.needs_you(), 0);

    assert!(matches!(
        press(&mut view, KeyCode::Char('a')),
        ViewAction::Redraw
    ));
    assert_eq!(
        view.notice.as_deref(),
        Some(tr(Locale::En, MessageId::AgentViewNoticeNothingToDecide).as_ref())
    );
}

#[test]
fn pin_and_unread_toggle_without_a_store() {
    let mut view = view_with(sample_rows());
    select(&mut view, "session:old");
    press(&mut view, KeyCode::Char('p'));
    assert_eq!(ordered_titles(&view)[0], "Older notes");
    press(&mut view, KeyCode::Char('p'));
    assert_eq!(
        ordered_titles(&view).last().map(String::as_str),
        Some("Older notes")
    );

    select(&mut view, "session:recent");
    press(&mut view, KeyCode::Char('u'));
    assert!(view.marks.is_unread(view.selected_row().expect("selected")));
    press(&mut view, KeyCode::Char('u'));
    assert!(!view.marks.is_unread(view.selected_row().expect("selected")));
}

#[test]
fn stop_targets_running_agents_and_the_current_turn_only() {
    let mut rows = sample_rows();
    let mut current = session_row("cur", BoardState::Working, "This one", NOW);
    current.is_current = true;
    rows.push(current);
    let mut view = view_with(rows);

    select(&mut view, "subagent:ag-run");
    assert!(matches!(
        press(&mut view, KeyCode::Char('s')),
        ViewAction::Emit(ViewEvent::SidebarAgentCancel { agent_id }) if agent_id == "ag-run"
    ));

    select(&mut view, "session:cur");
    assert!(matches!(
        press(&mut view, KeyCode::Char('s')),
        ViewAction::Emit(ViewEvent::StopActiveTurn)
    ));

    select(&mut view, "session:old");
    assert!(matches!(
        press(&mut view, KeyCode::Char('s')),
        ViewAction::Redraw
    ));
    assert_eq!(
        view.notice.as_deref(),
        Some(tr(Locale::En, MessageId::AgentViewNoticeNothingToStop).as_ref())
    );
}

#[test]
fn rename_and_archive_refuse_rows_that_are_not_saved_conversations() {
    let mut rows = sample_rows();
    rows.push(session_row("busy", BoardState::Working, "Busy", NOW));
    let mut view = view_with(rows);
    let sessions_only = tr(Locale::En, MessageId::AgentViewNoticeSessionsOnly).into_owned();

    select(&mut view, "subagent:ag-run");
    press(&mut view, KeyCode::Char('r'));
    assert_eq!(view.mode, InputMode::Normal);
    assert_eq!(view.notice.as_deref(), Some(sessions_only.as_str()));
    assert!(matches!(
        press(&mut view, KeyCode::Char('e')),
        ViewAction::Redraw
    ));
    assert_eq!(view.notice.as_deref(), Some(sessions_only.as_str()));

    select(&mut view, "session:busy");
    assert!(matches!(
        press(&mut view, KeyCode::Char('e')),
        ViewAction::Redraw
    ));
    assert_eq!(
        view.notice.as_deref(),
        Some(tr(Locale::En, MessageId::AgentViewNoticeBusy).as_ref())
    );

    select(&mut view, "session:old");
    press(&mut view, KeyCode::Char('r'));
    assert_eq!(view.mode, InputMode::Rename);
    assert_eq!(view.rename_input, "Older notes");
    press(&mut view, KeyCode::Esc);
    assert_eq!(view.mode, InputMode::Normal);
    assert_eq!(view.rows()[0].item.title, "Older notes");
}

#[test]
fn enter_opens_each_kind_of_conversation_in_its_own_surface() {
    let mut rows = sample_rows();
    let mut current = session_row("cur", BoardState::Idle, "This one", NOW);
    current.is_current = true;
    rows.push(current);
    let mut view = view_with(rows);

    select(&mut view, "session:old");
    assert!(matches!(
        press(&mut view, KeyCode::Enter),
        ViewAction::EmitAndClose(ViewEvent::SessionSelected { session_id, .. }) if session_id == "old"
    ));
    select(&mut view, "session:cur");
    assert!(matches!(
        press(&mut view, KeyCode::Enter),
        ViewAction::Close
    ));
    select(&mut view, "subagent:ag-run");
    assert!(matches!(
        press(&mut view, KeyCode::Enter),
        ViewAction::EmitAndClose(ViewEvent::OpenAgentTranscript { agent_id }) if agent_id == "ag-run"
    ));
    select(&mut view, "fleet:run-7");
    assert!(matches!(
        press(&mut view, KeyCode::Enter),
        ViewAction::EmitAndClose(ViewEvent::CommandPaletteSelected {
            action: CommandPaletteAction::ExecuteCommand { command }
        }) if command == "/fleet board"
    ));
    assert!(matches!(
        press(&mut view, KeyCode::Char('n')),
        ViewAction::EmitAndClose(ViewEvent::CommandPaletteSelected {
            action: CommandPaletteAction::InsertText { text }
        }) if text == "/agent "
    ));
}

#[test]
fn layout_cycles_and_narrow_terminals_fall_back_to_the_list() {
    let mut view = view_with(sample_rows());
    assert_eq!(view.layout(), AgentViewLayout::Split);
    press(&mut view, KeyCode::Tab);
    assert_eq!(view.layout(), AgentViewLayout::ListOnly);
    press(&mut view, KeyCode::BackTab);
    assert_eq!(view.layout(), AgentViewLayout::ConversationOnly);
    press(&mut view, KeyCode::Tab);
    assert_eq!(view.layout(), AgentViewLayout::Split);

    assert_eq!(
        render::effective_layout(&view, 60),
        AgentViewLayout::ListOnly
    );
    assert_eq!(render::effective_layout(&view, 120), AgentViewLayout::Split);

    view.layout = AgentViewLayout::ConversationOnly;
    select(&mut view, "session:recent");
    let selected = view.selected_id().map(str::to_string);
    press(&mut view, KeyCode::Up);
    assert_eq!(view.selected_id().map(str::to_string), selected);
    assert_eq!(view.conversation_scroll, 1);
    view.handle_key(KeyEvent::new(KeyCode::Char('K'), KeyModifiers::SHIFT));
    assert_ne!(view.selected_id().map(str::to_string), selected);
}

#[test]
fn close_keys_and_shell_shortcuts() {
    let mut view = view_with(sample_rows());
    assert!(matches!(press(&mut view, KeyCode::Esc), ViewAction::Close));
    assert!(matches!(
        press(&mut view, KeyCode::Char('q')),
        ViewAction::Close
    ));
    assert!(matches!(press(&mut view, KeyCode::F(6)), ViewAction::Close));
    assert!(matches!(
        view.handle_key(KeyEvent::new(KeyCode::Char('\\'), KeyModifiers::CONTROL)),
        ViewAction::Close
    ));

    let workspace = tempfile::tempdir().unwrap();
    let mut app = crate::tui::test_support::test_app_with_options(
        crate::tui::test_support::test_tui_options(workspace.path()),
    );
    let board = KeyEvent::new(KeyCode::Char('\\'), KeyModifiers::CONTROL);
    assert!(
        shell_shortcut(&app, &KeyEvent::new(KeyCode::F(6), KeyModifiers::SHIFT)).is_none()
            && shell_shortcut(&app, &key(KeyCode::Char('v'))).is_none()
    );

    shell_shortcut(&app, &key(KeyCode::F(6))).unwrap()(&mut app);
    assert_eq!(app.view_stack.top_kind(), Some(ModalKind::AgentView));
    assert!(shell_shortcut(&app, &key(KeyCode::F(6))).is_none());
    assert!(shell_shortcut(&app, &board).is_none());
    app.view_stack.handle_key(key(KeyCode::F(6)));
    assert!(app.view_stack.is_empty());

    shell_shortcut(&app, &board).unwrap()(&mut app);
    assert_eq!(app.view_stack.top_kind(), Some(ModalKind::AgentBoard));
    assert!(shell_shortcut(&app, &board).is_none());
    assert!(shell_shortcut(&app, &key(KeyCode::F(6))).is_some());
    app.view_stack.handle_key(board);
    assert!(app.view_stack.is_empty());
}

#[test]
fn open_on_start_is_off_by_default_and_settable() {
    let mut settings = codewhale_runtime::settings::Settings::default();
    assert!(!settings.agent_view_on_start);
    assert_eq!(
        codewhale_config::setting("agent_view_on_start").map(|def| def.default),
        Some("false")
    );
    settings.set("agent_view", "on").expect("alias accepted");
    assert!(settings.agent_view_on_start);
    settings
        .set("agent_view_on_start", "off")
        .expect("key accepted");
    assert!(!settings.agent_view_on_start);
}

#[test]
fn live_snapshot_keeps_saved_rows_and_replaces_live_ones() {
    let mut view = view_with(sample_rows());
    let mut current = session_row("old", BoardState::Working, "Older notes", NOW);
    current.is_current = true;
    view.apply_snapshot(AgentViewSnapshot {
        rows: vec![
            current,
            agent_row("ag-new", BoardState::Working, "New agent", None),
        ],
        live_panes: HashMap::new(),
        sessions_included: false,
    });
    let ids: HashSet<&str> = view.rows().iter().map(ConversationRow::id).collect();
    assert!(ids.contains("session:recent"));
    assert!(ids.contains("fleet:run-7"));
    assert!(ids.contains("subagent:ag-new"));
    assert!(!ids.contains("subagent:ag-run"));
    assert_eq!(
        view.rows()
            .iter()
            .filter(|row| row.id() == "session:old")
            .count(),
        1
    );
    assert!(
        view.rows()
            .iter()
            .any(|row| row.id() == "session:old" && row.is_current)
    );
}

#[test]
fn render_shows_groups_rows_waiting_decision_and_hints() {
    let view = view_with(sample_rows());
    let text = render_text(&view, 120, 30);
    assert!(text.contains("Agent View"), "{text}");
    assert!(text.contains("1 waiting on you"), "{text}");
    assert!(text.contains("Needs you · 1"), "{text}");
    assert!(text.contains("Working · 3"), "{text}");
    assert!(text.contains("Today"), "{text}");
    assert!(text.contains("Last 7 days"), "{text}");
    assert!(text.contains("Sweep worker"), "{text}");
    assert!(text.contains("Waiting on you: run cargo test"), "{text}");
    assert!(text.contains("approve"), "{text}");
    assert!(text.contains("layout"), "{text}");
}

#[test]
fn render_narrow_and_ascii_layouts_stay_readable() {
    let mut view = view_with(sample_rows());
    let narrow = render_text(&view, 60, 20);
    assert!(narrow.contains("Needs a shell"), "{narrow}");
    assert!(
        !narrow.contains("Waiting on you: run cargo test"),
        "{narrow}"
    );

    view.caps = Profile::Ascii.caps();
    let ascii = render_text(&view, 120, 30);
    assert!(ascii.contains("Needs a shell"), "{ascii}");
    assert!(!ascii.contains('▌'), "{ascii}");
    assert!(!ascii.contains('└'), "{ascii}");

    let empty = view_with(Vec::new());
    let text = render_text(&empty, 140, 20);
    assert!(
        text.contains("No conversations yet. Press n to start an agent."),
        "{text}"
    );
}

#[test]
fn clicking_a_row_selects_it_and_clicking_again_opens_it() {
    let mut view = view_with(sample_rows());
    render_text(&view, 120, 30);
    let (rect, id) = view
        .row_hitboxes
        .borrow()
        .iter()
        .find(|(_, id)| id == "session:recent")
        .cloned()
        .expect("recent row has a hitbox");
    let click = MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: rect.x + 2,
        row: rect.y,
        modifiers: KeyModifiers::NONE,
    };
    assert!(matches!(view.handle_mouse(click), ViewAction::Redraw));
    assert_eq!(view.selected_id(), Some(id.as_str()));
    assert!(matches!(
        view.handle_mouse(click),
        ViewAction::EmitAndClose(ViewEvent::SessionSelected { .. })
    ));
}

#[test]
fn snapshot_hides_non_interactive_sessions_but_keeps_the_current_one() {
    let _lock = crate::test_support::lock_test_env();
    let tmp = tempfile::tempdir().expect("tempdir");
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", tmp.path());
    let workspace = tmp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let manager = codewhale_engine::session_manager::SessionManager::default_location()
        .expect("session manager");
    let messages = vec![codewhale_models::Message {
        role: codewhale_models::Role::User,
        content: vec![codewhale_models::ContentBlock::Text {
            text: "work".to_string(),
            cache_control: None,
        }],
    }];
    for (id, mode) in [
        ("session-exec", Some("exec")),
        ("session-stream", Some("stream-json")),
        ("session-agent", Some("agent")),
    ] {
        let mut saved = codewhale_engine::session_manager::create_saved_session_with_mode(
            &messages,
            "deepseek-v4-pro",
            &workspace,
            16,
            None,
            mode,
        );
        saved.metadata.id = id.to_string();
        saved.metadata.workspace.clone_from(&workspace);
        manager.save_session(&saved).expect("save session");
    }
    let mut app = crate::tui::test_support::test_app_with_options(
        crate::tui::test_support::test_tui_options(&workspace),
    );
    app.current_session_id = None;
    let snapshot = snapshot_from_app(&app, None, true, NOW);
    assert!(snapshot.sessions_included);
    let ids: Vec<&str> = snapshot
        .rows
        .iter()
        .map(|row| row.item.id.as_str())
        .collect();
    assert!(ids.contains(&"session:session-agent"));
    assert!(!ids.contains(&"session:session-exec"));
    assert!(!ids.contains(&"session:session-stream"));

    app.current_session_id = Some("session-exec".to_string());
    let snapshot = snapshot_from_app(&app, None, true, NOW);
    let ids: Vec<&str> = snapshot
        .rows
        .iter()
        .map(|row| row.item.id.as_str())
        .collect();
    assert!(ids.contains(&"session:session-exec"));
    assert!(!ids.contains(&"session:session-stream"));
}

#[test]
fn transcript_projection_skips_harness_text_and_previews_tools() {
    use codewhale_models::{ContentBlock, Message, Role};
    let messages = vec![
        Message {
            role: Role::User,
            content: vec![
                ContentBlock::Text {
                    text: "<system-reminder>hidden</system-reminder>".to_string(),
                    cache_control: None,
                },
                ContentBlock::Text {
                    text: "Please fix the lexer".to_string(),
                    cache_control: None,
                },
            ],
        },
        Message {
            role: Role::Assistant,
            content: vec![ContentBlock::Text {
                text: "Done.".to_string(),
                cache_control: None,
            }],
        },
    ];
    let pane = project_messages(&messages, 2);
    assert_eq!(pane.omitted, 2);
    let texts: Vec<&str> = pane.lines.iter().map(|line| line.text.as_str()).collect();
    assert!(texts.contains(&"Please fix the lexer"));
    assert!(texts.contains(&"Done."));
    assert!(!texts.iter().any(|text| text.contains("hidden")));
}

#[test]
fn f6_leaves_an_unanswered_approval_on_screen() {
    let workspace = tempfile::tempdir().unwrap();
    let mut app = crate::tui::test_support::test_app_with_options(
        crate::tui::test_support::test_tui_options(workspace.path()),
    );
    let f6 = key(KeyCode::F(6));
    let approval = |id: &str| {
        crate::tui::approval::ApprovalView::new(crate::tui::approval::ApprovalRequest::new(
            id,
            "bash",
            "Run command",
            &serde_json::json!({"command": "git status"}),
            id,
        ))
    };

    shell_shortcut(&app, &f6).unwrap()(&mut app);
    app.view_stack.push(approval("over-agent-view"));
    shell_shortcut(&app, &f6).unwrap()(&mut app);
    assert!(!app.view_stack.contains_kind(ModalKind::AgentView));
    assert_eq!(app.view_stack.top_kind(), Some(ModalKind::Approval));

    shell_shortcut(&app, &f6).unwrap()(&mut app);
    assert_eq!(app.view_stack.top_kind(), Some(ModalKind::AgentView));
    app.view_stack.handle_key(f6);
    assert_eq!(app.view_stack.top_kind(), Some(ModalKind::Approval));
}

#[test]
fn an_imported_theme_colors_every_cell() {
    use crate::tui::color_compat::adapt_cell_colors;
    use codewhale_palette::{ColorDepth, UiTheme, parse_theme_import};

    let source = r##"scheme: "Warm"
base00: "#1f1a24"
base01: "#2a2431"
base02: "#3a3244"
base03: "#6b5f78"
base04: "#a89bb5"
base05: "#eadff2"
base06: "#f3ebf8"
base07: "#fbf7fd"
base08: "#e0605e"
base09: "#e08a4f"
base0A: "#e3c06b"
base0B: "#9fc27a"
base0C: "#7dbdb0"
base0D: "#e39a6b"
base0E: "#c48ad0"
base0F: "#a8744f"
"##;
    let imported = parse_theme_import("warm.yaml", source).unwrap();
    let area = Rect::new(0, 0, 120, 30);
    let mut buf = Buffer::empty(area);
    {
        let _scope = crate::tui::views::ModalThemeScope::enter(Some(imported.theme));
        view_with(sample_rows()).render(area, &mut buf);
    }
    let theme_colors = format!("{:?}", imported.theme);
    let stock = format!("{:?}", UiTheme::for_mode(imported.theme.mode));
    let mut strays = std::collections::BTreeSet::new();
    for cell in &buf.content {
        let mut cell = cell.clone();
        adapt_cell_colors(
            &mut cell,
            ColorDepth::TrueColor,
            imported.theme.mode,
            imported.base,
            &imported.theme,
            None,
        );
        for color in [cell.fg, cell.bg] {
            let name = format!("{color:?}");
            if stock.contains(&name) && !theme_colors.contains(&name) {
                strays.insert(name);
            }
        }
    }
    assert!(strays.is_empty(), "default palette colors: {strays:?}");
}
