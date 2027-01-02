use super::*;
use codewhale_engine::mcp::account_connector::stand_in::{
    AccountHome, AccountService, CONNECTOR_KEY, KEY_DOOR,
};

const TOKEN: &str = "account-connectors-token";
const SERVER: &str = "codewhale-account";

struct Runtime {
    addr: SocketAddr,
    manager: SharedRuntimeThreadManager,
    client: reqwest::Client,
    _server: tokio::task::JoinHandle<()>,
}

impl Runtime {
    async fn start(home: &AccountHome) -> Result<Self> {
        let config = home.config();
        let (addr, manager, server) =
            spawn_test_server_with_root_token_mobile_workspace_and_overrides(
                home.path().join("runtime"),
                home.path().join("sessions"),
                Some(TOKEN.to_string()),
                false,
                home.workspace(),
                TestServerOverrides {
                    config: Some(config),
                    ..TestServerOverrides::default()
                },
            )
            .await?
            .context("the test needs a loopback listener")?;
        Ok(Self {
            addr,
            manager,
            client: codewhale_release::tls::reqwest_client(),
            _server: server,
        })
    }

    fn request(&self, method: reqwest::Method, path: &str) -> reqwest::RequestBuilder {
        self.client
            .request(method, format!("http://{}{path}", self.addr))
            .bearer_auth(TOKEN)
    }

    async fn json(&self, method: reqwest::Method, path: &str) -> Result<Value> {
        Ok(self
            .request(method, path)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?)
    }

    async fn state(&self) -> Result<Value> {
        self.json(reqwest::Method::GET, "/v1/account/connectors")
            .await
    }

    async fn row(&self) -> Result<Value> {
        let listed = self
            .json(reqwest::Method::GET, "/v1/apps/mcp/servers")
            .await?;
        Ok(listed["servers"]
            .as_array()
            .context("servers")?
            .iter()
            .find(|row| row["name"] == SERVER)
            .context("the account's connectors are always listed")?
            .clone())
    }

    async fn switch(&self, on: bool) -> Result<Value> {
        let listed = self
            .request(reqwest::Method::GET, "/v1/apps/mcp/servers")
            .send()
            .await?
            .error_for_status()?
            .json::<Value>()
            .await?;
        let action = if on { "enable" } else { "disable" };
        Ok(self
            .request(
                reqwest::Method::POST,
                &format!("/v1/apps/mcp/servers/{SERVER}/{action}"),
            )
            .header("if-match", listed["revision"].as_str().context("revision")?)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?)
    }
}

fn grant(service: &AccountService, revision: &str) -> Value {
    json!({
        "url": format!("{}{KEY_DOOR}", service.url()),
        "token": CONNECTOR_KEY,
        "expires_at": (Utc::now() + chrono::Duration::hours(1)).to_rfc3339(),
        "revision": revision,
    })
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn a_lent_key_is_memory_only_answers_to_its_revision_and_never_leaves() -> Result<()> {
    let service = AccountService::start().await;
    let home = AccountHome::new(&service);
    service.accept(CONNECTOR_KEY);
    let runtime = Runtime::start(&home).await?;
    let info = runtime
        .json(reqwest::Method::GET, "/v1/runtime/info")
        .await?;
    assert_eq!(info["capabilities"]["account_connectors"], true);
    let path = "/v1/account/connectors";
    for request in [
        runtime.client.get(format!("http://{}{path}", runtime.addr)),
        runtime
            .client
            .put(format!("http://{}{path}", runtime.addr))
            .json(&grant(&service, "key_1")),
        runtime
            .client
            .delete(format!("http://{}{path}/key_1", runtime.addr))
            .bearer_auth("not-the-runtime-token"),
    ] {
        assert_eq!(request.send().await?.status(), StatusCode::UNAUTHORIZED);
    }
    assert_eq!(
        runtime.state().await?,
        json!({"state": "signed_out", "source": null, "revision": null, "expires_at": null})
    );
    let put = |body: Value| runtime.request(reqwest::Method::PUT, path).json(&body);
    for (field, value) in [
        ("url", json!("https://api.example/api/connectors/mcp")),
        ("url", json!("http://api.example/api/plugins/mcp")),
        ("token", json!("cwc_key_short")),
        ("revision", json!("two words")),
        ("expires_at", json!("2020-01-01T00:00:00Z")),
    ] {
        let mut body = grant(&service, "key_1");
        body[field] = value;
        let refused = put(body).send().await?;
        assert_eq!(refused.status(), StatusCode::BAD_REQUEST, "{field}");
        let said = refused.text().await?;
        assert!(said.contains("invalid_account_connectors"), "{said}");
        assert!(!said.contains("cwc_key_"), "{said}");
    }
    let mut extra = grant(&service, "key_1");
    extra["scope"] = json!("session");
    assert!(put(extra).send().await?.status().is_client_error());
    assert_eq!(runtime.state().await?["revision"], Value::Null);

    let body = grant(&service, "key/1");
    let stored = put(body.clone()).send().await?.error_for_status()?;
    assert_eq!(stored.headers()["cache-control"], "private, no-store");
    assert_eq!(
        stored.json::<Value>().await?,
        json!({
            "revision": "key/1",
            "expires_at": body["expires_at"],
            "backend": "memory",
            "stored": false,
        })
    );
    let state = runtime.state().await?;
    assert_eq!(
        state,
        json!({
            "state": "ready",
            "source": "granted",
            "revision": "key/1",
            "expires_at": body["expires_at"],
        })
    );
    let tools = runtime
        .json(
            reqwest::Method::GET,
            &format!("/v1/apps/mcp/tools?connect=true&server={SERVER}"),
        )
        .await?;
    assert_eq!(tools["connections"][0]["connected"], true, "{tools}");
    assert!(!tools.to_string().contains("cwc_key_"));
    put(grant(&service, "key_2"))
        .send()
        .await?
        .error_for_status()?;
    let remove = |revision: &str| {
        let path = format!("{path}/{}", revision.replace('/', "%2F"));
        let runtime = &runtime;
        async move { runtime.json(reqwest::Method::DELETE, &path).await }
    };
    assert_eq!(
        remove("key/1").await?,
        json!({"removed": false, "revision": "key/1"})
    );
    assert_eq!(runtime.state().await?["revision"], "key_2");
    assert_eq!(remove("key_2").await?["removed"], true);
    assert_eq!(remove("key_2").await?["removed"], false);
    assert_eq!(runtime.state().await?["state"], "signed_out");

    put(grant(&service, "key_3"))
        .send()
        .await?
        .error_for_status()?;
    let mut folders = vec![home.path().to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder)? {
            let path = entry?.path();
            if path.is_dir() {
                folders.push(path);
            } else {
                let bytes = fs::read(&path)?;
                assert!(
                    !String::from_utf8_lossy(&bytes).contains("cwc_key_"),
                    "{}",
                    path.display()
                );
            }
        }
    }
    Ok(())
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn sign_in_and_the_global_switch_cannot_approve_a_project() -> Result<()> {
    let service = AccountService::start().await;
    let home = AccountHome::new(&service);
    service.accept("first");
    let runtime = Runtime::start(&home).await?;
    let row = runtime.row().await?;
    assert_eq!(row["origin"], "account");
    assert_eq!(row["writable"], false);
    assert_eq!(row["auth_required"], false);
    assert_eq!(row["account"]["state"], "signed_out");

    home.sign_in("first");
    let row = runtime.row().await?;
    assert_eq!(row["account"]["state"], "signed_out");
    assert_eq!(row["account"]["source"], Value::Null);
    assert_eq!(row["url"], Value::Null);
    assert_eq!(row["connected"], false);
    assert!(service.calls().is_empty());
    assert_eq!(runtime.switch(false).await?["action"], "disabled");
    let row = runtime.row().await?;
    assert_eq!(row["enabled"], false);
    assert_eq!(row["account"]["state"], "off");
    assert_eq!(runtime.state().await?["state"], "off");
    let saved: Value =
        serde_json::from_str(&fs::read_to_string(home.path().join("runtime/mcp.json"))?)?;
    assert_eq!(saved["servers"][SERVER]["disabled"], true);
    assert_eq!(saved["servers"][SERVER]["url"], Value::Null, "{saved}");
    assert_eq!(runtime.switch(true).await?["action"], "enabled");
    assert_eq!(runtime.state().await?["state"], "signed_out");

    home.sign_out();
    assert_eq!(runtime.row().await?["account"]["state"], "signed_out");
    let refused = runtime
        .request(reqwest::Method::POST, "/v1/apps/mcp/servers")
        .header("if-match", "\"any\"")
        .json(&json!({"name": SERVER, "url": "https://example.test/mcp"}))
        .send()
        .await?;
    assert_eq!(refused.status(), StatusCode::CONFLICT);
    Ok(())
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn always_allow_needs_the_account_scope_and_a_card_that_offers_it() -> Result<()> {
    let service = AccountService::start().await;
    let home = AccountHome::new(&service);
    let runtime = Runtime::start(&home).await?;
    let answer = |id: &str, body: Value| {
        let request = runtime
            .request(reqwest::Method::POST, &format!("/v1/approvals/{id}"))
            .json(&body);
        async move { request.send().await }
    };
    for (body, delivered) in [
        (
            json!({"decision": "allow"}),
            ExternalApprovalDecision::Allow { remember: false },
        ),
        (
            json!({"decision": "allow", "remember": true}),
            ExternalApprovalDecision::Allow { remember: false },
        ),
        (
            json!({"decision": "allow", "remember": true, "remember_scope": "account"}),
            ExternalApprovalDecision::Allow { remember: true },
        ),
        (
            json!({"decision": "deny", "client": "web"}),
            ExternalApprovalDecision::Deny { remember: false },
        ),
    ] {
        let (id, received) = runtime
            .manager
            .register_pending_connector_approval_for_test("thread", true);
        let reply = answer(&id, body.clone()).await?;
        assert_eq!(reply.status(), StatusCode::OK, "{body}");
        assert_eq!(received.await?, delivered, "{body}");
    }
    let always = json!({"decision": "allow", "remember": true, "remember_scope": "account"});
    let (id, _received) = runtime
        .manager
        .register_pending_connector_approval_for_test("thread", false);
    let reply = answer(&id, always.clone()).await?;
    assert_eq!(reply.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let (id, _received) = runtime
        .manager
        .register_pending_connector_approval_for_test("thread", true);
    let rule = json!({"decision": "allow", "remember": true, "remember_scope": "workspace"});
    assert!(answer(&id, rule).await?.status().is_client_error());
    let (id, _received) = runtime
        .manager
        .register_pending_tool_approval_for_thread_for_test(
            "thread",
            "exec_shell",
            json!({"command": "ls"}),
        );
    let reply = answer(&id, always).await?;
    assert_eq!(reply.status(), StatusCode::BAD_REQUEST);
    Ok(())
}
