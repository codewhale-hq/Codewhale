use std::path::Path;
use std::sync::Arc;

use crate::tools::spec::ToolError;

type SeedWorktree = dyn Fn(&Path) -> Result<(), String> + Send + Sync;

#[derive(Clone)]
pub struct WorktreeSeedHook(Arc<SeedWorktree>);

impl WorktreeSeedHook {
    pub fn new(seed: impl Fn(&Path) -> Result<(), String> + Send + Sync + 'static) -> Self {
        Self(Arc::new(seed))
    }

    pub(super) fn apply(&self, worktree: Option<&Path>) -> Result<(), ToolError> {
        let worktree = worktree.ok_or_else(|| {
            ToolError::invalid_input("a worktree seed requires an isolated child worktree")
        })?;
        (self.0)(worktree).map_err(ToolError::execution_failed)
    }
}

impl std::fmt::Debug for WorktreeSeedHook {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("WorktreeSeedHook(..)")
    }
}

/// Workflow identity stamped onto children launched via `spawn_workflow_task`
/// (#4119). Lets panel/history render without parsing the child prompt.
#[derive(Debug, Clone)]
pub struct WorkflowTaskSpawnIdentity {
    pub workflow_run_id: String,
    pub workflow_phase_id: Option<String>,
    pub workflow_task_label: Option<String>,
    pub workflow_child_index: u32,
    /// Fingerprint of the exact-Fleet permission envelope this task was routed
    /// under, taken from the durable receipt.
    ///
    /// `None` for every non-Fleet task. When it is `Some`,
    /// `spawn_workflow_task` recomputes the fingerprint from the spawn input
    /// it actually built and refuses the launch on any difference. That check is
    /// what makes the Fleet's clamped authority a property of the child that
    /// runs rather than a value recorded next to it.
    pub fleet_authority_fingerprint: Option<String>,
    /// Host-only member captured from the exact Fleet snapshot. This value is
    /// never deserialized from tool input or looked up in the selected Fleet.
    pub exact_fleet_binding: Option<crate::fleet::exact::ExactMemberBinding>,
    pub worktree_seed: Option<WorktreeSeedHook>,
}
