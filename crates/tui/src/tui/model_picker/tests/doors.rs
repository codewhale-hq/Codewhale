use super::*;
use codewhale_config::catalog::maker::model_maker;

fn model_with_doors() -> ModelPickerView {
    let mut picker = test_picker();
    picker.model_rows[0].id = "kimi-k3".into();
    picker.model_rows[0].metadata.maker = model_maker(Some("kimi"));
    picker
}

#[test]
fn eighty_columns_keep_both_letter_logos_and_open_each_page_by_mouse() {
    for column in [0, 1] {
        let mut picker = model_with_doors();
        let area = Rect::new(0, 0, 80, 24);
        let mut buf = Buffer::empty(area);
        picker.render(area, &mut buf);
        let provider = picker.door_hitbox(0, 0).expect("provider link");
        let maker = picker.door_hitbox(0, 1).expect("maker link");
        assert_eq!(maker.y, provider.y);
        assert!(provider.right() <= maker.x && maker.right() <= area.right());
        let logo = |hit: Rect| {
            (hit.x..hit.x + 2)
                .map(|x| buf[(x, hit.y)].symbol())
                .collect::<String>()
        };
        assert_eq!(logo(provider), "OA");
        assert_eq!(logo(maker), "MO");
        let hit = [provider, maker][column];
        assert!(matches!(picker.handle_mouse(click(hit)), ViewAction::None));
        assert!(picker.door_hitbox(0, 0).is_none());
        let screen = render_text(&picker, 120, 32);
        if column == 0 {
            assert_eq!(picker.provider_filter.as_deref(), Some("openai"));
            assert_eq!(picker.maker_filter, None);
            assert!(screen.contains("Moonshot"), "{screen}");
        } else {
            assert_eq!(picker.provider_filter, None);
            assert_eq!(picker.maker_filter, Some("moonshot"));
            assert!(screen.contains("Made by Moonshot"), "{screen}");
        }
        assert!(picker.door_hitbox(0, 0).is_some());
        assert!(picker.door_hitbox(0, 1).is_none());
        let root = picker.models_crumb().expect("Models breadcrumb");
        assert!(matches!(picker.handle_mouse(click(root)), ViewAction::None));
        assert!(!picker.in_page());
        assert!(picker.history.is_empty());
    }
}

#[test]
fn adding_cost_and_status_columns_never_displaces_either_identity_link() {
    let picker = model_with_doors();
    for width in 40..=160 {
        let screen = render_text(&picker, width, 24);
        for column in [0, 1] {
            assert!(
                picker.door_hitbox(0, column).is_some(),
                "missing link {column} at {width} columns\n{screen}"
            );
        }
        if width == 120 {
            assert!(screen.contains("Cost"), "{screen}");
        }
    }
}

#[test]
fn keyboard_can_follow_both_doors_without_applying_the_model() {
    let mut picker = model_with_doors();
    render_text(&picker, 80, 24);
    for code in [KeyCode::Right, KeyCode::Right, KeyCode::Enter] {
        assert!(matches!(picker.handle_key(plain(code)), ViewAction::None));
    }
    assert_eq!(picker.maker_filter, Some("moonshot"));
    render_text(&picker, 80, 24);
    for code in [KeyCode::Right, KeyCode::Enter] {
        assert!(matches!(picker.handle_key(plain(code)), ViewAction::None));
    }
    assert_eq!(picker.provider_filter.as_deref(), Some("openai"));
    assert_eq!(picker.maker_filter, None);
    for code in [KeyCode::Left, KeyCode::Esc] {
        assert!(matches!(picker.handle_key(plain(code)), ViewAction::None));
    }
    assert!(!picker.in_page());
    assert_eq!(picker.resolved_model(), "kimi-k3");
}

#[test]
fn clicked_enter_hint_follows_the_focused_door() {
    let mut picker = model_with_doors();
    render_text(&picker, 120, 32);
    picker.handle_key(plain(KeyCode::Right));
    render_text(&picker, 120, 32);
    let enter = offered(&picker, KeyCode::Enter).expect("Enter hint");
    assert!(matches!(
        picker.handle_mouse(click(enter)),
        ViewAction::None
    ));
    assert_eq!(picker.provider_filter.as_deref(), Some("openai"));
}

#[test]
fn unverified_router_keeps_the_provider_link_and_has_no_maker_link() {
    let mut picker = test_picker();
    let mut router = model_row(ProviderKind::Orcarouter, true);
    router.id = "orcarouter/free".into();
    router.metadata.maker = model_maker(Some("auto"));
    picker.model_rows = vec![router];
    render_text(&picker, 100, 30);
    assert!(picker.door_hitbox(0, 0).is_some());
    assert!(picker.door_hitbox(0, 1).is_none());
    for code in [KeyCode::Right, KeyCode::Right, KeyCode::Enter] {
        assert!(matches!(picker.handle_key(plain(code)), ViewAction::None));
    }
    assert_eq!(picker.provider_filter.as_deref(), Some("orcarouter"));
    let screen = render_text(&picker, 100, 30);
    assert!(screen.contains("Others"), "{screen}");
    assert!(picker.door_hitbox(0, 0).is_none());
}

#[test]
fn duplicate_model_names_open_the_exact_provider_and_restore_the_clicked_route() {
    for (index, kind, label) in [
        (0, ProviderKind::Deepseek, "DeepSeek"),
        (
            1,
            ProviderKind::DeepseekAnthropic,
            "DeepSeek (Anthropic API)",
        ),
    ] {
        let mut picker = test_picker();
        picker.model_rows = vec![
            model_row(ProviderKind::Deepseek, true),
            model_row(ProviderKind::DeepseekAnthropic, true),
        ];
        render_text(&picker, 80, 24);
        let hit = picker.door_hitbox(index, 0).expect("provider link");
        assert!(matches!(picker.handle_mouse(click(hit)), ViewAction::None));
        assert_eq!(picker.provider_filter.as_deref(), Some(kind.as_str()));
        assert_eq!(picker.resolved_provider(), Some(kind));
        let page = render_text(&picker, 80, 24);
        assert_eq!(page.matches(label).count(), 1, "{page}");
        assert!(matches!(
            picker.handle_key(plain(KeyCode::Esc)),
            ViewAction::None
        ));
        assert_eq!(picker.resolved_provider(), Some(kind));
        assert_eq!(picker.resolved_model(), "model");
    }
}

#[test]
fn startup_notes_leave_a_clipped_provider_identifiable_before_applying() {
    let mut picker = test_picker();
    let mut row = model_row(ProviderKind::DeepseekAnthropic, true);
    row.id = "a-model-with-quite-a-long-identifier-from-2026".to_string();
    row.metadata.context_window = Some(1_000_000);
    picker.startup_route = Some(("deepseek-anthropic".into(), row.id.clone()));
    picker.model_rows = vec![model_row(ProviderKind::Openai, true), row];
    assert!(picker.is_startup_row(&picker.model_rows[1]));
    assert_eq!(picker.resolved_model(), picker.model_rows[1].id);
    let screen = render_text(&picker, 60, 20);
    assert!(screen.contains("1M"), "{screen}");
    let hit = picker.door_hitbox(0, 0).expect("clipped provider link");
    assert_eq!(hit.width, 2);
    picker.handle_key(plain(KeyCode::Right));
    let focused = render_text(&picker, 60, 20);
    assert!(focused.contains("DeepSeek (Anthropic API)"), "{focused}");
    assert!(matches!(
        picker.handle_key(plain(KeyCode::Enter)),
        ViewAction::None
    ));
    let page = render_text(&picker, 60, 20);
    assert_eq!(
        page.matches("DeepSeek (Anthropic API)").count(),
        1,
        "{page}"
    );
    assert_eq!(
        picker.provider_filter.as_deref(),
        Some("deepseek-anthropic")
    );
}

#[test]
fn visible_headers_sort_their_painted_columns() {
    for column in [
        ModelSortColumn::Model,
        ModelSortColumn::Provider,
        ModelSortColumn::Maker,
        ModelSortColumn::Context,
    ] {
        let mut picker = model_with_doors();
        let area = Rect::new(0, 0, 120, 32);
        let mut buf = Buffer::empty(area);
        picker.render(area, &mut buf);
        let hit = picker
            .hits
            .borrow()
            .headers
            .iter()
            .find_map(|(rect, key)| (*key == column).then_some(*rect))
            .expect("painted header");
        let painted = (hit.x..hit.right())
            .map(|x| buf[(x, hit.y)].symbol())
            .collect::<String>();
        assert!(!painted.trim().is_empty(), "{column:?}");
        assert!(matches!(picker.handle_mouse(click(hit)), ViewAction::None));
        assert_eq!(
            picker.sort,
            Some(ModelSort {
                column,
                descending: false
            })
        );
        assert_eq!(picker.resolved_model(), "kimi-k3");
    }
}

#[test]
fn provider_and_maker_links_keep_the_missing_key_reason_without_the_setup_shortcut() {
    for (width, height) in [(80, 24), (128, 36)] {
        let mut picker = model_with_doors();
        picker.model_rows[0].selectable = false;
        picker.model_rows[0].need = Some(RowNeed::Key);
        render_text(&picker, width, height);
        let setup = picker.highlighted_words(false).expect("setup action");
        assert!(setup.contains("Press Enter to set it up."), "{setup}");
        for _ in 0..2 {
            picker.handle_key(plain(KeyCode::Right));
            let screen = render_text(&picker, width, height);
            assert!(picker.door_label().is_some(), "{screen}");
            let reason = picker.highlighted_words(false).expect("key requirement");
            assert!(reason.contains("needs a key."), "{reason}");
            assert!(!reason.contains("Press Enter to set it up."), "{reason}");
        }
        picker.handle_key(plain(KeyCode::Esc));
        render_text(&picker, width, height);
        assert_eq!(picker.highlighted_words(false), Some(setup));
    }
}

#[test]
fn resizing_returns_enter_to_the_model_only_when_the_focused_link_disappears() {
    for column in 0..2 {
        let mut picker = model_with_doors();
        picker.model_rows[0].selectable = false;
        picker.model_rows[0].need = Some(RowNeed::Key);
        render_text(&picker, 80, 24);
        for _ in 0..=column {
            picker.handle_key(plain(KeyCode::Right));
        }
        let label = picker.door_label().expect("focused link");
        let visible = render_text(&picker, 30, 24);
        assert!(picker.door_hitbox(0, column).is_some(), "{visible}");
        assert!(visible.contains(&format!("Enter {label}")), "{visible}");
        let narrow = render_text(&picker, 29, 24);
        assert!(picker.door_hitbox(0, column).is_none(), "{narrow}");
        assert!(narrow.contains("Enter set up"), "{narrow}");
        assert!(narrow.contains("Press Enter to set it up."), "{narrow}");
        let action = if column == 0 {
            picker.handle_key(plain(KeyCode::Enter))
        } else {
            let wide = render_text(&picker, 80, 24);
            assert!(wide.contains("Enter set up"), "{wide}");
            let enter = offered(&picker, KeyCode::Enter).expect("restored model action");
            picker.handle_mouse(click(enter))
        };
        assert!(
            matches!(action, ViewAction::Emit(ViewEvent::ModelPickerNeedsAuth { model, .. }) if model == "kimi-k3")
        );
    }
}

#[test]
fn models_breadcrumb_from_a_direct_provider_leaves_its_search_and_sort_behind() {
    let mut picker = model_with_doors();
    picker
        .model_rows
        .push(model_row(ProviderKind::Anthropic, true));
    let identity = codewhale_runtime::config::ProviderIdentity::test_exact_identity(
        ProviderKind::Openai,
        "openai",
    );
    picker.browse_provider(&identity, Some("kimi-k3"));
    picker.update_query("kimi".into());
    picker.sort_column(ModelSortColumn::Model);
    assert!(picker.history.is_empty());
    assert!(picker.sort.is_some());
    assert_eq!(picker.model_row_count(), 1);
    render_text(&picker, 80, 24);
    let root = picker.models_crumb().expect("Models breadcrumb");
    assert!(matches!(picker.handle_mouse(click(root)), ViewAction::None));
    assert!(!picker.in_page());
    assert!(picker.query.is_empty());
    assert!(picker.sort.is_none());
    assert_eq!(picker.model_row_count(), 2);
}
