use std::sync::atomic::Ordering;

use super::{BackgroundShell, ShellManager, ShellStatus};

impl BackgroundShell {
    pub(super) fn note_status_transition(&self, was_running: bool) {
        if was_running && self.status != ShellStatus::Running {
            self.activity.fetch_add(1, Ordering::SeqCst);
        }
    }
}

impl ShellManager {
    pub fn job_activity_count(&self) -> u64 {
        self.job_activity.load(Ordering::SeqCst)
    }

    pub(super) fn note_job_started(&self) {
        self.job_activity.fetch_add(1, Ordering::SeqCst);
    }
}
