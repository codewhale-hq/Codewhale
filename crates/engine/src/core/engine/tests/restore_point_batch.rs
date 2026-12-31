use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use crate::llm_client::mock::{MockLlmClient, canned};
use crate::test_support::{EnvVarGuard, lock_test_env};
use codewhale_runtime::config::Config;
use codewhale_snapshot::{
    SnapshotId, SnapshotRepo, TakenSnapshot, WorkspaceSnapshotKind, WorkspaceSnapshotRef,
};

use super::*;

fn turn_spec(prompt: &str, config: &Config) -> Op {
    let Op::SendMessage(mut spec) = external_user_message_op(prompt, AppMode::Agent, config) else {
        unreachable!("external_user_message_op builds a SendMessage");
    };
    spec.auto_approve = true;
    spec.trust_mode = true;
    spec.approval_mode = ApprovalMode::Bypass;
    Op::SendMessage(spec)
}

struct TurnReceipts {
    snapshots: Vec<WorkspaceSnapshotRef>,
    local_ids: HashMap<String, String>,
}

fn two_write_turns() -> Vec<Vec<codewhale_models::StreamEvent>> {
    vec![vec![
        canned::message_start("mock_msg_two_writes"),
        canned::tool_use_block_start(0, "call-write-1", "write"),
        canned::tool_input_delta(0, r#"{"path":"one.md","content":"one\n"}"#),
        canned::block_stop(0),
        canned::tool_use_block_start(1, "call-write-2", "write"),
        canned::tool_input_delta(1, r#"{"path":"two.md","content":"two\n"}"#),
        canned::block_stop(1),
        canned::message_delta("tool_use", None),
        canned::message_stop(),
    ]]
}

fn build_engine(
    workspace: &std::path::Path,
    session_id: &str,
    tool_turns: Vec<Vec<codewhale_models::StreamEvent>>,
    max_steps: u32,
    tweak: impl FnOnce(&mut EngineConfig),
) -> (Engine, EngineHandle, Config) {
    let config = Config::default();
    let mut turns = tool_turns;
    turns.push(canned::simple_text_turn("done"));
    let client = Arc::new(MockLlmClient::new(turns));
    let mut engine_config = EngineConfig {
        session_id: Some(session_id.into()),
        snapshots_enabled: true,
        snapshots_max_workspace_bytes: 0,
        record_restore_points: true,
        max_steps,
        hook_executor: None,
        features: {
            let mut features = codewhale_runtime::features::Features::default();
            features.disable(codewhale_runtime::features::Feature::ExtensionHost);
            features
        },
        ..deterministic_engine_config(workspace)
    };
    tweak(&mut engine_config);
    let (engine, handle) = Engine::new_with_model_client(engine_config, &config, client);
    (engine, handle, config)
}

async fn drive_turn(engine: Engine, handle: EngineHandle, config: &Config) -> TurnReceipts {
    let run = tokio::spawn(engine.run());
    handle.send(turn_spec("write files", config)).await.unwrap();
    let mut receipts = TurnReceipts {
        snapshots: Vec::new(),
        local_ids: HashMap::new(),
    };
    let mut rx = handle.rx_event.write().await;
    while let Some(event) = tokio::time::timeout(model_turn_event_timeout(), rx.recv())
        .await
        .expect("turn events")
    {
        match event {
            Event::ToolCallStarted {
                id,
                model_call: Some(model_call),
                ..
            } => {
                receipts.local_ids.insert(model_call.provider_id, id);
            }
            Event::ToolCallComplete {
                id,
                result,
                model_call: Some(model_call),
                ..
            } => {
                assert_eq!(receipts.local_ids.get(&model_call.provider_id), Some(&id));
                let _ = result.expect("tool result");
            }
            Event::WorkspaceSnapshotTaken { snapshot } => receipts.snapshots.push(snapshot),
            Event::TurnComplete { status, error, .. } => {
                assert_eq!(status, TurnOutcomeStatus::Completed, "{error:?}");
                break;
            }
            _ => {}
        }
    }
    drop(rx);
    handle.send(Op::Shutdown).await.unwrap();
    tokio::time::timeout(Duration::from_secs(10), run)
        .await
        .unwrap()
        .unwrap();
    receipts
}

fn taken(tree: &SnapshotId) -> TakenSnapshot {
    TakenSnapshot {
        id: tree.clone(),
        tree: tree.clone(),
    }
}

async fn seed_post_tool_marker(engine: &mut Engine, tree: &SnapshotId) {
    engine.restore_point_since = Some(tree.clone());
    engine
        .refresh_restore_point_batch_marker(&taken(tree), WorkspaceSnapshotKind::PostTool)
        .await;
}

fn idle_shell_command() -> &'static str {
    use codewhale_sandbox::shell_dispatcher::{ShellKind, global_dispatcher};
    match global_dispatcher().kind() {
        kind if kind.is_powershell() => "Start-Sleep -Seconds 60",
        ShellKind::Cmd => "ping 127.0.0.1 -n 61 > NUL",
        _ => "sleep 60",
    }
}

fn shell_write_command() -> &'static str {
    use codewhale_sandbox::shell_dispatcher::{ShellKind, global_dispatcher};
    match global_dispatcher().kind() {
        kind if kind.is_powershell() => {
            "Set-Content -LiteralPath from-shell.txt -Value shell -Encoding ascii -NoNewline"
        }
        ShellKind::Cmd => "echo shell > from-shell.txt",
        _ => "printf shell > from-shell.txt",
    }
}

fn start_background_shell(engine: &Engine, session_id: &str, command: &str) -> String {
    let mut manager = engine.shell_manager.lock().unwrap();
    manager
        .execute_with_options_env_for_session(
            command,
            None,
            120_000,
            true,
            None,
            false,
            None,
            HashMap::new(),
            session_id,
        )
        .expect("background shell starts")
        .task_id
        .expect("background task id")
}

#[tokio::test]
async fn consecutive_writing_calls_take_separate_restore_points_with_one_scan() {
    let _environment = lock_test_env();
    let root = tempdir().unwrap();
    let _home = EnvVarGuard::set("CODEWHALE_HOME", root.path());
    let workspace = root.path().join("workspace");
    fs::create_dir(&workspace).unwrap();
    fs::write(workspace.join("README.md"), "fixture\n").unwrap();

    let (engine, handle, config) =
        build_engine(&workspace, "session-batch", two_write_turns(), 2, |_| {});
    let before = codewhale_snapshot::work_tree_scans();
    let receipts = drive_turn(engine, handle, &config).await;
    let scans = codewhale_snapshot::work_tree_scans() - before;

    let write_a = &receipts.local_ids["call-write-1"];
    let write_b = &receipts.local_ids["call-write-2"];
    let kinds: Vec<_> = receipts
        .snapshots
        .iter()
        .map(|receipt| (receipt.kind, receipt.tool_call_id.as_deref()))
        .collect();
    assert_eq!(
        scans, 5,
        "pre-turn, first tool, first post-tool, second post-tool and post-turn; the second tool call reuses the tree"
    );
    assert_eq!(
        kinds,
        [
            (WorkspaceSnapshotKind::PreTurn, None),
            (WorkspaceSnapshotKind::Tool, Some(write_a.as_str())),
            (WorkspaceSnapshotKind::PostTool, Some(write_a.as_str())),
            (WorkspaceSnapshotKind::Tool, Some(write_b.as_str())),
            (WorkspaceSnapshotKind::PostTool, Some(write_b.as_str())),
            (WorkspaceSnapshotKind::PostTurn, None),
        ],
        "every call keeps its own labelled restore points"
    );
    assert_ne!(
        receipts.snapshots[1].snapshot_id.as_str(),
        receipts.snapshots[3].snapshot_id.as_str(),
        "each tool call gets a distinct commit"
    );
    assert_ne!(
        receipts.snapshots[1].tree_id, receipts.snapshots[2].tree_id,
        "the first call's write changes the tree"
    );
    assert_eq!(
        receipts.snapshots[3].tree_id, receipts.snapshots[2].tree_id,
        "the second call's pre-tool snapshot reuses the known tree"
    );
    assert_eq!(
        receipts.snapshots[3].changed_paths,
        Some(Vec::new()),
        "the skip path reports no changed paths"
    );
    assert_ne!(
        receipts.snapshots[3].tree_id, receipts.snapshots[4].tree_id,
        "the second call's write changes the tree"
    );
    assert_eq!(
        receipts.snapshots[4].tree_id, receipts.snapshots[5].tree_id,
        "post-tool and post-turn hold the final tree"
    );

    let repo = SnapshotRepo::open_existing(&workspace)
        .unwrap()
        .expect("snapshot repo");
    let listed = repo.list(usize::MAX).unwrap();
    assert!(
        listed
            .iter()
            .any(|snapshot| snapshot.label == format!("tool:{write_b}")),
        "the skipped-scan snapshot is a real labelled commit"
    );
    let restore_id =
        SnapshotId::parse(receipts.snapshots[3].snapshot_id.as_str()).expect("restore id");
    repo.restore(&restore_id).expect("restore undo point");
    assert_eq!(
        fs::read_to_string(workspace.join("one.md")).unwrap(),
        "one\n"
    );
    assert!(!workspace.join("two.md").exists());
}

#[test]
fn completed_turn_packs_pruned_objects_even_when_restore_points_were_recorded() {
    let _environment = lock_test_env();
    let root = tempdir().unwrap();
    let _home = EnvVarGuard::set("CODEWHALE_HOME", root.path());
    let workspace = root.path().join("workspace");
    fs::create_dir(&workspace).unwrap();
    let repo = SnapshotRepo::open_or_init(&workspace).unwrap();
    fs::write(workspace.join("README.md"), "obsolete").unwrap();
    let old = repo
        .record_snapshot("tool:old", None, None, 2)
        .unwrap()
        .taken;
    fs::write(workspace.join("README.md"), "current").unwrap();
    crate::core::turn::test_max_snapshots::set(&workspace, 2);

    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let (engine, handle, config) =
                build_engine(&workspace, "session-pack", two_write_turns(), 2, |_| {});
            let receipts = drive_turn(engine, handle, &config).await;
            assert_eq!(receipts.snapshots.len(), 6);
        });

    assert!(!repo.has_tree(&old.tree).unwrap());
    let retained = repo.list(10).unwrap();
    assert_eq!(
        retained
            .iter()
            .filter(|s| s.label.starts_with("post-turn:"))
            .count(),
        1
    );
    let start = retained
        .iter()
        .find(|s| s.label.starts_with("pre-turn:"))
        .unwrap();
    repo.restore(&start.id).unwrap();
    assert!(!workspace.join("one.md").exists());
    assert!(!workspace.join("two.md").exists());
}

#[tokio::test]
async fn running_background_shell_forces_full_scan_for_the_batch() {
    let _environment = lock_test_env();
    let root = tempdir().unwrap();
    let _home = EnvVarGuard::set("CODEWHALE_HOME", root.path());
    let workspace = root.path().join("workspace");
    fs::create_dir(&workspace).unwrap();
    fs::write(workspace.join("README.md"), "fixture\n").unwrap();

    let (engine, handle, config) =
        build_engine(&workspace, "session-batch", two_write_turns(), 2, |_| {});
    let shell_manager = Arc::clone(&engine.shell_manager);
    let job_id = start_background_shell(&engine, "session-batch", idle_shell_command());
    let before = codewhale_snapshot::work_tree_scans();
    let receipts = drive_turn(engine, handle, &config).await;
    let scans = codewhale_snapshot::work_tree_scans() - before;
    {
        let mut manager = shell_manager.lock().unwrap();
        let _ = manager.kill(&job_id);
    }
    assert_eq!(
        scans, 6,
        "a running background shell forbids the skip path, so the second call scans too"
    );
    assert_eq!(receipts.snapshots.len(), 6);
    assert_eq!(
        receipts.snapshots[3].tree_id, receipts.snapshots[2].tree_id,
        "the second call still records the unchanged tree"
    );
    assert_ne!(
        receipts.snapshots[1].snapshot_id, receipts.snapshots[3].snapshot_id,
        "the second call still gets its own commit"
    );
}

#[tokio::test]
async fn shell_finishing_between_snapshots_forces_full_scan_with_its_writes() {
    let _environment = lock_test_env();
    let root = tempdir().unwrap();
    let _home = EnvVarGuard::set("CODEWHALE_HOME", root.path());
    let workspace = root.path().join("workspace");
    fs::create_dir(&workspace).unwrap();
    fs::write(workspace.join("base.txt"), "base\n").unwrap();

    let (mut engine, handle, _config) =
        build_engine(&workspace, "session-shell-gap", Vec::new(), 1, |_| {});
    assert!(
        engine
            .take_restore_point(
                WorkspaceSnapshotKind::Tool,
                "tool:first".into(),
                Some("first"),
                None,
            )
            .await
    );
    assert!(
        engine
            .take_restore_point(
                WorkspaceSnapshotKind::PostTool,
                "post-tool:first".into(),
                Some("first"),
                None,
            )
            .await
    );
    let tree = engine.restore_point_since.clone().expect("known tree");
    assert_eq!(
        engine
            .reusable_pre_tool_tree(false)
            .await
            .as_ref()
            .map(SnapshotId::as_str),
        Some(tree.as_str()),
        "a clean batch may reuse the known tree"
    );

    let job_id = start_background_shell(&engine, "session-shell-gap", shell_write_command());
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let jobs = engine.shell_manager.lock().unwrap().list_jobs();
        let job = jobs
            .iter()
            .find(|job| job.id == job_id)
            .expect("job tracked");
        if job.status != crate::tools::shell::ShellStatus::Running {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "shell did not finish"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(
        engine.reusable_pre_tool_tree(false).await.is_none(),
        "a shell that finished after the previous snapshot must forbid reuse"
    );
    let before = codewhale_snapshot::work_tree_scans();
    assert!(
        engine
            .take_tool_restore_point("tool:second".into(), Some("second"), None, false)
            .await
    );
    assert_eq!(
        codewhale_snapshot::work_tree_scans() - before,
        1,
        "the refused gate must produce a full scan"
    );
    let repo = SnapshotRepo::open_existing(&workspace)
        .unwrap()
        .expect("snapshot repo");
    let newest = repo.list(10).unwrap().into_iter().next().unwrap();
    assert_eq!(newest.label, "tool:second");
    repo.restore(&newest.id).unwrap();
    assert_eq!(
        fs::read_to_string(workspace.join("from-shell.txt"))
            .unwrap()
            .trim(),
        "shell",
        "the second call's restore point contains the shell's write"
    );
    let _ = handle;
}

#[tokio::test]
async fn skip_gate_refuses_hooks_extension_host_workers_and_approval_wait() {
    let _environment = lock_test_env();
    let root = tempdir().unwrap();
    let _home = EnvVarGuard::set("CODEWHALE_HOME", root.path());
    let workspace = root.path().join("workspace");
    fs::create_dir(&workspace).unwrap();
    fs::write(workspace.join("f.txt"), "f\n").unwrap();

    let (mut engine, handle, _config) =
        build_engine(&workspace, "session-gate", Vec::new(), 1, |_| {});
    assert!(
        engine
            .take_restore_point(
                WorkspaceSnapshotKind::PostTool,
                "post-tool:seed".into(),
                Some("seed"),
                None,
            )
            .await
    );
    let tree = engine.restore_point_since.clone().expect("known tree");
    seed_post_tool_marker(&mut engine, &tree).await;
    assert_eq!(
        engine
            .reusable_pre_tool_tree(false)
            .await
            .as_ref()
            .map(SnapshotId::as_str),
        Some(tree.as_str())
    );
    assert!(
        engine.reusable_pre_tool_tree(true).await.is_none(),
        "an approval wait forbids the skip path"
    );

    engine.config.hook_executor = Some(Arc::new(crate::hooks::HookExecutor::new(
        codewhale_config::hooks::HooksConfig::default(),
        workspace.clone(),
    )));
    assert!(
        engine.reusable_pre_tool_tree(false).await.is_some(),
        "an executor without hooks cannot write to the workspace"
    );
    engine.config.hook_executor = Some(Arc::new(crate::hooks::HookExecutor::new(
        codewhale_config::hooks::HooksConfig {
            enabled: true,
            hooks: vec![codewhale_config::hooks::Hook::new(
                codewhale_config::hooks::HookEvent::ToolCallAfter,
                "true",
            )],
            ..Default::default()
        },
        workspace.clone(),
    )));
    assert!(
        engine.reusable_pre_tool_tree(false).await.is_none(),
        "a configured hook forbids the skip path"
    );
    engine.begin_tool_batch();
    engine.config.hook_executor = None;
    seed_post_tool_marker(&mut engine, &tree).await;
    assert!(
        engine.reusable_pre_tool_tree(false).await.is_none(),
        "a hook seen earlier in the session can still be running"
    );
    engine.restore_point_hooks_seen = false;
    assert!(engine.reusable_pre_tool_tree(false).await.is_some());

    engine.extension_host = Some(crate::extension_host::manager().attach(Arc::new(
        codewhale_plugins::PluginRegistry::empty(&workspace),
    )));
    assert!(
        engine.reusable_pre_tool_tree(false).await.is_none(),
        "an attached extension host forbids the skip path"
    );
    engine.extension_host = None;
    assert!(engine.reusable_pre_tool_tree(false).await.is_some());

    let agent_id = {
        let mut manager = engine.subagent_manager.write().await;
        let agent_id = manager.insert_test_running_agent("other-session-agent", &workspace);
        manager.assign_test_session_owner(&agent_id, "some-other-session");
        agent_id
    };
    assert!(
        engine.reusable_pre_tool_tree(false).await.is_none(),
        "a sub-agent started after the marker forbids the skip path"
    );
    seed_post_tool_marker(&mut engine, &tree).await;
    assert!(
        engine.reusable_pre_tool_tree(false).await.is_none(),
        "a running sub-agent owned by another session forbids the skip path"
    );
    engine
        .subagent_manager
        .write()
        .await
        .finish_test_agent(&agent_id);
    assert!(
        engine.reusable_pre_tool_tree(false).await.is_none(),
        "a sub-agent that finished after the marker forbids the skip path"
    );
    seed_post_tool_marker(&mut engine, &tree).await;
    assert!(
        engine.reusable_pre_tool_tree(false).await.is_some(),
        "with no live worker the refreshed marker is reusable"
    );

    let job_id = start_background_shell(&engine, "some-other-session", idle_shell_command());
    assert!(
        engine.reusable_pre_tool_tree(false).await.is_none(),
        "a background shell owned by another session forbids the skip path"
    );
    seed_post_tool_marker(&mut engine, &tree).await;
    assert!(
        engine.reusable_pre_tool_tree(false).await.is_none(),
        "a running background shell forbids the skip path"
    );
    engine.shell_manager.lock().unwrap().kill(&job_id).unwrap();
    assert!(
        engine.reusable_pre_tool_tree(false).await.is_none(),
        "a shell killed after the marker forbids the skip path"
    );
    seed_post_tool_marker(&mut engine, &tree).await;
    assert!(
        engine.reusable_pre_tool_tree(false).await.is_some(),
        "with no running shell the refreshed marker is reusable"
    );
    let _ = handle;
}

#[tokio::test]
async fn stale_known_tree_from_another_session_falls_back_to_full_scan() {
    let _environment = lock_test_env();
    let root = tempdir().unwrap();
    let _home = EnvVarGuard::set("CODEWHALE_HOME", root.path());
    let workspace = root.path().join("workspace");
    fs::create_dir(&workspace).unwrap();
    fs::write(workspace.join("a.txt"), "a\n").unwrap();

    let (mut engine, handle, _config) =
        build_engine(&workspace, "session-b", Vec::new(), 1, |_| {});
    assert!(
        engine
            .take_restore_point(
                WorkspaceSnapshotKind::Tool,
                "tool:first".into(),
                Some("first"),
                None,
            )
            .await
    );
    assert!(
        engine
            .take_restore_point(
                WorkspaceSnapshotKind::PostTool,
                "post-tool:first".into(),
                Some("first"),
                None,
            )
            .await
    );
    let known_tree = engine.restore_point_since.clone().expect("known tree");

    let other = SnapshotRepo::open_existing(&workspace)
        .unwrap()
        .expect("snapshot repo");
    fs::write(workspace.join("b.txt"), "b\n").unwrap();
    let other_snapshot = other.snapshot("tool:other-session").unwrap();
    assert_eq!(
        other.list(10).unwrap()[0].id.as_str(),
        other_snapshot.as_str()
    );
    assert_ne!(
        other.list(10).unwrap()[0].tree.as_str(),
        known_tree.as_str()
    );
    assert_eq!(
        engine
            .reusable_pre_tool_tree(false)
            .await
            .as_ref()
            .map(SnapshotId::as_str),
        Some(known_tree.as_str()),
        "the local gate alone cannot see the other session's snapshot"
    );

    let before = codewhale_snapshot::work_tree_scans();
    assert!(
        engine
            .take_tool_restore_point("tool:second".into(), Some("second"), None, false)
            .await
    );
    assert_eq!(
        codewhale_snapshot::work_tree_scans() - before,
        1,
        "a moved shared HEAD tree forces the full-scan fallback"
    );
    let repo = SnapshotRepo::open_existing(&workspace)
        .unwrap()
        .expect("snapshot repo");
    let newest = repo.list(10).unwrap().into_iter().next().unwrap();
    assert_eq!(newest.label, "tool:second");
    repo.restore(&newest.id).unwrap();
    assert_eq!(
        fs::read_to_string(workspace.join("b.txt")).unwrap(),
        "b\n",
        "the fallback snapshot contains the other session's file"
    );
    let _ = handle;
}
