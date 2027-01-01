use super::*;
use crate::tui::history::{ExecCell, ExecSource, ExploringCell, ExploringEntry, GenericToolCell};
use crate::tui::test_support::{test_app_with_options, test_tui_options};
use codewhale_ratatui::{Caps, color::ColorDepth, detect::Appearance};
use ratatui::buffer::Buffer;

fn app() -> App {
    let mut app = test_app_with_options(test_tui_options("."));
    app.onboarding_needs_api_key = false;
    app.launch.visible = false;
    app.viewport.ocean_caps = Some(Caps {
        depth: ColorDepth::TrueColor,
        ascii: false,
        appearance: Appearance::Dark,
    });
    app
}

fn works(app: &mut App) {
    app.is_loading = true;
    app.runtime_turn_status = Some("in_progress".into());
    app.turn_started_at = Some(Instant::now());
}

fn runs(app: &mut App, tool: ToolCell) {
    let mut active = crate::tui::active_cell::ActiveCell::new();
    active.push_tool("one", HistoryCell::Tool(tool));
    app.active_cell = Some(active);
}

fn said(app: &mut App) -> (WorkKind, String, String) {
    let phase = ShellPhase::from_app(app);
    let doing = Doing::now(app, phase).expect("work");
    (doing.kind, doing.verb.into_owned(), doing.target)
}

fn drawn(app: &App, width: u16, rows: u16) -> Vec<String> {
    let shore = Rect::new(0, 0, width, rows + 1);
    let water = Water {
        shore,
        pool: Rect::new(0, rows + 1, width, 3),
        text: Rect::new(2, rows + 1, width - 4, 1),
        foot: None,
    };
    let mut buf = Buffer::empty(Rect::new(0, 0, width, rows + 4));
    paint(app, &water, &mut buf);
    (0..shore.height)
        .map(|y| (0..width).map(|x| buf[(x, y)].symbol()).collect())
        .collect()
}

#[test]
fn each_kind_of_work_is_named_with_what_it_is_done_to() {
    let mut app = app();
    works(&mut app);
    assert_eq!(said(&mut app).0, WorkKind::Working);
    let exec = |command: &str, description: Option<&str>| {
        ToolCell::Exec(ExecCell {
            command: command.into(),
            description: description.map(Into::into),
            status: ToolStatus::Running,
            output: None,
            live_output: None,
            shell_task_id: None,
            owner_agent_id: None,
            owner_agent_name: None,
            started_at: Some(Instant::now()),
            duration_ms: None,
            stale_elapsed_since_output_ms: None,
            waiting: None,
            source: ExecSource::Assistant,
            interaction: None,
            output_summary: None,
        })
    };
    runs(&mut app, exec("\n  cargo test tide\necho done", None));
    assert_eq!(
        said(&mut app),
        (
            WorkKind::Testing,
            "Running checks".into(),
            "cargo test tide".into()
        )
    );
    tick(&mut app, Size::new(100, 30), false);
    let rows = drawn(&app, 100, 4);
    assert!(
        rows.iter()
            .any(|line| line.contains("Running checks  cargo test tide  0s")),
        "{rows:?}"
    );
    assert_eq!(rows.iter().filter(|line| line.contains("cargo")).count(), 1);
    runs(&mut app, exec("ls -la", Some("See what is here\nand why")));
    assert_eq!(
        said(&mut app),
        (
            WorkKind::Running,
            "Running a command".into(),
            "See what is here".into()
        )
    );
    app.turn_started_at = Some(Instant::now() - Duration::from_secs(2411));
    runs(
        &mut app,
        exec("sleep 440; echo ready", Some("Wait for workers")),
    );
    tick(&mut app, Size::new(80, 23), false);
    let rows = drawn(&app, 80, 3).join("\n");
    assert!(rows.contains("Running a command  sleep 440s  0s"), "{rows}");
    assert!(!rows.contains("Wait for workers") && !rows.contains("40m"));
    assert_eq!(leading_sleep("sleep 10m"), None);
    assert_eq!(leading_sleep("sleep 20.5"), None);
    assert_eq!(leading_sleep("sleeping 20"), None);
    assert_eq!(
        leading_sleep("sleep 2s && echo ready"),
        Some("sleep 2s".into())
    );
    let looks = |label: String, search| {
        ToolCell::Exploring(ExploringCell {
            entries: vec![ExploringEntry {
                label,
                search,
                status: ToolStatus::Running,
                error: None,
            }],
        })
    };
    let reading = app
        .tr(MessageId::ToolExploringReading)
        .replace("{path}", "src/tide.rs");
    runs(&mut app, looks(reading, false));
    assert_eq!(
        said(&mut app),
        (
            WorkKind::Reading,
            "Reading files".into(),
            "src/tide.rs".into()
        )
    );
    let searching = app
        .tr(MessageId::ToolExploringSearching)
        .replace("{pattern}", "tide_table");
    runs(&mut app, looks(searching, true));
    assert_eq!(said(&mut app).2, "tide_table");
    runs(
        &mut app,
        ToolCell::Generic(GenericToolCell {
            name: "edit_file".into(),
            status: ToolStatus::Running,
            input_summary: Some("path: src/tide.rs, search: old".into()),
            output: None,
            prompts: None,
            spillover_path: None,
            output_summary: None,
            is_diff: false,
        }),
    );
    assert_eq!(
        said(&mut app),
        (
            WorkKind::Editing,
            "Changing files".into(),
            "src/tide.rs".into()
        )
    );
}

#[test]
fn a_question_for_the_person_is_never_called_a_tool() {
    let mut app = app();
    works(&mut app);
    let question = GenericToolCell {
        name: "request_user_input".into(),
        status: ToolStatus::Running,
        input_summary: Some("How hard should I test it?".into()),
        output: None,
        prompts: None,
        spillover_path: None,
        output_summary: None,
        is_diff: false,
    };
    runs(&mut app, ToolCell::Generic(question));
    let (kind, _, note) = said(&mut app);
    assert_eq!((kind, note.as_str()), (WorkKind::Working, ""));
}

#[test]
fn live_thinking_is_named_beside_the_whale_and_opens_on_a_click() {
    let mut app = app();
    works(&mut app);
    let index = crate::tui::streaming_thinking::ensure_active_entry(&mut app);
    crate::tui::streaming_thinking::append(
        &mut app,
        index,
        "The cache is keyed by path. So a rename misses",
    );
    assert!(!app.transcript_render_options().live_thinking_elsewhere);
    tick(&mut app, Size::new(100, 30), false);
    let rows = drawn(&app, 100, 4).join("\n");
    assert!(rows.contains("Thinking"), "{rows}");
    assert!(!rows.contains("The cache"), "{rows}");
    assert!(app.transcript_render_options().live_thinking_elsewhere);
    let cell = app.active_cell.as_ref().unwrap().entries()[index].clone();
    let options = app.transcript_render_options();
    let shown = |fold| cell.lines_with_options_folded(80, options, fold).0;
    assert!(shown(None).is_empty());
    register(&mut app, Rect::new(0, 20, 100, 3));
    let target = app.viewport.interaction_targets.target_at(20, 21).unwrap();
    assert_eq!(target.mouse_action, Some(InteractionAction::OpenThinking));
    toggle_thinking(&mut app);
    let fold = app.cell_folds.get(&(app.history.len() + index)).copied();
    assert_eq!(fold, Some(TranscriptFold::Expanded));
    let body = shown(fold)
        .iter()
        .map(ToString::to_string)
        .collect::<String>();
    assert!(
        body.contains("The cache is keyed by path. So a rename misses"),
        "{body}"
    );
    assert!(
        !body.contains("Thinking"),
        "already named beside the whale: {body}"
    );
    tick(&mut app, Size::new(100, 30), true);
    assert!(
        !app.transcript_render_options().live_thinking_elsewhere,
        "with nowhere to tell it, the conversation keeps it"
    );
}

#[test]
fn hidden_thinking_is_named_and_not_told() {
    let mut app = app();
    works(&mut app);
    let index = crate::tui::streaming_thinking::ensure_active_entry(&mut app);
    crate::tui::streaming_thinking::append(&mut app, index, "The cache is keyed by path. So");
    app.show_thinking = false;
    tick(&mut app, Size::new(100, 30), false);
    let rows = drawn(&app, 100, 4).join("\n");
    assert!(rows.contains("Thinking"), "{rows}");
    assert!(!rows.contains("The cache"), "{rows}");
    assert!(!takes_space(&app));
    register(&mut app, Rect::new(0, 20, 100, 3));
    assert!(app.viewport.interaction_targets.target_at(20, 21).is_none());
}

#[test]
fn a_finished_turn_says_so_and_then_the_water_is_quiet() {
    let mut app = app();
    app.low_motion = false;
    app.fancy_animations = true;
    works(&mut app);
    tick(&mut app, Size::new(100, 30), false);
    app.is_loading = false;
    app.turn_started_at = None;
    app.runtime_turn_status = Some("completed".into());
    tick(&mut app, Size::new(100, 30), false);
    assert!(drawn(&app, 100, 4).join("").contains("Finished"));
    assert!(app.shore.water.next_frame().is_some());
    app.shore.finished = Some((Instant::now() - FINISHED, "4s".into()));
    tick(&mut app, Size::new(100, 30), false);
    assert!(!app.shore.says_work());
}

#[test]
fn the_water_holds_still_while_the_page_is_scrolled_away_or_motion_is_off() {
    let mut app = app();
    app.low_motion = false;
    app.fancy_animations = true;
    works(&mut app);
    let size = Size::new(100, 30);
    tick(&mut app, size, false);
    app.shore.view = Some(PierView::new(Rect::new(0, 0, 100, 30), 4));
    app.shore.born = app.shore.born.map(|born| born - Duration::from_secs(5));
    tick(&mut app, size, false);
    assert!(crate::tui::ui::motion::shore_moves(&app));

    app.viewport.transcript_scroll = codewhale_tui_kit::scrolling::TranscriptScroll::at_line(0);
    assert!(!crate::tui::ui::motion::shore_moves(&app));

    app.viewport.transcript_scroll = codewhale_tui_kit::scrolling::TranscriptScroll::to_bottom();
    app.low_motion = true;
    tick(&mut app, size, false);
    assert!(!crate::tui::ui::motion::shore_moves(&app));
}

#[test]
fn the_rows_over_the_water_give_way_to_a_short_window() {
    let mut app = app();
    works(&mut app);
    for (height, rows) in [(9, 0), (12, 1), (14, 2), (18, 3), (27, 3), (28, 4), (60, 4)] {
        tick(&mut app, Size::new(100, height), false);
        assert_eq!(app.shore.rows(), rows, "{height}");
        assert_eq!(app.shore.says_work(), rows > 0, "{height}");
    }
}

#[test]
fn only_sending_a_message_starts_the_dive() {
    let mut app = app();
    app.launch.visible = true;
    app.low_motion = false;
    app.fancy_animations = true;
    let size = Size::new(100, 30);
    tick(&mut app, size, false);
    app.insert_str("ship it");
    tick(&mut app, size, false);
    assert!(!app.shore.water.diving());
    app.clear_input();
    app.launch.visible = false;
    works(&mut app);
    tick(&mut app, size, false);
    assert!(app.shore.water.diving());
}

fn question() -> codewhale_engine::tools::user_input::UserInputRequest {
    use codewhale_engine::tools::user_input::{
        UserInputOption, UserInputQuestion, UserInputRequest,
    };
    let option = |label: &str| UserInputOption {
        label: label.into(),
        description: String::new(),
    };
    UserInputRequest {
        require_typed_answers: false,
        questions: vec![UserInputQuestion {
            header: "Tests".into(),
            id: "tests".into(),
            question: "How hard should I test it?".into(),
            detail: None,
            intent: None,
            options: vec![option("20 runs"), option("200 runs")],
            allow_free_text: false,
            multi_select: false,
        }],
    }
}

#[test]
fn a_question_says_that_it_wants_an_answer() {
    let mut app = app();
    works(&mut app);
    app.pending_user_input_prompt = Some(("ask".into(), question()));
    let (kind, words, note) = said(&mut app);
    assert_eq!(
        (kind, words.as_str(), note.as_str()),
        (WorkKind::Asking, "Waiting for you", "")
    );
    app.view_stack
        .push(crate::tui::user_input::UserInputView::new(
            "ask",
            question(),
            app.ui_locale,
        ));
    let (kind, words, _) = said(&mut app);
    assert_eq!(
        (kind, words.as_str()),
        (WorkKind::Asking, "Waiting for your answer")
    );
}

#[test]
fn reduced_motion_keeps_the_completion_words_without_moving_the_water() {
    let mut app = app();
    app.low_motion = true;
    works(&mut app);
    tick(&mut app, Size::new(80, 24), false);
    app.is_loading = false;
    app.turn_started_at = None;
    app.runtime_turn_status = Some("completed".into());
    tick(&mut app, Size::new(80, 24), false);
    assert!(drawn(&app, 80, 2).join("").contains("Finished"));
    assert!(app.shore.water.next_frame().is_none());
    assert_eq!(app.shore.breath(), 0.0);
}

#[test]
fn a_borderless_composer_does_not_claim_the_live_words() {
    let mut app = app();
    app.composer_border = false;
    works(&mut app);
    tick(&mut app, Size::new(120, 36), false);
    assert!(!app.shore.says_work());
}

#[test]
fn restoring_an_open_conversation_skips_the_send_animation() {
    let mut app = app();
    app.launch.visible = true;
    app.low_motion = false;
    app.fancy_animations = true;
    let size = Size::new(80, 24);
    tick(&mut app, size, false);
    app.add_message(HistoryCell::User {
        content: "Earlier question".into(),
    });
    app.launch.visible = false;
    tick(&mut app, size, false);
    assert!(!app.shore.water.diving());
}

#[test]
fn scrolling_back_shows_how_full_the_water_was_there() {
    use codewhale_config::route::RouteLimits;
    use codewhale_models::{ContentBlock, Message, Role};
    use codewhale_tui_kit::scrolling::TranscriptScroll;

    let window_for = |app: &App, pct: f64| {
        let (used, _, _) = crate::tui::ui::context_usage_snapshot(app).expect("context");
        (used as f64 * 100.0 / pct).round() as u64
    };
    let set_percent = |app: &mut App, pct: f64| {
        app.active_route_limits = Some(RouteLimits {
            context_tokens: Some(window_for(app, pct)),
            ..Default::default()
        });
        let (_, _, actual) = crate::tui::ui::context_usage_snapshot(app).expect("context");
        assert!((actual - pct).abs() < 1.0, "{actual} vs {pct}");
    };

    let mut app = app();
    app.api_messages = codewhale_runtime::prompt_zones::AppendLog::from_messages(vec![Message {
        role: Role::User,
        content: vec![ContentBlock::Text {
            text: "context ".repeat(400),
            cache_control: None,
        }],
    }]);
    app.history = vec![HistoryCell::User {
        content: "first question".into(),
    }];
    app.resync_history_revisions();
    set_percent(&mut app, 10.0);
    tick(&mut app, Size::new(100, 30), false);
    app.add_message(HistoryCell::User {
        content: "second question".into(),
    });
    set_percent(&mut app, 80.0);
    tick(&mut app, Size::new(100, 30), false);
    assert_eq!(app.shore.facts.reading, None);

    app.viewport.transcript_cache.ensure(
        &app.history,
        &app.history_revisions,
        80,
        app.transcript_render_options(),
    );
    let read_cell = |app: &mut App, index: usize| {
        let line = app
            .viewport
            .transcript_cache
            .line_meta()
            .iter()
            .position(|meta| meta.cell_line().is_some_and(|(cell, _)| cell == index))
            .expect("message line");
        app.viewport.transcript_scroll = TranscriptScroll::at_line(line);
        app.viewport.last_transcript_top = line;
        refresh_reading(app);
        app.shore.facts.reading.expect("scrollback depth")
    };
    let early = read_cell(&mut app, 0);
    assert!((early - 0.10).abs() < 0.02, "{early}");
    let later = read_cell(&mut app, 1);
    assert!((later - 0.80).abs() < 0.02, "{later}");

    app.viewport.transcript_scroll = TranscriptScroll::to_bottom();
    refresh_reading(&mut app);
    assert_eq!(app.shore.facts.reading, None);
    let transient = app.virtual_cell_count();
    app.shore.readings.push(Reading {
        cell: transient,
        at: chrono::Utc::now(),
        depth: 0.95,
    });
    tick(&mut app, Size::new(100, 30), false);
    assert_eq!(app.shore.readings.len(), 2);
    assert!((app.shore.readings[0].depth - 0.10).abs() < 0.02);
    app.current_session_id = Some("this-session".into());
    tick(&mut app, Size::new(100, 30), false);
    assert_eq!(app.shore.readings.len(), 2);
    app.current_session_id = Some("different-session".into());
    tick(&mut app, Size::new(100, 30), false);
    assert_eq!(app.shore.readings.len(), 1);
    assert!((app.shore.readings[0].depth - 0.80).abs() < 0.02);
    // The new session has a live sample for its last cell only.
    assert_eq!(read_cell(&mut app, 0), 0.0);
    assert!((read_cell(&mut app, 1) - 0.80).abs() < 0.02);
}

#[test]
fn evicted_scrollback_does_not_borrow_a_later_depth() {
    use codewhale_tui_kit::scrolling::TranscriptScroll;

    let mut app = app();
    app.add_message(HistoryCell::User {
        content: "Oldest question".into(),
    });
    app.viewport.transcript_scroll = TranscriptScroll::at_line(0);
    app.viewport.last_transcript_top = 0;
    // A cache rebuild may leave the viewport without a row for one frame.
    assert_eq!(water_reading(&app, &[]), Some(0.0));
    app.viewport.transcript_cache.ensure(
        &app.history,
        &app.history_revisions,
        80,
        app.transcript_render_options(),
    );
    app.viewport.last_transcript_top = app
        .viewport
        .transcript_cache
        .line_meta()
        .iter()
        .position(|meta| meta.cell_line().is_some_and(|(cell, _)| cell == 0))
        .expect("first message line");
    for cell in 0..=MAX_WATER_READINGS {
        let depth = if cell % 2 == 0 { 0.25 } else { 0.75 };
        app.shore.remember_context(cell, depth, chrono::Utc::now());
    }
    assert_eq!(app.shore.readings.len(), MAX_WATER_READINGS);
    assert_eq!(app.shore.readings[0].cell, 1);
    assert_eq!(app.shore.readings[0].depth, 0.75);
    assert_eq!(water_reading(&app, &app.shore.readings), Some(0.0));
}

#[test]
fn an_idle_conversation_stops_asking_for_frames() {
    use crate::tui::ui::motion::shore_moves;
    let mut app = app();
    app.low_motion = false;
    app.fancy_animations = true;
    app.launch.visible = false;
    app.add_message(HistoryCell::User {
        content: "done already".into(),
    });
    let size = Size::new(100, 30);
    app.shore.view = Some(PierView::new(Rect::new(0, 0, 100, 30), 4));
    tick(&mut app, size, false);
    app.shore.water.settle();
    assert!(app.shore.rests());
    assert!(shore_moves(&app), "the water drifts until the grace ends");

    app.shore.quiet = true;
    assert!(!shore_moves(&app));
    let held = app.shore.clock;
    std::thread::sleep(Duration::from_millis(20));
    tick(&mut app, size, false);
    assert_eq!(app.shore.clock, held, "a redraw does not move still water");

    app.shore.quiet = false;
    std::thread::sleep(Duration::from_millis(5));
    tick(&mut app, size, false);
    assert!(app.shore.clock > held);
    assert!(app.shore.clock < held + Duration::from_secs(1));

    app.shore.away = true;
    assert!(!shore_moves(&app), "nobody is looking");
    app.shore.away = false;
    tick(&mut app, Size::new(100, 9), false);
    assert_eq!(app.shore.rows(), 0);
    assert!(!shore_moves(&app), "no row of water is on the screen");

    app.shore.quiet = true;
    works(&mut app);
    tick(&mut app, size, false);
    assert!(shore_moves(&app), "work moves again at once");
}

#[test]
fn an_unfocused_turn_counts_seconds_and_holds_the_sea_still() {
    use crate::tui::ui::motion::{
        activity_sweep_allowed, shore_moves, should_tick_status_animation,
        status_animation_interval_ms,
    };
    let mut app = app();
    app.low_motion = false;
    app.fancy_animations = true;
    works(&mut app);
    let size = Size::new(100, 30);
    tick(&mut app, size, false);
    app.shore.view = Some(PierView::new(Rect::new(0, 0, 100, 30), 4));
    app.shore.water.settle();
    assert!(shore_moves(&app) && activity_sweep_allowed(&app));
    assert!(status_animation_interval_ms(&app) < 100);

    app.shore.away = true;
    assert!(!shore_moves(&app) && !activity_sweep_allowed(&app));
    assert!(should_tick_status_animation(
        &app, false, false, false, false
    ));
    assert_eq!(status_animation_interval_ms(&app), 1_000);
    tick(&mut app, size, false);
    let held = app.shore.clock;
    std::thread::sleep(Duration::from_millis(20));
    tick(&mut app, size, false);
    assert_eq!(
        app.shore.clock, held,
        "a streamed frame does not jerk the sea"
    );
    let sampled = app.sample_ambient_clock_ms();
    std::thread::sleep(Duration::from_millis(5));
    assert_eq!(app.sample_ambient_clock_ms(), sampled);

    app.shore.away = false;
    assert!(shore_moves(&app), "motion is back with the focus");
    assert!(status_animation_interval_ms(&app) < 100);
    std::thread::sleep(Duration::from_millis(5));
    tick(&mut app, size, false);
    assert!(app.shore.clock > held && app.shore.clock < held + Duration::from_secs(1));
}

#[test]
fn a_dive_under_way_finishes_before_an_unfocused_sea_rests() {
    use crate::tui::ui::motion::shore_moves;
    let mut app = app();
    app.low_motion = false;
    app.fancy_animations = true;
    let size = Size::new(100, 30);
    app.shore.view = Some(PierView::new(Rect::new(0, 0, 100, 30), 4));
    tick(&mut app, size, false);
    works(&mut app);
    tick(&mut app, size, false);
    assert!(app.shore.water.diving());
    app.shore.away = true;
    assert!(shore_moves(&app));
    for _ in 0..4 {
        app.shore.born = app.shore.born.map(|born| born - Duration::from_secs(4));
        tick(&mut app, size, false);
    }
    assert!(!app.shore.water.diving());
    assert!(!shore_moves(&app));
}

#[test]
fn the_first_screen_settles_when_nobody_types() {
    use crate::tui::underwater::launch_light_drifts;
    let mut app = app();
    app.low_motion = false;
    app.fancy_animations = true;
    app.launch.visible = true;
    app.theme_id = codewhale_palette::ThemeId::Deep;
    app.ui_theme = app.theme_id.ui_theme();
    app.viewport.ocean_caps = Some(codewhale_ratatui::Caps {
        depth: codewhale_ratatui::color::ColorDepth::TrueColor,
        ascii: false,
        appearance: codewhale_ratatui::detect::Appearance::Dark,
    });
    let grace = Duration::from_millis(App::AMBIENT_IDLE_SETTLE_MS);
    assert!(launch_light_drifts(&app, false, Duration::ZERO));
    assert!(!launch_light_drifts(&app, true, Duration::ZERO));
    assert!(!launch_light_drifts(&app, false, grace));
}

#[test]
fn journal_depths_survive_saving_and_resuming_a_conversation() {
    use crate::tui::ui::{apply_loaded_session, build_session_snapshot};
    use codewhale_engine::session_manager::SessionManager;
    use codewhale_models::{ContentBlock, Message, Role};
    use codewhale_runtime::config::Config;

    let dir = tempfile::tempdir().unwrap();
    let manager = SessionManager::new(dir.path().join("sessions")).unwrap();
    let mut live = app();
    for (index, (role, text, depth)) in [
        (Role::User, "the question", 0.1),
        (Role::Assistant, "the answer", 0.8),
    ]
    .into_iter()
    .enumerate()
    {
        live.push_api_message(Message {
            role,
            content: vec![ContentBlock::Text {
                text: text.to_owned(),
                cache_control: None,
            }],
        });
        let at = chrono::DateTime::from_timestamp(1_700_000_000 + index as i64, 0).unwrap();
        live.api_message_stamps[index] = at;
        live.shore.remember_context(index, depth, at);
    }
    let snapshot = build_session_snapshot(&mut live, &manager).unwrap();
    manager.save_session(&snapshot).unwrap();
    let loaded = manager.load_session(&snapshot.metadata.id).unwrap();
    assert_eq!(loaded.context_depths, snapshot.context_depths);
    let mut resumed = app();
    apply_loaded_session(&mut resumed, &mut Config::default(), &loaded).unwrap();
    assert_eq!(resumed.shore.readings.len(), 2);
    assert_eq!(resumed.shore.readings[0].depth, 0.1);
    assert_eq!(resumed.shore.readings[1].depth, 0.8);
    assert!(depths::saved(&resumed, "unrelated").is_empty());
    for size in [Size::new(100, 40), Size::new(40, 12)] {
        tick(&mut resumed, size, false);
        assert_eq!(
            depths::saved(&resumed, &loaded.metadata.id),
            loaded.context_depths
        );
    }
    resumed.viewport.transcript_cache.ensure(
        &resumed.history,
        &resumed.history_revisions,
        40,
        resumed.transcript_render_options(),
    );
    for (reading, expected) in resumed.shore.readings.iter().zip([0.1, 0.8]) {
        let top = resumed
            .viewport
            .transcript_cache
            .line_meta()
            .iter()
            .position(|meta| {
                meta.cell_line()
                    .is_some_and(|(cell, _)| cell == reading.cell)
            })
            .expect("restored message");
        resumed.viewport.transcript_scroll =
            codewhale_tui_kit::scrolling::TranscriptScroll::at_line(top);
        resumed.viewport.last_transcript_top = top;
        assert_eq!(
            water_reading(&resumed, &resumed.shore.readings),
            Some(expected)
        );
    }
    resumed.is_compacting = true;
    tick(&mut resumed, Size::new(40, 12), false);
    resumed.is_compacting = false;
    assert_eq!(
        depths::saved(&resumed, &loaded.metadata.id),
        loaded.context_depths
    );
    let mut legacy = loaded.clone();
    legacy.context_depths.clear();
    apply_loaded_session(&mut resumed, &mut Config::default(), &legacy).unwrap();
    tick(&mut resumed, Size::new(40, 12), false);
    assert!(resumed.shore.readings.is_empty());
    resumed.push_api_message(Message {
        role: Role::User,
        content: vec![ContentBlock::Text {
            text: "another question".into(),
            cache_control: None,
        }],
    });
    resumed.add_message(HistoryCell::User {
        content: "another question".into(),
    });
    resumed.last_billed_input_tokens = Some(resumed.effective_context_window() / 2);
    tick(&mut resumed, Size::new(40, 12), false);
    assert_eq!(resumed.shore.readings.len(), 1);
    assert!((resumed.shore.readings[0].depth - 0.5).abs() < 0.01);
}

#[test]
fn compact_activity_has_its_own_row_above_the_reply_field() {
    for (width, height) in [(80, 23), (64, 20), (46, 34), (35, 18)] {
        let mut app = app();
        let size = Size::new(width, height);
        tick(&mut app, size, false);
        assert_eq!(app.shore.rows(), 1);
        works(&mut app);
        tick(&mut app, size, false);
        app.shore.view = Some(PierView::new(Rect::new(0, 0, width, height), 6));
        let rows = app.shore.rows();
        assert_eq!(rows, 3);
        let shore = Rect::new(0, height - 6 - rows, width, rows + 1);
        let live = live_rect(&app, shore);
        assert_eq!(live, Rect::new(2, shore.y + 1, width - 4, 1));
        let lines = drawn(&app, width, rows);
        assert!(lines[0].trim().is_empty(), "{lines:?}");
        assert!(
            lines[1].starts_with("  ") && !lines[1].trim().is_empty(),
            "{lines:?}"
        );
        assert!(lines[2].trim().is_empty(), "{lines:?}");
    }
}
