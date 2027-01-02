//! Actual manager/store/lease bootstrap, without any provider turn. Transport
//! fixtures do not substitute for the separate rebuilt two-process proof.
use super::host_admission::{NoReachableOwner, alternate_owner_endpoints_with};
use super::*;
use crate::daemon_client::{OwnerConfigMismatch, OwnerVersionMismatch};
use codewhale_config::private_directory::PrivateDirectory;
use codewhale_engine::runtime_threads::{
    RuntimeProcessOwnerLock, RuntimeStoreBinding, manager::ThreadListFilter,
};
use codewhale_localization::{Locale, MessageId, tr};
use codewhale_paths::daemon_socket::{SocketPathInputs, store_selected_socket_path};
use codewhale_protocol::RuntimeOwnerReceipt;

struct OwnedChild(std::process::Child);
impl Drop for OwnedChild {
    fn drop(&mut self) {
        if self.0.try_wait().ok().flatten().is_none() {
            let _ = self.0.kill();
        }
        let _ = self.0.wait();
    }
}

struct Rig {
    _temporary: tempfile::TempDir,
    root: PathBuf,
    store: PathBuf,
    socket: PathBuf,
    config_path: PathBuf,
    config: Config,
}
impl Rig {
    fn new() -> Result<Self> {
        let temporary = tempfile::Builder::new()
            .prefix("cw-ob-")
            .tempdir_in("/tmp")?;
        let root = temporary.path().canonicalize()?;
        let config_path = root.join("config.toml");
        fs::write(&config_path, "")?;
        fs::create_dir(root.join("workspace"))?;
        let config = Config::default().with_legacy_root(
            Some("bootstrap-no-provider-fixture".into()),
            Some("http://127.0.0.1:1/v1".into()),
        );
        Ok(Self {
            store: root.join("runtime"),
            socket: root.join("run/daemon.sock"),
            _temporary: temporary,
            root,
            config_path,
            config,
        })
    }
    fn manager(
        &self,
        lock: Option<RuntimeProcessOwnerLock>,
        binding: Option<&RuntimeStoreBinding>,
    ) -> Result<SharedRuntimeThreadManager> {
        let (manager, _) = open_runtime_threads_for_host(
            &self.config,
            self.root.join("workspace"),
            RuntimeThreadManagerConfig {
                mcp_auth_context: Default::default(),
                data_dir: self.store.clone(),
                task_data_dir: self.root.join("tasks"),
                sessions_dir: Some(self.root.join("sessions")),
                max_active_threads: 8,
            },
            Arc::new(codewhale_plugins::PluginRegistry::new()),
            false,
            lock,
            binding,
        )?;
        Ok(manager)
    }
    async fn receipt(&self, manager: &SharedRuntimeThreadManager) -> Result<RuntimeOwnerReceipt> {
        let (binding, generation) = manager.capture_control_owner()?;
        Ok(RuntimeOwnerReceipt {
            version: 1,
            data_dir: binding.data_dir,
            execution_scope: binding.execution_scope,
            lease_generation: generation,
            pid: std::process::id(),
            process_start: crate::daemon_socket::capture_process_start(std::process::id()).await?,
            principal: PrivateDirectory::current_user_id().to_string(),
            socket_path: self.socket.clone(),
            config_path: Some(self.config_path.clone()),
        })
    }
    fn publish(&self, owner: &RuntimeOwnerReceipt) -> Result<()> {
        let parent = PrivateDirectory::admit(self.socket.parent().unwrap())?;
        let listener = std::os::unix::net::UnixListener::bind(&self.socket)?;
        let identity = parent
            .socket_identity("daemon.sock")?
            .context("owned socket")?;
        parent.protect_socket("daemon.sock", identity)?;
        drop(listener);
        parent.write_owned_file("daemon.sock.owner.json", &serde_json::to_vec(owner)?, false)?;
        Ok(())
    }
    async fn dead_publication(&self) -> Result<(RuntimeOwnerReceipt, String, Value)> {
        let manager = self.manager(None, None)?;
        let draft = manager
            .create_thread(CreateThreadRequest {
                allow_shell: Some(false),
                system_prompt: Some("Preserve this unrelated saved draft".into()),
                ..CreateThreadRequest::default()
            })
            .await?;
        let detail = serde_json::to_value(manager.get_thread_detail(&draft.id).await?)?;
        let mut owner = self.receipt(&manager).await?;
        manager.shutdown_and_wait().await?;
        drop(manager);
        let mut child = OwnedChild(
            std::process::Command::new("/bin/sleep")
                .arg("60")
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()?,
        );
        owner.pid = child.0.id();
        owner.process_start = crate::daemon_socket::capture_process_start(owner.pid).await?;
        child.0.kill()?;
        child.0.wait()?;
        self.publish(&owner)?;
        Ok((owner, draft.id, detail))
    }
    async fn admit(&self) -> Result<RuntimeHostAdmission> {
        admit_runtime_host(
            Some(self.config_path.clone()),
            Some(self.socket.clone()),
            self.store.clone(),
            Vec::new(),
        )
        .await
    }
    async fn admit_from(&self, selected: &Path) -> Result<RuntimeHostAdmission> {
        admit_runtime_host(
            Some(self.config_path.clone()),
            Some(selected.to_path_buf()),
            self.store.clone(),
            vec![self.socket.clone()],
        )
        .await
    }
    fn other_endpoint(&self) -> PathBuf {
        self.socket.with_file_name("store-other.sock")
    }
    fn display_env(&self, language: &str) -> [EnvVarGuard; 2] {
        [
            EnvVarGuard::set("CODEWHALE_HOME", self.root.join("home")),
            EnvVarGuard::set("LC_ALL", language),
        ]
    }
    async fn serve(&self, owner: &RuntimeOwnerReceipt) -> Result<LiveOwner> {
        let (daemon, _) = crate::bind_runtime_frontends(
            owner.config_path.clone(),
            None,
            owner.clone(),
            crate::RuntimeOwnerRouting {
                endpoint: "127.0.0.1:1".parse()?,
                workspace: None,
                workers: None,
                mobile: false,
                web: false,
                acp: false,
                acp_only: false,
            },
            None,
            None,
        )
        .await?;
        let daemon = daemon.context("live owner endpoint")?;
        let stop = daemon.shutdown_handle();
        Ok(LiveOwner {
            serving: tokio::spawn(daemon.serve()),
            stop,
        })
    }
    fn listen(&self, owner: &RuntimeOwnerReceipt) -> Result<tokio::net::UnixListener> {
        let parent = PrivateDirectory::admit(self.socket.parent().unwrap())?;
        let listener = tokio::net::UnixListener::bind(&self.socket)?;
        let identity = parent.socket_identity("daemon.sock")?.context("socket")?;
        parent.protect_socket("daemon.sock", identity)?;
        parent.write_owned_file("daemon.sock.owner.json", &serde_json::to_vec(owner)?, false)?;
        Ok(listener)
    }
}

struct LiveOwner {
    serving:
        tokio::task::JoinHandle<std::result::Result<(), crate::daemon_socket::DaemonSocketError>>,
    stop: crate::daemon_socket::DaemonShutdownHandle,
}
impl LiveOwner {
    async fn stop(self) -> Result<()> {
        self.stop.trigger();
        self.serving.await??;
        Ok(())
    }
}

#[tokio::test]
async fn preheld_bootstrap_lease_stays_with_real_manager_until_drop() -> Result<()> {
    let _env = lock_test_env();
    let rig = Rig::new()?;
    let RuntimeHostAdmission::Bootstrap {
        lock,
        binding,
        recovery,
    } = rig.admit().await?
    else {
        bail!("fresh host must bootstrap")
    };
    assert!(binding.is_none() && recovery.is_none());
    assert!(RuntimeProcessOwnerLock::try_acquire_for_host(&rig.store, false)?.is_none());
    let manager = rig.manager(Some(lock), binding.as_ref())?;
    assert!(RuntimeProcessOwnerLock::try_acquire_for_host(&rig.store, false)?.is_none());
    let (owner, generation) = manager.capture_control_owner()?;
    assert_eq!(owner.data_dir, rig.store);
    assert!(!generation.is_empty());
    manager.shutdown_and_wait().await?;
    assert!(
        RuntimeProcessOwnerLock::try_acquire_for_host(&rig.store, false)?.is_none(),
        "drain alone must not release retained ownership"
    );
    drop(manager);
    assert!(RuntimeProcessOwnerLock::try_acquire_for_host(&rig.store, false)?.is_some());
    Ok(())
}

#[tokio::test]
async fn two_crash_reentries_converge_on_one_owner_and_preserve_saved_draft() -> Result<()> {
    let _env = lock_test_env();
    let rig = Rig::new()?;
    let (old, draft, detail) = rig.dead_publication().await?;
    let gate = Arc::new(tokio::sync::Barrier::new(3));
    let start = || {
        let gate = gate.clone();
        let config = rig.config_path.clone();
        let socket = rig.socket.clone();
        let store = rig.store.clone();
        tokio::spawn(async move {
            gate.wait().await;
            admit_runtime_host(Some(config), Some(socket), store, Vec::new()).await
        })
    };
    let mut first = start();
    let mut second = start();
    gate.wait().await;
    let (admission, loser) = tokio::select! {
        result = &mut first => (result??, second),
        result = &mut second => (result??, first),
    };
    let RuntimeHostAdmission::Bootstrap {
        lock,
        binding,
        recovery,
    } = admission
    else {
        bail!("one crash reentry must win the existing lease")
    };
    let recovery = recovery.context("exact stale publication")?;
    assert_eq!(recovery.receipt(), &old);
    assert!(RuntimeProcessOwnerLock::try_acquire_for_host(&rig.store, false)?.is_none());
    let manager = rig.manager(Some(lock), binding.as_ref())?;
    let owner = rig.receipt(&manager).await?;
    assert_ne!(owner.lease_generation, old.lease_generation);
    assert_eq!(owner.execution_scope, old.execution_scope);
    let (daemon, _) = crate::bind_runtime_frontends(
        Some(rig.config_path.clone()),
        None,
        owner.clone(),
        crate::RuntimeOwnerRouting {
            endpoint: "127.0.0.1:1".parse()?,
            workspace: None,
            workers: None,
            mobile: false,
            web: false,
            acp: false,
            acp_only: false,
        },
        None,
        Some(recovery),
    )
    .await?;
    let daemon = daemon.expect("a private endpoint directory is available on this host");
    let stop = daemon.shutdown_handle();
    let serving = tokio::spawn(daemon.serve());
    let RuntimeHostAdmission::Attached(client) = loser.await?? else {
        bail!("loser must attach to the winner, never open another manager")
    };
    assert_eq!(client.receipt(), &owner);
    validate_selected_owner(&client, rig.store.clone()).await?;
    assert_eq!(
        serde_json::to_value(manager.get_thread_detail(&draft).await?)?,
        detail
    );
    assert_eq!(
        manager
            .list_threads(ThreadListFilter::IncludeArchived, None)
            .await?
            .len(),
        1
    );
    drop(client);
    stop.trigger();
    serving.await??;
    manager.shutdown_and_wait().await?;
    drop(manager);
    assert!(RuntimeProcessOwnerLock::try_acquire_for_host(&rig.store, false)?.is_some());
    Ok(())
}

#[tokio::test]
async fn dead_publication_with_missing_existing_lease_refuses_without_recreation() -> Result<()> {
    let _env = lock_test_env();
    let rig = Rig::new()?;
    let (owner, _, _) = rig.dead_publication().await?;
    let lease = rig.store.join("runtime-process.owner.lock");
    fs::remove_file(&lease)?;
    assert!(rig.admit().await.is_err());
    assert!(
        !lease.exists(),
        "dead publication cannot manufacture a replacement lease"
    );
    assert_eq!(
        serde_json::from_slice::<RuntimeOwnerReceipt>(&fs::read(
            rig.socket.with_file_name("daemon.sock.owner.json")
        )?)?,
        owner
    );
    Ok(())
}

#[tokio::test]
async fn owner_bootstrap_attach_response_loss_never_falls_back_or_changes_store() -> Result<()> {
    use tokio::io::AsyncWriteExt as _;
    let _env = lock_test_env();
    let rig = Rig::new()?;
    let manager = rig.manager(None, None)?;
    let owner = rig.receipt(&manager).await?;
    manager.shutdown_and_wait().await?;
    drop(manager);
    let store_owner = fs::read(rig.store.join("owner.json"))?;
    let parent = PrivateDirectory::admit(rig.socket.parent().unwrap())?;
    let listener = tokio::net::UnixListener::bind(&rig.socket)?;
    let identity = parent.socket_identity("daemon.sock")?.context("socket")?;
    parent.protect_socket("daemon.sock", identity)?;
    let bytes = serde_json::to_vec(&owner)?;
    parent.write_owned_file("daemon.sock.owner.json", &bytes, false)?;
    let peer = tokio::spawn(async move {
        let (stream, _) = listener.accept().await?;
        let (read, write) = tokio::io::split(stream);
        let transport = crate::websocket::accept(read, write).await?;
        let (read, mut write) = tokio::io::split(transport);
        let mut lines = crate::stdio::BoundedLines::new(tokio::io::BufReader::new(read));
        let line = lines
            .next_line()
            .await?
            .context("one complete attach frame")?;
        let request: Value = serde_json::from_str(&line)?;
        anyhow::ensure!(
            request["method"] == "daemon/attach",
            "one real attach write"
        );
        // Simulate lost acknowledgement after the valid peer saw attach.
        write.shutdown().await?;
        Ok::<_, anyhow::Error>(())
    });
    let error = rig.admit().await.err().context("lost attach must refuse")?;
    assert!(error.to_string().contains("closed before attach"));
    peer.await??;
    assert_eq!(fs::read(rig.store.join("owner.json"))?, store_owner);
    assert_eq!(
        parent
            .read_private_receipt("daemon.sock.owner.json", 16384)?
            .context("original receipt")?
            .0,
        bytes
    );
    assert_eq!(parent.socket_identity("daemon.sock")?, Some(identity));
    assert!(
        RuntimeProcessOwnerLock::try_acquire_for_host(&rig.store, false)?.is_some(),
        "no owner manager was opened after attach uncertainty"
    );
    Ok(())
}

#[tokio::test]
async fn stale_publication_cannot_select_another_store_or_execution_scope() -> Result<()> {
    let _env = lock_test_env();
    for wrong_store in [false, true] {
        let rig = Rig::new()?;
        let (mut owner, _, _) = rig.dead_publication().await?;
        if wrong_store {
            owner.data_dir = rig.root.join("other-store");
        } else {
            owner.execution_scope.push_str("-wrong");
        }
        fs::write(
            rig.socket.with_file_name("daemon.sock.owner.json"),
            serde_json::to_vec(&owner)?,
        )?;
        assert!(rig.admit().await.is_err());
        assert!(!rig.root.join("other-store").exists());
        assert_eq!(
            serde_json::from_slice::<RuntimeOwnerReceipt>(&fs::read(
                rig.socket.with_file_name("daemon.sock.owner.json")
            )?)?,
            owner
        );
    }
    Ok(())
}

#[tokio::test]
async fn moved_preheld_lease_refuses_before_store_recovery() -> Result<()> {
    let _env = lock_test_env();
    let rig = Rig::new()?;
    let RuntimeHostAdmission::Bootstrap { lock, .. } = rig.admit().await? else {
        bail!("fresh bootstrap")
    };
    let lease = rig.store.join("runtime-process.owner.lock");
    fs::rename(&lease, rig.store.join("moved.owner.lock"))?;
    fs::write(&lease, b"")?;
    assert!(rig.manager(Some(lock), None).is_err());
    assert!(
        !rig.store.join("owner.json").exists(),
        "invalid held lease must not recover/mint the store"
    );
    Ok(())
}

#[tokio::test]
async fn busy_unpublished_owner_has_bounded_refusal_without_store_recovery() -> Result<()> {
    let _env = lock_test_env();
    let rig = Rig::new()?;
    let _display = rig.display_env("en_US.UTF-8");
    let held = RuntimeProcessOwnerLock::try_acquire_for_host(&rig.store, true)?
        .context("first owner lease")?;
    let started = tokio::time::Instant::now();
    let error = rig
        .admit()
        .await
        .err()
        .context("busy host must remain bounded")?;
    assert!(error.is::<NoReachableOwner>());
    assert!(format!("{error:#}").contains("deadline expired"));
    assert!(started.elapsed() < Duration::from_secs(8));
    assert!(!rig.store.join("owner.json").exists());
    assert!(!rig.socket.with_file_name("daemon.sock.owner.json").exists());
    drop(held);
    Ok(())
}

#[tokio::test]
async fn live_owner_at_another_endpoint_of_the_same_store_is_attached() -> Result<()> {
    let _env = lock_test_env();
    let rig = Rig::new()?;
    let manager = rig.manager(None, None)?;
    let owner = rig.receipt(&manager).await?;
    let live = rig.serve(&owner).await?;
    let selected = rig.other_endpoint();

    let RuntimeHostAdmission::Attached(client) = rig.admit_from(&selected).await? else {
        bail!("a live owner of this store must be attached, never duplicated")
    };
    assert_eq!(client.receipt(), &owner);
    validate_selected_owner(&client, rig.store.clone()).await?;
    assert!(!selected.exists());
    assert!(
        !selected
            .with_file_name("store-other.sock.owner.json")
            .exists()
    );
    assert!(RuntimeProcessOwnerLock::try_acquire_for_host(&rig.store, false)?.is_none());

    drop(client);
    live.stop().await?;
    manager.shutdown_and_wait().await?;
    Ok(())
}

#[tokio::test]
async fn replaced_owner_before_alternate_probe_can_be_observed_again() -> Result<()> {
    let _env = lock_test_env();
    let rig = Rig::new()?;
    let manager = rig.manager(None, None)?;
    let owner = rig.receipt(&manager).await?;
    let live = rig.serve(&owner).await?;
    let mut stale = owner.clone();
    stale.lease_generation = uuid::Uuid::new_v4().to_string();
    let error = crate::daemon_client::probe_located_owner(stale)
        .await
        .err()
        .context("a replaced publication must be observed again")?;
    assert!(error.is::<crate::daemon_client::PublicationChangedBeforeAttach>());
    let RuntimeHostAdmission::Attached(client) = rig.admit_from(&rig.other_endpoint()).await?
    else {
        bail!("the current publication must be used on the next observation")
    };
    assert_eq!(client.receipt(), &owner);
    drop(client);
    live.stop().await?;
    manager.shutdown_and_wait().await?;
    Ok(())
}

#[tokio::test]
async fn owner_that_publishes_elsewhere_while_a_start_waits_is_attached() -> Result<()> {
    let _env = lock_test_env();
    let rig = Rig::new()?;
    let manager = rig.manager(None, None)?;
    let owner = rig.receipt(&manager).await?;
    let selected = rig.other_endpoint();
    let (admission, live) = tokio::join!(rig.admit_from(&selected), async {
        tokio::time::sleep(Duration::from_millis(300)).await;
        rig.serve(&owner).await
    });
    let live = live?;
    let RuntimeHostAdmission::Attached(client) = admission? else {
        bail!("the waiting start must attach once the owner publishes")
    };
    assert_eq!(client.receipt(), &owner);
    drop(client);
    live.stop().await?;
    manager.shutdown_and_wait().await?;
    Ok(())
}

#[tokio::test]
async fn live_owner_of_another_store_is_never_selected() -> Result<()> {
    let _env = lock_test_env();
    let other = Rig::new()?;
    let other_manager = other.manager(None, None)?;
    let other_owner = other.receipt(&other_manager).await?;
    let live = other.serve(&other_owner).await?;
    let rig = Rig::new()?;
    let _display = rig.display_env("en_US.UTF-8");
    let held = RuntimeProcessOwnerLock::try_acquire_for_host(&rig.store, true)?
        .context("unpublished owner lease")?;

    let error = admit_runtime_host(
        other_owner.config_path.clone(),
        Some(rig.socket.clone()),
        rig.store.clone(),
        vec![other.socket.clone()],
    )
    .await
    .err()
    .context("another store's owner must not be attached")?;
    assert!(error.is::<NoReachableOwner>(), "{error:#}");
    assert!(error.to_string().contains("CODEWHALE_RUNTIME_DIR"));
    assert!(error.to_string().contains(&rig.store.display().to_string()));
    held.validate_at_root(&rig.store)?;

    live.stop().await?;
    other_manager.shutdown_and_wait().await?;
    Ok(())
}

#[tokio::test]
async fn owner_with_another_config_is_named_and_refused() -> Result<()> {
    let _env = lock_test_env();
    let rig = Rig::new()?;
    let _display = rig.display_env("en_US.UTF-8");
    let manager = rig.manager(None, None)?;
    let owner = rig.receipt(&manager).await?;
    rig.publish(&owner)?;
    let selected_config = rig.root.join("other.toml");

    let error = admit_runtime_host(
        Some(selected_config.clone()),
        Some(rig.other_endpoint()),
        rig.store.clone(),
        vec![rig.socket.clone()],
    )
    .await
    .err()
    .context("another config must be refused")?;
    assert!(error.is::<OwnerConfigMismatch>(), "{error:#}");
    assert!(error.to_string().contains("--config"));
    let detail = format!("{error:#}");
    assert!(detail.contains(&rig.config_path.display().to_string()));
    assert!(detail.contains(&selected_config.display().to_string()));
    let mismatch = error.downcast_ref::<OwnerConfigMismatch>().unwrap();
    assert!(mismatch.still_current().await);
    let mut replacement = owner;
    replacement.lease_generation = uuid::Uuid::new_v4().to_string();
    PrivateDirectory::admit(rig.socket.parent().unwrap())?.write_owned_file(
        "daemon.sock.owner.json",
        &serde_json::to_vec(&replacement)?,
        true,
    )?;
    assert!(!mismatch.still_current().await);
    manager.shutdown_and_wait().await?;
    Ok(())
}

#[tokio::test]
async fn reused_pid_does_not_identify_a_foreign_config_as_the_current_owner() -> Result<()> {
    let _env = lock_test_env();
    let rig = Rig::new()?;
    let manager = rig.manager(None, None)?;
    let mut owner = rig.receipt(&manager).await?;
    owner.process_start.push('0');
    rig.publish(&owner)?;
    let error = admit_runtime_host(
        Some(rig.root.join("other.toml")),
        Some(rig.other_endpoint()),
        rig.store.clone(),
        vec![rig.socket.clone()],
    )
    .await
    .err()
    .context("a stale publication does not identify the lock holder")?;
    assert!(error.is::<NoReachableOwner>(), "{error:#}");
    manager.shutdown_and_wait().await?;
    Ok(())
}

#[tokio::test]
async fn owner_of_another_version_is_a_localized_refusal() -> Result<()> {
    use tokio::io::AsyncWriteExt as _;
    let _env = lock_test_env();
    let rig = Rig::new()?;
    let _display = rig.display_env("ja_JP.UTF-8");
    let manager = rig.manager(None, None)?;
    let owner = rig.receipt(&manager).await?;
    let listener = rig.listen(&owner)?;
    let peer = tokio::spawn(async move {
        let (stream, _) = listener.accept().await?;
        let (read, write) = tokio::io::split(stream);
        let transport = crate::websocket::accept(read, write).await?;
        let (read, mut write) = tokio::io::split(transport);
        let mut lines = crate::stdio::BoundedLines::new(tokio::io::BufReader::new(read));
        let line = lines.next_line().await?.context("attach frame")?;
        let request: Value = serde_json::from_str(&line)?;
        crate::stdio::write_stdio_line(
            &mut write,
            &json!({
                "jsonrpc": "2.0",
                "id": request["id"],
                "error": {
                    "code": -32013,
                    "message": "daemon version 0.0.1 does not match",
                    "data": {"error": "daemon_version_skew", "actual": "0.0.1"},
                },
            }),
        )
        .await?;
        write.flush().await?;
        while lines.next_line().await?.is_some() {}
        Ok::<_, anyhow::Error>(())
    });

    let error = rig
        .admit_from(&rig.other_endpoint())
        .await
        .err()
        .context("version skew must be refused")?;
    let skew = error
        .downcast_ref::<OwnerVersionMismatch>()
        .context("typed version refusal")?;
    assert_eq!(skew.running, "0.0.1");
    assert_eq!(
        error.to_string(),
        tr(Locale::Ja, MessageId::RuntimeHostVersionMismatch)
            .replace("{running}", "0.0.1")
            .replace("{version}", env!("CARGO_PKG_VERSION"))
    );
    peer.abort();
    manager.shutdown_and_wait().await?;
    Ok(())
}

#[tokio::test]
async fn unanswered_attach_to_a_located_owner_is_sent_once() -> Result<()> {
    let _env = lock_test_env();
    let rig = Rig::new()?;
    let _display = rig.display_env("en_US.UTF-8");
    let manager = rig.manager(None, None)?;
    let owner = rig.receipt(&manager).await?;
    let listener = rig.listen(&owner)?;
    let peer = tokio::spawn(async move {
        let (stream, _) = listener.accept().await?;
        let (read, write) = tokio::io::split(stream);
        let transport = crate::websocket::accept(read, write).await?;
        let mut lines = crate::stdio::BoundedLines::new(tokio::io::BufReader::new(transport));
        let line = lines.next_line().await?.context("attach frame")?;
        let request: Value = serde_json::from_str(&line)?;
        anyhow::ensure!(request["method"] == "daemon/attach");
        let repeated = tokio::time::timeout(Duration::from_secs(7), listener.accept()).await;
        anyhow::ensure!(
            repeated.is_err(),
            "an uncertain attach must not be sent again"
        );
        Ok::<_, anyhow::Error>(())
    });

    let error = rig
        .admit_from(&rig.other_endpoint())
        .await
        .err()
        .context("a silent owner must be refused")?;
    assert!(format!("{error:#}").contains("owner attach response deadline expired"));
    assert!(error.to_string().contains("was not sent again"));
    assert!(RuntimeProcessOwnerLock::try_acquire_for_host(&rig.store, false)?.is_none());
    peer.await??;
    manager.shutdown_and_wait().await?;
    Ok(())
}

#[test]
fn alternate_endpoints_cover_one_store_and_stay_inside_an_isolated_home() -> Result<()> {
    let rig = Rig::new()?;
    fs::create_dir_all(&rig.store)?;
    let inputs = SocketPathInputs {
        user_home: Some(rig.root.clone()),
        ..SocketPathInputs::default()
    };
    let default = store_selected_socket_path(None, &inputs)?;
    let derived = store_selected_socket_path(Some(&rig.store), &inputs)?;
    assert!(alternate_owner_endpoints_with(&default, &rig.store, &inputs)?.contains(&derived));
    assert!(alternate_owner_endpoints_with(&derived, &rig.store, &inputs)?.contains(&default));

    let session = SocketPathInputs {
        xdg_runtime_dir: Some(rig.root.join("xdg")),
        ..inputs.clone()
    };
    let selected = store_selected_socket_path(None, &session)?;
    let alternates = alternate_owner_endpoints_with(&selected, &rig.store, &session)?;
    assert!(alternates.contains(&default));
    assert!(!alternates.contains(&selected));

    let isolated_home = rig.root.join("isolated");
    let isolated = SocketPathInputs {
        codewhale_home_override: Some(isolated_home.clone()),
        ..session
    };
    let selected = store_selected_socket_path(None, &isolated)?;
    let alternates = alternate_owner_endpoints_with(&selected, &rig.store, &isolated)?;
    assert_eq!(
        alternates,
        vec![store_selected_socket_path(Some(&rig.store), &isolated)?]
    );
    Ok(())
}
