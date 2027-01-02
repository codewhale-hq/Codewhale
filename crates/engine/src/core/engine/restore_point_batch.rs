use std::sync::atomic::{AtomicU64, Ordering};

use codewhale_snapshot::{SnapshotId, TakenSnapshot, WorkspaceSnapshotKind};

use super::Engine;
use crate::tools::shell::ShellStatus;

static TOOL_COMPLETION_COUNTER: AtomicU64 = AtomicU64::new(0);

pub(super) fn record_tool_completion() {
    TOOL_COMPLETION_COUNTER.fetch_add(1, Ordering::SeqCst);
}

#[derive(Clone)]
pub(in crate::core) struct RestorePointBatchMarker {
    tree: SnapshotId,
    job_activity: u64,
    subagent_activity: u64,
    tool_completions: u64,
}

impl Engine {
    pub(in crate::core) async fn reusable_pre_tool_tree(
        &self,
        approval_waited: bool,
    ) -> Option<SnapshotId> {
        if approval_waited
            || !self.config.record_restore_points
            || self.restore_point_landing.is_some()
            || self.restore_point_hooks_seen
            || self.hooks_may_run()
            || self.extension_host.is_some()
        {
            return None;
        }
        let marker = self.restore_point_batch.as_ref()?;
        if self.restore_point_since.as_ref() != Some(&marker.tree) {
            return None;
        }
        if TOOL_COMPLETION_COUNTER.load(Ordering::SeqCst) != marker.tool_completions {
            return None;
        }
        let shells_idle = self
            .shell_manager
            .lock()
            .map(|mut manager| {
                let jobs = manager.list_jobs();
                manager.job_activity_count() == marker.job_activity
                    && !jobs
                        .iter()
                        .any(|job| !job.stale && job.status == ShellStatus::Running)
            })
            .unwrap_or(false);
        if !shells_idle {
            return None;
        }
        let workers = self.subagent_manager.read().await;
        if workers.activity_generation() != marker.subagent_activity || workers.has_active_workers()
        {
            return None;
        }
        Some(marker.tree.clone())
    }

    pub(in crate::core) async fn take_tool_restore_point(
        &mut self,
        label: String,
        tool_call_id: Option<&str>,
        write_paths: Option<Vec<String>>,
        approval_waited: bool,
    ) -> bool {
        let known_tree = self.reusable_pre_tool_tree(approval_waited).await;
        self.take_restore_point_with_known_tree(
            WorkspaceSnapshotKind::Tool,
            label,
            tool_call_id,
            write_paths,
            known_tree,
        )
        .await
    }

    fn hooks_may_run(&self) -> bool {
        self.config
            .hook_executor
            .as_ref()
            .is_some_and(|hooks| hooks.may_run_hooks())
    }

    /// Start a batch with no known tree. A hook configured at any batch keeps
    /// full scans on for the session: its background process can outlive the
    /// configuration that started it.
    pub(in crate::core) fn begin_tool_batch(&mut self) -> bool {
        self.restore_point_hooks_seen |= self.hooks_may_run();
        self.restore_point_batch = None;
        TOOL_COMPLETION_COUNTER.fetch_add(1, Ordering::SeqCst);
        false
    }

    pub(in crate::core) async fn refresh_restore_point_batch_marker(
        &mut self,
        taken: &TakenSnapshot,
        kind: WorkspaceSnapshotKind,
    ) {
        self.restore_point_batch = match kind {
            WorkspaceSnapshotKind::PostTool => {
                let job_activity = self
                    .shell_manager
                    .lock()
                    .map(|manager| manager.job_activity_count())
                    .unwrap_or(u64::MAX);
                let subagent_activity = self.subagent_manager.read().await.activity_generation();
                Some(RestorePointBatchMarker {
                    tree: taken.tree.clone(),
                    job_activity,
                    subagent_activity,
                    tool_completions: TOOL_COMPLETION_COUNTER.load(Ordering::SeqCst),
                })
            }
            _ => None,
        };
    }
}
