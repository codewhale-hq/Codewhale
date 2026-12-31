//! `revert_turn` — agent-callable tool that rewinds the workspace to a
//! prior pre-turn snapshot.
//!
//! The model invokes this when the user says something like "undo the
//! last edit" or "roll back". It mirrors `/restore` but speaks JSON and
//! takes a turn-offset (default 1 = previous turn) instead of a list
//! index, so the model doesn't have to count entries.
//!
//! Approval is `Required` because this mutates the workspace.
//!
//! Known limit: like `/restore`, this is a whole-tree rollback. It restores
//! every path to the pre-turn snapshot, so an edit made after that turn (the
//! user's, or another session's) is overwritten too; it does not have the
//! path scoping, changed-since refusal or fork-inherited
//! restore points of `/undo` (#6644).

use std::collections::{HashMap, VecDeque};

use async_trait::async_trait;
use serde_json::{Value, json};

use super::spec::{
    ApprovalRequirement, ToolCapability, ToolContext, ToolError, ToolResult, ToolSpec, optional_u64,
};
use crate::core::turn::parse_snapshot_label;
use codewhale_snapshot::{Snapshot, SnapshotId, SnapshotRepo};

const DEFAULT_OFFSET: u64 = 1;
/// Hard cap so the model can't ask to roll back to the dawn of time.
const MAX_OFFSET: u64 = 50;

#[derive(Clone, Default)]
pub(crate) enum TurnBoundary {
    #[default]
    Unavailable,
    Captured {
        number: u64,
        tree: SnapshotId,
        /// Earlier turns of this session in this process that should have a
        /// starting snapshot, newest first. A review or another session's turn
        /// is absent; a turn whose snapshot failed is present.
        earlier: Vec<u64>,
    },
}

/// The restorable turns each session has started in this process.
#[derive(Default)]
pub(crate) struct SessionTurnStarts(HashMap<String, VecDeque<u64>>);

impl SessionTurnStarts {
    /// Record that `session` starts turn `number` and return its earlier turns,
    /// newest first.
    pub(crate) fn begin(&mut self, session: &str, number: u64) -> Vec<u64> {
        let starts = self.0.entry(session.to_owned()).or_default();
        let earlier = starts.iter().copied().collect();
        starts.push_front(number);
        starts.truncate(MAX_OFFSET as usize + 1);
        earlier
    }
}

fn select_turn<'a>(
    snapshots: &'a [Snapshot],
    session: &str,
    number: u64,
    tree: &SnapshotId,
    earlier: &[u64],
    offset: u64,
) -> Result<&'a Snapshot, String> {
    let mut boundaries = snapshots.iter().filter(|s| {
        s.session_id.as_deref() == Some(session)
            && (s.label.starts_with("pre-turn:") || s.label.starts_with("post-turn:"))
    });
    let changed = || {
        "NoSnapshotForTurn: the running turn's snapshot changed. Use /restore to choose a snapshot."
            .to_owned()
    };
    let missing = || {
        "NoSnapshotForTurn: a previous turn's starting snapshot could not be confirmed. Use /restore to choose a snapshot.".to_owned()
    };
    let mut target = boundaries.next().ok_or_else(changed)?;
    if &target.tree != tree
        || !target.label.starts_with("pre-turn:")
        || parse_snapshot_label(&target.label).seq != Some(number)
    {
        return Err(changed());
    }

    let mut newer = None;
    let mut earlier = earlier.iter().copied();
    for count in 0..offset {
        let boundary = boundaries.next().ok_or_else(|| {
            format!("Only {count} current-session pre-turn snapshot(s) exist; turn_offset={offset} is out of range.")
        })?;
        target = if let Some(end) = boundary.label.strip_prefix("post-turn:") {
            let start = boundaries.next().ok_or_else(missing)?;
            if start.label.strip_prefix("pre-turn:") != Some(end) {
                return Err(missing());
            }
            start
        } else {
            boundary
        };
        let previous = parse_snapshot_label(&target.label)
            .seq
            .ok_or_else(missing)?;
        let follows = match earlier.next() {
            Some(expected) => previous == expected,
            None => {
                let follows = newer.is_none_or(|newer| newer == 1 || previous == newer - 1);
                newer = Some(previous);
                follows
            }
        };
        if previous == 0 || !follows {
            return Err(missing());
        }
    }
    Ok(target)
}

pub struct RevertTurnTool;

#[async_trait]
impl ToolSpec for RevertTurnTool {
    fn name(&self) -> &str {
        "revert_turn"
    }

    fn description(&self) -> &str {
        "Roll back the workspace files to the snapshot taken before a recent turn. \
         Use when the user explicitly asks to undo, revert, or roll back the most recent edits. \
         Offset 1 targets the previous turn in this session, even if this turn has edited files. \
         Count unchanged turns and prior reverts. A second undo in a later turn can restore edits \
         undone by the first. Use a larger offset to go further back (max 50). \
         Warn before approval that the whole workspace is restored, including any edits made \
         during this turn or by the user. Conversation history stays unchanged."
    }

    fn input_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "turn_offset": {
                    "type": "integer",
                    "minimum": 1,
                    "maximum": MAX_OFFSET,
                    "description": "How many turns back to revert (default 1)."
                }
            },
            "additionalProperties": false
        })
    }

    fn capabilities(&self) -> Vec<ToolCapability> {
        vec![
            ToolCapability::WritesFiles,
            ToolCapability::RequiresApproval,
        ]
    }

    fn approval_requirement(&self) -> ApprovalRequirement {
        ApprovalRequirement::Required
    }

    async fn execute(&self, input: Value, context: &ToolContext) -> Result<ToolResult, ToolError> {
        let offset = optional_u64(&input, "turn_offset", DEFAULT_OFFSET)?;
        if offset == 0 || offset > MAX_OFFSET {
            return Err(ToolError::invalid_input(format!(
                "turn_offset must be between 1 and {MAX_OFFSET}; got {offset}",
            )));
        }

        let workspace = context.workspace.clone();
        let label = format!("revert_turn(offset={offset})");
        let session = context.state_namespace.clone();
        let TurnBoundary::Captured {
            number,
            tree,
            earlier,
        } = context.current_pre_turn.clone()
        else {
            return Ok(ToolResult::error(
                "NoSnapshotForTurn: the running turn's snapshot could not be confirmed. Use /restore to choose a snapshot.".to_owned(),
            ));
        };
        #[cfg(any(test, feature = "test-support"))]
        let env_scope = crate::test_support::env_scope_ticket();
        let result = tokio::task::spawn_blocking(move || -> Result<String, String> {
            #[cfg(any(test, feature = "test-support"))]
            let _env_scope = crate::test_support::join_env_scope(env_scope);
            let repo = SnapshotRepo::open_or_init(&workspace)
                .map_err(|e| format!("Snapshot repo init failed: {e}"))?;
            let limit = MAX_OFFSET as usize * 2 + 16;
            let list = |count| repo.list(count).map_err(|e| format!("Snapshot list failed: {e}"));
            let mut recent = list(limit)?;
            if recent.len() == limit && recent.iter().filter(|s| {
                s.session_id.as_deref() == Some(session.as_str()) && s.label.starts_with("pre-turn:")
            }).count() <= offset as usize {
                recent = list(usize::MAX)?;
            }
            let target = select_turn(&recent, &session, number, &tree, &earlier, offset)?;
            if repo
                .work_tree_matches_snapshot(&target.id)
                .map_err(|e| format!("Snapshot comparison failed: {e}"))?
            {
                return Err(format!(
                    "NoSnapshotForTurn: target '{}' ({}) already matches the current workspace. \
                     Revert operates at completed turn boundaries; there is no distinct later snapshot to restore.",
                    target.label,
                    short_sha(target.id.as_str()),
                ));
            }
            repo.restore(&target.id)
                .map_err(|e| format!("Restore failed: {e}"))?;
            Ok(format!(
                "{label}: restored '{}' ({}). Workspace files reverted; conversation unchanged.",
                target.label,
                short_sha(target.id.as_str()),
            ))
        })
        .await
        .map_err(|e| ToolError::execution_failed(format!("revert_turn join failed: {e}")))?;

        match result {
            Ok(msg) => Ok(ToolResult::success(msg)),
            Err(e) => Ok(ToolResult::error(e)),
        }
    }
}

fn short_sha(sha: &str) -> &str {
    &sha[..sha.len().min(8)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    /// Seals the user's home onto `home` for the duration of the test. Pinning
    /// `HOME` alone left an ambient `CODEWHALE_HOME` in charge of the snapshot
    /// store.
    fn scoped_home(home: &std::path::Path) -> crate::test_support::SealedHome {
        crate::test_support::SealedHome::at(home)
    }

    fn captured(number: u64, tree: SnapshotId, earlier: &[u64]) -> TurnBoundary {
        TurnBoundary::Captured {
            number,
            tree,
            earlier: earlier.to_vec(),
        }
    }

    #[tokio::test]
    async fn revert_turn_default_offset_restores_pre_turn_one() {
        let tmp = tempdir().unwrap();
        let workspace = tmp.path().join("ws");
        std::fs::create_dir_all(&workspace).unwrap();
        let _guard = scoped_home(tmp.path());

        // Setup: create pre-turn:1, post-turn:1 with file modifications.
        let repo = SnapshotRepo::open_or_init(&workspace).unwrap();
        std::fs::write(workspace.join("a.txt"), b"original").unwrap();
        repo.snapshot_with_session("pre-turn:0", Some("foreign"))
            .unwrap();
        repo.snapshot_with_session("pre-turn:1", Some("workspace"))
            .unwrap();
        std::fs::write(workspace.join("a.txt"), b"modified").unwrap();
        repo.snapshot_with_session("post-turn:1", Some("workspace"))
            .unwrap();

        let tool = RevertTurnTool;
        let mut ctx = ToolContext::new(workspace.clone());
        let current = repo
            .take_snapshot("pre-turn:2: undo", Some("workspace"))
            .unwrap();
        ctx.current_pre_turn = captured(2, current.tree, &[1]);
        repo.prune_keep_last_n(3).unwrap();
        repo.snapshot_with_session("pre-turn:foreign", Some("other"))
            .unwrap();
        let r = tool.execute(json!({}), &ctx).await.expect("execute");
        assert!(r.success, "expected success: {r:?}");

        let content = std::fs::read_to_string(workspace.join("a.txt")).unwrap();
        assert_eq!(content, "original");
    }

    #[tokio::test]
    async fn offsets_count_unchanged_turns_and_prior_reverts_even_after_current_edits() {
        let tmp = tempdir().unwrap();
        let workspace = tmp.path().join("ws");
        std::fs::create_dir_all(&workspace).unwrap();
        let _guard = scoped_home(tmp.path());
        let repo = SnapshotRepo::open_or_init(&workspace).unwrap();
        let path = workspace.join("a.txt");
        let snapshot = |label| repo.take_snapshot(label, Some("workspace")).unwrap().tree;
        std::fs::write(&path, "original").unwrap();
        snapshot("pre-turn:1");
        std::fs::write(&path, "modified").unwrap();
        snapshot("pre-turn:2: no edits");
        let mut ctx = ToolContext::new(workspace);
        ctx.current_pre_turn = captured(3, snapshot("pre-turn:3"), &[2, 1]);
        let tool = RevertTurnTool;
        assert_eq!(tool.approval_requirement(), ApprovalRequirement::Required);
        let saved = ctx.current_pre_turn.clone();
        ctx.current_pre_turn = TurnBoundary::Unavailable;
        let unavailable = tool.execute(json!({}), &ctx).await.unwrap();
        assert!(!unavailable.success);
        assert!(unavailable.content.contains("could not be confirmed"));
        ctx.current_pre_turn = saved;
        let matching = tool.execute(json!({}), &ctx).await.unwrap();
        assert!(matching.content.contains("NoSnapshotForTurn"));
        std::fs::write(&path, "edits during turn").unwrap();
        assert!(tool.execute(json!({}), &ctx).await.unwrap().success);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "modified");
        assert!(
            tool.execute(json!({"turn_offset": 2}), &ctx)
                .await
                .unwrap()
                .success
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "original");
        ctx.current_pre_turn = captured(1, snapshot("pre-turn:1: resumed"), &[]);
        assert!(tool.execute(json!({}), &ctx).await.unwrap().success);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "modified");
    }

    #[tokio::test]
    async fn consecutive_default_reverts_target_the_previous_start_even_after_current_edits() {
        let tmp = tempdir().unwrap();
        let workspace = tmp.path().join("ws");
        std::fs::create_dir_all(&workspace).unwrap();
        let _guard = scoped_home(tmp.path());
        let repo = SnapshotRepo::open_or_init(&workspace).unwrap();
        let path = workspace.join("a.txt");
        let mut ctx = ToolContext::new(workspace);
        let mut starts = SessionTurnStarts::default();
        let snapshot = |kind, number, prompt| {
            let label = crate::core::turn::format_snapshot_label(kind, number, Some(prompt));
            repo.take_snapshot(&label, Some("workspace")).unwrap().tree
        };

        std::fs::write(&path, "original").unwrap();
        starts.begin("workspace", 1);
        snapshot("pre-turn", 1, "modify");
        std::fs::write(&path, "modified").unwrap();
        snapshot("post-turn", 1, "modify");

        for (number, expected) in [(2, "original"), (3, "modified")] {
            let earlier = starts.begin("workspace", number);
            ctx.current_pre_turn = captured(number, snapshot("pre-turn", number, "undo"), &earlier);
            if number == 2 {
                std::fs::write(&path, "edits in the running turn").unwrap();
            }
            let result = RevertTurnTool.execute(json!({}), &ctx).await.unwrap();
            assert!(result.success, "turn {number}: {}", result.content);
            assert_eq!(std::fs::read_to_string(&path).unwrap(), expected);
            snapshot("post-turn", number, "undo");
        }
    }

    #[tokio::test]
    async fn revert_turn_refuses_to_cross_a_missing_start() {
        let tmp = tempdir().unwrap();
        let _guard = scoped_home(tmp.path());
        for (index, labels, current, offset) in [
            (1, vec!["pre-turn:1", "post-turn:1", "post-turn:2"], 3, 1),
            (2, vec!["pre-turn:1", "post-turn:1"], 3, 1),
            (3, vec!["pre-turn:1", "post-turn:2", "pre-turn:3"], 4, 2),
            (
                4,
                vec!["pre-turn:1: before restart", "post-turn:1: after restart"],
                2,
                1,
            ),
        ] {
            let workspace = tmp.path().join(index.to_string());
            std::fs::create_dir_all(&workspace).unwrap();
            let path = workspace.join("a.txt");
            let repo = SnapshotRepo::open_or_init(&workspace).unwrap();
            for label in labels {
                std::fs::write(&path, label).unwrap();
                repo.take_snapshot(label, Some("workspace")).unwrap();
            }
            std::fs::write(&path, "later work").unwrap();
            let mut ctx = ToolContext::new(workspace);
            let snap = repo
                .take_snapshot(&format!("pre-turn:{current}"), Some("workspace"))
                .unwrap();
            ctx.current_pre_turn =
                captured(current, snap.tree, &(1..current).rev().collect::<Vec<_>>());
            let result = RevertTurnTool
                .execute(json!({"turn_offset":offset}), &ctx)
                .await
                .unwrap();
            assert!(!result.success, "case {index}");
            assert!(
                result.content.contains("NoSnapshotForTurn"),
                "{}",
                result.content
            );
            assert_eq!(std::fs::read_to_string(&path).unwrap(), "later work");
        }
    }

    #[tokio::test]
    async fn revert_turn_skips_reviews_and_other_sessions_but_not_lost_snapshots() {
        let tmp = tempdir().unwrap();
        let workspace = tmp.path().join("ws");
        std::fs::create_dir_all(&workspace).unwrap();
        let _guard = scoped_home(tmp.path());
        let repo = SnapshotRepo::open_or_init(&workspace).unwrap();
        let path = workspace.join("a.txt");
        let snapshot = |content: &str, label: &str, session: &str| {
            std::fs::write(&path, content).unwrap();
            repo.take_snapshot(label, Some(session)).unwrap().tree
        };
        let mut ctx = ToolContext::new(workspace.clone());
        let tool = RevertTurnTool;

        snapshot("older process, turn 7", "pre-turn:7", "workspace");
        snapshot("older process, turn 8", "pre-turn:8", "workspace");
        let mut starts = SessionTurnStarts::default();
        starts.begin("other", 1);
        snapshot("other session", "pre-turn:1", "other");
        let first = starts.begin("workspace", 2);
        assert!(first.is_empty());
        let tree = snapshot("turn 2", "pre-turn:2", "workspace");
        ctx.current_pre_turn = captured(2, tree, &first);
        assert!(tool.execute(json!({}), &ctx).await.unwrap().success);
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "older process, turn 8"
        );

        let earlier = starts.begin("workspace", 4);
        assert_eq!(earlier, [2], "turn 3 was a review");
        starts.begin("other", 5);
        let earlier_after_switch = starts.begin("workspace", 6);
        snapshot("turn 4", "pre-turn:4", "workspace");
        snapshot("other session again", "pre-turn:5", "other");
        let tree = snapshot("turn 6", "pre-turn:6", "workspace");
        ctx.current_pre_turn = captured(6, tree.clone(), &earlier_after_switch);
        for (offset, restored) in [
            (1, "turn 4"),
            (2, "turn 2"),
            (3, "older process, turn 8"),
            (4, "older process, turn 7"),
        ] {
            let result = tool
                .execute(json!({"turn_offset": offset}), &ctx)
                .await
                .unwrap();
            assert!(result.success, "offset {offset}: {}", result.content);
            assert_eq!(std::fs::read_to_string(&path).unwrap(), restored);
        }

        std::fs::write(&path, "kept").unwrap();
        ctx.current_pre_turn = captured(6, tree, &[5, 4, 2]);
        let lost = tool.execute(json!({}), &ctx).await.unwrap();
        assert!(!lost.success);
        assert!(lost.content.contains("could not be confirmed"));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "kept");
    }

    #[tokio::test]
    async fn revert_turn_requires_the_current_boundary_even_when_history_exists() {
        let tmp = tempdir().unwrap();
        let workspace = tmp.path().join("ws");
        std::fs::create_dir_all(&workspace).unwrap();
        let _guard = scoped_home(tmp.path());
        let path = workspace.join("a.txt");
        let repo = SnapshotRepo::open_or_init(&workspace).unwrap();
        std::fs::write(&path, "old").unwrap();
        let earlier = repo.take_snapshot("pre-turn:1", Some("workspace")).unwrap();
        std::fs::write(&path, "new").unwrap();
        let mut ctx = ToolContext::new(workspace);
        let result = RevertTurnTool.execute(json!({}), &ctx).await.unwrap();
        assert!(!result.success);
        assert!(result.content.contains("could not be confirmed"));
        ctx.current_pre_turn = captured(1, earlier.tree, &[]);
        repo.take_snapshot("pre-turn:1: resumed", Some("workspace"))
            .unwrap();
        let result = RevertTurnTool.execute(json!({}), &ctx).await.unwrap();
        assert!(!result.success);
        assert!(result.content.contains("snapshot changed"));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "new");
    }

    #[tokio::test]
    async fn revert_turn_invalid_offset_rejected() {
        let tmp = tempdir().unwrap();
        let workspace = tmp.path().join("ws");
        std::fs::create_dir_all(&workspace).unwrap();
        let _guard = scoped_home(tmp.path());

        let tool = RevertTurnTool;
        let ctx = ToolContext::new(workspace);
        let r = tool.execute(json!({"turn_offset": 0}), &ctx).await;
        assert!(r.is_err());
    }

    #[tokio::test]
    async fn revert_turn_rejects_snapshot_matching_current_workspace() {
        let tmp = tempdir().unwrap();
        let workspace = tmp.path().join("ws");
        std::fs::create_dir_all(&workspace).unwrap();
        let _guard = scoped_home(tmp.path());

        let repo = SnapshotRepo::open_or_init(&workspace).unwrap();
        std::fs::write(workspace.join("a.txt"), b"unchanged").unwrap();
        repo.snapshot_with_session("pre-turn:1", Some("workspace"))
            .unwrap();

        let tool = RevertTurnTool;
        let mut ctx = ToolContext::new(workspace);
        let current = repo.take_snapshot("pre-turn:2", Some("workspace")).unwrap();
        ctx.current_pre_turn = captured(2, current.tree, &[1]);
        let r = tool.execute(json!({}), &ctx).await.expect("execute");
        assert!(!r.success);
        assert!(r.content.contains("NoSnapshotForTurn"), "{}", r.content);
    }

    #[tokio::test]
    async fn revert_turn_no_snapshots_returns_error_result() {
        let tmp = tempdir().unwrap();
        let workspace = tmp.path().join("ws");
        std::fs::create_dir_all(&workspace).unwrap();
        let _guard = scoped_home(tmp.path());

        let tool = RevertTurnTool;
        let ctx = ToolContext::new(workspace);
        let r = tool.execute(json!({}), &ctx).await.expect("execute");
        assert!(!r.success);
        assert!(r.content.contains("could not be confirmed"));
    }

    #[tokio::test]
    async fn revert_turn_rejects_legacy_and_foreign_session_snapshots() {
        let tmp = tempdir().unwrap();
        let workspace = tmp.path().join("ws");
        std::fs::create_dir_all(&workspace).unwrap();
        let _guard = scoped_home(tmp.path());

        let repo = SnapshotRepo::open_or_init(&workspace).unwrap();
        std::fs::write(workspace.join("a.txt"), b"legacy").unwrap();
        repo.snapshot("pre-turn:legacy").unwrap();
        std::fs::write(workspace.join("a.txt"), b"foreign").unwrap();
        repo.snapshot_with_session("pre-turn:foreign", Some("other-session"))
            .unwrap();
        std::fs::write(workspace.join("a.txt"), b"current").unwrap();

        let tool = RevertTurnTool;
        let mut ctx = ToolContext::new(workspace.clone());
        let current = repo.take_snapshot("pre-turn:1", Some("workspace")).unwrap();
        ctx.current_pre_turn = captured(1, current.tree, &[]);
        let r = tool.execute(json!({}), &ctx).await.expect("execute");
        assert!(!r.success);
        assert!(
            r.content.contains("Only 0 current-session"),
            "{}",
            r.content
        );
        assert_eq!(
            std::fs::read_to_string(workspace.join("a.txt")).unwrap(),
            "current"
        );
    }
}
