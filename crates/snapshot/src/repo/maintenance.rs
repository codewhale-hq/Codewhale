use std::io;
use std::time::Duration;

use super::{
    SNAPSHOT_LOCK_WAIT, SnapshotRepo, git_command, io_other, run_bounded_git_with_timeout,
};
use crate::size::forget_store_size;

const PENDING_GC: &str = "codewhale-gc-pending";

impl SnapshotRepo {
    pub(super) fn prune_after_record_locked(&self, max_count: usize) -> io::Result<usize> {
        let removed = self.prune_keep_last_n_locked(max_count, (max_count / 2).max(1))?;
        if removed > 0
            && let Err(error) = std::fs::File::create_new(self.git_dir.join(PENDING_GC))
            && error.kind() != io::ErrorKind::AlreadyExists
        {
            return Err(error);
        }
        Ok(removed)
    }

    pub(super) fn gc_pending(&self) -> io::Result<bool> {
        self.git_dir.join(PENDING_GC).try_exists()
    }

    pub fn pack_if_idle(&self) -> io::Result<()> {
        if !self.gc_pending()? {
            return Ok(());
        }
        self.with_write_lock_within(Duration::ZERO, || {
            if self.gc_pending()? {
                self.reclaim_unreachable(SNAPSHOT_LOCK_WAIT / 3)?;
            }
            Ok(())
        })
    }

    /// Expire the reflog and gc every unreachable object now, reclaiming the
    /// space of the snapshots a prune dropped. Runs only under the snapshot
    /// write lock: an immediate prune is safe because no other writer that
    /// takes the lock can hold a new, not yet referenced object meanwhile.
    pub(super) fn reclaim_unreachable(&self, timeout: Duration) -> io::Result<()> {
        forget_store_size(&self.git_dir);
        for args in [
            &["reflog", "expire", "--expire=now", "--all"][..],
            &["gc", "--prune=now", "--quiet"],
        ] {
            let mut cmd = git_command(&self.git_dir, &self.work_tree)?;
            let output = run_bounded_git_with_timeout(cmd.args(args), args[0], timeout)?;
            if !output.status.success() {
                return Err(io_other(format!(
                    "git {} failed: {}",
                    args[0],
                    String::from_utf8_lossy(&output.stderr).trim()
                )));
            }
        }
        match std::fs::remove_file(self.git_dir.join(PENDING_GC)) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repo::{SNAPSHOT_LOCK_FILE, open_snapshot_lock_file, tests::make_repo};
    use std::fs;
    use tempfile::tempdir;

    #[test]
    fn tool_prune_leaves_packing_for_an_idle_post_turn() -> io::Result<()> {
        let tmp = tempdir()?;
        let (repo, _home) = make_repo(tmp.path());
        let path = repo.work_tree().join("file");
        fs::write(&path, "before")?;
        repo.record_snapshot("pre-turn:1", Some("a"), None, 2)?;
        fs::write(&path, "intermediate")?;
        let old = repo.record_snapshot("tool:1", Some("a"), None, 2)?.taken;
        fs::write(&path, "after")?;
        let latest = repo
            .record_snapshot("post-tool:1", Some("a"), None, 2)?
            .taken;
        let next = repo.record_snapshot_on_tree("tool:2", Some("a"), &latest.tree, 2)?;
        assert_eq!(next.pruned?, 1);
        assert!(repo.has_tree(&old.tree)?);
        assert!(!repo.list(10)?.iter().any(|s| s.tree == old.tree));

        let mut peer = fd_lock::RwLock::new(open_snapshot_lock_file(
            &repo.git_dir.join(SNAPSHOT_LOCK_FILE),
        )?);
        let held = peer.write()?;
        assert_eq!(
            repo.pack_if_idle().unwrap_err().kind(),
            io::ErrorKind::TimedOut
        );
        drop(held);

        let reopened = SnapshotRepo::open_existing(repo.work_tree())?.unwrap();
        let end = reopened.record_snapshot("post-turn:1", Some("a"), None, 10)?;
        assert_eq!(end.pruned?, 0);
        assert!(reopened.has_tree(&old.tree)?);
        reopened.pack_if_idle()?;
        assert!(!reopened.has_tree(&old.tree)?);
        assert!(reopened.has_tree(&latest.tree)?);
        let start = reopened
            .list(10)?
            .into_iter()
            .find(|s| s.label == "pre-turn:1")
            .unwrap();
        reopened.restore(&start.id)?;
        assert_eq!(fs::read_to_string(path)?, "before");
        Ok(())
    }

    #[test]
    fn pressure_reclaims_pending_garbage_before_dropping_more_history() -> io::Result<()> {
        let tmp = tempdir()?;
        let (repo, _home) = make_repo(tmp.path());
        let path = repo.work_tree().join("file");
        let data: Vec<u8> = (0u32..200_000).flat_map(u32::to_le_bytes).collect();
        fs::write(&path, data)?;
        let old = repo.record_snapshot("tool:1", None, None, 2)?.taken;
        fs::write(&path, "keep")?;
        repo.record_snapshot("tool:2", None, None, 2)?;
        fs::write(&path, "latest")?;
        assert_eq!(
            repo.record_snapshot("post-tool:2", None, None, 2)?.pruned?,
            1
        );
        assert!(repo.has_tree(&old.tree)?);
        let cap = repo.measure_store_size()? / 2;
        assert_eq!(repo.prune_size_pressure(cap, cap)?, 0);
        assert!(repo.measure_store_size()? <= cap);
        assert!(!repo.has_tree(&old.tree)?);
        assert_eq!(repo.list(10)?.len(), 2);
        Ok(())
    }
}
