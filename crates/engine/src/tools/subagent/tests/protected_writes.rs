use super::*;

#[tokio::test]
async fn builder_and_custom_children_keep_approval_gate_for_carve_out_exclusions() {
    for role in [FleetRole::Builder, FleetRole::Custom] {
        for accept_edits in [false, true] {
            let tmp = tempdir().expect("tempdir");
            std::fs::create_dir(tmp.path().join(".git")).expect("git marker");
            let workspace = tmp.path().to_path_buf();
            let mut runtime = stub_runtime();
            runtime.context = ToolContext::new(workspace.clone());
            runtime.context.auto_approve = false;
            runtime.accept_edits = accept_edits;
            let registry = ChildCoreProbe::new(
                runtime,
                role.clone(),
                None,
                Arc::new(Mutex::new(TodoList::new())),
                Arc::new(Mutex::new(PlanState::default())),
            );

            registry
                .execute(
                    "agent_test",
                    "write",
                    json!({"path": "src/ok.txt", "content": "ok"}),
                )
                .await
                .expect("ordinary write should remain delegated");
            assert_eq!(
                std::fs::read_to_string(workspace.join("src/ok.txt")).expect("ok file"),
                "ok"
            );

            for path in [".codewhale/worktrees.toml", ".git/hooks/pre-commit", ".env"] {
                let err = registry
                    .execute(
                        "agent_test",
                        "write",
                        json!({"path": path, "content": "blocked"}),
                    )
                    .await
                    .expect_err("carve-out excluded path must retain approval gate");
                assert!(
                    matches!(err.downcast_ref::<ToolError>(), Some(ToolError::NotAvailable { message })
                        if message == "child caller has no host that can answer this approval"),
                    "{role:?} accept_edits={accept_edits} {path}: unexpected error {err}"
                );
                assert!(
                    !workspace.join(path).exists(),
                    "{role:?} accept_edits={accept_edits} must not silently write {path}"
                );
            }
        }
    }
}
