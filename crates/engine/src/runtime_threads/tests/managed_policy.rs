use super::external_agent::{
    fixture_script, fixture_thread_request, node_available, wait_for_approval,
};
use super::*;
use crate::core::engine::MockEngineHandle;

const PERMISSION_NOTE: &str = "Your organization limits permissions here.";
const ON_REQUEST: &str = "allowed_approval_policies = ['on-request']\n";

struct Rig {
    dir: tempfile::TempDir,
    manager: RuntimeThreadManager,
}

impl Rig {
    fn new() -> Result<Self> {
        let dir = tempfile::tempdir()?;
        let manager = test_manager(dir.path().join("runtime"))?;
        Ok(Self { dir, manager })
    }

    fn require(&self, requirements: &str) -> Result<()> {
        let path = self.dir.path().join("requirements.toml");
        fs::write(&path, requirements)?;
        self.manager.config.write().requirements_path = Some(path.display().to_string());
        Ok(())
    }

    fn manage(&self, managed: &str) -> Result<()> {
        let path = self.dir.path().join("managed.toml");
        fs::write(&path, managed)?;
        self.manager.config.write().managed_config_path = Some(path.display().to_string());
        Ok(())
    }

    async fn thread(&self, posture: &str) -> Result<ThreadRecord> {
        self.manager
            .create_thread(CreateThreadRequest {
                permission_posture: Some(posture.into()),
                allow_shell: Some(true),
                ..Default::default()
            })
            .await
    }

    async fn notes(&self, thread_id: &str) -> Result<Vec<String>> {
        Ok(self
            .manager
            .get_thread_detail(thread_id)
            .await?
            .items
            .into_iter()
            .filter(|item| item.kind == TurnItemKind::Status)
            .filter_map(|item| item.detail)
            .filter(|detail| detail.contains("Your organization"))
            .collect())
    }
}

fn prompt(text: &str) -> StartTurnRequest {
    StartTurnRequest {
        prompt: text.into(),
        ..Default::default()
    }
}

fn posture_update(posture: &str) -> UpdateThreadRequest {
    UpdateThreadRequest {
        permission_posture: Some(posture.into()),
        ..Default::default()
    }
}

async fn next_turn(harness: &mut MockEngineHandle) -> Result<TurnSpec> {
    loop {
        let op = tokio::time::timeout(Duration::from_secs(10), harness.rx_op.recv())
            .await?
            .context("engine mailbox closed")?;
        if let Op::SendMessage(spec) = op {
            return Ok(spec);
        }
    }
}

async fn finish_turn(
    rig: &Rig,
    harness: &MockEngineHandle,
    turn: &TurnRecord,
) -> Result<TurnRecord> {
    harness
        .tx_event
        .send(EngineEvent::TurnComplete {
            error_source: None,
            source_accounting: false,
            turn_id: None,
            submission_id: None,
            compaction_id: None,
            usage: Usage::default(),
            parent_route_usage: Usage::default(),
            routed_usage_dropped_records: 0,
            status: TurnOutcomeStatus::Completed,
            error: None,
            tool_catalog: None,
            base_url: None,
        })
        .await?;
    wait_for_terminal_turn(&rig.manager, &turn.id).await
}

#[tokio::test]
async fn sessions_without_a_policy_keep_every_permission() -> Result<()> {
    let _home = crate::test_support::SealedHome::new();
    let rig = Rig::new()?;
    for (posture, approval) in [
        ("ask", ApprovalMode::Suggest),
        ("accept_edits", ApprovalMode::AcceptEdits),
        ("auto_review", ApprovalMode::Auto),
        ("full_access", ApprovalMode::Bypass),
    ] {
        let thread = rig.thread(posture).await?;
        let mut harness = install_mock_engine(&rig.manager, &thread.id).await;
        let turn = rig.manager.start_turn(&thread.id, prompt("go")).await?;
        let spec = next_turn(&mut harness).await?;
        assert_eq!(spec.approval_mode, approval);
        assert_eq!(spec.auto_approve, approval == ApprovalMode::Bypass);
        assert!(spec.allow_shell);
        assert_eq!(spec.route.config.sandbox_mode, None);
        assert_eq!(turn.permission_posture.as_deref(), Some(posture));
        let saved = rig.manager.get_thread(&thread.id).await?;
        assert_eq!(saved.permission_posture, thread.permission_posture);
        assert_eq!(saved.auto_approve, thread.auto_approve);
        assert_eq!(saved.mode, thread.mode);
        assert_eq!(rig.manager.allowed_permission(&saved).await, None);
        assert!(rig.notes(&thread.id).await?.is_empty());
        rig.manager
            .refuse_managed_raise(&thread.id, &posture_update("full_access"))
            .await?;
        let expected = if approval == ApprovalMode::Bypass {
            "danger-full-access"
        } else {
            "workspace-write"
        };
        let sandbox = rig.manager.thread_job_sandbox_policy(&saved).await?;
        assert_eq!(sandbox.config_value(), expected);
    }
    Ok(())
}

#[tokio::test]
async fn a_saved_permission_is_lowered_for_the_turn_and_never_overwritten() -> Result<()> {
    let _home = crate::test_support::SealedHome::new();
    for managed in [false, true] {
        for legacy in [false, true] {
            let rig = Rig::new()?;
            let mut thread = rig.thread("full_access").await?;
            if legacy {
                thread.permission_posture = None;
                thread.auto_approve = true;
                rig.manager.store.save_thread(&thread)?;
            }
            if managed {
                rig.manage("approval_policy = 'on-request'\n")?;
            } else {
                rig.require(ON_REQUEST)?;
            }
            let mut harness = install_mock_engine(&rig.manager, &thread.id).await;
            for resend in [None, Some(true)] {
                let request = StartTurnRequest {
                    auto_approve: resend,
                    ..prompt("go")
                };
                let turn = rig.manager.start_turn(&thread.id, request).await?;
                let spec = next_turn(&mut harness).await?;
                assert_eq!(spec.approval_mode, ApprovalMode::Suggest);
                assert!(!spec.auto_approve);
                assert!(spec.allow_shell);
                assert_eq!(turn.permission_posture.as_deref(), Some("ask"));
                finish_turn(&rig, &harness, &turn).await?;
            }
            let saved = rig.manager.get_thread(&thread.id).await?;
            assert_eq!(saved.permission_posture, thread.permission_posture);
            assert_eq!(saved.auto_approve, thread.auto_approve);
            assert_eq!(rig.manager.allowed_permission(&saved).await, Some("ask"));
            let notes = rig.notes(&thread.id).await?;
            assert_eq!(notes.len(), 1, "{notes:?}");
            assert!(notes[0].starts_with(PERMISSION_NOTE), "{notes:?}");
        }
    }
    Ok(())
}

#[tokio::test]
async fn plan_mode_stays_read_only_and_is_not_announced() -> Result<()> {
    let _home = crate::test_support::SealedHome::new();
    let rig = Rig::new()?;
    let thread = rig.thread("full_access").await?;
    rig.require(ON_REQUEST)?;
    let mut harness = install_mock_engine(&rig.manager, &thread.id).await;
    let request = StartTurnRequest {
        mode: Some("plan".into()),
        ..prompt("look around")
    };
    rig.manager.start_turn(&thread.id, request).await?;
    let spec = next_turn(&mut harness).await?;
    assert_eq!(spec.mode, codewhale_config::AppMode::Plan);
    assert!(rig.notes(&thread.id).await?.is_empty());
    Ok(())
}

#[tokio::test]
async fn a_keyed_retry_returns_its_turn_after_the_policy_changes() -> Result<()> {
    let _home = crate::test_support::SealedHome::new();
    let rig = Rig::new()?;
    let thread = rig.thread("full_access").await?;
    let mut harness = install_mock_engine(&rig.manager, &thread.id).await;
    let request = StartTurnRequest {
        operation_key: Some("policy-replay".into()),
        ..prompt("once")
    };
    let turn = rig.manager.start_turn(&thread.id, request.clone()).await?;
    next_turn(&mut harness).await?;
    rig.require(ON_REQUEST)?;
    let replay = rig.manager.start_turn(&thread.id, request.clone()).await?;
    assert_eq!(replay.id, turn.id);
    finish_turn(&rig, &harness, &turn).await?;
    let replay = rig.manager.start_turn(&thread.id, request).await?;
    assert_eq!(replay.id, turn.id);
    assert_eq!(
        rig.manager.store.list_turns_for_thread(&thread.id)?.len(),
        1
    );
    Ok(())
}

#[tokio::test]
async fn a_sandbox_policy_reaches_turns_and_jobs() -> Result<()> {
    let _home = crate::test_support::SealedHome::new();
    let rig = Rig::new()?;
    let thread = rig.thread("full_access").await?;
    rig.require("allowed_sandbox_modes = ['workspace-write']\n")?;
    let mut harness = install_mock_engine(&rig.manager, &thread.id).await;
    let turn = rig.manager.start_turn(&thread.id, prompt("go")).await?;
    let spec = next_turn(&mut harness).await?;
    assert_eq!(spec.approval_mode, ApprovalMode::Bypass);
    assert_eq!(
        spec.route.config.sandbox_mode.as_deref(),
        Some("workspace-write")
    );
    assert_eq!(turn.permission_posture.as_deref(), Some("full_access"));
    let sandbox = rig.manager.thread_job_sandbox_policy(&thread).await?;
    assert_eq!(sandbox.config_value(), "workspace-write");
    let notes = rig.notes(&thread.id).await?;
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(notes[0].contains("workspace-write"), "{notes:?}");
    Ok(())
}

#[tokio::test]
async fn a_managed_shell_setting_reaches_turns_and_jobs() -> Result<()> {
    let _home = crate::test_support::SealedHome::new();
    let rig = Rig::new()?;
    let thread = rig.thread("ask").await?;
    rig.manage("allow_shell = false\n")?;
    let mut harness = install_mock_engine(&rig.manager, &thread.id).await;
    rig.manager.start_turn(&thread.id, prompt("go")).await?;
    let spec = next_turn(&mut harness).await?;
    assert!(!spec.allow_shell);
    assert_eq!(spec.approval_mode, ApprovalMode::Suggest);
    assert!(rig.manager.get_thread(&thread.id).await?.allow_shell);
    let error = rig
        .manager
        .thread_job_sandbox_policy(&thread)
        .await
        .expect_err("shell is managed off");
    assert!(error.to_string().contains("managed configuration"));
    Ok(())
}

#[tokio::test]
async fn only_a_raise_past_the_policy_and_the_saved_value_is_refused() -> Result<()> {
    let _home = crate::test_support::SealedHome::new();
    let rig = Rig::new()?;
    let ask = rig.thread("ask").await?;
    let full = rig.thread("full_access").await?;
    rig.require(ON_REQUEST)?;
    for request in [
        posture_update("full_access"),
        posture_update("accept_edits"),
        UpdateThreadRequest {
            auto_approve: Some(true),
            ..Default::default()
        },
        UpdateThreadRequest {
            mode: Some("plan".into()),
            ..posture_update("full_access")
        },
    ] {
        let error = rig
            .manager
            .refuse_managed_raise(&ask.id, &request)
            .await
            .expect_err("raise past the policy");
        assert!(error.is::<ManagedPolicyRefusal>(), "{error:#}");
        rig.manager.refuse_managed_raise(&full.id, &request).await?;
    }
    for request in [
        posture_update("ask"),
        UpdateThreadRequest {
            mode: Some("plan".into()),
            ..Default::default()
        },
        UpdateThreadRequest {
            title: Some("renamed".into()),
            ..Default::default()
        },
    ] {
        for thread in [&ask, &full] {
            rig.manager
                .refuse_managed_raise(&thread.id, &request)
                .await?;
        }
    }
    let saved = rig.manager.get_thread(&ask.id).await?;
    assert_eq!(saved.permission_posture, ask.permission_posture);
    Ok(())
}

#[tokio::test]
async fn a_live_update_keeps_the_saved_value_and_sends_the_allowed_one() -> Result<()> {
    let _home = crate::test_support::SealedHome::new();
    for (requirements, mode, approval) in [
        (
            ON_REQUEST,
            codewhale_config::AppMode::Agent,
            ApprovalMode::Suggest,
        ),
        (
            "allowed_approval_policies = 'ask'\n",
            codewhale_config::AppMode::Plan,
            ApprovalMode::Suggest,
        ),
    ] {
        let rig = Rig::new()?;
        let thread = rig.thread("full_access").await?;
        let mut harness = install_mock_engine(&rig.manager, &thread.id).await;
        rig.require(requirements)?;
        let updated = rig
            .manager
            .update_thread(
                &thread.id,
                UpdateThreadRequest {
                    trust_mode: Some(true),
                    ..Default::default()
                },
            )
            .await?;
        assert_eq!(updated.permission_posture, thread.permission_posture);
        let sent = loop {
            let op = tokio::time::timeout(Duration::from_secs(10), harness.rx_op.recv())
                .await?
                .context("engine mailbox closed")?;
            if let Op::ChangeMode {
                mode,
                approval_mode,
                auto_approve,
                ..
            } = op
            {
                break (mode, approval_mode, auto_approve);
            }
        };
        assert_eq!(sent, (mode, approval, false));
    }
    Ok(())
}

#[tokio::test]
async fn work_does_not_start_while_the_policy_is_unreadable() -> Result<()> {
    let _home = crate::test_support::SealedHome::new();
    let rig = Rig::new()?;
    let thread = rig.thread("ask").await?;
    rig.require("allowed_approval_policies = 'ask'\n")?;
    let _harness = install_mock_engine(&rig.manager, &thread.id).await;
    let error = rig
        .manager
        .start_turn(&thread.id, prompt("go"))
        .await
        .expect_err("unreadable policy");
    assert!(error.to_string().contains("requirements file"), "{error:#}");
    assert!(
        rig.manager
            .thread_job_sandbox_policy(&thread)
            .await
            .is_err()
    );
    assert!(
        rig.manager
            .store
            .list_turns_for_thread(&thread.id)?
            .is_empty()
    );
    let saved = rig.manager.get_thread(&thread.id).await?;
    assert_eq!(saved.permission_posture, thread.permission_posture);
    Ok(())
}

#[tokio::test]
async fn compaction_records_the_allowed_permission() -> Result<()> {
    let _home = crate::test_support::SealedHome::new();
    for (requirements, expected) in [(None, "full_access"), (Some(ON_REQUEST), "ask")] {
        let rig = Rig::new()?;
        let thread = rig.thread("full_access").await?;
        if let Some(requirements) = requirements {
            rig.require(requirements)?;
        }
        let _harness = install_mock_engine(&rig.manager, &thread.id).await;
        let turn = rig
            .manager
            .compact_thread(&thread.id, CompactThreadRequest::default())
            .await?;
        assert_eq!(turn.permission_posture.as_deref(), Some(expected));
        let saved = rig.manager.get_thread(&thread.id).await?;
        assert_eq!(saved.permission_posture, thread.permission_posture);
    }
    Ok(())
}

#[tokio::test]
async fn an_external_agent_asks_when_full_access_is_not_allowed() -> Result<()> {
    if !node_available().await {
        return Ok(());
    }
    let _env = crate::test_support::lock_test_env();
    let _fixture = crate::test_support::EnvVarGuard::set(
        crate::fleet::agents::FIXTURE_AGENT_ENV,
        fixture_script(),
    );
    let rig = Rig::new()?;
    let workspace = rig.dir.path().join("work");
    fs::create_dir_all(&workspace)?;
    fs::write(workspace.join("fixture-plan.json"), r#"{"offerAsk":true}"#)?;
    let thread = rig
        .manager
        .create_thread(fixture_thread_request(&workspace, "full_access"))
        .await?;
    rig.require(ON_REQUEST)?;
    let request = StartTurnRequest {
        operation_key: Some("external-policy".into()),
        ..prompt("go")
    };
    let turn = rig.manager.start_turn(&thread.id, request.clone()).await?;
    assert_eq!(turn.permission_posture.as_deref(), Some("ask"));
    wait_for_approval(&rig.manager, &thread.id).await?;
    assert_eq!(
        fs::read_to_string(workspace.join("selected-mode.jsonl"))?.trim(),
        r#""ask""#
    );
    assert!(!workspace.join("fixture.txt").exists());
    let replay = rig.manager.start_turn(&thread.id, request).await?;
    assert_eq!(replay.id, turn.id);
    let saved = rig.manager.get_thread(&thread.id).await?;
    assert_eq!(saved.permission_posture.as_deref(), Some("full_access"));
    rig.manager.interrupt_turn(&thread.id, &turn.id).await?;
    rig.manager.shutdown_and_wait().await?;
    Ok(())
}

#[tokio::test]
async fn a_managed_external_turn_requires_a_matching_mode_before_prompting() -> Result<()> {
    if !node_available().await {
        return Ok(());
    }
    let _env = crate::test_support::lock_test_env();
    let _fixture = crate::test_support::EnvVarGuard::set(
        crate::fleet::agents::FIXTURE_AGENT_ENV,
        fixture_script(),
    );
    let rig = Rig::new()?;
    let workspace = rig.dir.path().join("work");
    fs::create_dir_all(&workspace)?;
    fs::write(
        workspace.join("fixture-plan.json"),
        r#"{"ignoreCancel":true}"#,
    )?;
    let thread = rig
        .manager
        .create_thread(fixture_thread_request(&workspace, "ask"))
        .await?;
    rig.require(ON_REQUEST)?;
    let turn = rig.manager.start_turn(&thread.id, prompt("go")).await?;
    let settled = wait_for_terminal_turn(&rig.manager, &turn.id).await?;
    assert_eq!(settled.status, RuntimeTurnStatus::Failed);
    assert!(!workspace.join("held-prompts.jsonl").exists());
    rig.manage("allow_shell = false\n")?;
    let error = rig
        .manager
        .start_turn(&thread.id, prompt("again"))
        .await
        .expect_err("managed shell");
    assert!(error.to_string().contains("managed shell"));
    rig.manager.shutdown_and_wait().await?;
    Ok(())
}

#[test]
fn managed_cli_runs_require_explicit_modes() {
    use crate::fleet::agents::DirectCliKind::*;
    use crate::runtime_threads::manager::external_agent::cli_plan_for_policy;
    for kind in [Claude, Codex, Antigravity, Grok, Generic] {
        assert_eq!(
            cli_plan_for_policy(kind, ApprovalMode::Suggest, false, false),
            Some(false)
        );
        for permission in [
            ApprovalMode::Suggest,
            ApprovalMode::Never,
            ApprovalMode::Auto,
        ] {
            let plan = cli_plan_for_policy(kind, permission, false, true);
            assert_eq!(plan, (!matches!(kind, Grok | Generic)).then_some(true));
        }
    }
}

#[tokio::test]
async fn before_worker_dispatch_the_loaded_engine_receives_current_limits() -> Result<()> {
    let _home = crate::test_support::SealedHome::new();
    let rig = Rig::new()?;
    let thread = rig.thread("full_access").await?;
    let mut harness = install_mock_engine(&rig.manager, &thread.id).await;
    let engine = rig
        .manager
        .loaded_engine(&thread.id)
        .await
        .context("loaded engine")?;
    rig.require(ON_REQUEST)?;
    rig.manage("allow_shell = false\n")?;
    rig.manager
        .prepare_worker_policy(&thread.id, &engine)
        .await?;
    let op = tokio::time::timeout(Duration::from_secs(5), harness.rx_op.recv()).await?;
    assert!(matches!(
        op,
        Some(Op::ChangeMode {
            allow_shell: false,
            auto_approve: false,
            approval_mode: ApprovalMode::Suggest,
            ..
        })
    ));
    assert_eq!(
        rig.manager.get_thread(&thread.id).await?.permission_posture,
        thread.permission_posture
    );
    Ok(())
}

#[tokio::test]
async fn an_idle_follow_up_after_remote_work_does_not_raise_the_engine() -> Result<()> {
    let _home = crate::test_support::SealedHome::new();
    let rig = Rig::new()?;
    let thread = rig.thread("full_access").await?;
    let mut harness = install_mock_engine(&rig.manager, &thread.id).await;
    let engine = rig
        .manager
        .loaded_engine(&thread.id)
        .await
        .context("loaded engine")?;
    rig.manage("allow_shell = false\n")?;
    rig.manager
        .active
        .lock()
        .await
        .remote_holds
        .insert(thread.id.clone(), Default::default());
    rig.manager
        .prepare_worker_policy(&thread.id, &engine)
        .await?;
    let op = tokio::time::timeout(Duration::from_secs(5), harness.rx_op.recv()).await?;
    assert!(matches!(
        op,
        Some(Op::ChangeMode {
            auto_approve: false,
            approval_mode: ApprovalMode::Suggest,
            ..
        })
    ));
    Ok(())
}

#[tokio::test]
async fn a_pause_during_a_held_turn_keeps_the_saved_permission() -> Result<()> {
    let _home = crate::test_support::SealedHome::new();
    let rig = Rig::new()?;
    let thread = rig.thread("full_access").await?;
    rig.manage("approval_policy = 'auto-review'\n")?;
    let mut harness = install_mock_engine(&rig.manager, &thread.id).await;
    let turn = rig.manager.start_turn(&thread.id, prompt("go")).await?;
    assert_eq!(
        next_turn(&mut harness).await?.approval_mode,
        ApprovalMode::Auto
    );
    harness
        .tx_event
        .send(EngineEvent::AutoReviewPaused {
            reason: "paused".into(),
            approval_mode: ApprovalMode::Suggest,
        })
        .await?;
    finish_turn(&rig, &harness, &turn).await?;
    assert_eq!(
        rig.manager.get_thread(&thread.id).await?.permission_posture,
        thread.permission_posture
    );
    Ok(())
}

#[tokio::test]
async fn lowered_fleet_and_scheduled_tasks_require_an_interactive_session() -> Result<()> {
    let _home = crate::test_support::SealedHome::new();
    let rig = Rig::new()?;
    rig.require(ON_REQUEST)?;
    let requested = RuntimePolicyProjection {
        mode: codewhale_config::AppMode::Agent,
        permission: ApprovalMode::Bypass,
    };
    let held = rig.manager.hold_policy(requested, true, false).await?;
    for origin in [ThreadOrigin::Automation, ThreadOrigin::FleetWorker] {
        let error = held.check_unattended(Some(origin), requested).unwrap_err();
        assert!(error.to_string().contains("interactive session"));
    }
    held.check_unattended(Some(ThreadOrigin::Conversation), requested)?;
    let asked = RuntimePolicyProjection {
        mode: codewhale_config::AppMode::Agent,
        permission: ApprovalMode::Suggest,
    };
    let held = rig.manager.hold_policy(asked, true, false).await?;
    held.check_unattended(Some(ThreadOrigin::FleetWorker), asked)?;
    for (managed, refused) in [("accept-edits", true), ("auto-review", false)] {
        let rig = Rig::new()?;
        rig.manage(&format!("approval_policy = '{managed}'\n"))?;
        let held = rig.manager.hold_policy(requested, true, false).await?;
        for origin in [ThreadOrigin::Automation, ThreadOrigin::FleetWorker] {
            assert_eq!(
                held.check_unattended(Some(origin), requested).is_err(),
                refused,
                "{managed} {origin:?}"
            );
        }
    }
    Ok(())
}

#[tokio::test]
async fn trust_mode_is_stripped_only_when_the_policy_lowers_the_permission() -> Result<()> {
    let _home = crate::test_support::SealedHome::new();
    for (requirements, posture, trusted) in [
        (None, "ask", true),
        (None, "full_access", true),
        (Some(ON_REQUEST), "ask", true),
        (Some(ON_REQUEST), "full_access", false),
    ] {
        let rig = Rig::new()?;
        let workspace = rig.dir.path().join("project");
        fs::create_dir(&workspace)?;
        codewhale_runtime::config::set_workspace_trust(&workspace, true)?;
        let thread = rig
            .manager
            .create_thread(CreateThreadRequest {
                workspace: Some(workspace),
                permission_posture: Some(posture.into()),
                allow_shell: Some(true),
                ..Default::default()
            })
            .await?;
        if let Some(requirements) = requirements {
            rig.require(requirements)?;
        }
        rig.manager
            .update_thread(
                &thread.id,
                UpdateThreadRequest {
                    trust_mode: Some(true),
                    ..Default::default()
                },
            )
            .await?;
        let mut harness = install_mock_engine(&rig.manager, &thread.id).await;
        rig.manager.start_turn(&thread.id, prompt("go")).await?;
        let spec = next_turn(&mut harness).await?;
        assert_eq!(spec.trust_mode, trusted, "{posture} {requirements:?}");
    }
    Ok(())
}

#[tokio::test]
async fn a_worker_dispatch_cannot_raise_a_running_turn() -> Result<()> {
    let _home = crate::test_support::SealedHome::new();
    let rig = Rig::new()?;
    let thread = rig.thread("full_access").await?;
    rig.manage("allow_shell = false\n")?;
    let mut harness = install_mock_engine(&rig.manager, &thread.id).await;
    let request = StartTurnRequest {
        permission_posture: Some("ask".into()),
        ..prompt("go")
    };
    rig.manager.start_turn(&thread.id, request).await?;
    next_turn(&mut harness).await?;
    let engine = rig
        .manager
        .loaded_engine(&thread.id)
        .await
        .context("loaded engine")?;
    rig.manager
        .prepare_worker_policy(&thread.id, &engine)
        .await?;
    let sent = loop {
        let op = tokio::time::timeout(Duration::from_secs(10), harness.rx_op.recv())
            .await?
            .context("engine mailbox closed")?;
        if let Op::ChangeMode {
            approval_mode,
            auto_approve,
            ..
        } = op
        {
            break (approval_mode, auto_approve);
        }
    };
    assert_eq!(sent, (ApprovalMode::Suggest, false));
    assert_eq!(
        engine.runtime_permission_authority().approval_mode,
        ApprovalMode::Suggest
    );
    Ok(())
}
