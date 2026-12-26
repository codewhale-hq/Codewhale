use super::*;

/// One recorded receipt with the span data a recording engine reports.
pub(super) fn span_receipt(
    kind: codewhale_snapshot::WorkspaceSnapshotKind,
    taken: &codewhale_snapshot::TakenSnapshot,
    call: Option<&str>,
    write_paths: Option<&[&str]>,
    changed: Option<Vec<String>>,
) -> codewhale_snapshot::WorkspaceSnapshotRef {
    let mut receipt = snapshot_receipt(kind, taken, "thr_a");
    receipt.tool_call_id = call.map(str::to_string);
    receipt.write_paths = write_paths.map(|paths| paths.iter().map(|p| p.to_string()).collect());
    receipt.changed_paths = changed;
    receipt
}

#[test]
fn patch_undo_protects_editor_saves_between_undeclared_tools() -> Result<()> {
    use codewhale_snapshot::WorkspaceSnapshotKind::{PostTool, PostTurn, PreTurn, Tool};
    if git_missing() {
        return Ok(());
    }
    let _lock = lock_test_env();
    let root = tempfile::tempdir()?;
    let _home = EnvVarGuard::set("HOME", root.path());
    for existing in [false, true] {
        let workspace = root.path().join(if existing { "edit" } else { "create" });
        fs::create_dir_all(&workspace)?;
        let repo = codewhale_snapshot::SnapshotRepo::open_or_init(&workspace)?;
        let notes = workspace.join("notes.txt");
        if existing {
            fs::write(&notes, "draft")?;
        }
        let session = Some("thr_a");
        let pre = repo.take_snapshot("pre-turn:1", session)?;
        let a = repo.take_snapshot("tool:a", session)?;
        fs::write(workspace.join("one.txt"), "first")?;
        let after_a = repo.take_snapshot("post-tool:a", session)?;
        fs::write(&notes, "saved")?;
        let b = repo
            .record_snapshot_on_tree("tool:b", session, &after_a.tree, 1000)
            .or_else(|_| repo.record_snapshot("tool:b", session, Some(&after_a.tree), 1000))?;
        fs::write(workspace.join("two.txt"), "second")?;
        let after_b = repo.take_snapshot("post-tool:b", session)?;
        let post = repo.take_snapshot("post-turn:1", session)?;
        let delta = |from, to| Some(changed_between(&repo, from, to));
        let receipts = vec![
            span_receipt(PreTurn, &pre, None, None, None),
            span_receipt(Tool, &a, Some("a"), None, delta(&pre, &a)),
            span_receipt(PostTool, &after_a, Some("a"), None, delta(&a, &after_a)),
            span_receipt(Tool, &b.taken, Some("b"), None, delta(&after_a, &b.taken)),
            span_receipt(
                PostTool,
                &after_b,
                Some("b"),
                None,
                delta(&b.taken, &after_b),
            ),
            span_receipt(PostTurn, &post, None, None, delta(&after_b, &post)),
        ];
        let err = patch_undo_workspace_files(&workspace, &[dropped_turn("turn_1", true, receipts)])
            .expect_err("Undo must refuse to overwrite an intervening save");
        assert_eq!(
            err.code,
            Some(PATCH_UNDO_WORKSPACE_CHANGED),
            "{}",
            err.message
        );
        assert!(err.message.contains("notes.txt"), "{}", err.message);
        assert_eq!(fs::read_to_string(&notes)?, "saved");
        assert_eq!(fs::read_to_string(workspace.join("one.txt"))?, "first");
        assert_eq!(fs::read_to_string(workspace.join("two.txt"))?, "second");
    }
    Ok(())
}
