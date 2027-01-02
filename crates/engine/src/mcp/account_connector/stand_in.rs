use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use chrono::Utc;
use codewhale_secrets::account::{
    AccountAuthBundle, AccountSession, AccountSessionStore, AccountUser,
    secure_account_session_secrets,
};
use parking_lot::Mutex;
use serde_json::{Value, json};
use wiremock::matchers::any;
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

use crate::test_support::{EnvVarGuard, TestEnvLock, lock_test_env};

pub const SESSION_DOOR: &str = "/api/connectors/mcp";
pub const KEY_DOOR: &str = "/api/plugins/mcp";
pub const CONNECTOR_KEY: &str =
    "cwc_key_0123456789abcdef01234567_AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";

#[derive(Clone, Debug)]
pub struct Sent {
    pub door: String,
    pub bearer: String,
    pub params: Value,
}

impl Sent {
    #[must_use]
    pub fn decision(&self) -> Option<&str> {
        self.params["_meta"]["net.codewhale/decision"].as_str()
    }
}

#[derive(Default)]
struct Books {
    accepted: Mutex<HashSet<String>>,
    renews_to: Mutex<Option<String>>,
    renewals: Mutex<usize>,
    tools: Mutex<Vec<Value>>,
    answers: Mutex<HashMap<String, Value>>,
    refusal: Mutex<Option<(u16, Value)>>,
    lost: Mutex<Option<(u16, Value)>>,
    calls: Mutex<Vec<Sent>>,
    lists: Mutex<usize>,
}

struct Desk(Arc<Books>);

impl Respond for Desk {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let books = &self.0;
        let body: Value = serde_json::from_slice(&request.body).unwrap_or(Value::Null);
        let door = request.url.path().to_owned();
        if door == "/api/auth/refresh" {
            *books.renewals.lock() += 1;
            return match books.renews_to.lock().clone() {
                Some(token) => {
                    books.accepted.lock().insert(token.clone());
                    ResponseTemplate::new(200).set_body_json(bundle("owner", "session", &token))
                }
                None => ResponseTemplate::new(401).set_body_json(json!({"error": "Signed out."})),
            };
        }
        if door != SESSION_DOOR && door != KEY_DOOR {
            return ResponseTemplate::new(404).set_body_json(json!({"error": "No such page."}));
        }
        let bearer = request
            .headers
            .get("authorization")
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.strip_prefix("Bearer "))
            .unwrap_or_default()
            .to_owned();
        if !books.accepted.lock().contains(&bearer) {
            return ResponseTemplate::new(401).set_body_json(json!({
                "error": "This sign-in has ended.",
                "code": "session_ended",
            }));
        }
        if let Some((status, body)) = books.refusal.lock().clone() {
            return ResponseTemplate::new(status).set_body_json(body);
        }
        let id = body["id"].clone();
        let result = |result: Value| {
            ResponseTemplate::new(200)
                .set_body_json(json!({"jsonrpc": "2.0", "id": id, "result": result}))
        };
        match body["method"].as_str().unwrap_or_default() {
            "initialize" => result(json!({
                "protocolVersion": "2025-06-18",
                "capabilities": {"tools": {"listChanged": false}},
                "serverInfo": {"name": "codewhale-plugins", "version": "1"},
            })),
            "tools/list" => {
                *books.lists.lock() += 1;
                result(json!({"tools": *books.tools.lock()}))
            }
            "tools/call" => {
                let params = body["params"].clone();
                let name = params["name"].as_str().unwrap_or_default().to_owned();
                if let Some((status, body)) = books.lost.lock().clone() {
                    return ResponseTemplate::new(status).set_body_json(body);
                }
                books.calls.lock().push(Sent {
                    door,
                    bearer,
                    params,
                });
                match books.answers.lock().get(&name) {
                    Some(answer) if answer.get("error").is_some() => ResponseTemplate::new(200)
                        .set_body_json(
                            json!({"jsonrpc": "2.0", "id": id, "error": answer["error"]}),
                        ),
                    Some(answer) => result(answer.clone()),
                    None => result(json!({
                        "content": [{"type": "text", "text": format!("{name} ran")}],
                        "_meta": {"status": "completed"},
                    })),
                }
            }
            method if method.starts_with("notifications/") => ResponseTemplate::new(202),
            _ => ResponseTemplate::new(200).set_body_json(json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": {"code": -32601, "message": "Method not found"},
            })),
        }
    }
}

pub struct AccountService {
    server: MockServer,
    books: Arc<Books>,
}

#[must_use]
pub fn tool(name: &str, level: Option<&str>, title: &str, read_only: bool) -> Value {
    let (connector, own) = name.split_once("__").unwrap_or((name, ""));
    let mut meta = json!({
        "net.codewhale/connection": {
            "id": format!("ci_{connector}"),
            "connectorId": connector,
            "label": connector.to_uppercase(),
            "toolId": own,
        }
    });
    if let Some(level) = level {
        meta["net.codewhale/approval"] = level.into();
    }
    json!({
        "name": name,
        "title": title,
        "description": format!("{connector}: {title}."),
        "inputSchema": {
            "type": "object",
            "properties": {
                "about": {"type": "string"},
                "body": {"type": "string"},
                "payment": {"type": "string"},
                "to": {"type": "string"},
            },
        },
        "annotations": {"readOnlyHint": read_only},
        "_meta": meta,
    })
}

impl AccountService {
    pub async fn start() -> Self {
        codewhale_release::tls::ensure_rustls_crypto_provider();
        let server = MockServer::start().await;
        let books = Arc::new(Books::default());
        *books.tools.lock() = vec![
            tool("mail__find", Some("always_allow"), "Find messages", true),
            tool("mail__send", Some("ask"), "Send a message", false),
            tool("pay__refund", Some("review"), "Refund a payment", false),
            tool("notes__add", None, "Add a note", false),
            json!({
                "name": "codewhale__await_tool_result",
                "description": "Wait for a call.",
                "inputSchema": {"type": "object"},
            }),
        ];
        Mock::given(any())
            .respond_with(Desk(Arc::clone(&books)))
            .mount(&server)
            .await;
        Self { server, books }
    }

    #[must_use]
    pub fn url(&self) -> String {
        self.server.uri()
    }

    pub fn accept(&self, bearer: &str) {
        self.books.accepted.lock().insert(bearer.to_owned());
    }

    pub fn end(&self, bearer: &str) {
        self.books.accepted.lock().remove(bearer);
    }

    pub fn renew_to(&self, token: Option<&str>) {
        *self.books.renews_to.lock() = token.map(str::to_owned);
    }

    #[must_use]
    pub fn renewals(&self) -> usize {
        *self.books.renewals.lock()
    }

    pub fn refuse(&self, refusal: Option<(u16, Value)>) {
        *self.books.refusal.lock() = refusal;
    }

    pub fn lose_calls(&self, answer: Option<(u16, Value)>) {
        *self.books.lost.lock() = answer;
    }

    pub fn offer(&self, tools: Vec<Value>) {
        *self.books.tools.lock() = tools;
    }

    pub fn answer(&self, tool: &str, answer: Value) {
        self.books.answers.lock().insert(tool.to_owned(), answer);
    }

    #[must_use]
    pub fn calls(&self) -> Vec<Sent> {
        self.books.calls.lock().clone()
    }

    #[must_use]
    pub fn lists(&self) -> usize {
        *self.books.lists.lock()
    }
}

fn bundle(account: &str, session: &str, token: &str) -> AccountAuthBundle {
    let now = Utc::now();
    AccountAuthBundle {
        token_type: "Bearer".into(),
        access_token: token.into(),
        refresh_token: "synthetic-refresh".into(),
        session: Some(AccountSession {
            id: session.into(),
            expires_at: (now + chrono::Duration::minutes(15)).to_rfc3339(),
            refresh_expires_at: (now + chrono::Duration::days(20)).to_rfc3339(),
            ..Default::default()
        }),
        user: Some(AccountUser {
            id: account.into(),
            ..Default::default()
        }),
    }
}

pub struct AccountHome {
    root: tempfile::TempDir,
    base: String,
    _guards: Vec<EnvVarGuard>,
    _lock: TestEnvLock,
}

impl AccountHome {
    #[must_use]
    pub fn new(service: &AccountService) -> Self {
        Self::at(&service.url())
    }

    #[must_use]
    pub fn at(api_base: &str) -> Self {
        let lock = lock_test_env();
        let root = tempfile::tempdir().expect("temporary home");
        let home = root.path().join("home");
        std::fs::create_dir_all(&home).expect("home");
        std::fs::create_dir_all(root.path().join("workspace")).expect("workspace");
        let guards = vec![
            EnvVarGuard::set("CODEWHALE_HOME", &home),
            EnvVarGuard::set("HOME", &home),
            EnvVarGuard::set("USERPROFILE", &home),
            EnvVarGuard::set("CODEWHALE_CONFIG_PATH", home.join("config.toml")),
            EnvVarGuard::set("CODEWHALE_CLOUD_API_BASE", api_base),
            EnvVarGuard::remove("CODEWHALE_API_BASE"),
            EnvVarGuard::remove("CODEWHALE_DEVICE_ENROLLMENT"),
        ];
        Self {
            root,
            base: api_base.to_owned(),
            _guards: guards,
            _lock: lock,
        }
    }

    #[must_use]
    pub fn workspace(&self) -> PathBuf {
        self.root
            .path()
            .join("workspace")
            .canonicalize()
            .expect("workspace")
    }

    #[must_use]
    pub fn mcp_config(&self) -> PathBuf {
        self.root.path().join("home").join("mcp.json")
    }

    #[must_use]
    pub fn config(&self) -> codewhale_runtime::config::Config {
        let mut config = codewhale_runtime::config::Config::default();
        config.mcp_config_path = Some(self.mcp_config().to_string_lossy().into_owned());
        config
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        self.root.path()
    }

    pub fn trust(&self) {
        codewhale_runtime::config::save_workspace_trust(&self.workspace()).expect("trust");
    }

    fn store(&self, profile: Option<&str>) -> AccountSessionStore {
        AccountSessionStore::new(
            secure_account_session_secrets().expect("session storage"),
            profile,
            &self.base,
        )
    }

    pub fn sign_in(&self, token: &str) {
        self.sign_in_as(None, "owner", "session", token);
    }

    pub fn sign_in_as(&self, profile: Option<&str>, account: &str, session: &str, token: &str) {
        self.store(profile)
            .save(bundle(account, session, token))
            .expect("sign in");
    }

    pub fn sign_out(&self) {
        self.store(None).clear().expect("sign out");
    }
}
