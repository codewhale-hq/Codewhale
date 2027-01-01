use super::*;

fn click(app: &mut App, line: usize) {
    let area = app.viewport.last_transcript_area.expect("transcript");
    let offset = line - app.viewport.last_transcript_top + app.viewport.last_transcript_padding_top;
    let row = area.y + u16::try_from(offset).unwrap();
    assert!(row < area.bottom());
    for kind in [
        MouseEventKind::Down(MouseButton::Left),
        MouseEventKind::Up(MouseButton::Left),
    ] {
        handle_mouse_event(
            app,
            MouseEvent {
                kind,
                column: area.x + 3,
                row,
                modifiers: KeyModifiers::NONE,
            },
            Instant::now(),
        );
    }
}

fn row(app: &App, cell: usize, line: usize) -> usize {
    app.viewport
        .transcript_cache
        .line_meta()
        .iter()
        .position(|meta| meta.cell_line() == Some((cell, line)))
        .expect("visible thought row")
}

#[test]
fn click_the_same_heading_twice_while_another_cell_is_last() {
    for streaming in [false, true] {
        let mut app = create_test_app();
        app.show_thinking = true;
        app.thinking_default_expanded = false;
        app.push_history_cell(long_reasoning("first", false));
        app.push_history_cell(HistoryCell::Assistant {
            content: "another line".into(),
            streaming,
        });
        let _ = render_underwater_test_app(&mut app, 100, 54);
        let header = row(&app, 0, 0);
        click(&mut app, header);
        assert_eq!(app.cell_folds.get(&0), Some(&TranscriptFold::Expanded));
        let _ = render_underwater_test_app(&mut app, 100, 54);
        let body = row(&app, 0, 1);
        click(&mut app, body);
        assert_eq!(app.cell_folds.get(&0), Some(&TranscriptFold::Expanded));
        let header = row(&app, 0, 0);
        click(&mut app, header);
        assert_eq!(app.cell_folds.get(&0), Some(&TranscriptFold::Collapsed));
        assert!(!app.cell_folds.contains_key(&1));
        let _ = render_underwater_test_app(&mut app, 100, 54);
        let header = row(&app, 0, 0);
        click(&mut app, header);
        assert_eq!(app.cell_folds.get(&0), Some(&TranscriptFold::Expanded));
    }
}
