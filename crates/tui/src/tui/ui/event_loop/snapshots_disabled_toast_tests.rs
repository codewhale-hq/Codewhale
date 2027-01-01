use super::should_toast_snapshots_disabled_scope;
use codewhale_engine::core::turn::SnapshotsDisabledScope;

#[test]
fn should_toast_snapshots_disabled_scope_only_for_failures_and_repairs() {
    assert!(should_toast_snapshots_disabled_scope(Some(
        SnapshotsDisabledScope::Failing
    )));
    assert!(should_toast_snapshots_disabled_scope(Some(
        SnapshotsDisabledScope::HistoryRepaired
    )));
    assert!(!should_toast_snapshots_disabled_scope(Some(
        SnapshotsDisabledScope::WorkspaceTooLarge
    )));
    assert!(!should_toast_snapshots_disabled_scope(Some(
        SnapshotsDisabledScope::TooManyFiles
    )));
    assert!(!should_toast_snapshots_disabled_scope(Some(
        SnapshotsDisabledScope::UnsafeLocation
    )));
    assert!(!should_toast_snapshots_disabled_scope(None));
}
