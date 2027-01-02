use super::*;

#[test]
fn letter_shortcuts_work_with_shift_in_every_view() {
    for view in [ProviderListView::Configured, ProviderListView::Catalog] {
        for modifiers in [KeyModifiers::NONE, KeyModifiers::SHIFT] {
            let mut picker = everyday_picker_with_saved_key();
            if view == ProviderListView::Catalog {
                picker.toggle_view();
            }
            let code = 'M';
            let action = picker.handle_key(KeyEvent::new(KeyCode::Char(code), modifiers));
            assert!(
                !matches!(action, ViewAction::None) || picker.stage == Stage::ModelPick,
                "M must open the models in {view:?}: {action:?}"
            );
            assert!(picker.query.is_empty(), "{}", picker.query);

            let mut picker = everyday_picker_with_saved_key();
            if view == ProviderListView::Catalog {
                picker.toggle_view();
            }
            let code = 'R';
            picker.handle_key(KeyEvent::new(KeyCode::Char(code), modifiers));
            assert_eq!(picker.stage, Stage::KeyEntry, "R in {view:?}");
        }
    }
}

#[test]
fn alt_shift_letters_match_alt_letters_while_filtering_and_in_the_key_list() {
    for open_keys in [false, true] {
        for (code, modifiers) in [
            ('r', KeyModifiers::ALT),
            ('R', KeyModifiers::ALT),
            ('R', KeyModifiers::ALT | KeyModifiers::SHIFT),
        ] {
            let mut picker = everyday_picker_with_saved_key();
            picker.handle_key(key(KeyCode::Char('/')));
            for letter in "deep".chars() {
                picker.handle_key(key(KeyCode::Char(letter)));
            }
            if open_keys {
                picker.handle_key(key(KeyCode::Char('?')));
            }
            picker.handle_key(KeyEvent::new(KeyCode::Char(code), modifiers));
            assert_eq!(
                picker.stage,
                Stage::KeyEntry,
                "{code} {modifiers:?} open_keys={open_keys}"
            );
            assert_eq!(picker.query, "deep");
        }
    }
}

#[test]
fn every_listed_provider_key_does_what_pressing_it_in_the_list_does() {
    let _lock = crate::test_support::lock_test_env();
    let state = |picker: &ProviderPickerView, action: ViewAction| {
        format!(
            "{action:?} {:?} {:?} {:?} {} {}",
            picker.stage,
            picker.view,
            picker.selected_idx,
            picker.search_mode,
            picker.show_all_providers
        )
    };
    let fresh = |view| {
        let mut picker = everyday_picker_with_saved_key();
        if view == ProviderListView::Catalog {
            picker.toggle_view();
        }
        picker
    };
    for view in [ProviderListView::Configured, ProviderListView::Catalog] {
        let count = fresh(view).list_key_rows().len();
        assert!(count >= 9, "{count}");
        for index in 0..count {
            let mut direct = fresh(view);
            let pressed = direct.list_key_rows()[index].key;
            let action = direct.handle_key(pressed);
            let expected = state(&direct, action);
            let untouched = fresh(view);
            assert_ne!(
                expected,
                state(&untouched, ViewAction::None),
                "{pressed:?} is listed in {view:?} and does nothing"
            );
            let mut listed = fresh(view);
            listed.handle_key(key(KeyCode::Char('?')));
            for _ in 0..index {
                listed.handle_key(key(KeyCode::Down));
            }
            let action = listed.handle_key(key(KeyCode::Enter));
            assert_eq!(state(&listed, action), expected, "{pressed:?} in {view:?}");
        }
    }
}

#[test]
fn listed_provider_keys_work_while_search_text_is_present() {
    let _lock = crate::test_support::lock_test_env();
    let state = |picker: &ProviderPickerView, action: ViewAction| {
        format!(
            "{action:?} {:?} {:?} {:?} {}",
            picker.stage, picker.view, picker.selected_idx, picker.show_all_providers
        )
    };
    let fresh = |view, searching: bool| {
        let mut picker = everyday_picker_with_saved_key();
        if view == ProviderListView::Catalog {
            picker.toggle_view();
        }
        if searching {
            picker.handle_key(key(KeyCode::Char('/')));
            for ch in "deep".chars() {
                picker.handle_key(key(KeyCode::Char(ch)));
            }
        }
        picker
    };
    for view in [ProviderListView::Configured, ProviderListView::Catalog] {
        let keys: Vec<_> = fresh(view, false)
            .list_key_rows()
            .into_iter()
            .map(|row| row.key)
            .collect();
        assert!(keys.len() >= 9, "{keys:?}");
        assert!(keys.iter().any(|key| key.code == KeyCode::Char('/')));
        let filtered: Vec<_> = fresh(view, true)
            .list_key_rows()
            .into_iter()
            .map(|row| row.key)
            .collect();
        assert_eq!(
            filtered,
            keys.into_iter()
                .filter(|key| !matches!(key.code, KeyCode::Char('/') | KeyCode::Tab))
                .collect::<Vec<_>>(),
            "{view:?}"
        );
        for pressed in filtered {
            let mut direct = fresh(view, false);
            let action = direct.handle_key(pressed);
            let expected = state(&direct, action);
            let mut searching = fresh(view, true);
            assert_eq!(searching.query, "deep");
            let action = searching.handle_key(pressed);
            assert_eq!(
                state(&searching, action),
                expected,
                "{pressed:?} in {view:?} while searching"
            );
            if pressed == KeyEvent::new(KeyCode::Char('l'), KeyModifiers::ALT) {
                assert_eq!(searching.view, ProviderListView::Local);
                assert!(searching.query.is_empty());
                assert!(!searching.search_mode);
                assert!(searching.search_origin.is_none());
                assert!(searching.row_visible(searching.selected_idx));
            } else {
                assert!(searching.search_mode, "{pressed:?} ended the search");
                assert_eq!(searching.query, "deep", "{pressed:?} edited the query");
            }
        }
    }
}

#[test]
fn provider_search_returns_to_a_visible_route_after_a_refresh_or_view_change() {
    let _lock = crate::test_support::lock_test_env();
    let mut picker = everyday_picker_with_saved_key();
    picker.toggle_view();
    move_to_provider(&mut picker, ProviderKind::Anthropic);
    picker.update_query("deep".into());
    let mut fresh = everyday_picker_with_saved_key();
    for row in &mut fresh.rows {
        row.is_configured = row.provider == ProviderKind::Deepseek;
    }
    fresh.rows.reverse();
    picker.finish_connection_check(fresh);
    picker.handle_key(key(KeyCode::Esc));
    assert_eq!(picker.selected_provider(), ProviderKind::Anthropic);
    picker.update_query("deep".into());
    picker.handle_key(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::ALT));
    assert_eq!(picker.view, ProviderListView::Configured);
    picker.handle_key(key(KeyCode::Esc));
    assert!(picker.row_visible(picker.selected_idx));
    assert_eq!(picker.selected_provider(), ProviderKind::Deepseek);
}

#[test]
fn a_space_is_still_an_edit_even_when_it_does_not_filter_providers() {
    let _lock = crate::test_support::lock_test_env();
    let mut picker = everyday_picker_with_saved_key();
    picker.handle_key(key(KeyCode::Char(' ')));
    assert_eq!(picker.query, " ");
    assert!(picker.searching());
    assert!(
        !picker
            .list_key_rows()
            .iter()
            .any(|row| row.key.code == KeyCode::Char('/'))
    );
    assert!(matches!(
        picker.handle_key(key(KeyCode::Esc)),
        ViewAction::None
    ));
    assert!(picker.query.is_empty());
    assert!(!picker.searching());
    assert!(
        picker
            .list_key_rows()
            .iter()
            .any(|row| row.key.code == KeyCode::Char('/'))
    );
}

#[test]
fn search_can_type_space_or_question_mark_on_the_catalog_expansion_row() {
    let _lock = crate::test_support::lock_test_env();
    for character in [' ', '?', '？'] {
        let mut picker = everyday_picker_with_saved_key();
        picker.toggle_view();
        picker.handle_key(key(KeyCode::Tab));
        picker.handle_key(key(KeyCode::Char('/')));
        picker.handle_key(key(KeyCode::End));
        assert!(picker.on_last_row());
        assert!(matches!(
            picker.handle_key(key(KeyCode::Char(character))),
            ViewAction::None
        ));
        assert_eq!(picker.query, character.to_string());
        assert!(!picker.show_all_providers);
    }
}
