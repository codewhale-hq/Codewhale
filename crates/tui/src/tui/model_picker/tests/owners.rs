use super::*;

fn row_with_maker(
    provider: ProviderKind,
    id: &str,
    maker: (&'static str, &'static str),
) -> ModelPickerRow {
    let mut row = model_row(provider, true);
    row.id = id.to_string();
    row.metadata.maker = Some(ModelMaker {
        id: maker.0,
        name: maker.1,
    });
    row
}

fn owner_picker() -> ModelPickerView {
    let mut picker = test_picker();
    picker.view = ModelListView::Catalog;
    picker.model_rows = vec![
        row_with_maker(ProviderKind::Openai, "gpt-5", ("openai", "OpenAI")),
        row_with_maker(ProviderKind::Deepseek, "gpt-5-relay", ("openai", "OpenAI")),
        row_with_maker(
            ProviderKind::Anthropic,
            "claude-5",
            ("anthropic", "Anthropic"),
        ),
    ];
    picker.selected_model_idx = 1;
    picker
}

#[test]
fn a_model_row_opens_its_provider_and_maker_pages_and_escape_returns() {
    let mut picker = owner_picker();
    render_text(&picker, 140, 30);
    let expected_maker = picker
        .selected_row_link_target(RowLink::Maker)
        .expect("maker link");
    let expected_count = picker
        .model_rows
        .iter()
        .filter(|row| {
            row.metadata
                .maker
                .as_ref()
                .is_some_and(|m| m.id == expected_maker)
        })
        .count();
    let expected_provider = picker
        .selected_row_link_target(RowLink::Provider)
        .expect("provider link");
    picker.handle_key(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE));
    assert_eq!(picker.row_link, Some(RowLink::Maker));
    picker.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert_eq!(
        picker.maker_filter.as_deref(),
        Some(expected_maker.as_str())
    );
    assert_eq!(picker.model_row_count(), expected_count);
    let screen = render_text(&picker, 140, 30);
    assert!(
        screen.contains("OpenAI") || screen.contains("Anthropic"),
        "{screen}"
    );
    picker.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(picker.maker_filter.is_none());
    assert_eq!(picker.selected_model_idx, 1);

    render_text(&picker, 140, 30);
    picker.handle_key(KeyEvent::new(KeyCode::Left, KeyModifiers::NONE));
    assert_eq!(picker.row_link, Some(RowLink::Provider));
    picker.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert_eq!(
        picker.provider_filter.as_deref(),
        Some(expected_provider.as_str())
    );
    assert_eq!(picker.model_row_count(), 1);
    picker.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(picker.provider_filter.is_none());
    assert_eq!(picker.selected_model_idx, 1);
}

#[test]
fn clicking_the_owner_names_opens_each_page() {
    let mut picker = owner_picker();
    render_text(&picker, 150, 30);
    let maker_rect = picker
        .hits
        .borrow()
        .cells
        .iter()
        .find(|(_, (row, cell))| *row == 0 && *cell == 1)
        .map(|(rect, _)| *rect)
        .expect("maker cell hitbox");
    picker.handle_mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: maker_rect.x,
        row: maker_rect.y,
        modifiers: KeyModifiers::NONE,
    });
    let first_maker = picker.visible_model_rows()[0]
        .metadata
        .maker
        .as_ref()
        .map(|maker| maker.id.to_owned());
    assert_eq!(picker.maker_filter, first_maker);
    picker.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    render_text(&picker, 150, 30);
    let provider_rect = picker
        .hits
        .borrow()
        .cells
        .iter()
        .find(|(_, (row, cell))| *row == 0 && *cell == 0)
        .map(|(rect, _)| *rect)
        .expect("provider cell hitbox");
    let expected_provider = row_provider_filter_key(&picker.visible_model_rows()[0]);
    picker.handle_mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: provider_rect.x,
        row: provider_rect.y,
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!(picker.provider_filter, expected_provider);
}

#[test]
fn escape_cancels_link_focus_and_nested_pages_restore_the_previous_search() {
    let mut picker = owner_picker();
    picker.update_query("gpt-5".into());
    let press = |picker: &mut ModelPickerView, key| {
        picker.handle_key(KeyEvent::new(key, KeyModifiers::NONE))
    };
    press(&mut picker, KeyCode::Right);
    assert_eq!(picker.row_link, Some(RowLink::Maker));
    press(&mut picker, KeyCode::Esc);
    assert_eq!(picker.row_link, None);
    assert_eq!(picker.query, "gpt-5");
    let original = picker.resolved_model();
    press(&mut picker, KeyCode::Right);
    press(&mut picker, KeyCode::Enter);
    assert_eq!(picker.query, "");
    assert_eq!(picker.maker_filter.as_deref(), Some("openai"));
    press(&mut picker, KeyCode::Left);
    press(&mut picker, KeyCode::Enter);
    assert!(picker.provider_filter.is_some());
    press(&mut picker, KeyCode::Esc);
    assert_eq!(picker.maker_filter.as_deref(), Some("openai"));
    press(&mut picker, KeyCode::Esc);
    assert_eq!(picker.query, "gpt-5");
    assert_eq!(picker.resolved_model(), original);
    assert!(!picker.broad_filter_active());
}

#[test]
fn moving_to_another_model_cancels_link_focus() {
    let mut picker = owner_picker();
    picker.handle_key(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE));
    assert_eq!(picker.row_link, Some(RowLink::Maker));
    picker.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    assert_eq!(picker.row_link, None);
    assert!(picker.filter_history.is_empty());
}

#[test]
fn returning_from_each_owner_restores_the_exact_route_after_reordering() {
    for key in [KeyCode::Left, KeyCode::Right] {
        let mut picker = owner_picker();
        for row in &mut picker.model_rows {
            row.id = "same-name".to_string();
        }
        let original = picker.highlighted_route().expect("highlighted route");
        let row = picker
            .key_rows()
            .iter()
            .position(|row| row.key.code == key)
            .expect("owner shortcut");
        picker.run_key_row(row);
        assert!(picker.row_link.is_some());
        picker.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(picker.broad_filter_active());
        picker.pinned_models = vec![PinnedModel {
            provider: original
                .1
                .clone()
                .unwrap_or_else(|| original.0.as_str().to_owned()),
            model: original.2.clone(),
            label: None,
        }];
        *picker.projection.get_mut() = None;
        picker.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert_eq!(picker.selected_model_idx, 0);
        assert_eq!(picker.highlighted_route(), Some(original));
    }
}

#[test]
fn escape_broadens_a_maker_search_without_losing_the_query() {
    let mut picker = owner_picker();
    picker.update_query("gpt-5".to_string());
    for key in [KeyCode::Right, KeyCode::Enter] {
        picker.handle_key(KeyEvent::new(key, KeyModifiers::NONE));
    }
    assert_eq!(picker.owner_filter_label().as_deref(), Some("OpenAI"));
    picker.update_query("claude-5".to_string());
    assert!(picker.broaden_search());
    picker.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert_eq!(picker.query, "claude-5");
    assert!(picker.filter_history.is_empty());
    assert!(!picker.broad_filter_active());
    assert_eq!(picker.resolved_model(), "claude-5");
}

#[test]
fn sorting_by_maker_in_either_direction_leaves_unknowns_last() {
    let mut picker = owner_picker();
    picker.model_rows[1].metadata.maker = None;
    for (descending, first) in [(false, "Anthropic"), (true, "OpenAI")] {
        picker.set_sort(Some(ModelSort {
            column: ModelSortColumn::Maker,
            descending,
        }));
        let rows = picker.visible_model_rows();
        assert_eq!(rows[0].metadata.maker.as_ref().unwrap().name, first);
        assert!(rows[rows.len() - 1].metadata.maker.is_none());
    }
}
