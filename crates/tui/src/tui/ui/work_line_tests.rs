use super::*;
use crate::tui::history::{HistoryCell, ToolCell, ToolStatus};
use crate::tui::tool_routing::{
    handle_tool_call_complete, handle_tool_call_started, handle_tool_execution_started,
};
use crate::tui::widgets::{ChatWidget, Renderable};
use codewhale_engine::tools::spec::ToolResult;
use ratatui::{buffer::Buffer, layout::Rect};
use serde_json::{Value, json};
use std::time::Duration;

fn app() -> App {
    let mut app = crate::tui::test_support::test_app_with_options(crate::tui::app::TuiOptions {
        skip_onboarding: true,
        ..crate::tui::test_support::test_tui_options(std::path::PathBuf::from("."))
    });
    app.tool_collapse_mode = crate::tui::app::ToolCollapseMode::Compact;
    app.add_message(HistoryCell::User {
        content: "start the preview".to_string(),
    });
    app.is_loading = true;
    app
}

fn start(app: &mut App, id: &str, name: &str, input: Value) {
    handle_tool_call_started(app, id, name, &input);
    handle_tool_execution_started(app, id);
}

fn run(app: &mut App, id: &str, name: &str, input: Value, result: ToolResult) {
    start(app, id, name, input);
    handle_tool_call_complete(app, id, name, &Ok(result));
}

fn read_two_files(app: &mut App) {
    for (id, path) in [("read-1", "src/one.rs"), ("read-2", "src/two.rs")] {
        run(
            app,
            id,
            "read",
            json!({"path": path}),
            ToolResult::success("saved file text"),
        );
        app.flush_active_cell();
    }
}

fn end_turn(app: &mut App) {
    app.flush_active_cell();
    app.add_message(HistoryCell::Assistant {
        content: "The preview is up.".to_string(),
        streaming: false,
    });
    app.turn_work_durations.insert(0, Duration::from_secs(9));
    app.is_loading = false;
}

fn drawn(app: &mut App) -> String {
    let area = Rect::new(0, 0, 80, 24);
    let mut buffer = Buffer::empty(area);
    ChatWidget::new(app, area).render(area, &mut buffer);
    (0..area.height)
        .map(|y| {
            (0..area.width)
                .map(|x| buffer[(x, y)].symbol())
                .collect::<String>()
                .trim_end()
                .to_string()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn command_index(app: &App) -> usize {
    (0..app.virtual_cell_count())
        .find(|index| {
            matches!(
                app.cell_at_virtual_index(*index),
                Some(HistoryCell::Tool(ToolCell::Exec(_)))
            )
        })
        .expect("command row")
}

fn status(app: &App, index: usize) -> ToolStatus {
    match app.cell_at_virtual_index(index) {
        Some(HistoryCell::Tool(ToolCell::Exec(exec))) => exec.status,
        _ => panic!("expected the command row"),
    }
}

fn background_result(id: &str) -> ToolResult {
    ToolResult::success(format!("Background task started: {id}")).with_metadata(json!({
        "status": "Running", "task_id": id, "command": "npm run preview",
    }))
}

#[test]
fn a_waiting_question_keeps_its_row_beside_the_folded_work() {
    let mut app = app();
    read_two_files(&mut app);
    let question = json!({"questions": [{
        "id": "port", "header": "Port", "question": "Which port should the preview use?",
        "options": [{"label": "3000", "description": "Default"}, {"label": "8080", "description": "Alternate"}]
    }]});
    start(&mut app, "ask-1", "request_user_input", question);
    let index = app.tool_cells["ask-1"];

    let waiting = drawn(&mut app);
    assert!(app.collapsed_cell_map.contains(&index), "{waiting}");
    assert!(waiting.contains("2 steps \u{203A}"), "{waiting}");
    assert!(waiting.contains("waiting for you"), "{waiting}");
    assert!(
        waiting.contains("Which port should the preview use?"),
        "{waiting}"
    );

    handle_tool_call_complete(
        &mut app,
        "ask-1",
        "request_user_input",
        &Ok(ToolResult::success("{\"answers\":{\"port\":\"3000\"}}")),
    );
    end_turn(&mut app);
    let answered = drawn(&mut app);
    assert!(!answered.contains("waiting for you"), "{answered}");
    assert!(answered.contains("Worked for 9s"), "{answered}");
}

#[test]
fn a_command_still_running_after_the_turn_keeps_its_row_until_it_finishes() {
    for interrupted in [false, true] {
        let mut app = app();
        app.current_session_id = Some("work-line".to_string());
        let manager = app
            .runtime_services
            .shell_manager
            .clone()
            .expect("shell manager");
        let task_id = manager
            .lock()
            .unwrap()
            .execute_with_options_env_for_session(
                if cfg!(windows) {
                    "ping -n 61 127.0.0.1"
                } else {
                    "sleep 60"
                },
                None,
                1_000,
                true,
                None,
                false,
                None,
                Default::default(),
                "work-line",
            )
            .expect("background command")
            .task_id
            .expect("task id");
        read_two_files(&mut app);
        run(
            &mut app,
            "serve-1",
            "bash",
            json!({"command": "npm run preview", "background": true}),
            background_result(&task_id),
        );
        if interrupted {
            app.finalize_active_cell_as_interrupted();
        }
        end_turn(&mut app);
        refresh_shell_exec_live_output(&mut app);
        let index = command_index(&app);
        assert_eq!(status(&app, index), ToolStatus::Running);

        let running = drawn(&mut app);
        assert!(app.collapsed_cell_map.contains(&index), "{running}");
        assert!(running.contains("Worked for 9s"), "{running}");
        assert!(running.contains("npm run preview"), "{running}");
        assert!(!running.contains("src/one.rs"), "{running}");

        manager
            .lock()
            .unwrap()
            .kill(&task_id)
            .expect("stop command");
        refresh_shell_exec_live_output(&mut app);
        assert_ne!(status(&app, index), ToolStatus::Running);
        let settled = drawn(&mut app);
        assert!(!app.collapsed_cell_map.contains(&index), "{settled}");
        assert!(settled.contains("The preview is up."), "{settled}");
    }
}
