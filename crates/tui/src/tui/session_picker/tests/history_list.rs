use super::*;

fn history() -> SessionPickerView {
    let today = Local::now().date_naive();
    let sessions = [0, 1, 4, 12, 60, 120, 180]
        .into_iter()
        .enumerate()
        .map(|(index, days)| {
            let mut session = test_session(index, &format!("row {index}"));
            session.updated_at = (today - chrono::Days::new(days))
                .and_hms_opt(12, 0, 0)
                .unwrap()
                .and_local_timezone(Local)
                .earliest()
                .unwrap()
                .with_timezone(&Utc);
            session
        })
        .collect();
    picker_with(sessions, None)
}

#[test]
fn dates_do_not_get_mouse_hits_or_numbers() {
    let mut view = history();
    let area = Rect::new(0, 0, 124, 40);
    let mut buf = Buffer::empty(area);
    view.render(area, &mut buf);
    let text = buffer_text(&buf, area);
    for label in ["Today", "Yesterday", "Last 7 days", "Last 30 days"] {
        let y = row_containing(&buf, area, label).unwrap_or_else(|| panic!("{label}: {text}"));
        assert!(
            !view
                .last_row_hitboxes
                .borrow()
                .iter()
                .any(|(row, _)| *row == y)
        );
    }
    assert!(text.contains("3. row 2"), "{text}");
    assert!(view.select_visible_shortcut('3'));
    assert_eq!(view.selected_session().unwrap().title, "row 2");
    view.cycle_sort();
    view.render(area, &mut buf);
    assert!(!buffer_text(&buf, area).contains("Last 30 days"));
}

#[test]
fn the_selected_row_survives_many_sections_at_short_heights() {
    let mut view = history();
    for &locale in Locale::shipped() {
        view.locale = locale;
        for (width, height) in [(40, 12), (60, 16), (94, 22), (132, 40)] {
            let area = Rect::new(0, 0, width, height);
            for index in (0..view.filtered.len()).chain((0..view.filtered.len()).rev()) {
                view.selected = index;
                let mut buf = Buffer::empty(area);
                view.render(area, &mut buf);
                let hits = view.last_row_hitboxes.borrow();
                assert!(
                    hits.iter().any(|(_, i)| *i == index),
                    "{locale:?} {width}x{height} {index}: {}",
                    buffer_text(&buf, area)
                );
                for &(y, i) in hits.iter() {
                    assert!(
                        buffer_row_text(&buf, area, y).contains(&format!("row {i}")),
                        "{locale:?} {width}x{height} {i}: {}",
                        buffer_text(&buf, area)
                    );
                }
            }
        }
    }
}

#[test]
fn a_title_longer_than_thirty_two_cells_gets_the_whole_available_row() {
    let title = "A careful audit of the database migration";
    let session = test_session(0, title);
    for selected in [false, true] {
        let width = title.width() as u16 + 3;
        let line = super::super::history_list::session_row(
            &session,
            "1. ",
            false,
            false,
            selected,
            width,
            Locale::En,
        );
        assert_eq!(line.to_string(), format!("1. {title}"));
    }
}
