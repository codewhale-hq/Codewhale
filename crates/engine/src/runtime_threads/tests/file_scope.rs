use super::*;
use crate::file_scope::{FileScope, FileScopeLimit};
use crate::runtime_threads::manager::ask_ceiling::HeldTurn;
use crate::runtime_threads::manager::file_scope::{FileScopeRefusal, ThreadFileScope};

struct Rig {
    _home: crate::test_support::SealedHome,
    dir: tempfile::TempDir,
    manager: RuntimeThreadManager,
}

impl Rig {
    fn new() -> Result<Self> {
        let home = crate::test_support::SealedHome::new();
        let dir = tempfile::tempdir()?;
        let manager = test_manager(dir.path().join("runtime"))?;
        Ok(Self {
            _home: home,
            dir,
            manager,
        })
    }

    fn folder(&self, name: &str, trusted: bool) -> Result<PathBuf> {
        let folder = self.dir.path().join(name);
        fs::create_dir_all(&folder)?;
        codewhale_runtime::config::set_workspace_trust(&folder, trusted)?;
        Ok(folder)
    }

    async fn thread(&self, folder: PathBuf) -> Result<ThreadRecord> {
        self.manager
            .create_thread(CreateThreadRequest {
                workspace: Some(folder),
                permission_posture: Some("full_access".into()),
                ..Default::default()
            })
            .await
    }

    async fn select(&self, id: &str, scope: FileScope) -> Result<View> {
        let report = self
            .manager
            .select_file_scope(id, scope, None, None)
            .await?;
        Ok(view(&report))
    }

    async fn read(&self, id: &str) -> Result<View> {
        Ok(view(&self.manager.file_scope(id).await?))
    }
}

type View = (FileScope, FileScope, Option<FileScopeLimit>);

fn view(report: &ThreadFileScope) -> View {
    (
        report.state.selected(),
        report.state.effective(),
        report.state.limited_by(),
    )
}

fn refusal(error: &anyhow::Error) -> Option<FileScopeRefusal> {
    error.downcast_ref::<FileScopeRefusal>().copied()
}

const PROJECT: View = (FileScope::Project, FileScope::Project, None);
const MACHINE: View = (FileScope::Machine, FileScope::Machine, None);

fn held_by(limit: FileScopeLimit) -> View {
    (FileScope::Machine, FileScope::Project, Some(limit))
}

#[tokio::test]
async fn full_access_stays_in_the_project_until_the_scope_is_chosen() -> Result<()> {
    let rig = Rig::new()?;
    let thread = rig.thread(rig.folder("project", true)?).await?;
    assert_eq!(thread.permission_posture.as_deref(), Some("full_access"));
    assert_eq!(rig.read(&thread.id).await?, PROJECT);

    assert_eq!(rig.select(&thread.id, FileScope::Machine).await?, MACHINE);
    let saved = rig.manager.get_thread(&thread.id).await?;
    assert!(saved.trust_mode);
    assert_eq!(saved.permission_posture, thread.permission_posture);

    let mut harness = install_mock_engine(&rig.manager, &thread.id).await;
    rig.manager
        .start_turn(
            &thread.id,
            StartTurnRequest {
                prompt: "go".into(),
                ..Default::default()
            },
        )
        .await?;
    loop {
        let op = tokio::time::timeout(Duration::from_secs(10), harness.rx_op.recv())
            .await?
            .context("engine mailbox closed")?;
        if let Op::SendMessage(spec) = op {
            assert!(spec.trust_mode);
            break;
        }
    }
    assert!(
        rig.manager
            .file_scope(&thread.id)
            .await?
            .active_turn
            .is_some()
    );
    assert_eq!(rig.select(&thread.id, FileScope::Project).await?, PROJECT);
    Ok(())
}

#[tokio::test]
async fn an_untrusted_folder_cannot_choose_the_machine() -> Result<()> {
    let rig = Rig::new()?;
    let thread = rig.thread(rig.folder("project", false)?).await?;
    let error = rig
        .select(&thread.id, FileScope::Machine)
        .await
        .expect_err("untrusted folder");
    assert_eq!(refusal(&error), Some(FileScopeRefusal::WorkspaceUntrusted));
    assert_eq!(rig.read(&thread.id).await?, PROJECT);
    assert!(!rig.manager.get_thread(&thread.id).await?.trust_mode);
    Ok(())
}

#[tokio::test]
async fn plan_policy_and_remote_replies_limit_a_chosen_machine_scope() -> Result<()> {
    let rig = Rig::new()?;
    let thread = rig.thread(rig.folder("project", true)?).await?;
    rig.select(&thread.id, FileScope::Machine).await?;

    for (mode, expected) in [("plan", held_by(FileScopeLimit::Plan)), ("agent", MACHINE)] {
        rig.manager
            .update_thread(
                &thread.id,
                UpdateThreadRequest {
                    mode: Some(mode.into()),
                    ..Default::default()
                },
            )
            .await?;
        assert_eq!(rig.read(&thread.id).await?, expected, "{mode}");
    }

    rig.manager.active.lock().await.record_ask_ceiling(
        &thread.id,
        HeldTurn {
            ask: true,
            remote: true,
            automatic: false,
        },
    );
    assert_eq!(
        rig.read(&thread.id).await?,
        held_by(FileScopeLimit::RemoteSession)
    );
    rig.manager.active.lock().await.record_ask_ceiling(
        &thread.id,
        HeldTurn {
            ask: false,
            remote: false,
            automatic: false,
        },
    );
    assert_eq!(rig.read(&thread.id).await?, MACHINE);

    let requirements = rig.dir.path().join("requirements.toml");
    fs::write(
        &requirements,
        "allowed_approval_policies = ['on-request']\n",
    )?;
    rig.manager.config.write().requirements_path = Some(requirements.display().to_string());
    assert_eq!(
        rig.read(&thread.id).await?,
        held_by(FileScopeLimit::ManagedPolicy)
    );
    let error = rig
        .select(&thread.id, FileScope::Machine)
        .await
        .expect_err("managed policy");
    assert_eq!(refusal(&error), Some(FileScopeRefusal::ManagedPolicy));

    fs::write(&requirements, "not valid toml = [")?;
    assert_eq!(
        rig.read(&thread.id).await?,
        held_by(FileScopeLimit::ManagedPolicy),
        "an unreadable policy must not be reported as machine access"
    );
    assert_eq!(rig.select(&thread.id, FileScope::Project).await?, PROJECT);
    Ok(())
}

#[tokio::test]
async fn a_plan_turn_gets_project_files_even_when_the_machine_was_chosen() -> Result<()> {
    let rig = Rig::new()?;
    let thread = rig.thread(rig.folder("project", true)?).await?;
    rig.select(&thread.id, FileScope::Machine).await?;
    let mut harness = install_mock_engine(&rig.manager, &thread.id).await;
    rig.manager
        .start_turn(
            &thread.id,
            StartTurnRequest {
                prompt: "look".into(),
                mode: Some("plan".into()),
                ..Default::default()
            },
        )
        .await?;
    loop {
        let op = tokio::time::timeout(Duration::from_secs(10), harness.rx_op.recv())
            .await?
            .context("engine mailbox closed")?;
        if let Op::SendMessage(spec) = op {
            assert!(!spec.trust_mode);
            return Ok(());
        }
    }
}

#[tokio::test]
async fn a_worker_cannot_reach_past_the_session_that_started_it() -> Result<()> {
    let rig = Rig::new()?;
    let folder = rig.folder("project", true)?;
    let parent = rig.thread(folder.clone()).await?;
    let worker = rig
        .manager
        .create_thread(CreateThreadRequest {
            workspace: Some(folder),
            trust_mode: Some(true),
            parent_thread_id: Some(parent.id.clone()),
            parent_edge_kind: Some(crate::runtime_threads::ThreadEdgeKind::Spawned),
            origin: Some(ThreadOrigin::Subagent),
            ..Default::default()
        })
        .await?;
    assert_eq!(
        rig.read(&worker.id).await?,
        held_by(FileScopeLimit::DelegatedWorker)
    );
    let error = rig
        .select(&worker.id, FileScope::Machine)
        .await
        .expect_err("delegated worker");
    assert_eq!(refusal(&error), Some(FileScopeRefusal::DelegatedWorker));
    Ok(())
}

#[tokio::test]
async fn moving_to_another_folder_returns_to_the_project() -> Result<()> {
    let rig = Rig::new()?;
    let thread = rig.thread(rig.folder("project", true)?).await?;
    rig.select(&thread.id, FileScope::Machine).await?;
    let moved = rig
        .manager
        .update_thread(
            &thread.id,
            UpdateThreadRequest {
                workspace: Some(rig.folder("elsewhere", false)?),
                ..Default::default()
            },
        )
        .await?;
    assert!(!moved.trust_mode);
    assert_eq!(rig.read(&thread.id).await?, PROJECT);
    Ok(())
}

#[tokio::test]
async fn choosing_ask_clears_the_machine_grant_until_explicit_confirmation() -> Result<()> {
    let rig = Rig::new()?;
    let thread = rig.thread(rig.folder("project", true)?).await?;
    rig.select(&thread.id, FileScope::Machine).await?;
    for posture in ["ask", "full_access"] {
        let saved = rig
            .manager
            .update_thread(
                &thread.id,
                UpdateThreadRequest {
                    permission_posture: Some(posture.into()),
                    trust_mode: (posture == "ask").then_some(true),
                    ..Default::default()
                },
            )
            .await?;
        assert!(!saved.trust_mode);
        assert_eq!(rig.read(&thread.id).await?, PROJECT);
    }
    assert_eq!(rig.select(&thread.id, FileScope::Machine).await?, MACHINE);
    Ok(())
}

#[tokio::test]
async fn revoking_folder_trust_limits_the_next_turn_without_enabling_retry() -> Result<()> {
    let rig = Rig::new()?;
    let folder = rig.folder("revocable", true)?;
    let thread = rig.thread(folder.clone()).await?;
    assert_eq!(rig.select(&thread.id, FileScope::Machine).await?, MACHINE);
    assert!(!rig.manager.unsandboxed_retry_is_allowed().await);
    codewhale_runtime::config::set_workspace_trust(&folder, false)?;
    assert_eq!(
        rig.read(&thread.id).await?,
        held_by(FileScopeLimit::WorkspaceUntrusted)
    );
    let mut harness = install_mock_engine(&rig.manager, &thread.id).await;
    rig.manager
        .start_turn(
            &thread.id,
            StartTurnRequest {
                prompt: "go".into(),
                ..Default::default()
            },
        )
        .await?;
    loop {
        let op = tokio::time::timeout(Duration::from_secs(10), harness.rx_op.recv())
            .await?
            .context("engine mailbox closed")?;
        if let Op::SendMessage(spec) = op {
            assert!(!spec.trust_mode);
            break;
        }
    }
    Ok(())
}
