use std::io;

use super::{SnapshotRepo, dir_size_bytes, size_pressure_survivors};

impl SnapshotRepo {
    pub(crate) fn prune_size_pressure(
        &self,
        max_bytes: u64,
        target_bytes: u64,
    ) -> io::Result<usize> {
        self.with_write_lock(|| {
            let current_bytes = dir_size_bytes(&self.git_dir)?;
            if current_bytes <= max_bytes {
                return Ok(0);
            }
            tracing::warn!(
                target: "snapshot",
                current_mb = current_bytes / super::BYTES_PER_MB,
                limit_mb = max_bytes / super::BYTES_PER_MB,
                "snapshot storage over limit — pruning the oldest snapshots"
            );
            let mut removed_total: usize = 0;
            loop {
                let snapshots = self.list(usize::MAX)?;
                let mut survivors = size_pressure_survivors(&snapshots, snapshots.len() / 2);
                if survivors.len() >= snapshots.len() {
                    survivors = size_pressure_survivors(&snapshots, 0);
                }
                if survivors.is_empty() || survivors.len() >= snapshots.len() {
                    break;
                }
                self.rebuild_survivor_chain(&survivors, &snapshots[0].id)?;
                self.reclaim_unreachable();
                removed_total = removed_total.saturating_add(snapshots.len() - survivors.len());
                let new_size = dir_size_bytes(&self.git_dir)?;
                if new_size <= target_bytes {
                    tracing::info!(
                        target: "snapshot",
                        new_size_mb = new_size / super::BYTES_PER_MB,
                        "pruned snapshot storage back under limit"
                    );
                    break;
                }
            }
            Ok(removed_total)
        })
    }
}
