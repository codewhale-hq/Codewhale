use super::*;
use codewhale_engine::model_preference::ModelPreference;

fn provider_picker(id: &str) -> ModelPickerView {
    let mut picker = test_picker();
    let mut row = model_row(ProviderKind::Deepseek, true);
    row.id = id.to_owned();
    picker.initial_identity = row.admitted_identity.clone();
    picker.initial_provider = ProviderKind::Deepseek;
    picker.initial_provider_identity = "deepseek".into();
    picker.initial_model = id.into();
    picker.model_rows = vec![row];
    picker
}

#[test]
fn a_preference_shows_all_three_modes_and_clicking_specific_emits_the_exact_id() {
    let _env = crate::test_support::lock_test_env();
    let mut picker = provider_picker("deepseek-v4-pro");
    picker.handle_key(plain(KeyCode::Char('D')));
    let screen = render_text(&picker, 120, 32);
    for text in [
        "Recommended",
        "Latest in family",
        "Specific model",
        "deepseek-v4-pro",
    ] {
        assert!(screen.contains(text), "{text}: {screen}");
    }
    let row = picker
        .hits
        .borrow()
        .keys
        .iter()
        .find_map(|(rect, id)| (*id == 2).then_some(*rect))
        .unwrap();
    let action = picker.handle_mouse(click(row));
    assert!(
        matches!(action, ViewAction::EmitAndClose(ViewEvent::ModelPreferenceSelected {
        identity, choice: ModelPreference::Pinned(ref id), ref resolved, ..
    }) if identity.provider == ProviderKind::Deepseek && id == "deepseek-v4-pro" && resolved == id)
    );
}

#[test]
fn only_ambiguous_defaults_offer_migration_and_a_missing_model_needs_consent() {
    let _env = crate::test_support::lock_test_env();
    let old = "deepseek-old";
    let mut picker = provider_picker(old);
    picker.model_rows[0].not_listed = Some(NotListed {
        provider: "DeepSeek".into(),
        checked: "2026-12-30".into(),
    });
    for choice in [
        ModelPreference::Recommended,
        ModelPreference::Pinned(old.into()),
        ModelPreference::LatestFamily("deepseek".into()),
    ] {
        picker
            .saved_preferences
            .by_provider
            .insert("deepseek".into(), choice);
        assert!(!picker.offer_migration());
    }
    picker
        .saved_preferences
        .by_provider
        .insert("deepseek".into(), ModelPreference::Legacy(old.into()));
    assert!(picker.offer_migration());
    let screen = render_text(&picker, 120, 32);
    for text in ["deepseek-old", "Use recommended", "Choose another model"] {
        assert!(screen.contains(text), "{screen}");
    }
    assert!(matches!(
        picker.handle_key(plain(KeyCode::Esc)),
        ViewAction::Redraw
    ));
    assert!(!picker.editing_default);
    assert!(picker.offer_migration());
    picker.handle_key(plain(KeyCode::Down));
    assert!(matches!(
        picker.handle_key(plain(KeyCode::Enter)),
        ViewAction::Redraw
    ));
    assert!(picker.editing_default);
    assert_eq!(picker.provider_filter.as_deref(), Some("deepseek"));
}

#[test]
fn an_available_legacy_model_can_be_kept_without_pinning_the_session_override() {
    let _env = crate::test_support::lock_test_env();
    let mut picker = provider_picker("deepseek-v4-pro");
    picker.initial_model = "deepseek-v4-flash".into();
    picker.saved_preferences.by_provider.insert(
        "deepseek".into(),
        ModelPreference::Legacy("deepseek-v4-pro".into()),
    );
    assert!(picker.offer_migration());
    assert!(
        matches!(picker.handle_key(plain(KeyCode::Enter)), ViewAction::EmitAndClose(ViewEvent::ModelPreferenceSelected {
        choice: ModelPreference::Pinned(id), ..
    }) if id == "deepseek-v4-pro")
    );
}
