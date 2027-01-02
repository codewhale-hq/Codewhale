use super::*;
use codewhale_config::catalog::maker::model_maker;

fn offering(provider: ProviderKind, id: &str, family: &str, released: &str) -> ModelPickerRow {
    let mut row = model_row(provider, true);
    row.id = id.into();
    row.metadata.maker = model_maker(Some(family));
    row.metadata.release_date = (!released.is_empty()).then(|| released.into());
    row
}

fn key(picker: &mut ModelPickerView, code: KeyCode) -> ViewAction {
    picker.handle_key(KeyEvent::new(code, KeyModifiers::NONE))
}

#[test]
fn deepseek_picker_heading_hides_legacy_family_metadata() {
    let _env = crate::test_support::lock_test_env();
    let _catalog = codewhale_engine::provider_lake::lock_live_snapshot();
    let mut row = model_row(ProviderKind::Deepseek, true);
    row.id = "deepseek-v4-pro".into();
    row.metadata = effective_picker_metadata(&Config::default(), row.provider, &row.id);
    let mut picker = test_picker();
    picker.set_provider_filter(Some("deepseek".into()));
    assert_eq!(picker.page_group(&row, "DeepSeek"), "DeepSeek");
    row.metadata = EffectivePickerMetadata::default();
    assert_eq!(row_maker(&row), None);
    assert_eq!(picker.page_group(&row, "DeepSeek"), "Others");
}

#[test]
fn provider_groups_makers_by_newest_release_and_keeps_unknowns_last() {
    let mut picker = test_picker();
    let route = ProviderKind::Orcarouter;
    picker.model_rows = vec![
        offering(route, "older", "qwen-max", "2025-12-01"),
        offering(route, "router", "auto", "2026-12-01"),
        offering(route, "different", "glm", "2026-07-20"),
        offering(route, "undated", "qwen-plus", ""),
        offering(route, "latest", "qwen-flash", "2026-08-17"),
    ];
    picker.follow_provider(0);
    assert_eq!(picker.provider_filter.as_deref(), Some(route.as_str()));
    assert_eq!(picker.maker_filter, None);
    assert_eq!(
        picker
            .visible_model_rows()
            .iter()
            .map(|row| row.id.as_str())
            .collect::<Vec<_>>(),
        ["latest", "older", "undated", "different", "router"]
    );
    assert_eq!(
        row_group_key(&picker.model_rows[0]),
        row_group_key(&picker.model_rows[3])
    );
    picker.follow_maker(4);
    assert_eq!(picker.provider_filter.as_deref(), Some(route.as_str()));
    assert_eq!(picker.maker_filter, None);
    picker.follow_maker(0);
    assert_eq!(picker.maker_filter, Some("qwen"));
    assert_eq!(picker.provider_filter, None);
    assert_eq!(picker.model_row_count(), 3);
    assert!(matches!(key(&mut picker, KeyCode::Esc), ViewAction::None));
    assert_eq!(picker.provider_filter.as_deref(), Some(route.as_str()));
}

#[test]
fn maker_page_lists_all_providers_and_back_preserves_the_exact_route() {
    let mut picker = test_picker();
    let first = ProviderKind::Openai;
    let second = ProviderKind::Anthropic;
    picker.model_rows = vec![
        offering(first, "kimi-k3", "kimi", "2026-07-22"),
        offering(second, "kimi-k3", "kimi", "2026-07-21"),
        offering(second, "other", "glm", "2026-07-23"),
    ];
    picker.model_rows[1].default_rank = None;
    picker.model_rows[2].default_rank = None;
    assert_eq!(picker.model_row_count(), 1);
    picker.follow_maker(0);
    assert_eq!(picker.maker_filter, Some("moonshot"));
    assert_eq!(
        picker
            .visible_model_rows()
            .iter()
            .map(|row| row.provider)
            .collect::<Vec<_>>(),
        [Some(first), Some(second)]
    );
    picker.follow_provider(1);
    assert_eq!(picker.provider_filter.as_deref(), Some(second.as_str()));
    assert_eq!(picker.maker_filter, None);
    assert_eq!(picker.model_row_count(), 2);
    assert!(matches!(key(&mut picker, KeyCode::Left), ViewAction::None));
    assert_eq!(picker.maker_filter, Some("moonshot"));
    assert_eq!(picker.provider_filter, None);
    assert_eq!(picker.resolved_provider(), Some(second));
    assert_eq!(picker.resolved_model(), "kimi-k3");
    assert!(matches!(key(&mut picker, KeyCode::Esc), ViewAction::None));
    assert!(!picker.in_page());
    assert_eq!(picker.view, ModelListView::Configured);
    assert!(matches!(
        key(&mut picker, KeyCode::Esc),
        ViewAction::EmitAndClose(ViewEvent::ModelPickerDismissed { .. })
    ));
}

#[test]
fn maker_search_restores_a_sorted_search_and_esc_clears_local_search_first() {
    let mut picker = test_picker();
    picker.model_rows = vec![
        offering(ProviderKind::Openai, "kimi-k3", "kimi", "2026-07-22"),
        offering(ProviderKind::Anthropic, "kimi-k2", "kimi", ""),
        offering(ProviderKind::Openai, "other", "qwen", ""),
    ];
    picker.update_query("Moonshot kimi".into());
    assert_eq!(picker.model_row_count(), 2);
    picker.sort_column(ModelSortColumn::Model);
    let sort = picker.sort;
    picker.follow_maker(1);
    assert!(picker.query.is_empty());
    assert!(picker.sort.is_none());
    picker.update_query("k3".into());
    assert_eq!(picker.model_row_count(), 1);
    assert!(matches!(key(&mut picker, KeyCode::Esc), ViewAction::None));
    assert_eq!(picker.maker_filter, Some("moonshot"));
    assert_eq!(picker.model_row_count(), 2);
    picker.follow_provider(0);
    picker.models_root();
    assert!(!picker.in_page());
    assert!(picker.history.is_empty());
    assert_eq!(picker.sort, sort);
    assert_eq!(picker.query, "Moonshot kimi");
    assert_eq!(picker.resolved_model(), "kimi-k3");
}

#[test]
fn maker_filters_exclude_unverified_custom_rows_and_reset_stale_click_targets() {
    let mut picker = test_picker();
    picker.model_rows = vec![offering(ProviderKind::Openai, "kimi-k3", "kimi", "")];
    picker.initial_model = "unknown".into();
    picker.show_custom_model_row = true;
    assert_eq!(picker.model_row_count(), 2);
    picker.follow_maker(1);
    assert!(!picker.in_page());
    picker
        .row_hitboxes
        .get_mut()
        .push((Rect::new(0, 0, 10, 1), Pane::Model, 1));
    picker.follow_maker(0);
    assert!(picker.row_hitboxes.borrow().is_empty());
    assert_eq!(picker.model_row_count(), 1);
    assert!(picker.custom_model_row().is_none());
    picker.back_page();
    assert_eq!(picker.model_row_count(), 2);
}

#[test]
fn opening_the_full_catalog_never_duplicates_a_previously_unlisted_route() {
    let mut picker = test_picker();
    picker.model_rows = vec![
        model_row(ProviderKind::Openai, false),
        model_row(ProviderKind::Anthropic, true),
    ];
    picker.show_custom_model_row = true;
    assert_eq!(picker.model_row_count(), 2);
    let (model, identity) = picker.custom_model_row().unwrap();
    assert_eq!(model, "model");
    assert_eq!(identity.provider, ProviderKind::Openai);
    picker.follow_provider(1);
    assert_eq!(picker.model_row_count(), 1);
    assert!(picker.custom_model_row().is_none());
    picker.back_page();
    assert_eq!(picker.resolved_provider(), Some(ProviderKind::Openai));
    picker.show_view(ModelListView::Catalog);
    assert_eq!(picker.model_row_count(), 2);
    assert!(picker.custom_model_row().is_none());
}

#[test]
fn every_bundled_provider_and_maker_page_opens_and_goes_back_to_its_row() {
    let mut picker = test_picker();
    let mut listed = std::collections::BTreeSet::new();
    picker.model_rows = codewhale_config::catalog::bundled_catalog_offerings()
        .iter()
        .filter_map(|entry| {
            let provider = ProviderKind::parse(&entry.provider)?;
            listed
                .insert((entry.provider.clone(), entry.wire_model_id.clone()))
                .then(|| {
                    let family = entry.family.as_deref().unwrap_or_default();
                    offering(provider, &entry.wire_model_id, family, "")
                })
        })
        .collect();
    picker.view = ModelListView::Catalog;
    let rows: Vec<_> = picker
        .visible_model_rows()
        .iter()
        .map(|row| (row.id.clone(), row_provider_filter_key(row), row_maker(row)))
        .collect();
    assert!(rows.len() > 50, "{}", rows.len());
    let mut providers = std::collections::BTreeSet::new();
    let mut makers = std::collections::BTreeSet::new();
    for (index, (id, provider, maker)) in rows.iter().enumerate() {
        let provider = provider.clone().expect("a bundled model has a provider");
        if providers.insert(provider.clone()) {
            picker.follow_provider(index);
            assert_eq!(picker.provider_filter.as_ref(), Some(&provider));
            assert!(picker.model_row_count() > 0, "{provider}");
            key(&mut picker, KeyCode::Esc);
            assert!(!picker.in_page());
            assert_eq!(picker.resolved_model(), *id);
        }
        if let Some(maker) = maker
            && makers.insert(maker.id)
        {
            picker.follow_maker(index);
            assert_eq!(picker.maker_filter, Some(maker.id));
            let shown = picker.visible_model_rows();
            assert!(shown.iter().all(|row| row_maker(row) == Some(*maker)));
            assert!(shown.iter().any(|row| row.id == *id));
            drop(shown);
            key(&mut picker, KeyCode::Esc);
            assert!(!picker.in_page());
            assert_eq!(picker.resolved_model(), *id);
        }
    }
    assert!(providers.len() > 5 && makers.len() > 5);
}

#[test]
fn maker_back_keeps_the_provider_search_and_default_editor() {
    let mut picker = test_picker();
    picker.model_rows = vec![
        offering(ProviderKind::Openai, "kimi-k3", "kimi", ""),
        offering(ProviderKind::Openai, "kimi-k2", "kimi", ""),
        offering(ProviderKind::Anthropic, "kimi-k3", "kimi", ""),
    ];
    picker.editing_default = true;
    picker.view = ModelListView::Catalog;
    picker.set_provider_filter(Some("openai".into()));
    picker.update_query("k3".into());
    render_text(&picker, 120, 32);
    let maker = picker.door_hitbox(0, 0).expect("maker on provider page");
    picker.handle_mouse(click(maker));
    assert_eq!(picker.maker_filter, Some("moonshot"));
    let screen = render_text(&picker, 120, 32);
    assert!(screen.contains("Esc back"), "{screen}");
    picker.update_query("no-such-model".into());
    assert_eq!(picker.model_row_count(), 0);
    assert!(!picker.broaden_search());
    let screen = render_text(&picker, 120, 32);
    assert!(screen.contains("Press Esc to clear."), "{screen}");
    key(&mut picker, KeyCode::Esc);
    assert!(picker.query.is_empty());
    assert_eq!(picker.maker_filter, Some("moonshot"));
    key(&mut picker, KeyCode::Esc);
    assert!(picker.editing_default);
    assert_eq!(picker.provider_filter.as_deref(), Some("openai"));
    assert_eq!(picker.query, "k3");
    assert_eq!(picker.resolved_provider(), Some(ProviderKind::Openai));
    assert_eq!(picker.resolved_model(), "kimi-k3");
    key(&mut picker, KeyCode::Esc);
    assert!(picker.query.is_empty());
    key(&mut picker, KeyCode::Esc);
    assert!(!picker.editing_default);
    assert!(!picker.in_page());
}

#[test]
fn keyboard_sorts_by_maker_in_both_directions_and_leaves_unknowns_last() {
    let mut picker = test_picker();
    let route = ProviderKind::Orcarouter;
    picker.model_rows = vec![
        offering(route, "first", "glm", ""),
        offering(route, "other", "auto", ""),
        offering(route, "last", "qwen", ""),
    ];
    picker.follow_provider(0);
    let selected = picker.resolved_model();
    for (column, descending) in [
        (ModelSortColumn::Model, false),
        (ModelSortColumn::Model, true),
        (ModelSortColumn::Maker, false),
        (ModelSortColumn::Maker, true),
        (ModelSortColumn::Context, false),
    ] {
        picker.handle_key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL));
        assert_eq!(picker.sort, Some(ModelSort { column, descending }));
        assert_eq!(picker.resolved_model(), selected);
        if column == ModelSortColumn::Maker {
            let visible = picker.visible_model_rows();
            let ids = visible
                .iter()
                .map(|row| row.id.as_str())
                .collect::<Vec<_>>();
            assert_eq!(
                ids,
                if descending {
                    ["first", "last", "other"]
                } else {
                    ["last", "first", "other"]
                }
            );
        }
    }
}

#[test]
fn provider_and_maker_pictures_keep_the_same_model_rows_and_page_footprint() {
    use crate::tui::graphics::{Graphics, is_placeholder};
    use codewhale_ratatui::LogoShow;
    let mut picker = test_picker();
    picker.model_rows = vec![offering(
        ProviderKind::Openrouter,
        "deepseek/deepseek-v4-flash",
        "deepseek",
        "",
    )];
    let session = Graphics::new(LogoShow::Pictures);
    let draw = |picker: &ModelPickerView, width, height| {
        let area = Rect::new(0, 0, width, height);
        let mut buf = Buffer::empty(area);
        picker.render(area, &mut buf);
        buf
    };
    let letters = draw(&picker, 120, 34);
    let _frame = session.clone().enter();
    let pictures = draw(&picker, 120, 34);
    let count = |buffer: &Buffer| {
        buffer
            .content
            .iter()
            .filter(|cell| is_placeholder(cell))
            .count()
    };
    assert_eq!(count(&letters), 0);
    assert_eq!(count(&pictures), 4);
    for (cell, plain) in pictures.content.iter().zip(&letters.content) {
        if !is_placeholder(cell) {
            assert_eq!(cell.symbol(), plain.symbol());
        }
    }
    picker.follow_maker(0);
    assert_eq!(picker.maker_filter, Some("deepseek"));
    assert!(count(&draw(&picker, 120, 34)) >= 32);
    assert!(count(&draw(&picker, 34, 14)) < 32);
    key(&mut picker, KeyCode::Esc);
    assert_eq!(count(&draw(&picker, 120, 34)), 4);
}

#[test]
fn returning_from_each_owner_restores_the_exact_route_after_reordering() {
    for maker in [false, true] {
        let mut picker = test_picker();
        picker.view = ModelListView::Catalog;
        picker.model_rows = vec![
            offering(ProviderKind::Openai, "kimi-k3", "kimi", "2026-07-22"),
            offering(ProviderKind::Anthropic, "kimi-k3", "kimi", "2026-07-21"),
        ];
        picker.selected_model_idx = 1;
        let original = picker.highlighted_route().expect("highlighted route");
        if maker {
            picker.follow_maker(1);
        } else {
            picker.follow_provider(1);
        }
        assert!(picker.in_page());
        picker.pinned_models = vec![PinnedModel {
            provider: original
                .1
                .clone()
                .unwrap_or_else(|| original.0.as_str().to_owned()),
            model: original.2.clone(),
            label: None,
        }];
        *picker.projection.get_mut() = None;
        key(&mut picker, KeyCode::Esc);
        assert_eq!(picker.selected_model_idx, 0);
        assert_eq!(picker.highlighted_route(), Some(original));
    }
}

#[test]
fn escape_broadens_a_maker_search_without_losing_the_query() {
    let mut picker = test_picker();
    picker.view = ModelListView::Catalog;
    picker.model_rows = vec![
        offering(ProviderKind::Openai, "kimi-k3", "kimi", "2026-07-22"),
        offering(ProviderKind::Anthropic, "qwen-plus", "qwen", "2026-07-21"),
    ];
    picker.update_query("kimi-k3".into());
    picker.follow_maker(0);
    assert_eq!(picker.maker_filter, Some("moonshot"));
    picker.update_query("qwen-plus".into());
    assert!(picker.broaden_search());
    let screen = render_text(&picker, 100, 30);
    assert!(screen.contains("No Moonshot models match"), "{screen}");
    assert!(
        screen.contains("Press Esc to search every provider"),
        "{screen}"
    );
    assert!(matches!(key(&mut picker, KeyCode::Esc), ViewAction::None));
    assert_eq!(picker.query, "qwen-plus");
    assert!(picker.history.is_empty());
    assert!(!picker.in_page());
    assert_eq!(picker.resolved_model(), "qwen-plus");
}

#[test]
fn default_editor_keeps_its_provider_when_an_empty_search_is_cleared() {
    let mut picker = test_picker();
    picker.editing_default = true;
    picker.view = ModelListView::Catalog;
    picker.set_provider_filter(Some("openai".into()));
    picker.update_query("no-such-model".into());
    assert_eq!(picker.model_row_count(), 0);
    let screen = render_text(&picker, 120, 32);
    assert!(screen.contains("Press Esc to clear."), "{screen}");
    key(&mut picker, KeyCode::Esc);
    assert!(picker.query.is_empty());
    assert!(picker.editing_default);
    assert_eq!(picker.provider_filter.as_deref(), Some("openai"));
}
