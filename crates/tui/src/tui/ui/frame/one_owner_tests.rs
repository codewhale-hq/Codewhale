//! Each selected fact appears once in the composed frame.

// These tests print the composed frame as failure evidence. They run under
// `cargo test`, never inside the alt-screen, so `tui/mod.rs`'s
// `#![deny(clippy::print_stderr)]` — which exists to stop the scroll demon in
// production paint paths — does not apply here. The exception is test-module
// only; production TUI code still denies unstructured stderr.
#![allow(clippy::print_stderr)]

use std::path::PathBuf;
use std::time::{Duration, Instant};

use ratatui::{Terminal, backend::TestBackend};

use crate::tui::app::App;
use crate::tui::history::HistoryCell;
use codewhale_runtime::config::Config;

fn frame_app() -> App {
    let mut app = crate::tui::test_support::test_app_with_options(crate::tui::app::TuiOptions {
        model: "deepseek-v4-flash".to_string(),
        start_in_agent_mode: true,
        max_subagents: 4,
        ..crate::tui::test_support::test_tui_options(PathBuf::from("."))
    });
    app.onboarding = crate::tui::app::OnboardingState::None;
    app.launch.visible = false;
    app.work_surface.placement = crate::tui::work_surface::WorkSurfacePlacement::Off;
    app.ui_locale = codewhale_localization::Locale::En;
    app.metrics_line = codewhale_runtime::config::ChromeRowPreset::Full;
    app.status_items.extend([
        codewhale_runtime::config::StatusItem::SessionMetrics,
        codewhale_runtime::config::StatusItem::Tokens,
    ]);
    // The posture bar's permission chip carries the filesystem-scope notice
    // (`files: workspace (unenforced)`) whenever no sandbox backend can
    // actually enforce the policy — true on default Linux and all Windows,
    // false on macOS, which resolves seatbelt. That is 30 columns of chip
    // that appears or not depending on which machine runs the test, and it
    // decides what an 80-column shed ladder can still hold: these tests
    // passed locally and failed on both CI legs until it was pinned. Force
    // the wider, unenforced reading so every host asserts the same row.
    app.sandbox_backend = None;
    // The fixture config carries no key; a keyless launch paints "model not
    // connected" (U3). These rows are about a connected route.
    app.onboarding_needs_api_key = false;
    app.last_billed_input_tokens = Some(app.effective_context_window() / 25);
    app.low_motion = true;
    app
}

fn subagent(
    id: &str,
    status: codewhale_engine::tools::subagent::SubAgentStatus,
) -> codewhale_engine::tools::subagent::SubAgentResult {
    codewhale_engine::tools::subagent::SubAgentResult {
        usage: None,
        name: id.to_string(),
        agent_id: id.to_string(),
        context_mode: "fresh".to_string(),
        fork_context: false,
        workspace: None,
        git_branch: None,
        agent_type: codewhale_agent_contract::role::FleetRole::Worker,
        assignment: codewhale_engine::tools::subagent::SubAgentAssignment {
            native_preset: None,
            objective: format!("objective-{id}"),
            role: Some("worker".to_string()),
        },
        model: "deepseek-v4-flash".to_string(),
        nickname: None,
        status,
        worker_status: None,
        runtime_permissions: None,
        parent_run_id: None,
        spawn_depth: 0,
        child_route: None,
        result: None,
        steps_taken: 0,
        checkpoint: None,
        needs_input: None,
        duration_ms: 0,
        started_at: None,
        from_prior_session: false,
        idle_ms: None,
        heartbeat_timeout_ms: None,
    }
}

/// A working turn with two running sub-agents and a session that has
/// already reported one turn's metrics.
fn working_app() -> App {
    let mut app = frame_app();
    app.history = vec![HistoryCell::User {
        content: "audit the shell".to_string(),
    }];
    app.resync_history_revisions();
    app.is_loading = true;
    app.turn_started_at = Some(Instant::now() - Duration::from_secs(75));
    app.subagent_cache = vec![
        subagent(
            "agent_a",
            codewhale_engine::tools::subagent::SubAgentStatus::Running,
        ),
        subagent(
            "agent_b",
            codewhale_engine::tools::subagent::SubAgentStatus::Running,
        ),
    ];
    app.session_metrics
        .record_model_call(1_200, 29_600, Some(400), Some(30_000));
    app.session.last_completion_tokens = Some(1_200);
    app
}

fn draw(app: &mut App, width: u16, height: u16) -> Vec<String> {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    draw_into(app, &mut terminal).0
}

fn draw_into(
    app: &mut App,
    terminal: &mut Terminal<TestBackend>,
) -> (Vec<String>, Option<(u16, u16)>) {
    let config = Config::default();
    let mut cursor = None;
    super::prepare_frame_cursor(terminal).unwrap();
    terminal
        .draw(|frame| {
            cursor = super::render(frame, app, &config);
        })
        .unwrap();
    super::finish_frame_cursor(terminal, cursor).unwrap();
    let buf = terminal.backend().buffer();
    let rows = (0..buf.area.height)
        .map(|y| {
            (0..buf.area.width)
                .map(|x| buf[(x, y)].symbol())
                .collect::<String>()
        })
        .collect();
    (rows, cursor)
}

fn count_rows_containing(rows: &[String], needle: &str) -> usize {
    rows.iter().filter(|row| row.contains(needle)).count()
}

#[test]
fn composed_frame_paints_each_fact_once() {
    for (width, height) in [(80u16, 24u16), (120, 32), (160, 40), (200, 40)] {
        let mut app = working_app();
        let rows = draw(&mut app, width, height);
        let pct = super::info_context_percent(&app);
        let (_, model) = app.effective_route_identity_display();
        let permission = crate::tui::underwater::dial_chip(&app).0.into_owned();
        // The context reading paints exactly once, at every fullness from
        // 1% up (#5950 — it used to go silent below 50%).
        assert!(pct > 0, "the fixture carries a real reading");
        let mut facts = vec![
            ("permission chip", permission.clone()),
            ("model", model),
            ("cost", super::session_cost_label(&app)),
            ("ttft", "ttft 400ms".to_string()),
        ];
        facts.push((
            "context reading",
            format!(
                "context {}",
                crate::tui::context_meter::ContextReading::from_app(&app)
                    .unwrap()
                    .short()
            ),
        ));
        facts.push(("output rate", "40 avg tok/s".to_string()));
        facts.push(("agent count", "2 agents".to_string()));
        facts.push(("interrupt", "Esc to interrupt".to_string()));
        facts.push(("scope", "files: workspace (unenforced)".to_string()));
        facts.push(("turn clock", "1m 15s".to_string()));
        if width >= 120 {
            assert_eq!(
                count_rows_containing(
                    &rows,
                    &crate::tui::shell_key_routing::info_help_hint(app.ui_locale)
                ),
                0,
                "help yields to live actions during a turn"
            );
        }
        for (name, needle) in facts {
            if needle.is_empty() {
                continue;
            }
            assert_eq!(
                rows.iter()
                    .map(|row| row.matches(&needle).count())
                    .sum::<usize>(),
                1,
                "{width}x{height}: {name} {needle:?} must appear once:\n{}",
                rows.join("\n")
            );
        }
        assert_eq!(count_rows_containing(&rows, "Working with 2 agents"), 1);
        // One clock at a time (#6041): the turn's while it runs, the
        // session's total once it rests.
        let mut worked = working_app();
        worked.cumulative_turn_duration = Duration::from_secs(60);
        let rows = draw(&mut worked, width, height);
        assert_eq!(count_rows_containing(&rows, "worked"), 0, "{rows:#?}");
        assert_eq!(count_rows_containing(&rows, "1m 15s"), 1, "{rows:#?}");
        worked.is_loading = false;
        worked.turn_started_at = None;
        worked.subagent_cache.clear();
        let rows = draw(&mut worked, width, height);
        assert_eq!(count_rows_containing(&rows, "worked 1m"), 1, "{rows:#?}");
        // No dead key hints anywhere in the frame.
        for row in &rows {
            assert!(!row.contains("F1"), "F1 is not receivable: {row}");
            assert!(!row.contains("? help"), "bare ? is composer text: {row}");
        }
    }
}

#[test]
fn idle_frame_keeps_permissions_and_last_turn_metrics() {
    let mut app = working_app();
    app.is_loading = false;
    app.turn_started_at = None;
    app.subagent_cache.clear();
    // 120 columns: the labeled readings ("thinking: max", "context 4%",
    // mark 8) are wider than the bare ones, so at 100 columns the output
    // count (shed priority 7, ahead of the help hint) is shed by design.
    let rows = draw(&mut app, 120, 32);
    let permission = crate::tui::underwater::dial_chip(&app).0;
    let context = format!(
        "context {}",
        crate::tui::context_meter::ContextReading::from_app(&app)
            .unwrap()
            .short()
    );
    for reading in [permission.as_ref(), &context, "40 avg tok/s", "↓ 1.2K"] {
        assert_eq!(count_rows_containing(&rows, reading), 1, "{rows:?}");
    }
    assert_eq!(count_rows_containing(&rows, "Esc to interrupt"), 0);
}

#[test]
fn context_cap_warns_once() {
    let mut app = working_app();
    app.active_route_limits = Some(codewhale_config::route::RouteLimits {
        context_tokens: Some(60),
        ..Default::default()
    });
    // 140 columns: the fixture always paints the filesystem scope notice
    // (`frame_app` pins `sandbox_backend = None`), so the width has to hold
    // the warning with the notice present. The clock halves shed first.
    let rows = draw(&mut app, 140, 32);
    let pct = super::info_context_percent(&app);
    assert!(pct >= 80, "fixture must sit at the cap: {pct}");
    assert_eq!(
        count_rows_containing(&rows, "surface soon — /compact"),
        1,
        "cap warning rows:\n{}",
        rows.join("\n")
    );
    assert_eq!(
        count_rows_containing(&rows, &format!("{pct}%")),
        1,
        "context reading rows:\n{}",
        rows.join("\n")
    );
}

#[test]
fn row_presets_reclaim_rows_and_quiet_them_in_the_composed_frame() {
    use codewhale_runtime::config::ChromeRowPreset;
    let (width, height) = (160u16, 32u16);
    let mut app = working_app();
    let permission = crate::tui::underwater::dial_chip(&app).0.into_owned();
    let (_, model) = app.effective_route_identity_display();
    let context = format!(
        "context {}",
        crate::tui::context_meter::ContextReading::from_app(&app)
            .unwrap()
            .short()
    );
    let full = draw(&mut app, width, height);
    let full_height = app.viewport.last_transcript_area.unwrap().height;
    for fact in [permission.as_str(), "Esc to interrupt", "tok/s", &context] {
        assert_eq!(count_rows_containing(&full, fact), 1, "{full:?}");
    }

    app.posture_bar = ChromeRowPreset::Hidden;
    let rows = draw(&mut app, width, height);
    for fact in [permission.as_str(), "1m 15s", &context] {
        assert_eq!(count_rows_containing(&rows, fact), 1, "{rows:?}");
    }
    assert_eq!(count_rows_containing(&rows, "Esc to interrupt"), 0);

    app.metrics_line = ChromeRowPreset::Hidden;
    let rows = draw(&mut app, width, height);
    assert_eq!(
        app.viewport.last_transcript_area.unwrap().height,
        full_height + 1
    );
    assert_eq!(count_rows_containing(&rows, &context), 0);
    assert_eq!(count_rows_containing(&rows, &model), 0);

    app.posture_bar = ChromeRowPreset::Compact;
    app.metrics_line = ChromeRowPreset::Compact;
    let rows = draw(&mut app, width, height);
    assert_eq!(
        app.viewport.last_transcript_area.unwrap().height,
        full_height
    );
    for fact in [
        permission.as_str(),
        &model,
        &context,
        "ttft 400ms",
        "40 avg tok/s",
    ] {
        assert_eq!(count_rows_containing(&rows, fact), 1, "{rows:?}");
    }
    for gone in [
        "Esc to interrupt",
        "↓ 1.2K",
        crate::tui::shell_key_routing::info_help_hint(app.ui_locale).as_str(),
    ] {
        assert_eq!(count_rows_containing(&rows, gone), 0, "{gone} in {rows:?}");
    }
}

/// Exercise live preset transitions on the same terminal and App, including
/// restoration. Fresh buffers alone cannot expose stale chrome or hitboxes.
#[test]
fn statusline_full_frame_presets_preserve_transcript_composer_and_hitboxes() {
    use crate::tui::tideline::{InteractionAction, InteractionTargetId};
    use codewhale_runtime::config::{ChromeRowPreset, StatusItem};
    use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
    use ratatui::layout::Position;

    for (width, height) in [(40, 12), (60, 16), (80, 24), (100, 32)] {
        let mut app = frame_app();
        app.history = vec![HistoryCell::User {
            content: (0..60)
                .map(|row| format!("transcript-line-{row:02}"))
                .collect::<Vec<_>>()
                .join("\n"),
        }];
        app.resync_history_revisions();
        app.input = "ab中文".to_string();
        app.cursor_position = app.input.chars().count();
        app.composer_border = true;
        app.status_items = StatusItem::default_footer();
        if !app.status_items.contains(&StatusItem::Workspace) {
            app.status_items.push(StatusItem::Workspace);
        }
        app.status_items
            .extend([StatusItem::Ttft, StatusItem::OutputRate, StatusItem::Tokens]);
        app.posture_bar = ChromeRowPreset::Full;
        app.metrics_line = ChromeRowPreset::Full;
        app.session_metrics
            .record_model_call(1_200, 29_600, Some(400), Some(30_000));
        app.session.last_completion_tokens = Some(1_200);
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        let (full, _) = draw_into(&mut app, &mut terminal);
        let full_buffer = terminal.backend().buffer().clone();
        let full_transcript = app.viewport.last_transcript_area.unwrap();
        let full_composer = app.viewport.last_composer_area.unwrap();
        let full_visible = count_rows_containing(&full, "transcript-line-");
        assert!(
            full_visible > 0 && full_visible < 60,
            "populated scrollback fixture"
        );

        for (name, posture, metrics, reclaimed) in [
            ("full", ChromeRowPreset::Full, ChromeRowPreset::Full, 0),
            (
                "metrics-hidden",
                ChromeRowPreset::Full,
                ChromeRowPreset::Hidden,
                1,
            ),
            (
                "posture-hidden",
                ChromeRowPreset::Hidden,
                ChromeRowPreset::Full,
                0,
            ),
            (
                "both-hidden",
                ChromeRowPreset::Hidden,
                ChromeRowPreset::Hidden,
                1,
            ),
            (
                "both-compact",
                ChromeRowPreset::Compact,
                ChromeRowPreset::Compact,
                0,
            ),
            (
                "full-restored",
                ChromeRowPreset::Full,
                ChromeRowPreset::Full,
                0,
            ),
        ] {
            app.posture_bar = posture;
            app.metrics_line = metrics;
            let (rows, cursor) = draw_into(&mut app, &mut terminal);
            let evidence = format!("{width}x{height} {name}\n{}", rows.join("\n"));
            eprintln!("{evidence}");
            let transcript = app.viewport.last_transcript_area.unwrap();
            let composer = app.viewport.last_composer_area.unwrap();
            assert_eq!(
                transcript.height,
                full_transcript.height + reclaimed,
                "{evidence}"
            );
            assert_eq!(composer.y, full_composer.y + reclaimed, "{evidence}");
            assert_eq!(composer.height, full_composer.height, "{evidence}");
            assert_eq!(transcript.bottom(), composer.y, "{evidence}");
            assert_eq!(
                count_rows_containing(&rows, "transcript-line-"),
                full_visible + usize::from(reclaimed),
                "{evidence}"
            );
            assert!(
                rows.iter().any(|row| row.contains("transcript-line-59")),
                "latest transcript survives: {evidence}"
            );
            assert_eq!(app.input, "ab中文");
            assert!(
                rows.iter().all(|row| !row.contains('\u{fffd}')),
                "{evidence}"
            );

            let cursor = cursor.expect("active composer exposes its caret");
            let inner = app.viewport.last_composer_content.unwrap();
            let text = crate::tui::widgets::composer_content_geometry(inner, false).text_area;
            let submit = crate::tui::widgets::active_composer_submit_rect(&app, composer).unwrap();
            assert!(
                text.contains(Position::from(cursor)),
                "caret inside text grid: {evidence}"
            );
            assert_eq!(
                cursor.0,
                text.x + 6,
                "two ASCII and two wide glyphs: {evidence}"
            );
            assert!(
                !submit.contains(Position::from(cursor)),
                "caret cannot hit Send: {evidence}"
            );
            assert!(terminal.backend().cursor_visible());
            terminal
                .backend_mut()
                .assert_cursor_position(Position::from(cursor));
            // Terminal backends skip continuation cells covered by a wide
            // glyph. TestBackend can retain a prior border in those cells;
            // it is not visible terminal text after the wide glyph is drawn.
            let mut painted_input = String::new();
            let mut x = text.x;
            while x < cursor.0 {
                let symbol = terminal.backend().buffer()[(x, cursor.1)].symbol();
                painted_input.push_str(symbol);
                x += unicode_width::UnicodeWidthStr::width(symbol).max(1) as u16;
            }
            assert_eq!(painted_input, "ab中文", "{evidence}");
            app.viewport.composer_click_trace = None;
            assert!(crate::tui::mouse_ui::handle_composer_mouse(
                &mut app,
                MouseEvent {
                    kind: MouseEventKind::Down(MouseButton::Left),
                    column: cursor.0,
                    row: cursor.1,
                    modifiers: KeyModifiers::NONE,
                },
                Instant::now()
            ));
            assert_eq!(
                app.cursor_position,
                app.input.chars().count(),
                "CJK mouse/caret boundary: {evidence}"
            );

            let context = app
                .viewport
                .interaction_targets
                .iter()
                .find(|target| target.id == InteractionTargetId::HEADER_CONTEXT);
            let model = app
                .viewport
                .interaction_targets
                .iter()
                .find(|target| target.id == InteractionTargetId::HEADER_MODEL);
            if metrics == ChromeRowPreset::Hidden {
                assert!(app.viewport.last_infoline_hitboxes.is_empty(), "{evidence}");
                assert!(
                    context.is_none() && model.is_none(),
                    "hidden chrome has no stale actions: {evidence}"
                );
                assert_eq!(count_rows_containing(&rows, "context "), 0, "{evidence}");
            } else {
                let context = context.expect("visible context has an inspector hitbox");
                let model = model.expect("visible model has a picker hitbox");
                assert_eq!(
                    context.mouse_action,
                    Some(InteractionAction::InspectContext)
                );
                assert_eq!(model.mouse_action, Some(InteractionAction::OpenModelPicker));
                for target in [context, model] {
                    assert_eq!(target.keyboard_action, target.mouse_action);
                    assert_eq!(
                        app.viewport
                            .interaction_targets
                            .target_at(target.area.x, target.area.y),
                        Some(target)
                    );
                    assert!(!composer.intersects(target.area), "{evidence}");
                }
                assert_eq!(
                    count_rows_containing(
                        &rows,
                        &format!(
                            "context {}",
                            crate::tui::context_meter::ContextReading::from_app(&app)
                                .unwrap()
                                .short()
                        )
                    ),
                    1,
                    "{evidence}"
                );
            }
            if metrics == ChromeRowPreset::Compact {
                if width >= 60 {
                    for fact in ["ttft", "avg tok/s"] {
                        assert_eq!(count_rows_containing(&rows, fact), 1, "{evidence}");
                    }
                }
                for shed in ["↓ 1.2K", "Ctrl+/ help"] {
                    assert_eq!(count_rows_containing(&rows, shed), 0, "{evidence}");
                }
            }
            if name == "full-restored" {
                let restored = terminal.backend().buffer();
                assert_eq!(restored.area, full_buffer.area);
                for y in full_buffer.area.y..full_buffer.area.bottom() {
                    let mut x = full_buffer.area.x;
                    while x < full_buffer.area.right() {
                        let expected = &full_buffer[(x, y)];
                        assert_eq!(
                            &restored[(x, y)],
                            expected,
                            "restoration leaves no stale visible cell or style at ({x}, {y}): {evidence}"
                        );
                        // Covered continuation cells are not rendered by a
                        // terminal, so TestBackend's retained contents there
                        // are not part of visible restoration.
                        x += unicode_width::UnicodeWidthStr::width(expected.symbol()).max(1) as u16;
                    }
                }
            }
        }
    }
}

/// #5976 supersedes #5950's blanket custom-cost omission, and the cost line
/// now carries confirmed dollars only: an unpriced session shows no money at
/// any width, and a partly priced one shows exactly the confirmed amount.
#[test]
fn statusline_cost_shows_confirmed_dollars_only() {
    use codewhale_config::ProviderKind;
    use codewhale_engine::route_billing::{BillingPresentation, UsageChip};
    use codewhale_runtime::config::{ChromeRowPreset, StatusItem};

    for (width, height) in [(40, 12), (60, 16), (80, 24), (100, 32)] {
        let mut app = frame_app();
        app.history = vec![HistoryCell::User {
            content: "Review saved usage".to_string(),
        }];
        app.resync_history_revisions();
        app.set_provider_identity(ProviderKind::Custom, "my-gateway");
        app.active_route_base_url = "https://gateway.example/v1".to_string();
        app.model = "vendor-model-x".to_string();
        app.reasoning_effort = codewhale_engine::reasoning_preference::ReasoningEffort::High;
        app.billing_presentation = BillingPresentation::Unknown;
        app.session.cost_coverage_unknown_legacy = true;
        app.status_items = vec![StatusItem::ContextPercent, StatusItem::Cost];
        app.posture_bar = ChromeRowPreset::Hidden;
        app.metrics_line = ChromeRowPreset::Compact;
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();

        assert_eq!(app.api_provider, ProviderKind::Custom);
        assert!(matches!(app.cumulative_usage_chip(), UsageChip::Unknown(_)));
        assert_eq!(
            super::session_cost_label(&app),
            "",
            "{width}: an unpriced session shows no money"
        );
        let (rows, _) = draw_into(&mut app, &mut terminal);
        let metrics = rows.join("\n");
        let reading = format!(
            "context {}",
            crate::tui::context_meter::ContextReading::from_app(&app)
                .unwrap()
                .short()
        );
        assert!(metrics.contains(&reading), "{metrics}");
        assert!(!metrics.contains('$'), "{width}: {metrics}");
        assert!(!metrics.contains("cost"), "{width}: {metrics}");

        app.status_items.retain(|item| *item != StatusItem::Cost);
        let (hidden, _) = draw_into(&mut app, &mut terminal);
        assert_eq!(
            hidden, rows,
            "an empty cost line changes no frame at {width}"
        );
        app.status_items.push(StatusItem::Cost);

        // A confirmed amount with a coverage gap prints as that amount alone.
        app.billing_presentation = BillingPresentation::Metered;
        app.session.cost_coverage_unknown_legacy = false;
        app.session.cost_priced_turns = 1;
        app.session.cost_unpriced_turns = 1;
        app.session.session_cost = 0.42;
        assert!(
            matches!(
                app.cumulative_usage_chip(),
                UsageChip::PricedSubtotal { .. }
            ),
            "{:?}",
            app.cumulative_usage_chip()
        );
        let label = super::session_cost_label(&app);
        assert!(
            label.contains("0.42") && !label.contains("unknown"),
            "{label}"
        );
        let (priced, _) = draw_into(&mut app, &mut terminal);
        if width >= 60 {
            assert_eq!(count_rows_containing(&priced, &label), 1, "{priced:?}");
        }
        assert_eq!(app.session.cost_unpriced_turns, 1);
    }
}

#[test]
fn statusline_full_frame_context_reading_updates_below_and_at_warning() {
    use crate::tui::tideline::InteractionTargetId;
    use codewhale_models::{ContentBlock, Message, Role};
    use codewhale_palette::ChromeInk;
    use codewhale_runtime::config::{ChromeRowPreset, StatusItem};

    for (width, height) in [(40, 12), (60, 16), (80, 24), (100, 32)] {
        let mut app = frame_app();
        app.history = vec![HistoryCell::User {
            content: "Keep the context reading visible".to_string(),
        }];
        app.resync_history_revisions();
        app.last_billed_input_tokens = None;
        app.api_messages =
            codewhale_runtime::prompt_zones::AppendLog::from_messages(vec![Message {
                role: Role::User,
                content: vec![ContentBlock::Text {
                    text: "context ".repeat(400),
                    cache_control: None,
                }],
            }]);
        app.input = "next".to_string();
        app.cursor_position = app.input.chars().count();
        app.status_items = StatusItem::default_footer();
        app.posture_bar = ChromeRowPreset::Full;
        app.metrics_line = ChromeRowPreset::Full;
        let (used, _, _) = super::context_usage_snapshot(&app).unwrap();
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        let mut first_geometry = None;
        let mut first_frame = None;

        for pct in [0u8, 10, 79, 80, 10, 0] {
            let window = if pct == 0 {
                // 0.1% rounds to the displayed 0% even with real context.
                used as u64 * 1_000
            } else {
                (used as f64 * 100.0 / f64::from(pct)).round() as u64
            };
            app.active_route_limits = Some(codewhale_config::route::RouteLimits {
                context_tokens: Some(window),
                ..Default::default()
            });
            assert_eq!(super::info_context_percent(&app), pct);
            let (rows, cursor) = draw_into(&mut app, &mut terminal);
            let evidence = format!("{width}x{height} context-{pct}\n{}", rows.join("\n"));
            eprintln!("{evidence}");
            let label = format!("context ~{pct}%");
            assert_eq!(
                count_rows_containing(&rows, &label),
                usize::from(pct > 0),
                "{evidence}"
            );
            assert!(
                rows.iter()
                    .any(|row| row.contains("Keep the context reading visible")),
                "{evidence}"
            );
            let context = app
                .viewport
                .interaction_targets
                .iter()
                .find(|target| target.id == InteractionTargetId::HEADER_CONTEXT);
            assert_eq!(context.is_some(), pct > 0, "{evidence}");
            // Attention, not Failure: the posture bar calls this same >= 80
            // threshold Attention, and the two must not disagree one row apart.
            let value_fg = if pct >= 80 {
                codewhale_palette::grammar::chrome_style(&app.ui_theme, ChromeInk::Attention)
                    .fg
                    .unwrap()
            } else {
                codewhale_palette::grammar::chrome_style(&app.ui_theme, ChromeInk::Info)
                    .fg
                    .unwrap()
            };
            let label_fg = if pct >= 80 {
                codewhale_palette::grammar::chrome_style(&app.ui_theme, ChromeInk::Attention)
                    .fg
                    .unwrap()
            } else {
                app.ui_theme.text_soft
            };
            if let Some(context) = context {
                let buffer = terminal.backend().buffer();
                // The value starts after the "context " label.
                for (x, expected) in [(context.area.x, label_fg), (context.area.x + 8, value_fg)] {
                    assert_eq!(
                        buffer[(x, context.area.y)].fg,
                        expected,
                        "warning ink must also clear after 80%: {evidence}",
                    );
                }
            }
            let geometry = (
                app.viewport.last_transcript_area,
                app.viewport.last_composer_area,
                cursor,
            );
            if let Some(first) = first_geometry {
                assert_eq!(geometry, first, "{evidence}");
            } else {
                first_geometry = Some(geometry);
            }
            if pct == 0 {
                if let Some(first) = first_frame.as_ref() {
                    assert_eq!(
                        terminal.backend().buffer(),
                        first,
                        "returning to 0% clears the warning frame and ink"
                    );
                } else {
                    first_frame = Some(terminal.backend().buffer().clone());
                }
            }
        }
    }
}

#[test]
fn an_empty_context_paints_nothing_until_there_is_something_to_read() {
    use crate::tui::infoline::InfoSegmentId;

    let mut app = frame_app();
    app.api_messages = Default::default();
    app.last_billed_input_tokens = None;
    let reading = |app: &App| {
        super::info_segments(app, 160)
            .into_iter()
            .find(|segment| segment.id == InfoSegmentId::Context)
            .map(|segment| segment.value)
    };
    assert_eq!(super::info_context_percent(&app), 0);
    assert_eq!(reading(&app), None);

    app.context_drop_notice = Some((18_400, Instant::now()));
    assert!(
        reading(&app).is_some_and(|value| value.starts_with("0% ") && value.ends_with("18k")),
        "a fresh drop is still announced"
    );

    app.context_drop_notice = None;
    app.last_billed_input_tokens = Some(app.effective_context_window() / 100 + 1);
    assert_eq!(reading(&app).as_deref(), Some("1%"));
}

#[test]
fn conversation_mode_label_shows_creator_and_nothing_for_standard() {
    for (width, height) in [(80u16, 24u16), (120, 32)] {
        let mut standard = frame_app();
        let standard_rows = draw(&mut standard, width, height);
        assert!(
            standard_rows
                .iter()
                .all(|row| !row.contains("Creator mode") && !row.contains("Standard mode")),
            "{width}x{height}: Standard shows nothing new:\n{}",
            standard_rows.join("\n")
        );

        let mut creator = frame_app();
        creator.install_conversation_mode(Some("creator".to_string()), None);
        let rows = draw(&mut creator, width, height);
        assert_eq!(
            count_rows_containing(&rows, "Creator mode"),
            1,
            "{width}x{height}: the mode name paints once, as text:\n{}",
            rows.join("\n")
        );

        let mut unavailable = frame_app();
        unavailable.install_conversation_mode(
            Some("creator".to_string()),
            Some("Not ready yet in this version.".to_string()),
        );
        let rows = draw(&mut unavailable, width, height);
        assert_eq!(
            count_rows_containing(&rows, "Creator mode (unavailable)"),
            1,
            "{width}x{height}:\n{}",
            rows.join("\n")
        );
    }
}

#[test]
fn a_first_request_shows_the_whole_permission_line_while_it_runs() {
    use crate::tui::shell_key_routing::{ShellBindingId, binding};
    use codewhale_localization::{Locale, MessageId, tr};
    let letters = |text: &str| {
        text.chars()
            .filter(|character| character.is_alphanumeric())
            .collect::<String>()
    };
    for &locale in Locale::shipped() {
        for (edits_in_place, line) in [
            (true, MessageId::FirstPermissionAcceptEdits),
            (false, MessageId::FirstPermissionAsk),
        ] {
            let line = tr(locale, line).replace(
                "{key}",
                binding(ShellBindingId::PermissionCycle).footer_chord,
            );
            for (width, request) in [80, 40]
                .into_iter()
                .flat_map(|width| [(width, 1), (width, 40)])
            {
                let mut app = frame_app();
                app.ui_locale = locale;
                app.guidance =
                    crate::tui::guidance::Guidance::new(true).with_unchosen_permission(true);
                app.footer_hint_uses.clear();
                app.launch.saved_sessions = 0;
                app.launch.edits_in_place = edits_in_place;
                app.mode = codewhale_config::AppMode::Agent;
                app.set_agent_runtime_baseline(
                    true,
                    false,
                    codewhale_execpolicy::ApprovalMode::AcceptEdits,
                );
                app.is_loading = true;
                app.turn_started_at = Some(Instant::now());
                app.add_message(HistoryCell::User {
                    content: vec!["explain this repo"; request].join("\n"),
                });
                app.show_pending_lesson();
                for reply in [None, Some("Reading the project.")] {
                    if let Some(reply) = reply {
                        app.add_message(HistoryCell::Assistant {
                            content: reply.to_string(),
                            streaming: false,
                        });
                    }
                    let rows = draw(&mut app, width, 24);
                    assert_eq!(
                        letters(&rows.concat()).matches(&letters(&line)).count(),
                        1,
                        "{locale:?} {width}x24, {request} lines, reply {reply:?}:\n{}",
                        rows.join("\n")
                    );
                }
            }
        }
    }
}

#[test]
fn message_box_and_dock_give_permission_one_clickable_home() {
    use crate::tui::tideline::{InteractionAction, InteractionTargetId};
    use crate::tui::views::ModalKind;
    use crate::tui::work_surface::WorkSurfacePlacement::{Bottom, Left, Off, Right, Top};
    use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
    for (width, height) in [(80, 24), (120, 36), (160, 44)] {
        for edge in [Top, Left, Right, Bottom, Off] {
            let mut app = frame_app();
            app.composer_border = true;
            app.work_surface.placement = edge;
            let rows = draw(&mut app, width, height);
            let text = rows.join("\n");
            let permissions: Vec<_> = app
                .viewport
                .interaction_targets
                .iter()
                .filter(|target| target.id == InteractionTargetId::PERMISSIONS)
                .copied()
                .collect();
            assert_eq!(permissions.len(), 1, "{edge:?} {text}");
            let target = permissions[0];
            assert_eq!(
                target.mouse_action,
                Some(InteractionAction::OpenPermissions)
            );
            let mode = crate::tui::underwater::dial_chip(&app).0;
            let permission = mode.split(" · ").next().unwrap();
            assert_eq!(text.matches(permission).count(), 1, "{edge:?} {text}");
            let input = app.viewport.last_composer_content.unwrap();
            assert!(!input.intersects(target.area), "{edge:?} {text}");
            assert!(
                rows[usize::from(target.area.y)].contains(permission),
                "{edge:?} {text}"
            );
            assert_eq!(
                text.matches("Describe a task").count(),
                1,
                "{edge:?} {text}"
            );
            let old = app.approval_mode;
            crate::tui::mouse_ui::handle_mouse_event(
                &mut app,
                MouseEvent {
                    kind: MouseEventKind::Down(MouseButton::Left),
                    column: target.area.x,
                    row: target.area.y,
                    modifiers: KeyModifiers::NONE,
                },
                Instant::now(),
            );
            assert_eq!(app.view_stack.top_kind(), Some(ModalKind::Config));
            assert_eq!(app.approval_mode, old);
        }
    }
}

fn foot(app: &mut App, width: u16, height: u16) -> String {
    draw(app, width, height);
    draw(app, width, height).pop().unwrap()
}

fn quiet_app() -> App {
    let mut app = frame_app();
    app.metrics_line = codewhale_runtime::config::ChromeRowPreset::Hidden;
    app.work_surface.placement = crate::tui::work_surface::WorkSurfacePlacement::Top;
    app.sandbox_backend = Some(codewhale_sandbox::SandboxType::None);
    app
}

#[test]
fn a_notice_in_the_foot_keeps_the_sentence_that_says_what_to_do() {
    use crate::tui::app::StatusToastLevel::{Info, Warning};
    let mut app = quiet_app();
    app.push_status_toast(
        "Account not loaded. Run codewhale login. Your provider key still works.",
        Warning,
        Some(60_000),
    );
    for (width, says) in [
        (80, "Account not loaded. Run codewhale login."),
        (120, "Your provider key still works."),
    ] {
        let foot = foot(&mut app, width, 24);
        assert!(foot.contains(says), "{width}: {foot}");
    }
    let mut app = quiet_app();
    app.approval_mode = codewhale_execpolicy::ApprovalMode::Suggest;
    app.push_status_toast(
        "Saved for later. Connect a provider to send.",
        Info,
        Some(60_000),
    );
    let foot = foot(&mut app, 40, 12);
    assert!(foot.contains("Saved for later."), "{foot}");
}

#[test]
fn the_foot_names_what_the_keys_do_now_and_never_half_a_key() {
    let mut app = quiet_app();
    for width in 40..=120 {
        let foot = foot(&mut app, width, 24);
        for (key, whole) in [("Shift", "Shift+Tab Permissions"), ("/ C", "/ Commands")] {
            assert_eq!(foot.contains(key), foot.contains(whole), "{width}: {foot}");
        }
    }
    app.insert_str("/mo");
    for width in [40, 80] {
        let foot = foot(&mut app, width, 24);
        assert!(
            foot.contains("Run [↵]") || foot.contains("Run  ↵ "),
            "{width}: {foot}"
        );
        if width == 80 {
            for words in ["Tab Complete", "↑↓ Select", "Esc Keep typing"] {
                assert!(foot.contains(words), "{width}: {foot}");
            }
        }
        assert!(!foot.contains("Send"), "{width}: {foot}");
    }
    app.slash_menu_hidden = true;
    let foot = foot(&mut app, 80, 24);
    assert!(foot.contains("Send") && !foot.contains("Select"), "{foot}");
}

#[test]
fn there_is_nothing_to_reply_to_before_anybody_has_spoken() {
    let mut app = quiet_app();
    app.history = vec![HistoryCell::System {
        content: "contextual_tips = false".into(),
    }];
    app.resync_history_revisions();
    let rows = draw(&mut app, 80, 24).join("\n");
    assert!(rows.contains("Describe a task"), "{rows}");
    app.add_message(HistoryCell::User {
        content: "audit the shell".into(),
    });
    let rows = draw(&mut app, 80, 24).join("\n");
    assert!(
        rows.contains("Reply") && !rows.contains("Describe a task"),
        "{rows}"
    );
}

#[test]
fn a_panel_in_a_short_window_gets_all_of_it() {
    use crate::tui::views::HelpView;
    use crate::tui::work_surface::bar_visible;
    let mut app = quiet_app();
    for (height, stays) in [(12, false), (24, true)] {
        draw(&mut app, 40, height);
        assert!(bar_visible(&app), "{height}");
        app.view_stack.push(HelpView::new_for_locale(app.ui_locale));
        let rows = draw(&mut app, 40, height);
        assert_eq!(bar_visible(&app), stays, "{}", rows.join("\n"));
        app.view_stack.pop();
        draw(&mut app, 40, height);
        assert!(bar_visible(&app), "{height}");
    }
}

#[test]
fn mounted_message_maps_clicks_to_the_same_wide_and_wrapped_source() {
    use crate::tui::work_surface::WorkSurfacePlacement::{Bottom, Left, Top};
    use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
    for edge in [Top, Left, Bottom] {
        let mut app = frame_app();
        app.composer_border = true;
        app.work_surface.placement = edge;
        app.input = format!("a鲸x\n{}", "letter ".repeat(240));
        app.cursor_position = 0;
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        let (rows, cursor) = draw_into(&mut app, &mut terminal);
        let text = rows.join("\n");
        let input = app.viewport.last_composer_content.unwrap();
        let start = cursor.expect("draft has focus");
        assert_eq!(start.0, input.x);
        assert!(input.height > 1, "{text}");
        assert!(crate::tui::mouse_ui::handle_composer_mouse(
            &mut app,
            MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                column: start.0 + 3,
                row: start.1,
                modifiers: KeyModifiers::NONE,
            },
            Instant::now()
        ));
        assert_eq!(app.cursor_position, 2, "{text}");
        app.cursor_position = app.input.chars().count();
        let (_, cursor) = draw_into(&mut app, &mut terminal);
        assert!(
            app.viewport.last_composer_scroll_offset > 0,
            "{edge:?} {input:?}"
        );
        assert!(input.contains(cursor.unwrap().into()));
    }
}

#[test]
fn the_pier_shows_the_whale_and_readable_actions_on_both_sea_palettes() {
    use codewhale_palette::{DEEP_UI_THEME, SHALLOWS_UI_THEME, ThemeId};
    use codewhale_ratatui::{Caps, color::ColorDepth, detect::Appearance};
    for (id, palette, appearance) in [
        (ThemeId::Deep, DEEP_UI_THEME, Appearance::Dark),
        (ThemeId::Shallows, SHALLOWS_UI_THEME, Appearance::Light),
    ] {
        let mut app = frame_app();
        app.theme_id = id;
        app.ui_theme = palette;
        app.viewport.ocean_caps = Some(Caps {
            depth: ColorDepth::TrueColor,
            ascii: false,
            appearance,
        });
        app.launch.visible = true;
        app.work_surface.placement = crate::tui::work_surface::WorkSurfacePlacement::Top;
        for (width, height) in [(40, 12), (80, 24), (120, 36)] {
            let rows = draw(&mut app, width, height);
            let screen = rows.join("\n");
            // This local project offers task starters. The help action is
            // present on both the project and empty-workspace menus.
            assert!(screen.contains("What Codewhale can do"), "{screen}");
            if width >= 80 {
                let whale = rows
                    .iter()
                    .skip(1)
                    .flat_map(|row| row.chars().skip(width as usize / 2))
                    .filter(|c| ('\u{2801}'..='\u{28ff}').contains(c))
                    .count();
                assert!(whale > 0, "the whale disappeared on {id:?}: {screen}");
            }
        }
    }
}

#[test]
fn panel_and_checkpoint_text_is_readable_on_the_first_animated_frame() {
    use crate::tui::history::NoticeCell;
    use crate::tui::work_surface::{self, RailPanel, WorkSurfacePlacement};
    use codewhale_engine::tools::todo::TodoStatus;
    use codewhale_palette::{DEEP_UI_THEME, SHALLOWS_UI_THEME, ThemeId};
    use codewhale_ratatui::{Caps, color::ColorDepth, detect::Appearance};

    fn assert_readable(app: &mut App, word: &str) {
        let mut terminal = Terminal::new(TestBackend::new(100, 30)).unwrap();
        let (rows, _) = draw_into(app, &mut terminal);
        let buf = terminal.backend().buffer();
        let cells = buf
            .content
            .chunks_exact(usize::from(buf.area.width))
            .flat_map(|row| row.windows(word.len()))
            .find(|cells| cells.iter().map(|c| c.symbol()).collect::<String>() == word)
            .unwrap_or_else(|| panic!("missing {word}\n{}", rows.join("\n")));
        // TestBackend stores palette tokens. Apply the terminal backend's
        // remapping before measuring the visible colors, especially on Shallows.
        for mut cell in cells.iter().cloned() {
            crate::tui::color_compat::adapt_cell_colors(
                &mut cell,
                codewhale_palette::ColorDepth::TrueColor,
                app.ui_theme.mode,
                app.theme_id,
                &app.ui_theme,
                None,
            );
            let contrast = codewhale_palette::contrast_ratio(cell.fg, cell.bg)
                .expect("truecolor text on the panel surface");
            assert!(
                contrast >= codewhale_palette::AA_BODY_CONTRAST,
                "{word} at {contrast}: {cell:?}"
            );
        }
    }

    for (id, palette, appearance) in [
        (ThemeId::Deep, DEEP_UI_THEME, Appearance::Dark),
        (ThemeId::Shallows, SHALLOWS_UI_THEME, Appearance::Light),
    ] {
        let mut app = frame_app();
        app.theme_id = id;
        app.ui_theme = palette;
        app.viewport.ocean_caps = Some(Caps {
            depth: ColorDepth::TrueColor,
            ascii: false,
            appearance,
        });
        app.low_motion = false;
        app.fancy_animations = true;
        app.work_surface.placement = WorkSurfacePlacement::Top;
        app.add_message(HistoryCell::User {
            content: "Keep the station name".into(),
        });
        app.todos
            .try_lock()
            .unwrap()
            .add("Calibration".into(), TodoStatus::InProgress);
        work_surface::select_dock_panel(&mut app, RailPanel::Tasks);
        work_surface::release_focus(&mut app);
        assert_readable(&mut app, "Calibration");

        let index = app.virtual_cell_count();
        app.add_message(HistoryCell::Notice(NoticeCell::made_room(
            "station",
            "Saved a checkpoint".into(),
            Some("Northwash".into()),
        )));
        assert!(crate::tui::ui::open_details_pager_for_cell(&mut app, index));
        assert_readable(&mut app, "Northwash");
    }
}

#[test]
fn send_and_compaction_keep_each_message_visible_through_the_transition() {
    use crate::tui::ui::{apply_compaction_completed, apply_compaction_started};
    let record = std::env::var_os("CODEWHALE_TEST_RECORD_TRANSITION").is_some();
    for reduced in [false, true] {
        let mut app = frame_app();
        app.low_motion = reduced;
        app.fancy_animations = true;
        app.launch.visible = true;
        let mut terminal = Terminal::new(TestBackend::new(100, 30)).unwrap();
        draw_into(&mut app, &mut terminal);
        app.add_message(HistoryCell::User {
            content: "Review the manifest".into(),
        });
        app.launch.visible = false;
        app.is_loading = true;
        app.turn_started_at = Some(Instant::now());
        let mut surfaced = false;
        let mut dived = false;
        let step = if record { 16 } else { 250 };
        for millis in (0..=14000).step_by(step) {
            if millis == 2000 {
                app.add_message(HistoryCell::Assistant {
                    content: "All entries accounted for".into(),
                    streaming: false,
                });
            }
            if millis == 4000 {
                apply_compaction_started(&mut app, "sample".into(), true);
            }
            if millis == 8000 {
                apply_compaction_completed(
                    &mut app,
                    "sample",
                    true,
                    "Saved the manifest".into(),
                    Some(9),
                    Some(3),
                    Some("All entries verified".into()),
                );
            }
            app.shore
                .set_animation_elapsed(Duration::from_millis(millis));
            let (rows, _) = draw_into(&mut app, &mut terminal);
            if record {
                eprintln!(
                    "frame {reduced} {millis} {}",
                    serde_json::to_string(&rows).unwrap()
                );
            }
            let count = |text| count_rows_containing(&rows, text);
            assert_eq!(count("Review the manifest"), 1, "{millis} ms: {rows:?}");
            assert_eq!(
                count("All entries accounted for"),
                usize::from(millis >= 2000),
                "{millis} ms: {rows:?}"
            );
            assert_eq!(
                count("Made room"),
                usize::from(millis >= 8000),
                "{millis} ms: {rows:?}"
            );
            dived |= app.shore.water.diving();
            surfaced |= (4000..8000).contains(&millis) && app.is_compacting;
        }
        assert_eq!(dived, !reduced);
        assert!(surfaced);
        assert!(!app.is_compacting);
    }
}
