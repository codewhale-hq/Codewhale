use super::*;

tokio::task_local! {
    static AFTER_PREFLIGHT: mpsc::UnboundedSender<oneshot::Sender<()>>;
}

pub(super) async fn pause_after_preflight() {
    let (resume, paused) = oneshot::channel();
    if AFTER_PREFLIGHT
        .try_with(|hook| hook.send(resume).is_ok())
        .unwrap_or(false)
    {
        paused.await.expect("resume turn admission");
    }
}

#[tokio::test]
async fn session_key_revisions_refuse_revocation_between_preflight_and_admission() -> Result<()> {
    let mut config = Config::default();
    config.provider = Some("deepseek".to_owned());
    config.session_provider_keys_only = true;
    let identity = config
        .active_provider_identity()
        .map_err(anyhow::Error::msg)?;
    let revision = "mrev_11111111111111111111111111111111";
    let keys = config.session_provider_keys.clone();
    assert!(keys.insert(
        identity.clone(),
        config.base_url_for_route(&identity),
        codewhale_runtime::credentials::Credential::ApiKey {
            key: "fixture-session-key".to_owned()
        },
        Some(revision.to_owned()),
    ));
    let data_dir = crate::test_support::test_scratch_dir("codewhale-turn-session-key-admission");
    let manager = RuntimeThreadManager::open(
        config,
        PathBuf::from("."),
        RuntimeThreadManagerConfig {
            mcp_auth_context: Default::default(),
            task_data_dir: data_dir.clone(),
            sessions_dir: None,
            data_dir,
            max_active_threads: 4,
        },
    )?;
    let thread = manager
        .create_thread(CreateThreadRequest::default())
        .await?;
    let mut engine = install_mock_engine(&manager, &thread.id).await;
    let (pause, mut preflight_done) = mpsc::unbounded_channel();
    let turn = AFTER_PREFLIGHT.scope(
        pause,
        manager.start_turn(
            &thread.id,
            StartTurnRequest {
                prompt: "start with explicit provider".to_owned(),
                model_provider: Some("deepseek".to_owned()),
                model: Some("deepseek-v4-pro".to_owned()),
                ..StartTurnRequest::default()
            },
        ),
    );
    let (result, race) = tokio::join!(turn, async {
        let resume =
            tokio::time::timeout(std::time::Duration::from_secs(10), preflight_done.recv())
                .await?
                .context("explicit-provider preflight completed")?;
        assert!(keys.revoke(&identity, revision.to_owned()));
        resume.send(()).expect("resume admission after revocation");
        Ok::<_, anyhow::Error>(())
    });
    race?;
    assert!(
        matches!(
            engine.rx_op.try_recv(),
            Err(mpsc::error::TryRecvError::Empty)
        ),
        "revoked key reached the Engine mailbox"
    );
    let error = result.expect_err("turn preflighted with a revoked revision must be refused");
    assert!(
        error.to_string().contains("session provider key changed"),
        "{error}"
    );
    assert!(manager.store.list_turns_for_thread(&thread.id)?.is_empty());
    Ok(())
}
