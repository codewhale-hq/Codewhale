use std::sync::atomic::{AtomicU64, Ordering};

use codewhale_snapshot::{SnapshotId, TakenSnapshot, WorkspaceSnapshotKind};

use super::Engine;
use crate::core::turn::{format_snapshot_label, post_turn_snapshot};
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
    /// With [`super::EngineConfig::record_restore_points`], take the post-turn
    /// snapshot now — before `TurnComplete` — and report it.
    pub(super) async fn post_turn_snapshot_before_complete(&mut self, prompt: &str) {
        if !self.config.record_restore_points {
            return;
        }
        let label = format_snapshot_label("post-turn", self.turn_counter, Some(prompt));
        self.take_restore_point(WorkspaceSnapshotKind::PostTurn, label, None, None)
            .await;
    }

    /// Without [`super::EngineConfig::record_restore_points`], reserve the post-turn
    /// snapshot [`Self::post_turn_snapshot_after_complete`] takes. Called
    /// before `TurnComplete`, so a `/undo` the user types as soon as the
    /// turn ends waits for that snapshot instead of racing it (#6644).
    pub(super) fn reserve_post_turn_snapshot(
        &self,
    ) -> Option<codewhale_snapshot::PendingPostTurnSnapshot> {
        (self.config.snapshots_enabled && !self.config.record_restore_points)
            .then(codewhale_snapshot::PendingPostTurnSnapshot::reserve)
    }

    /// Finish any reserved snapshot and attempt pending packing on the
    /// blocking pool after `TurnComplete`. Release the reservation before packing.
    pub(super) fn post_turn_snapshot_after_complete(
        &self,
        task: &'static str,
        prompt: String,
        pending: Option<codewhale_snapshot::PendingPostTurnSnapshot>,
    ) {
        if !self.config.snapshots_enabled {
            return;
        }
        let workspace = self.session.workspace.clone();
        let seq = self.turn_counter;
        let cap = self.config.snapshots_max_workspace_bytes;
        let sid = self.session.id.clone();
        codewhale_util::utils::spawn_blocking_supervised(task, move || {
            if let Some(pending) = pending {
                post_turn_snapshot(&workspace, seq, cap, Some(&prompt), Some(&sid));
                drop(pending);
            }
            if let Ok(Some(repo)) = codewhale_snapshot::SnapshotRepo::open_existing(&workspace)
                && let Err(error) = repo.pack_if_idle()
            {
                tracing::debug!(target: "snapshot", %error, "snapshot packing deferred");
            }
        });
    }

    pub(in crate::core) async fn reusable_pre_tool_tree(
        &self,
        approval_waited: bool,
    ) -> Option<SnapshotId> {
        if approval_waited
            || !self.config.record_restore_points
            || self.restore_point_landing.is_some()
            || self.config.hook_executor.is_some()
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

    pub(in crate::core) fn begin_tool_batch(&mut self) -> bool {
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
