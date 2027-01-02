use super::*;
use serde_json::json;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering as AtomicOrdering};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::{Notify, Semaphore};
use tokio_util::sync::CancellationToken;

struct EchoReplyTransport {
    reply: serde_json::Value,
    pending_ids: Mutex<VecDeque<serde_json::Value>>,
}

impl EchoReplyTransport {
    fn new(reply: serde_json::Value) -> Self {
        Self {
            reply,
            pending_ids: Mutex::new(VecDeque::new()),
        }
    }
}

#[async_trait::async_trait]
impl McpTransport for EchoReplyTransport {
    async fn send(&mut self, msg: Vec<u8>) -> Result<()> {
        let value: serde_json::Value = serde_json::from_slice(&msg)?;
        if let Some(id) = value.get("id").cloned() {
            self.pending_ids.lock().unwrap().push_back(id);
        }
        Ok(())
    }

    async fn recv(&mut self) -> Result<Vec<u8>> {
        let id = self
            .pending_ids
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_else(|| json!(1));
        let frame = json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": self.reply,
        });
        Ok(serde_json::to_vec(&frame)?)
    }
}

fn http_server_config(addr: std::net::SocketAddr) -> McpServerConfig {
    serde_json::from_value(json!({
        "url": format!("http://{addr}/mcp"),
        "connect_timeout": 10,
        "execute_timeout": 10,
    }))
    .unwrap()
}

fn mock_tool(name: &str) -> McpTool {
    McpTool {
        name: name.to_string(),
        description: None,
        input_schema: json!({"type": "object"}),
        annotations: None,
        meta: None,
    }
}

fn ready_fast_connection(pool: &McpPool, name: &str, reply: serde_json::Value) -> McpConnection {
    let config: McpServerConfig = serde_json::from_value(json!({
        "command": "mock",
        "args": [],
    }))
    .unwrap();
    let mut conn = McpConnection::ready_for_tests(name, config);
    conn.transport = Box::new(EchoReplyTransport::new(reply));
    conn.tools = vec![mock_tool("run")];
    conn.catalog_generation = pool.current_catalog_generation();
    conn.auth_context = pool.auth_context();
    conn
}

async fn write_http_response(socket: &mut tokio::net::TcpStream, response: &[u8]) {
    let _ = socket.write_all(response).await;
    let _ = socket.flush().await;
    let _ = socket.shutdown().await;
}

async fn read_http_request(socket: &mut tokio::net::TcpStream) -> Option<(String, Vec<u8>)> {
    let mut request = Vec::new();
    let mut buf = [0u8; 4096];
    let header_end = loop {
        let n = socket.read(&mut buf).await.ok()?;
        if n == 0 {
            return None;
        }
        request.extend_from_slice(&buf[..n]);
        if let Some(pos) = request.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
    };
    let headers = String::from_utf8_lossy(&request[..header_end]).to_string();
    let content_length = headers
        .lines()
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case("content-length")
                .then(|| value.trim().parse::<usize>().ok())
                .flatten()
        })
        .unwrap_or(0);
    while request.len() < header_end + content_length {
        let n = socket.read(&mut buf).await.ok()?;
        if n == 0 {
            return None;
        }
        request.extend_from_slice(&buf[..n]);
    }
    Some((
        headers,
        request[header_end..header_end + content_length].to_vec(),
    ))
}

fn json_rpc_http_response(id: serde_json::Value, result: serde_json::Value) -> Vec<u8> {
    let body = json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result,
    })
    .to_string();
    format!(
        "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
        body.len(),
        body
    )
    .into_bytes()
}

#[tokio::test]
async fn hanging_connect_does_not_hold_pool_lock_or_block_healthy_server() -> Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let accepted = Arc::new(Notify::new());
    let server_accepted = Arc::clone(&accepted);
    let _hold_sockets = Arc::new(tokio::sync::Mutex::new(Vec::new()));
    let sockets_clone = Arc::clone(&_hold_sockets);
    let server = tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            sockets_clone.lock().await.push(socket);
            server_accepted.notify_waiters();
        }
    });

    let slow_cfg = http_server_config(addr);
    let fast_cfg: McpServerConfig = serde_json::from_value(json!({
        "command": "mock",
        "args": [],
    }))?;
    let mut pool = McpPool::new(McpConfig {
        delegated_operations: Default::default(),
        servers: HashMap::from([
            ("slow".to_string(), slow_cfg.clone()),
            ("fast".to_string(), fast_cfg),
        ]),
        timeouts: McpTimeouts::default(),
    })
    .with_backend(McpBackend::Rust);

    let mut old_slow = McpConnection::ready_for_tests("slow", slow_cfg);
    old_slow.state = ConnectionState::Disconnected;
    old_slow.tools = vec![mock_tool("ping")];
    old_slow.catalog_generation = pool.current_catalog_generation();
    old_slow.auth_context = pool.auth_context();
    pool.connections.insert("slow".to_string(), old_slow);

    let fast_conn = ready_fast_connection(&pool, "fast", json!({"fast": true}));
    pool.connections.insert("fast".to_string(), fast_conn);
    let pool = Arc::new(tokio::sync::Mutex::new(pool));

    let slow_pool = Arc::clone(&pool);
    let slow_task = tokio::spawn(async move {
        call_tool_unlocked(
            &slow_pool,
            "mcp_slow_ping",
            json!({}),
            &[],
            None,
            |_| Ok(()),
        )
        .await
    });

    tokio::time::timeout(Duration::from_secs(5), accepted.notified())
        .await
        .expect("slow connect reached server");

    assert!(
        pool.try_lock().is_ok(),
        "pool lock must be free during reconnect"
    );
    {
        let guard = pool.lock().await;
        assert!(guard.connecting_servers().contains(&"slow".to_string()));
        assert!(
            guard
                .all_tools()
                .iter()
                .any(|(name, _)| name == "mcp_slow_ping"),
            "previous connection catalog must stay visible during reconnect"
        );
    }

    let fast_result = tokio::time::timeout(
        Duration::from_secs(5),
        call_tool_unlocked(&pool, "mcp_fast_run", json!({}), &[], None, |_| Ok(())),
    )
    .await
    .expect("healthy server call must not wait for hanging connect")?;
    assert_eq!(fast_result["fast"], true);
    assert!(!slow_task.is_finished());

    slow_task.abort();
    let _ = slow_task.await;
    assert!(
        pool.lock().await.connecting_servers().is_empty(),
        "abandoned connect must not wedge connecting_servers"
    );
    server.abort();
    Ok(())
}

struct GatedServer {
    pool: Arc<tokio::sync::Mutex<McpPool>>,
    init_count: Arc<AtomicUsize>,
    init_started: Arc<Notify>,
    release_init: Arc<Semaphore>,
    server: tokio::task::JoinHandle<()>,
}

async fn gated_server() -> Result<GatedServer> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let init_count = Arc::new(AtomicUsize::new(0));
    let init_started = Arc::new(Notify::new());
    let release_init = Arc::new(Semaphore::new(0));

    let s_init_count = Arc::clone(&init_count);
    let s_init_started = Arc::clone(&init_started);
    let s_release_init = Arc::clone(&release_init);
    let server = tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let init_count = Arc::clone(&s_init_count);
            let init_started = Arc::clone(&s_init_started);
            let release_init = Arc::clone(&s_release_init);
            tokio::spawn(async move {
                let Some((headers, body)) = read_http_request(&mut socket).await else {
                    return;
                };
                if headers.starts_with("GET /mcp ") {
                    let resp = b"HTTP/1.1 200 OK\r\nConnection: close\r\nMcp-Session-Id: sess-1\r\nContent-Length: 0\r\n\r\n";
                    write_http_response(&mut socket, resp).await;
                    return;
                }
                let Ok(req) = serde_json::from_slice::<serde_json::Value>(&body) else {
                    return;
                };
                let method = req.get("method").and_then(|v| v.as_str()).unwrap_or("");
                let id = req.get("id").cloned().unwrap_or_else(|| json!(0));
                if method == "initialize" {
                    init_count.fetch_add(1, AtomicOrdering::SeqCst);
                    init_started.notify_one();
                    let _ = release_init.acquire().await;
                }
                let result = match method {
                    "initialize" => json!({
                        "protocolVersion": "2024-11-05",
                        "capabilities": {"tools": {}, "resources": {}, "prompts": {}}
                    }),
                    "tools/list" => json!({
                        "tools": [{ "name": "echo", "inputSchema": {"type": "object"} }]
                    }),
                    "resources/list" => json!({ "resources": [] }),
                    "resources/templates/list" => json!({ "resourceTemplates": [] }),
                    "prompts/list" => json!({ "prompts": [] }),
                    "tools/call" => json!({ "content": [{ "type": "text", "text": "ok" }] }),
                    _ => {
                        write_http_response(
                            &mut socket,
                            b"HTTP/1.1 202 Accepted\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
                        )
                        .await;
                        return;
                    }
                };
                write_http_response(&mut socket, &json_rpc_http_response(id, result)).await;
            });
        }
    });

    let cfg = McpConfig {
        delegated_operations: Default::default(),
        servers: HashMap::from([("gated".to_string(), http_server_config(addr))]),
        timeouts: McpTimeouts::default(),
    };
    let pool = Arc::new(tokio::sync::Mutex::new(
        McpPool::new(cfg).with_backend(McpBackend::Rust),
    ));

    Ok(GatedServer {
        pool,
        init_count,
        init_started,
        release_init,
        server,
    })
}

#[tokio::test]
async fn concurrent_calls_to_same_connecting_server_wait_on_single_attempt() -> Result<()> {
    let GatedServer {
        pool,
        init_count,
        init_started,
        release_init,
        server,
    } = gated_server().await?;
    let p1 = Arc::clone(&pool);
    let call1 = tokio::spawn(async move {
        call_tool_unlocked(&p1, "mcp_gated_echo", json!({}), &[], None, |_| Ok(())).await
    });
    tokio::time::timeout(Duration::from_secs(5), init_started.notified())
        .await
        .expect("first caller reached initialize");

    let p2 = Arc::clone(&pool);
    let call2 = tokio::spawn(async move {
        call_tool_unlocked(&p2, "mcp_gated_echo", json!({}), &[], None, |_| Ok(())).await
    });
    for _ in 0..32 {
        tokio::task::yield_now().await;
    }

    assert!(pool.try_lock().is_ok());
    assert_eq!(
        init_count.load(AtomicOrdering::SeqCst),
        1,
        "second caller must wait for in-flight connect rather than duplicating it"
    );

    release_init.add_permits(4);
    let r1 = tokio::time::timeout(Duration::from_secs(10), call1)
        .await
        .expect("call1 finished")
        .unwrap()?;
    let r2 = tokio::time::timeout(Duration::from_secs(10), call2)
        .await
        .expect("call2 finished")
        .unwrap()?;
    assert_eq!(r1["content"][0]["text"], "ok");
    assert_eq!(r2["content"][0]["text"], "ok");
    assert_eq!(init_count.load(AtomicOrdering::SeqCst), 1);
    server.abort();
    Ok(())
}

#[tokio::test]
async fn cancelling_the_first_turn_does_not_cancel_the_pooled_connection() -> Result<()> {
    let GatedServer {
        pool,
        init_count,
        release_init,
        server,
        ..
    } = gated_server().await?;
    release_init.add_permits(2);
    let cancel = CancellationToken::new();
    connect_server_unlocked(&pool, "gated", &cancel).await?;
    cancel.cancel();
    assert!(
        !pool.lock().await.connections["gated"]
            .cancel_token
            .is_cancelled()
    );
    let response =
        call_tool_unlocked(&pool, "mcp_gated_echo", json!({}), &[], None, |_| Ok(())).await?;
    assert_eq!(response["content"][0]["text"], "ok");
    assert_eq!(init_count.load(AtomicOrdering::SeqCst), 1);
    server.abort();
    Ok(())
}

#[tokio::test]
async fn an_abandoned_connect_mark_expires_and_the_waiter_takes_over() -> Result<()> {
    let GatedServer {
        pool,
        init_count,
        release_init,
        server,
        ..
    } = gated_server().await?;
    let orphan = pool.lock().await.mark_connecting("gated");
    release_init.add_permits(1);
    tokio::time::pause();
    let cancel = CancellationToken::new();
    let connect = connect_server_unlocked(&pool, "gated", &cancel);
    tokio::pin!(connect);
    assert!(futures_util::poll!(&mut connect).is_pending());
    tokio::time::advance(Duration::from_secs(11)).await;
    tokio::time::resume();
    tokio::time::timeout(Duration::from_secs(10), connect).await??;
    assert!(matches!(
        *orphan.borrow(),
        pool_connect::InFlightConnectState::Cancelled
    ));
    assert_eq!(init_count.load(AtomicOrdering::SeqCst), 1);
    server.abort();
    Ok(())
}

#[tokio::test]
async fn a_server_that_exits_after_discovery_is_not_redialled_forever() -> Result<()> {
    let GatedServer {
        pool,
        init_count,
        release_init,
        server,
        ..
    } = gated_server().await?;
    release_init.add_permits(2);
    let result = call_tool_unlocked(&pool, "mcp_gated_echo", json!({}), &[], None, |pool| {
        if let Some(connection) = pool.connections.get_mut("gated") {
            connection.close();
        }
        anyhow::ensure!(
            init_count.load(AtomicOrdering::SeqCst) <= 1,
            "unexpected repeat"
        );
        Ok(())
    })
    .await;
    assert!(
        result
            .unwrap_err()
            .to_string()
            .contains("disconnected after connecting")
    );
    assert_eq!(init_count.load(AtomicOrdering::SeqCst), 1);
    server.abort();
    Ok(())
}

#[tokio::test]
async fn dropping_a_multi_request_lease_never_recycles_its_last_id() {
    let pool = McpPool::new(McpConfig::default());
    let mut conn = ready_fast_connection(&pool, "ids", json!({}));
    let Ok(lease) = conn.lease_for_call(None).await else {
        panic!("lease unavailable")
    };
    let first = lease.connection.next_id();
    let last = lease.connection.next_id();
    drop(lease);
    let Ok(next) = conn.lease_for_call(None).await else {
        panic!("second lease unavailable")
    };
    let current = next.connection.next_id();
    assert_ne!(current, first);
    assert_ne!(current, last);
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn disabling_computer_use_stops_its_server_and_preserves_manual_mcp() -> Result<()> {
    let _env = crate::test_support::lock_test_env();
    let (root, mut registry, fixture, server) = computer_use_test_fixture();
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path());
    let _backend = crate::test_support::EnvVarGuard::set("CODEWHALE_SECRET_BACKEND", "file");
    let manual = ready_fast_connection(&fixture, "manual", json!({"alive": true}));
    let mut config = fixture.config.clone();
    config
        .servers
        .insert("manual".into(), manual.config.clone());
    let mut pool = McpPool::new_with_auth_context(config.clone(), fixture.auth_context())
        .with_backend(McpBackend::Rust);
    pool.store_ready_connection("manual".into(), manual)?;
    pool.get_or_connect(&server).await?;
    let consent = McpPool::mcp_model_tool_name(&server, "consent");
    assert!(pool.to_api_tools().iter().any(|tool| tool.name == consent));
    assert!(pool.connections[&server].is_transport_ready());

    Arc::make_mut(&mut registry)
        .disable(COMPUTER_USE_PLUGIN_NAME)
        .map_err(anyhow::Error::msg)?;
    let remaining: Vec<_> = pool
        .to_api_tools()
        .into_iter()
        .map(|tool| tool.name)
        .collect();
    assert_eq!(remaining, ["mcp_manual_run"]);
    tokio::time::timeout(Duration::from_secs(5), async {
        while !pool.connections[&server].transport.probe_dead() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("disabling Computer Use must stop its idle child without another call");
    assert!(pool.get_or_connect(&server).await.is_err());

    config.servers.remove(&server);
    let mut next =
        McpPool::new_with_auth_context(config, pool.auth_context()).with_backend(McpBackend::Rust);
    assert_eq!(next.adopt_handoff(pool.retire_for_handoff()), 1);
    let reply = next.call_tool("mcp_manual_run", json!({})).await?;
    assert_eq!(reply["alive"], true);
    next.shutdown_all().await;
    Ok(())
}

#[tokio::test]
async fn registering_an_unrelated_runtime_server_keeps_a_good_connect() -> Result<()> {
    let GatedServer {
        pool,
        init_started,
        release_init,
        server,
        ..
    } = gated_server().await?;
    let task_pool = pool.clone();
    let task = tokio::spawn(async move {
        connect_server_unlocked(&task_pool, "gated", &CancellationToken::new()).await
    });
    tokio::time::timeout(Duration::from_secs(5), init_started.notified()).await?;
    {
        let mut guard = pool.lock().await;
        let config = guard.config.servers["gated"].clone();
        guard
            .add_runtime_server_config("other".into(), config)
            .unwrap();
        guard.sync_runtime_servers();
    }
    release_init.add_permits(1);
    task.await??;
    let guard = pool.lock().await;
    assert_eq!(
        guard.connections["gated"].catalog_generation,
        guard.current_catalog_generation()
    );
    server.abort();
    Ok(())
}

#[tokio::test]
async fn login_replaces_a_pre_login_flight_and_ignores_its_late_result() -> Result<()> {
    let GatedServer {
        pool,
        init_count,
        init_started,
        release_init,
        server,
    } = gated_server().await?;
    let task_pool = pool.clone();
    let old = tokio::spawn(async move {
        connect_server_unlocked(&task_pool, "gated", &CancellationToken::new()).await
    });
    tokio::time::timeout(Duration::from_secs(5), init_started.notified()).await?;
    let task_pool = pool.clone();
    let fresh = tokio::spawn(async move {
        pool_connect::reconnect_after_login(
            &task_pool,
            "gated",
            &AuthenticateToolOutcome::Authenticated {
                authorization_url: "https://example.invalid".into(),
            },
        )
        .await
    });
    tokio::time::timeout(Duration::from_secs(5), init_started.notified()).await?;
    release_init.add_permits(2);
    fresh.await??;
    assert!(old.await?.unwrap_err().to_string().contains("superseded"));
    assert_eq!(init_count.load(AtomicOrdering::SeqCst), 2);
    assert!(pool.lock().await.connections["gated"].is_transport_ready());
    server.abort();
    Ok(())
}

#[tokio::test]
async fn cancel_during_connect_clears_connecting_and_wakes_waiter() -> Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let init_count = Arc::new(AtomicUsize::new(0));
    let first_init = Arc::new(Notify::new());
    let release_first = Arc::new(Semaphore::new(0));

    let s_init_count = Arc::clone(&init_count);
    let s_first_init = Arc::clone(&first_init);
    let s_release_first = Arc::clone(&release_first);
    let server = tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let init_count = Arc::clone(&s_init_count);
            let first_init = Arc::clone(&s_first_init);
            let release_first = Arc::clone(&s_release_first);
            tokio::spawn(async move {
                let Some((headers, body)) = read_http_request(&mut socket).await else {
                    return;
                };
                if headers.starts_with("GET /mcp ") {
                    let resp = b"HTTP/1.1 200 OK\r\nConnection: close\r\nMcp-Session-Id: sess-c\r\nContent-Length: 0\r\n\r\n";
                    write_http_response(&mut socket, resp).await;
                    return;
                }
                let Ok(req) = serde_json::from_slice::<serde_json::Value>(&body) else {
                    return;
                };
                let method = req.get("method").and_then(|v| v.as_str()).unwrap_or("");
                let id = req.get("id").cloned().unwrap_or_else(|| json!(0));
                if method == "initialize" {
                    let attempt = init_count.fetch_add(1, AtomicOrdering::SeqCst);
                    if attempt == 0 {
                        first_init.notify_waiters();
                        let _ = release_first.acquire().await;
                    }
                }
                let result = match method {
                    "initialize" => json!({
                        "protocolVersion": "2024-11-05",
                        "capabilities": {"tools": {}, "resources": {}, "prompts": {}}
                    }),
                    "tools/list" => json!({
                        "tools": [{ "name": "echo", "inputSchema": {"type": "object"} }]
                    }),
                    "resources/list" => json!({ "resources": [] }),
                    "resources/templates/list" => json!({ "resourceTemplates": [] }),
                    "prompts/list" => json!({ "prompts": [] }),
                    "tools/call" => json!({ "content": [{ "type": "text", "text": "recovered" }] }),
                    _ => {
                        write_http_response(
                            &mut socket,
                            b"HTTP/1.1 202 Accepted\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
                        )
                        .await;
                        return;
                    }
                };
                write_http_response(&mut socket, &json_rpc_http_response(id, result)).await;
            });
        }
    });

    let server_cfg = http_server_config(addr);
    let mut pool = McpPool::new(McpConfig {
        delegated_operations: Default::default(),
        servers: HashMap::from([("cancellable".to_string(), server_cfg.clone())]),
        timeouts: McpTimeouts::default(),
    })
    .with_backend(McpBackend::Rust);
    let mut old_conn = McpConnection::ready_for_tests("cancellable", server_cfg);
    old_conn.state = ConnectionState::Disconnected;
    old_conn.tools = vec![mock_tool("echo")];
    old_conn.catalog_generation = pool.current_catalog_generation();
    old_conn.auth_context = pool.auth_context();
    pool.connections.insert("cancellable".to_string(), old_conn);
    let pool = Arc::new(tokio::sync::Mutex::new(pool));

    let primary_cancel = CancellationToken::new();
    let waiter_cancel = CancellationToken::new();
    let survivor_cancel = CancellationToken::new();

    let p1 = Arc::clone(&pool);
    let c1 = primary_cancel.clone();
    let primary = tokio::spawn(async move {
        call_tool_unlocked_with_cancel(
            &p1,
            "mcp_cancellable_echo",
            json!({}),
            &[],
            None,
            McpCallBinding::default(),
            &c1,
            |_| Ok(()),
        )
        .await
    });
    tokio::time::timeout(Duration::from_secs(5), first_init.notified())
        .await
        .expect("primary connect started");

    let p2 = Arc::clone(&pool);
    let c2 = waiter_cancel.clone();
    let cancelled_waiter = tokio::spawn(async move {
        call_tool_unlocked_with_cancel(
            &p2,
            "mcp_cancellable_echo",
            json!({}),
            &[],
            None,
            McpCallBinding::default(),
            &c2,
            |_| Ok(()),
        )
        .await
    });

    let p3 = Arc::clone(&pool);
    let c3 = survivor_cancel.clone();
    let surviving_waiter = tokio::spawn(async move {
        call_tool_unlocked_with_cancel(
            &p3,
            "mcp_cancellable_echo",
            json!({}),
            &[],
            None,
            McpCallBinding::default(),
            &c3,
            |_| Ok(()),
        )
        .await
    });

    for _ in 0..32 {
        tokio::task::yield_now().await;
    }

    waiter_cancel.cancel();
    let waiter_err = tokio::time::timeout(Duration::from_secs(5), cancelled_waiter)
        .await
        .expect("cancelled waiter stopped promptly")
        .unwrap()
        .expect_err("cancelled waiter must error");
    assert!(format!("{waiter_err:#}").contains("cancelled"));
    assert!(!primary.is_finished());

    primary_cancel.cancel();
    let primary_err = tokio::time::timeout(Duration::from_secs(5), primary)
        .await
        .expect("cancelled primary stopped promptly")
        .unwrap()
        .expect_err("cancelled primary must error");
    assert!(format!("{primary_err:#}").contains("cancelled"));

    let survivor = tokio::time::timeout(Duration::from_secs(10), surviving_waiter)
        .await
        .expect("surviving waiter recovered after primary cancelled")
        .unwrap()?;
    assert_eq!(survivor["content"][0]["text"], "recovered");
    assert!(pool.lock().await.connecting_servers().is_empty());
    assert_eq!(init_count.load(AtomicOrdering::SeqCst), 2);
    release_first.add_permits(1);
    server.abort();
    Ok(())
}

#[tokio::test]
async fn stale_session_reconnects_outside_pool_lock_and_connection_lost_does_not_retry()
-> Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let get_count = Arc::new(AtomicUsize::new(0));
    let stale_seen = Arc::new(AtomicBool::new(false));
    let reconnect_started = Arc::new(Notify::new());
    let release_reconnect = Arc::new(Semaphore::new(0));
    let drop_mode = Arc::new(AtomicBool::new(false));
    let drop_calls = Arc::new(AtomicUsize::new(0));

    let s_get = Arc::clone(&get_count);
    let s_stale = Arc::clone(&stale_seen);
    let s_reconnect_started = Arc::clone(&reconnect_started);
    let s_release_reconnect = Arc::clone(&release_reconnect);
    let s_drop_mode = Arc::clone(&drop_mode);
    let s_drop_calls = Arc::clone(&drop_calls);
    let server = tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let get_count = Arc::clone(&s_get);
            let stale_seen = Arc::clone(&s_stale);
            let reconnect_started = Arc::clone(&s_reconnect_started);
            let release_reconnect = Arc::clone(&s_release_reconnect);
            let drop_mode = Arc::clone(&s_drop_mode);
            let drop_calls = Arc::clone(&s_drop_calls);
            tokio::spawn(async move {
                let Some((headers, body)) = read_http_request(&mut socket).await else {
                    return;
                };
                let session_header = headers.lines().find_map(|line| {
                    let (name, value) = line.split_once(':')?;
                    name.eq_ignore_ascii_case("mcp-session-id")
                        .then(|| value.trim().to_string())
                });
                if headers.starts_with("GET /mcp ") {
                    let count = get_count.fetch_add(1, AtomicOrdering::SeqCst);
                    if count == 1 {
                        reconnect_started.notify_waiters();
                        let _ = release_reconnect.acquire().await;
                    }
                    let session = if count == 0 { "sess-old" } else { "sess-new" };
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nConnection: close\r\nMcp-Session-Id: {session}\r\nContent-Length: 0\r\n\r\n"
                    );
                    write_http_response(&mut socket, resp.as_bytes()).await;
                    return;
                }
                let Ok(req) = serde_json::from_slice::<serde_json::Value>(&body) else {
                    return;
                };
                let method = req.get("method").and_then(|v| v.as_str()).unwrap_or("");
                let id = req.get("id").cloned().unwrap_or_else(|| json!(0));
                if method == "tools/call" && session_header.as_deref() == Some("sess-old") {
                    stale_seen.store(true, AtomicOrdering::SeqCst);
                    write_http_response(
                        &mut socket,
                        b"HTTP/1.1 404 Not Found\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: 27\r\n\r\n{\"error\":\"session expired\"}",
                    )
                    .await;
                    return;
                }
                if method == "tools/call" && drop_mode.load(AtomicOrdering::SeqCst) {
                    drop_calls.fetch_add(1, AtomicOrdering::SeqCst);
                    drop(socket);
                    return;
                }
                let result = match method {
                    "initialize" => json!({
                        "protocolVersion": "2024-11-05",
                        "capabilities": {"tools": {}, "resources": {}, "prompts": {}}
                    }),
                    "tools/list" => json!({
                        "tools": [{ "name": "search", "inputSchema": {"type": "object"} }]
                    }),
                    "resources/list" => json!({ "resources": [] }),
                    "resources/templates/list" => json!({ "resourceTemplates": [] }),
                    "prompts/list" => json!({ "prompts": [] }),
                    "tools/call" => {
                        assert_eq!(session_header.as_deref(), Some("sess-new"));
                        json!({ "content": [{ "type": "text", "text": "ok" }] })
                    }
                    _ => {
                        write_http_response(
                            &mut socket,
                            b"HTTP/1.1 202 Accepted\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
                        )
                        .await;
                        return;
                    }
                };
                write_http_response(&mut socket, &json_rpc_http_response(id, result)).await;
            });
        }
    });

    let fast_cfg: McpServerConfig = serde_json::from_value(json!({
        "command": "mock",
        "args": [],
    }))?;
    let mut pool = McpPool::new(McpConfig {
        delegated_operations: Default::default(),
        servers: HashMap::from([
            ("dephy".to_string(), http_server_config(addr)),
            ("fast".to_string(), fast_cfg),
        ]),
        timeouts: McpTimeouts::default(),
    })
    .with_backend(McpBackend::Rust);
    let fast_conn = ready_fast_connection(&pool, "fast", json!({"fast": true}));
    pool.connections.insert("fast".to_string(), fast_conn);
    let pool = Arc::new(tokio::sync::Mutex::new(pool));

    connect_server_unlocked(&pool, "dephy", &CancellationToken::new()).await?;

    let retry_pool = Arc::clone(&pool);
    let retry_task = tokio::spawn(async move {
        call_tool_unlocked(
            &retry_pool,
            "mcp_dephy_search",
            json!({}),
            &[],
            None,
            |_| Ok(()),
        )
        .await
    });

    tokio::time::timeout(Duration::from_secs(5), reconnect_started.notified())
        .await
        .expect("stale session triggered unlocked reconnect");

    assert!(pool.try_lock().is_ok());
    assert!(
        pool.lock()
            .await
            .all_tools()
            .iter()
            .any(|(name, _)| name == "mcp_dephy_search"),
        "old connection must stay visible during stale-session reconnect"
    );

    let fast = tokio::time::timeout(
        Duration::from_secs(5),
        call_tool_unlocked(&pool, "mcp_fast_run", json!({}), &[], None, |_| Ok(())),
    )
    .await
    .expect("healthy call must not block on stale-session reconnect")?;
    assert_eq!(fast["fast"], true);

    release_reconnect.add_permits(1);
    let retried = tokio::time::timeout(Duration::from_secs(10), retry_task)
        .await
        .expect("stale session retry finished")
        .unwrap()?;
    assert_eq!(retried["content"][0]["text"], "ok");
    assert!(stale_seen.load(AtomicOrdering::SeqCst));
    assert_eq!(get_count.load(AtomicOrdering::SeqCst), 2);

    drop_mode.store(true, AtomicOrdering::SeqCst);
    let lost_err = call_tool_unlocked(&pool, "mcp_dephy_search", json!({}), &[], None, |_| Ok(()))
        .await
        .expect_err("mid-call connection loss must fail without retry");
    assert!(
        format!("{lost_err:#}").contains("not retried")
            || format!("{lost_err:#}").contains("connection"),
        "unexpected error: {lost_err:#}"
    );
    assert_eq!(
        drop_calls.load(AtomicOrdering::SeqCst),
        1,
        "call with unknown outcome must never be repeated"
    );

    server.abort();
    Ok(())
}

struct GatedRefreshTransport {
    pending: Mutex<VecDeque<(serde_json::Value, String)>>,
    list_started: Arc<Notify>,
    release_list: Arc<Semaphore>,
    list_tools: std::result::Result<Vec<serde_json::Value>, String>,
    call_count: Arc<AtomicUsize>,
}

#[async_trait::async_trait]
impl McpTransport for GatedRefreshTransport {
    async fn send(&mut self, msg: Vec<u8>) -> Result<()> {
        let value: serde_json::Value = serde_json::from_slice(&msg)?;
        let method = value
            .get("method")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if method == "tools/call" {
            self.call_count.fetch_add(1, AtomicOrdering::SeqCst);
        }
        if let Some(id) = value.get("id").cloned() {
            self.pending.lock().unwrap().push_back((id, method));
        }
        Ok(())
    }

    async fn recv(&mut self) -> Result<Vec<u8>> {
        let (id, method) = self
            .pending
            .lock()
            .unwrap()
            .pop_front()
            .ok_or_else(|| anyhow::anyhow!("unexpected recv with no pending request"))?;
        if method == "tools/list" {
            self.list_started.notify_waiters();
            let _ = self.release_list.acquire().await;
            match &self.list_tools {
                Ok(tools) => {
                    let frame = json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": { "tools": tools },
                    });
                    return Ok(serde_json::to_vec(&frame)?);
                }
                Err(message) => anyhow::bail!("{message}"),
            }
        }
        let frame = json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": { "called": true },
        });
        Ok(serde_json::to_vec(&frame)?)
    }
}

struct DynamicGrantAuth(Arc<std::sync::atomic::AtomicU64>);

impl AuthContext for DynamicGrantAuth {
    fn env(&self, _: &str) -> Option<String> {
        None
    }

    fn mcp_bearer_generation(&self, _: &str, _: &str, _: &str) -> Option<u64> {
        Some(self.0.load(AtomicOrdering::SeqCst))
    }
}

fn gated_stale_connection(
    pool: &McpPool,
    name: &str,
    config: McpServerConfig,
    initial_tool: &str,
    list_tools: std::result::Result<Vec<serde_json::Value>, String>,
) -> (McpConnection, Arc<Notify>, Arc<Semaphore>, Arc<AtomicUsize>) {
    let list_started = Arc::new(Notify::new());
    let release_list = Arc::new(Semaphore::new(0));
    let call_count = Arc::new(AtomicUsize::new(0));
    let mut conn = McpConnection::ready_for_tests(name, config);
    conn.transport = Box::new(GatedRefreshTransport {
        pending: Mutex::new(VecDeque::new()),
        list_started: Arc::clone(&list_started),
        release_list: Arc::clone(&release_list),
        list_tools,
        call_count: Arc::clone(&call_count),
    });
    conn.server_capabilities = Some(McpServerCapabilities {
        tools: true,
        resources: false,
        prompts: false,
    });
    conn.tools = vec![mock_tool(initial_tool)];
    conn.catalog_generation = pool.current_catalog_generation();
    conn.connect_sequence = 1;
    conn.catalog_stale = true;
    conn.auth_context = pool.auth_context();
    (conn, list_started, release_list, call_count)
}

#[tokio::test]
async fn slow_catalog_refresh_does_not_hold_pool_lock_or_block_healthy_server() -> Result<()> {
    let mock_cfg: McpServerConfig = serde_json::from_value(json!({
        "command": "mock",
        "args": [],
    }))?;
    let mut pool = McpPool::new(McpConfig {
        delegated_operations: Default::default(),
        servers: HashMap::from([
            ("slow".to_string(), mock_cfg.clone()),
            ("fast".to_string(), mock_cfg.clone()),
        ]),
        timeouts: McpTimeouts::default(),
    })
    .with_backend(McpBackend::Rust);

    let (slow_conn, list_started, release_list, slow_calls) = gated_stale_connection(
        &pool,
        "slow",
        mock_cfg,
        "run",
        Ok(vec![
            json!({"name": "run", "inputSchema": {"type": "object"}}),
            json!({"name": "v2", "inputSchema": {"type": "object"}}),
        ]),
    );
    let fast_conn = ready_fast_connection(&pool, "fast", json!({"fast": true}));
    pool.connections.insert("slow".to_string(), slow_conn);
    pool.connections.insert("fast".to_string(), fast_conn);
    let pool = Arc::new(tokio::sync::Mutex::new(pool));

    let refresh_pool = Arc::clone(&pool);
    let refresh_task =
        tokio::spawn(async move { revalidate_catalogs_unlocked(&refresh_pool).await });

    tokio::time::timeout(Duration::from_secs(5), list_started.notified())
        .await
        .expect("refresh sent tools/list");

    assert!(
        pool.try_lock().is_ok(),
        "pool lock must be free while catalog refresh waits on transport"
    );

    let fast = tokio::time::timeout(
        Duration::from_secs(5),
        call_tool_unlocked(&pool, "mcp_fast_run", json!({}), &[], None, |_| Ok(())),
    )
    .await
    .expect("healthy server must not wait on catalog refresh")?;
    assert_eq!(fast["fast"], true);

    let queued_pool = Arc::clone(&pool);
    let queued_call = tokio::spawn(async move {
        call_tool_unlocked(&queued_pool, "mcp_slow_run", json!({}), &[], None, |_| {
            Ok(())
        })
        .await
    });
    for _ in 0..32 {
        tokio::task::yield_now().await;
    }
    assert_eq!(
        slow_calls.load(AtomicOrdering::SeqCst),
        0,
        "same-server call must stay serialized behind in-flight catalog refresh"
    );
    assert!(pool.try_lock().is_ok());

    release_list.add_permits(1);
    let refreshed = tokio::time::timeout(Duration::from_secs(5), refresh_task)
        .await
        .expect("refresh finished")
        .unwrap();
    assert_eq!(refreshed, vec!["slow".to_string()]);

    let queued_result = tokio::time::timeout(Duration::from_secs(5), queued_call)
        .await
        .expect("queued call finished after refresh")
        .unwrap();
    assert!(queued_result.is_err() || queued_result.unwrap()["called"] == true);

    let guard = pool.lock().await;
    let slow = guard.connections.get("slow").unwrap();
    assert_eq!(slow.catalog_revision, 1);
    assert!(slow.tools.iter().any(|tool| tool.name == "v2"));
    assert!(!slow.catalog_stale);
    Ok(())
}

#[tokio::test]
async fn catalog_refresh_discards_stale_result_when_connection_generation_or_grant_changes()
-> Result<()> {
    let mock_cfg: McpServerConfig = serde_json::from_value(json!({
        "command": "mock",
        "args": [],
    }))?;

    let mut pool = McpPool::new(McpConfig {
        delegated_operations: Default::default(),
        servers: HashMap::from([("srv".to_string(), mock_cfg.clone())]),
        timeouts: McpTimeouts::default(),
    })
    .with_backend(McpBackend::Rust);
    let (conn, list_started, release_list, _) = gated_stale_connection(
        &pool,
        "srv",
        mock_cfg.clone(),
        "v1",
        Ok(vec![
            json!({"name": "stale_conn", "inputSchema": {"type": "object"}}),
        ]),
    );
    pool.connections.insert("srv".to_string(), conn);
    let pool = Arc::new(tokio::sync::Mutex::new(pool));
    let p = Arc::clone(&pool);
    let task = tokio::spawn(async move { revalidate_catalogs_unlocked(&p).await });
    tokio::time::timeout(Duration::from_secs(5), list_started.notified())
        .await
        .expect("conn case started");
    {
        let mut guard = pool.lock().await;
        let mut replacement = McpConnection::ready_for_tests("srv", mock_cfg.clone());
        replacement.tools = vec![mock_tool("replacement")];
        replacement.catalog_generation = guard.current_catalog_generation();
        replacement.connect_sequence = 2;
        replacement.auth_context = guard.auth_context();
        guard.connections.insert("srv".to_string(), replacement);
    }
    release_list.add_permits(1);
    assert!(task.await.unwrap().is_empty());
    assert!(
        pool.lock()
            .await
            .connections
            .get("srv")
            .unwrap()
            .tools
            .iter()
            .any(|t| t.name == "replacement")
    );

    let mut pool = McpPool::new(McpConfig {
        delegated_operations: Default::default(),
        servers: HashMap::from([("srv".to_string(), mock_cfg.clone())]),
        timeouts: McpTimeouts::default(),
    })
    .with_backend(McpBackend::Rust);
    let (conn, list_started, release_list, _) = gated_stale_connection(
        &pool,
        "srv",
        mock_cfg,
        "v1",
        Ok(vec![
            json!({"name": "stale_gen", "inputSchema": {"type": "object"}}),
        ]),
    );
    pool.connections.insert("srv".to_string(), conn);
    let pool = Arc::new(tokio::sync::Mutex::new(pool));
    let p = Arc::clone(&pool);
    let task = tokio::spawn(async move { revalidate_catalogs_unlocked(&p).await });
    tokio::time::timeout(Duration::from_secs(5), list_started.notified())
        .await
        .expect("gen case started");
    pool.lock()
        .await
        .catalog_generation
        .fetch_add(1, Ordering::SeqCst);
    release_list.add_permits(1);
    assert!(task.await.unwrap().is_empty());
    assert!(
        pool.lock()
            .await
            .connections
            .get("srv")
            .unwrap()
            .tools
            .iter()
            .all(|t| t.name == "v1")
    );

    let grant_gen = Arc::new(std::sync::atomic::AtomicU64::new(1));
    let auth: Arc<dyn AuthContext> = Arc::new(DynamicGrantAuth(Arc::clone(&grant_gen)));
    let bearer_cfg: McpServerConfig = serde_json::from_value(json!({
        "url": "https://fixture.example/mcp",
        "bearer_token_env_var": "TOKEN",
    }))?;
    let mut pool = McpPool::new_with_auth_context(
        McpConfig {
            delegated_operations: Default::default(),
            servers: HashMap::from([("srv".to_string(), bearer_cfg.clone())]),
            timeouts: McpTimeouts::default(),
        },
        Arc::clone(&auth),
    )
    .with_backend(McpBackend::Rust);
    let (mut conn, list_started, release_list, _) = gated_stale_connection(
        &pool,
        "srv",
        bearer_cfg,
        "v1",
        Ok(vec![
            json!({"name": "stale_grant", "inputSchema": {"type": "object"}}),
        ]),
    );
    conn.workspace_generation = Some(1);
    pool.connections.insert("srv".to_string(), conn);
    let pool = Arc::new(tokio::sync::Mutex::new(pool));
    let p = Arc::clone(&pool);
    let task = tokio::spawn(async move { revalidate_catalogs_unlocked(&p).await });
    tokio::time::timeout(Duration::from_secs(5), list_started.notified())
        .await
        .expect("grant case started");
    grant_gen.store(2, AtomicOrdering::SeqCst);
    release_list.add_permits(1);
    assert!(task.await.unwrap().is_empty());
    assert!(
        pool.lock()
            .await
            .connections
            .get("srv")
            .unwrap()
            .tools
            .iter()
            .all(|t| t.name == "v1")
    );
    Ok(())
}

#[tokio::test]
async fn failed_catalog_refresh_retires_matching_connection_but_not_replacement() -> Result<()> {
    let mock_cfg: McpServerConfig = serde_json::from_value(json!({
        "command": "mock",
        "args": [],
    }))?;

    let mut pool = McpPool::new(McpConfig {
        delegated_operations: Default::default(),
        servers: HashMap::from([("srv".to_string(), mock_cfg.clone())]),
        timeouts: McpTimeouts::default(),
    })
    .with_backend(McpBackend::Rust);
    let (conn, list_started, release_list, _) = gated_stale_connection(
        &pool,
        "srv",
        mock_cfg.clone(),
        "v1",
        Err("tools/list failed".to_string()),
    );
    pool.connections.insert("srv".to_string(), conn);
    let pool = Arc::new(tokio::sync::Mutex::new(pool));
    let p = Arc::clone(&pool);
    let task = tokio::spawn(async move { revalidate_catalogs_unlocked(&p).await });
    tokio::time::timeout(Duration::from_secs(5), list_started.notified())
        .await
        .expect("failing refresh started");
    release_list.add_permits(1);
    assert!(task.await.unwrap().is_empty());
    assert_eq!(
        pool.lock().await.connections.get("srv").unwrap().state(),
        ConnectionState::Disconnected
    );

    let mut pool = McpPool::new(McpConfig {
        delegated_operations: Default::default(),
        servers: HashMap::from([("srv".to_string(), mock_cfg.clone())]),
        timeouts: McpTimeouts::default(),
    })
    .with_backend(McpBackend::Rust);
    let (conn, list_started, release_list, _) = gated_stale_connection(
        &pool,
        "srv",
        mock_cfg.clone(),
        "v1",
        Err("old transport failed".to_string()),
    );
    pool.connections.insert("srv".to_string(), conn);
    let pool = Arc::new(tokio::sync::Mutex::new(pool));
    let p = Arc::clone(&pool);
    let task = tokio::spawn(async move { revalidate_catalogs_unlocked(&p).await });
    tokio::time::timeout(Duration::from_secs(5), list_started.notified())
        .await
        .expect("failing old refresh started");
    {
        let mut guard = pool.lock().await;
        let mut replacement = McpConnection::ready_for_tests("srv", mock_cfg);
        replacement.tools = vec![mock_tool("replacement")];
        replacement.catalog_generation = guard.current_catalog_generation();
        replacement.connect_sequence = 2;
        replacement.auth_context = guard.auth_context();
        guard.connections.insert("srv".to_string(), replacement);
    }
    release_list.add_permits(1);
    assert!(task.await.unwrap().is_empty());
    assert!(
        pool.lock().await.connections.get("srv").unwrap().is_ready(),
        "failed refresh on superseded connection must not retire replacement"
    );
    Ok(())
}

#[tokio::test]
async fn a_new_connection_must_match_the_approved_sign_in() -> Result<()> {
    let GatedServer {
        pool,
        init_count,
        release_init,
        server,
        ..
    } = gated_server().await?;
    release_init.add_permits(1);
    let error = call_tool_unlocked_with_cancel(
        &pool,
        "mcp_gated_echo",
        json!({}),
        &[],
        None,
        McpCallBinding {
            sign_in: Some(42),
            ..Default::default()
        },
        &CancellationToken::new(),
        |_| Ok(()),
    )
    .await
    .unwrap_err();
    server.abort();
    assert_eq!(init_count.load(AtomicOrdering::SeqCst), 1);
    assert!(error.is::<McpSignInChanged>());
    Ok(())
}
