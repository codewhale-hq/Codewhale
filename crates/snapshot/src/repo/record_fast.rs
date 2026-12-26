use std::io;

use super::super::{
    BYTES_PER_MB, MAX_SNAPSHOT_SIZE_MB, PRUNE_TARGET_MB, SnapshotId, SnapshotRepo, TakenSnapshot,
    io_other, notify_snapshot_history_pruned_once, run_git,
};
use super::RecordedSnapshot;

impl SnapshotRepo {
    pub fn record_snapshot_on_tree(
        &self,
        label: &str,
        session_id: Option<&str>,
        tree: &SnapshotId,
        max_count: usize,
    ) -> io::Result<RecordedSnapshot> {
        self.with_write_lock(|| {
            self.record_snapshot_on_tree_locked(label, session_id, tree, max_count)
        })
    }

    fn record_snapshot_on_tree_locked(
        &self,
        label: &str,
        session_id: Option<&str>,
        tree: &SnapshotId,
        max_count: usize,
    ) -> io::Result<RecordedSnapshot> {
        let parent = self.current_head();
        let head_tree = parent
            .as_deref()
            .map(|commit| self.tree_of_commit(commit))
            .transpose()?
            .flatten();
        if head_tree.as_deref() != Some(tree.as_str()) {
            return Err(io_other(format!(
                "snapshot store HEAD tree ({head_tree:?}) does not match the known tree"
            )));
        }
        let pressure = self.prune_size_pressure(
            MAX_SNAPSHOT_SIZE_MB * BYTES_PER_MB,
            PRUNE_TARGET_MB * BYTES_PER_MB,
        );
        if let Ok(removed) = pressure {
            self.notify_snapshot_history_pruned_once(removed);
        }
        let parent = if !matches!(pressure, Ok(0)) {
            self.current_head()
        } else {
            parent
        };
        let mut args = vec!["commit-tree".to_string(), tree.as_str().to_string()];
        if let Some(parent) = parent.as_deref() {
            args.push("-p".to_string());
            args.push(parent.to_string());
        }
        args.push("-m".to_string());
        args.push(Self::encode_session_label(label, session_id));
        let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
        let commit = run_git(&self.git_dir, &self.work_tree, &arg_refs)?;
        if !commit.status.success() {
            return Err(io_other(format!(
                "git commit-tree failed: {}",
                String::from_utf8_lossy(&commit.stderr).trim()
            )));
        }
        let sha = String::from_utf8_lossy(&commit.stdout).trim().to_string();
        self.move_head(Some(&sha), parent.as_deref())?;
        let id = SnapshotId::parse(&sha).map_err(|_| {
            io_other(format!(
                "git commit-tree returned a malformed commit id: {sha:?}"
            ))
        })?;
        let pruned = self.prune_keep_last_n_batched(max_count);
        Ok(RecordedSnapshot {
            taken: TakenSnapshot {
                id,
                tree: tree.clone(),
            },
            history_restarted: false,
            changed: Some(Ok(Vec::new())),
            pruned,
        })
    }

    pub(super) fn current_head(&self) -> Option<String> {
        let output = run_git(
            &self.git_dir,
            &self.work_tree,
            &["rev-parse", "--verify", "--quiet", "HEAD^{commit}"],
        )
        .ok()?;
        if !output.status.success() {
            return None;
        }
        let head = String::from_utf8_lossy(&output.stdout).trim().to_string();
        (!head.is_empty()).then_some(head)
    }

    pub(super) fn tree_of_commit(&self, commit: &str) -> io::Result<Option<String>> {
        let revision = format!("{commit}^{{tree}}");
        let output = run_git(
            &self.git_dir,
            &self.work_tree,
            &["rev-parse", "--verify", "--quiet", &revision],
        )?;
        if !output.status.success() {
            return Ok(None);
        }
        Ok(Some(
            String::from_utf8_lossy(&output.stdout).trim().to_string(),
        ))
    }

    fn notify_snapshot_history_pruned_once(&self, removed: usize) {
        if removed > 0 {
            notify_snapshot_history_pruned_once(&self.work_tree, removed);
        }
    }
}
