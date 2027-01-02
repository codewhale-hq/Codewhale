use std::path::{Path, PathBuf};

/// Restores the process-wide test artifact root on drop.
pub(super) struct TestArtifactRoot {
    previous: Option<PathBuf>,
    _guard: std::sync::MutexGuard<'static, ()>,
}

impl Drop for TestArtifactRoot {
    fn drop(&mut self) {
        codewhale_runtime::artifacts::set_test_artifact_sessions_root(self.previous.take());
    }
}

pub(super) fn test_artifact_root(root: &Path) -> TestArtifactRoot {
    let guard = codewhale_runtime::artifacts::TEST_ARTIFACT_SESSIONS_GUARD
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    TestArtifactRoot {
        previous: codewhale_runtime::artifacts::set_test_artifact_sessions_root(Some(
            root.to_path_buf(),
        )),
        _guard: guard,
    }
}
