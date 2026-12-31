use std::io;

use super::{SnapshotRepo, run_git};
use crate::size::forget_store_size;

const RECLAIM_PENDING_FILE: &str = "codewhale-reclaim-pending";

impl SnapshotRepo {
    /// Expire the reflog and gc every unreachable object now, reclaiming the
    /// space of the snapshots a prune dropped. Runs only under the snapshot
    /// write lock: an immediate prune is safe because no other writer that
    /// takes the lock can hold a new, not yet referenced object meanwhile.
    pub(super) fn reclaim_unreachable(&self) {
        let reclaimed = [
            &["reflog", "expire", "--expire=now", "--all"][..],
            &["gc", "--prune=now", "--quiet"],
        ]
        .into_iter()
        .all(|args| {
            run_git(&self.git_dir, &self.work_tree, args)
                .is_ok_and(|output| output.status.success())
        });
        forget_store_size(&self.git_dir);
        if reclaimed {
            let _ = std::fs::remove_file(self.git_dir.join(RECLAIM_PENDING_FILE));
        } else {
            let _ = self.mark_reclaim_pending();
        }
    }

    fn mark_reclaim_pending(&self) -> io::Result<()> {
        std::fs::write(self.git_dir.join(RECLAIM_PENDING_FILE), b"")
    }

    pub(super) fn defer_reclaim(&self) {
        if let Err(err) = self.mark_reclaim_pending() {
            tracing::debug!(target: "snapshot", "could not defer snapshot gc, running it now: {err}");
            self.reclaim_unreachable();
        }
    }

    pub(super) fn reclaim_is_pending(&self) -> bool {
        self.git_dir.join(RECLAIM_PENDING_FILE).exists()
    }

    pub fn reclaim_pending(&self) -> io::Result<bool> {
        if !self.reclaim_is_pending() {
            return Ok(false);
        }
        self.with_write_lock(|| {
            if !self.reclaim_is_pending() {
                return Ok(false);
            }
            self.reclaim_unreachable();
            Ok(true)
        })
    }
}
