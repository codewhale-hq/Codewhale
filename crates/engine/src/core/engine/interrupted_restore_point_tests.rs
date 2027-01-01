use super::*;
use crate::llm_client::mock::{MockLlmClient, canned};
use crate::test_support::{EnvVarGuard, lock_test_env};

#[test]
fn interrupted_closing_restore_points_stay_reserved_and_land_in_order() {
    let _env = lock_test_env();
    let root = tempfile::tempdir().unwrap();
    let _home = EnvVarGuard::set("CODEWHALE_HOME", root.path());
    let _user_home = EnvVarGuard::set("HOME", root.path());
    let _user_profile = EnvVarGuard::set("USERPROFILE", root.path());
    let workspace = root.path().join("workspace");
    std::fs::create_dir(&workspace).unwrap();
    std::fs::write(workspace.join("out.md"), "out\n").unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let config = Config::default();
        let client = Arc::new(MockLlmClient::new(vec![canned::simple_text_turn("unused")]));
        let (mut engine, _handle) = Engine::new_with_model_client(
            EngineConfig {
                workspace: workspace.clone(),
                session_id: Some("session-interrupted".into()),
                snapshots_enabled: true,
                snapshots_max_workspace_bytes: 0,
                record_restore_points: true,
                subagents_enabled: false,
                ..EngineConfig::default()
            },
            &config,
            client,
        );
        engine.cancel_token.cancel();
        let closed_tool = engine
            .take_restore_point(
                WorkspaceSnapshotKind::PostTool,
                "post-tool:call-write".to_string(),
                Some("call-write"),
                None,
            )
            .await;
        let closed_turn = engine
            .take_restore_point(
                WorkspaceSnapshotKind::PostTurn,
                format_snapshot_label("post-turn", 1, Some("write out.md")),
                None,
                None,
            )
            .await;
        assert!(!closed_tool && !closed_turn);
    });
    assert!(codewhale_snapshot::wait_for_pending_post_turn_snapshots(
        Duration::from_secs(60)
    ));
    let repo = codewhale_snapshot::SnapshotRepo::open_existing(&workspace)
        .unwrap()
        .expect("snapshot repo");
    let labels: Vec<String> = repo
        .list(usize::MAX)
        .unwrap()
        .into_iter()
        .map(|snapshot| snapshot.label)
        .collect();
    assert_eq!(labels.len(), 2, "{labels:?}");
    assert!(labels[0].starts_with("post-turn:"), "{labels:?}");
    assert_eq!(labels[1], "post-tool:call-write");
    drop(runtime);
}
