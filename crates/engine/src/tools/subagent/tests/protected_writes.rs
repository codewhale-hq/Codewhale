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

#[tokio::test]
async fn home_relative_writes_keep_the_approval_gate_when_file_trust_is_on() {
    let _env = crate::test_support::lock_test_env();
    let home = tempdir().expect("home");
    let _home = crate::test_support::EnvVarGuard::set("HOME", home.path());
    let _profile = crate::test_support::EnvVarGuard::set("USERPROFILE", home.path());
    let tmp = tempdir().expect("tempdir");
    std::fs::create_dir(tmp.path().join(".git")).expect("git marker");
    let workspace = tmp.path().to_path_buf();

    for raw in ["~/escaped.txt", "~", "~/.zshrc"] {
        assert!(
            !crate::core::authority::paths_within_workspace_write_carve_out(
                &workspace,
                &[raw.to_string()],
            ),
            "{raw} leaves the workspace"
        );
    }

    for role in [FleetRole::Builder, FleetRole::Custom] {
        for accept_edits in [false, true] {
            let mut runtime = stub_runtime();
            runtime.context = ToolContext::new(workspace.clone());
            runtime.context.auto_approve = false;
            runtime.context.trust_mode = true;
            runtime.accept_edits = accept_edits;
            let registry = ChildCoreProbe::new(
                runtime,
                role.clone(),
                None,
                Arc::new(Mutex::new(TodoList::new())),
                Arc::new(Mutex::new(PlanState::default())),
            );

            let outcome = registry
                .execute(
                    "agent_test",
                    "write",
                    json!({"path": "~/escaped.txt", "content": "outside"}),
                )
                .await;
            assert!(
                !home.path().join("escaped.txt").exists(),
                "{role:?} accept_edits={accept_edits} wrote into the home folder without approval"
            );
            let err = outcome.expect_err("home-relative write must retain the approval gate");
            assert!(
                matches!(err.downcast_ref::<ToolError>(), Some(ToolError::NotAvailable { message })
                    if message == "child caller has no host that can answer this approval"),
                "{role:?} accept_edits={accept_edits}: unexpected error {err}"
            );
        }
    }
}
