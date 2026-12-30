use std::io;
use std::path::PathBuf;

use super::{SnapshotId, SnapshotRepo, TakenSnapshot, io_other, run_git};

#[path = "record_fast.rs"]
mod record_fast;

#[derive(Debug)]
pub struct RecordedSnapshot {
    pub taken: TakenSnapshot,
    pub history_restarted: bool,
    pub changed: Option<io::Result<Vec<PathBuf>>>,
    pub pruned: io::Result<usize>,
}

#[cfg(test)]
thread_local! {
    pub(super) static WRITE_LOCKS_TAKEN: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl SnapshotRepo {
    pub fn record_snapshot(
        &self,
        label: &str,
        session_id: Option<&str>,
        since: Option<&SnapshotId>,
        max_count: usize,
    ) -> io::Result<RecordedSnapshot> {
        self.with_write_lock(|| {
            let (taken, history_restarted) = self.take_snapshot_locked(label, session_id)?;
            let changed = since.map(|since| {
                if since.as_str() == taken.tree.as_str() {
                    Ok(Vec::new())
                } else {
                    self.changed_paths_between(since, &taken.tree)
                }
            });
            let pruned = self.prune_keep_last_n_batched(max_count);
            Ok(RecordedSnapshot {
                taken,
                history_restarted,
                changed,
                pruned,
            })
        })
    }

    /// Repair a side repo whose HEAD names a commit that no longer exists
    /// (an interrupted gc or prune, a copied or partially deleted
    /// `~/.codewhale/snapshots` directory). Left alone, every later snapshot
    /// fails on `commit-tree -p <missing>` and /undo is dead without a word.
    ///
    /// The broken ref is deleted so the next snapshot starts a fresh history.
    /// Restore points before the break cannot be recovered; the caller tells
    /// the user. Returns `true` when a repair happened.
    pub fn repair_broken_head(&self) -> io::Result<bool> {
        self.with_write_lock(|| self.repaired_head().map(|(_, restarted)| restarted))
    }

    pub(super) fn repaired_head(&self) -> io::Result<(Option<String>, bool)> {
        let commit = run_git(
            &self.git_dir,
            &self.work_tree,
            &["rev-parse", "--verify", "--quiet", "HEAD^{commit}"],
        )?;
        if commit.status.success() {
            let head = String::from_utf8_lossy(&commit.stdout).trim().to_string();
            return Ok((Some(head).filter(|head| !head.is_empty()), false));
        }
        // An unborn branch (fresh repo) names nothing: nothing to repair.
        let named = run_git(
            &self.git_dir,
            &self.work_tree,
            &["rev-parse", "--verify", "--quiet", "HEAD"],
        )?;
        if !named.status.success() {
            return Ok((None, false));
        }
        let missing = String::from_utf8_lossy(&named.stdout).trim().to_string();
        // A lookup can fail for a moment while another session sharing this
        // repo runs gc or repack. Only a commit that is really absent
        // justifies touching HEAD: deleting it discards every restore point.
        if self.is_commit(&missing)? {
            return Ok((Some(missing), false));
        }
        let recovered = self.reset_missing_head(&missing)?;
        let restarted = recovered.is_none();
        Ok((recovered, restarted))
    }

    /// Move HEAD off `missing`, a commit id it named when this repair looked,
    /// and return the commit it was reset to (`None`: a fresh history).
    /// Both moves are compare-and-swap against `missing`: a writer that does
    /// not take the snapshot lock (an older build) may have published a valid
    /// snapshot since, and neither the reflog reset nor the delete may then
    /// overwrite it. A refused reset is reported, never followed by a delete.
    pub(super) fn reset_missing_head(&self, missing: &str) -> io::Result<Option<String>> {
        // The newest reflog entry that still names a commit keeps the
        // restore points before the break.
        if let Some(recovered) = self.newest_reflog_commit(missing)? {
            self.move_head(Some(&recovered), Some(missing))
                .map_err(|error| {
                    io_other(format!(
                        "snapshot history HEAD pointed at missing commit {missing} and was not reset to {recovered}: {error}"
                    ))
                })?;
            tracing::warn!(
                target: "snapshot",
                "snapshot history HEAD pointed at missing commit {missing}; reset to {recovered} from the reflog"
            );
            return Ok(Some(recovered));
        }
        self.move_head(None, Some(missing)).map_err(|error| {
            io_other(format!(
                "snapshot history HEAD points at missing commit {missing} and could not be reset: {error}"
            ))
        })?;
        tracing::warn!(
            target: "snapshot",
            "snapshot history HEAD pointed at missing commit {missing}; started a fresh history"
        );
        Ok(None)
    }
}
