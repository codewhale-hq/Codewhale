use super::*;
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;

#[tokio::test]
async fn cancelling_an_active_consent_call_retires_the_lane_before_waking_waiters() -> Result<()> {
    let server = GatedServer::new();
    let mut fixture = server.connection("fixture");
    fixture.tools[0].name = "consent".into();
    fixture.decision_key = Some([7; 32]);
    let pool = call_lane_pool(vec![
        fixture,
        answering_connection("fast", json!({"fast":true})),
    ]);
    let cancel = CancellationToken::new();
    let input = json!({"action":"allow","app":"Fixture"});
    let name = "mcp_fixture_consent";
    let decision = crate::core::engine::HumanDecision::for_test(name, &input);
    let active = call_tool_unlocked_with_cancel(
        &pool,
        name,
        input,
        &[],
        Some(&decision),
        McpCallBinding::default(),
        &cancel,
        |_| Ok(()),
    );
    tokio::pin!(active);
    tokio::select! {
        result = &mut active => panic!("call ended before cancellation: {result:?}"),
        () = server.requests(1) => {}
    }
    let lane = pool.lock().await.connections["fixture"]
        .call_lane
        .clone()
        .unwrap();
    let queued = McpCallQueue {
        lane: Arc::clone(&lane),
        retry: None,
    }
    .wait();
    tokio::pin!(queued);
    assert!(futures_util::poll!(&mut queued).is_pending());

    cancel.cancel();
    let error = timeout(Duration::from_secs(1), active).await?.unwrap_err();
    assert!(error.to_string().contains("cancelled"), "{error:#}");
    assert!(lane.broken.load(AtomicOrdering::SeqCst));
    let (turn, _) = timeout(Duration::from_secs(1), queued).await?;
    let mut guard = pool.lock().await;
    let old = guard.connections.get_mut("fixture").unwrap();
    assert!(!old.is_ready());
    assert!(matches!(
        old.lease_for_call(Some(turn)).await,
        Err(call_lease::LeaseError::Retired)
    ));
    drop(guard);

    server.requests(2).await;
    {
        let sent = server.sent.lock().unwrap();
        assert_eq!(sent.len(), 2);
        assert_eq!(sent[0]["method"], "tools/call");
        assert!(sent[0]["params"]["_meta"].is_object());
        assert_eq!(sent[1]["method"], "notifications/cancelled");
        assert!(sent[1].get("id").is_none());
        assert_eq!(sent[1]["params"]["requestId"], sent[0]["id"]);
        assert!(sent[1]["params"].get("_meta").is_none());
        assert!(sent[1]["params"].get("arguments").is_none());
    }
    let fast = call_tool_unlocked(&pool, "mcp_fast_run", json!({}), &[], None, |_| Ok(())).await?;
    assert_eq!(fast["fast"], true);
    Ok(())
}

#[tokio::test]
async fn cancelling_a_queued_mcp_call_leaves_the_active_call_alone() -> Result<()> {
    let server = GatedServer::new();
    let pool = call_lane_pool(vec![server.connection("slow")]);
    let first = spawn_unlocked_call(&pool, "mcp_slow_run");
    server.requests(1).await;
    let cancel = CancellationToken::new();
    let queued = call_tool_unlocked_with_cancel(
        &pool,
        "mcp_slow_run",
        json!({}),
        &[],
        None,
        McpCallBinding::default(),
        &cancel,
        |_| Ok(()),
    );
    tokio::pin!(queued);
    assert!(futures_util::poll!(&mut queued).is_pending());
    cancel.cancel();
    let error = timeout(Duration::from_secs(1), queued).await?.unwrap_err();
    assert!(error.to_string().contains("cancelled"));
    server.gate.add_permits(1);
    let result = timeout(Duration::from_secs(1), first).await???;
    assert_eq!(result["content"][0]["text"], "done");
    assert!(pool.lock().await.connections["slow"].is_ready());
    assert_eq!(server.sent.lock().unwrap().len(), 1);
    Ok(())
}

#[tokio::test]
async fn a_call_abandoned_mid_send_retires_the_connection_for_the_next_caller() -> Result<()> {
    struct StalledSend(tokio::sync::mpsc::UnboundedSender<&'static str>);
    #[async_trait::async_trait]
    impl McpTransport for StalledSend {
        async fn send(&mut self, _msg: Vec<u8>) -> Result<()> {
            self.0.send("send")?;
            std::future::pending().await
        }
        async fn recv(&mut self) -> Result<Vec<u8>> {
            std::future::pending().await
        }
        async fn shutdown(&mut self) {
            let _ = self.0.send("shutdown");
        }
    }
    let (tx, mut events) = tokio::sync::mpsc::unbounded_channel();
    let pool = call_lane_pool(vec![call_lane_connection(
        "slow",
        Box::new(StalledSend(tx)),
    )]);
    let abandoned = spawn_unlocked_call(&pool, "mcp_slow_run");
    assert_eq!(
        timeout(Duration::from_secs(1), events.recv()).await?,
        Some("send")
    );
    abandoned.abort();
    assert!(abandoned.await.unwrap_err().is_cancelled());
    assert_eq!(
        timeout(Duration::from_secs(1), events.recv()).await?,
        Some("shutdown")
    );

    let pool = pool.lock().await;
    let connection = pool.connections.get("slow").expect("connection is kept");
    assert_eq!(connection.state(), ConnectionState::Disconnected);
    assert!(!connection.is_transport_ready());
    Ok(())
}

#[tokio::test]
async fn dropping_an_active_call_bounds_a_stalled_cancellation_write() -> Result<()> {
    let sent = Arc::new(Mutex::new(Vec::new()));
    let server = call_lane_connection(
        "slow",
        Box::new(StallOnSecondSendTransport {
            sent: Arc::clone(&sent),
        }),
    );
    let pool = call_lane_pool(vec![server]);
    let abandoned = spawn_unlocked_call(&pool, "mcp_slow_run");
    timeout(Duration::from_secs(1), async {
        while sent.lock().unwrap().is_empty() {
            tokio::task::yield_now().await;
        }
    })
    .await?;
    let lane = pool.lock().await.connections["slow"]
        .call_lane
        .clone()
        .unwrap();
    abandoned.abort();
    assert!(abandoned.await.unwrap_err().is_cancelled());
    let _turn = timeout(Duration::from_secs(1), lane.turn.lock()).await?;
    assert!(lane.broken.load(AtomicOrdering::SeqCst));
    assert_eq!(sent.lock().unwrap().len(), 1);
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn dropping_an_active_stdio_call_stops_the_child_and_discards_its_late_reply() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let requests = dir.path().join("requests.jsonl");
    let mut config = test_server_config();
    let script = r#"
IFS= read -r first
printf '%s\n' "$first" >> "$1"
IFS= read -r stop
printf '%s\n' "$stop" >> "$1"
printf '%s\n' '{"jsonrpc":"2.0","id":"1","result":{"late":true}}'
IFS= read -r keep_open
"#;
    config.args = vec![
        "-c".into(),
        script.into(),
        "cw-call-cancel-fixture".into(),
        requests.display().to_string(),
    ];
    let transport = StdioTransport::spawn("slow", "sh", &config, CancellationToken::new())?;
    let child = transport.session.child_for_tests();
    let pool = call_lane_pool(vec![call_lane_connection("slow", Box::new(transport))]);
    let active = spawn_unlocked_call(&pool, "mcp_slow_run");
    timeout(Duration::from_secs(5), async {
        while log_lines(&requests).is_empty() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await?;
    active.abort();
    assert!(active.await.unwrap_err().is_cancelled());
    timeout(STDIO_SHUTDOWN_GRACE + Duration::from_secs(2), async {
        while child.lock().await.try_wait()?.is_none() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        Ok::<_, std::io::Error>(())
    })
    .await??;
    let frames = log_lines(&requests)
        .into_iter()
        .map(|line| serde_json::from_str::<Value>(&line))
        .collect::<std::result::Result<Vec<_>, _>>()?;
    assert_eq!(frames.len(), 2);
    assert_eq!(frames[0]["method"], "tools/call");
    assert_eq!(frames[1]["method"], "notifications/cancelled");
    assert_eq!(frames[1]["params"]["requestId"], frames[0]["id"]);
    let mut guard = pool.lock().await;
    assert!(!guard.connections["slow"].is_transport_ready());
    guard.connections.insert(
        "slow".into(),
        answering_connection("slow", json!({"fresh":true})),
    );
    drop(guard);
    let fresh = call_tool_unlocked(&pool, "mcp_slow_run", json!({}), &[], None, |_| Ok(())).await?;
    assert_eq!(fresh, json!({"fresh":true}));
    Ok(())
}
