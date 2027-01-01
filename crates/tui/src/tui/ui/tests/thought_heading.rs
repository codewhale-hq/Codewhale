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

#[test]
fn a_long_thought_keeps_its_heading_while_the_reply_grows() {
    for (width, height, streaming) in [(80, 24, false), (117, 47, true)] {
        let mut app = create_test_app();
        app.show_thinking = true;
        app.thinking_default_expanded = false;
        app.is_loading = streaming;
        app.push_history_cell(HistoryCell::Assistant {
            content: "Earlier observation.\n".repeat(60),
            streaming: false,
        });
        app.push_history_cell(reasoning_with_lines("reef", 84, false));
        app.push_history_cell(HistoryCell::Assistant {
            content: "The reply".into(),
            streaming,
        });
        let _ = render_underwater_test_app(&mut app, width, height);
        let header = row(&app, 1, 0);
        let top = app.viewport.last_transcript_top;
        assert!(top > 0);
        for _ in 0..2 {
            click(&mut app, header);
            let open = render_underwater_test_app(&mut app, width, height);
            assert_eq!(app.viewport.last_transcript_top, top, "{open}");
            assert!(open.contains("reef line 01"), "{open}");
            assert!(!open.contains("reef line 84"), "{open}");
            if streaming {
                let HistoryCell::Assistant { content, .. } = &mut app.history[2] else {
                    unreachable!()
                };
                content.push_str("\nNext line");
                app.bump_history_cell(2);
                let _ = render_underwater_test_app(&mut app, width, height);
                assert_eq!(app.viewport.last_transcript_top, top);
            }
            click(&mut app, header);
            let closed = render_underwater_test_app(&mut app, width, height);
            assert!(!closed.contains("reef line 01"), "{closed}");
            assert!(closed.contains("The reply"), "{closed}");
        }
    }
}

#[test]
fn space_on_a_filtered_thought_leaves_scrolling_in_the_users_hands() {
    let mut app = create_test_app();
    app.show_thinking = true;
    app.thinking_default_expanded = false;
    app.push_history_cell(HistoryCell::User {
        content: "Filtered prompt".into(),
    });
    app.push_history_cell(reasoning_with_lines("reef", 84, false));
    app.collapsed_cells.insert(0);
    let _ = render_underwater_test_app(&mut app, 80, 24);
    select_original_cell(&mut app, 1);
    let _ = render_underwater_test_app(&mut app, 80, 24);
    assert!(handle_transcript_space(&mut app));
    let open = render_underwater_test_app(&mut app, 80, 24);
    assert!(open.contains("reef line 01"), "{open}");
    let top = app.viewport.last_transcript_top;
    app.scroll_down(4);
    let _ = render_underwater_test_app(&mut app, 80, 24);
    assert_eq!(app.viewport.last_transcript_top, top + 4);
    app.scroll_to_bottom();
    let tail = render_underwater_test_app(&mut app, 80, 24);
    assert!(tail.contains("reef line 84"), "{tail}");
    assert!(app.viewport.transcript_scroll.is_at_tail());
}
