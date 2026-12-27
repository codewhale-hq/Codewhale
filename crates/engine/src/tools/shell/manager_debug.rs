use std::sync::atomic::Ordering;

use super::ShellManager;

impl std::fmt::Debug for ShellManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ShellManager")
            .field("processes", &self.processes.len())
            .field("job_activity", &self.job_activity.load(Ordering::SeqCst))
            .field("stale_jobs", &self.stale_jobs.len())
            .field("default_workspace", &self.default_workspace)
            .field("sandbox_policy", &self.sandbox_policy)
            .field(
                "active_waits",
                &self
                    .active_waits
                    .iter()
                    .filter(|(_, wait)| wait.strong_count() > 0)
                    .count(),
            )
            .finish()
    }
}
