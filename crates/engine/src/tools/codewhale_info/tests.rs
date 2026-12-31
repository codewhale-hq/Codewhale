use super::*;
use crate::provider_lake::{LiveSnapshotLock, clear_live_snapshot, lock_live_snapshot};
use crate::test_support::{EnvVarGuard, SealedHome};
use std::sync::Arc;

const KEY: &str = "sk-go-fixture-4f1c9a7e2b";
const CUSTOM_KEY: &str = "custom-fixture-8d3e6f";
const HY: &str = "openrouter/tencent/hy4.1-flash";

struct Fixture {
    context: ToolContext,
    _env: Vec<EnvVarGuard>,
    _live: LiveSnapshotLock,
    _home: SealedHome,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        clear_live_snapshot();
        crate::models_dev_live::reset_status_for_test();
    }
}

impl Fixture {
    fn new(openrouter_key: Option<&str>) -> Self {
        let home = SealedHome::new();
        let live = lock_live_snapshot();
        clear_live_snapshot();
        crate::models_dev_live::reset_status_for_test();
        let list = home.home().join("models.json");
        std::fs::write(
            &list,
            json!({
                "models": {},
                "providers": {
                    "openrouter": {"id": "openrouter", "models": {
                        "tencent/hy4.1-flash": {
                            "id": "tencent/hy4.1-flash", "name": "Hy4.1 Flash", "tool_call": true,
                            "limit": {"context": 262_144, "output": 32_768},
                            "cost": {"input": 0.05, "output": 0.2}
                        },
                        "tencent/hy4.1-pro": {"id": "tencent/hy4.1-pro", "name": "Hy4.1 Pro"}
                    }},
                    "fixture-cloud": {"id": "fixture-cloud", "models": {
                        "hy4.1-flash": {"id": "hy4.1-flash", "name": "Hy4.1 Flash"}
                    }}
                }
            })
            .to_string(),
        )
        .unwrap();
        let env = vec![
            EnvVarGuard::remove("OPENROUTER_API_KEY"),
            EnvVarGuard::remove(crate::models_dev_live::ENV_MODELS_DEV_URL),
            EnvVarGuard::set(crate::models_dev_live::ENV_MODELS_DEV_PATH, &list),
        ];
        let openrouter = openrouter_key
            .map(|key| format!("[providers.openrouter]\napi_key = \"{key}\"\n"))
            .unwrap_or_default();
        let config: Config = toml::from_str(&format!(
            "provider = \"opencode-go\"\n[providers.opencode_go]\napi_key = \"{KEY}\"\n\
             [providers.lab-host]\nkind = \"openai-compatible\"\n\
             base_url = \"https://user:{CUSTOM_KEY}@lab.invalid/v1\"\n\
             api_key = \"{CUSTOM_KEY}\"\nmodel = \"lab-one\"\n{openrouter}"
        ))
        .unwrap();
        let workspace = home.home().join("repo");
        std::fs::create_dir_all(&workspace).unwrap();
        let mut context = ToolContext::new(workspace);
        context.install_session = Some(Arc::new(InstallSession {
            route: Some(SessionRoute {
                model: "glm-5".into(),
                auto_model: false,
                mode: AppMode::Plan,
            }),
            config,
        }));
        Self {
            context,
            _env: env,
            _live: live,
            _home: home,
        }
    }

    async fn text(&self, input: Value) -> String {
        CodewhaleInfoTool
            .execute(input, &self.context)
            .await
            .unwrap()
            .content
    }

    async fn call(&self, input: Value) -> Value {
        serde_json::from_str(&self.text(input).await).unwrap()
    }
}

fn row<'a>(rows: &'a Value, key: &str, value: &str) -> &'a Value {
    rows.as_array()
        .unwrap()
        .iter()
        .find(|row| row[key] == value)
        .unwrap_or_else(|| panic!("no {key}={value} in {rows}"))
}

#[tokio::test]
async fn no_action_returns_any_configured_key() {
    let fixture = Fixture::new(Some("sk-or-fixture-77aa"));
    for input in [
        json!({"action": "overview"}),
        json!({"action": "providers"}),
        json!({"action": "models", "query": "hy4.1"}),
        json!({"action": "models", "provider": "lab-host"}),
        json!({"action": "agent_routes"}),
        json!({"action": "docs", "query": "providers"}),
    ] {
        let text = fixture.text(input.clone()).await;
        for secret in [KEY, CUSTOM_KEY, "sk-or-fixture-77aa"] {
            assert!(!text.contains(secret), "{input} leaked {secret}");
        }
    }
    let answer = fixture.call(json!({"action": "providers"})).await;
    let go = row(&answer["providers"], "id", "opencode-go");
    assert_eq!(go["active"], true);
    assert_eq!(go["credential_present"], true);
    assert_eq!(go["usable"], true);
    assert_eq!(
        row(&answer["providers"], "id", "lab-host")["credential_present"],
        true
    );
}

#[tokio::test]
async fn models_search_finds_a_provider_row_and_says_it_cannot_be_routed_without_a_key() {
    let fixture = Fixture::new(None);
    let answer = fixture
        .call(json!({"action": "models", "query": "hy4.1 flash"}))
        .await;
    assert_eq!(answer["result"]["total"], 2, "{answer}");
    let hy = row(&answer["result"]["models"], "id", HY);
    assert_eq!(hy["provider"], "openrouter");
    assert_eq!(hy["model"], "tencent/hy4.1-flash");
    assert_eq!(hy["price"]["input_per_million"], 0.05);
    assert_eq!(hy["context_window"], 262_144);
    assert_eq!(hy["max_output_tokens"], 32_768);
    assert_eq!(hy["tool_support"], true);
    assert_eq!(hy["routable"], false);
    assert_eq!(hy["route_status"], "provider has no credential");
    let served = row(&answer["result"]["served_by"], "id", "openrouter");
    assert_eq!(served["usable"], false);
    assert!(
        answer["usable_providers"]
            .as_array()
            .unwrap()
            .contains(&json!("opencode-go"))
    );
    assert_eq!(answer["model_list"]["source"], "file");
    let other = row(&answer["result"]["models"], "provider", "fixture-cloud");
    assert_eq!(other["routable"], false);
}

#[tokio::test]
async fn a_credential_makes_the_same_row_routable_and_first() {
    let fixture = Fixture::new(Some("sk-or-fixture-77aa"));
    let answer = fixture
        .call(json!({"action": "models", "query": "hy4.1-flash"}))
        .await;
    let first = &answer["result"]["models"][0];
    assert_eq!(first["id"], HY);
    assert_eq!(first["routable"], true, "{first}");
}

#[tokio::test]
async fn model_pages_continue_and_match_the_command_line_rows() {
    let fixture = Fixture::new(None);
    let first = fixture
        .call(json!({"action": "models", "query": "hy4.1", "limit": 1}))
        .await;
    assert_eq!(first["result"]["next_offset"], 1);
    let all = fixture
        .call(json!({"action": "models", "query": "hy4.1", "limit": 100}))
        .await;
    assert_eq!(all["result"]["total"], 3);
    let session = fixture.context.install_session.as_ref().unwrap();
    let command = crate::provider_lake::searched_model_rows(&session.config, "hy4.1", None).await;
    assert_eq!(
        serde_json::to_value(command).unwrap(),
        all["result"]["models"]
    );
}

#[tokio::test]
async fn overview_and_agent_routes_describe_the_session() {
    let fixture = Fixture::new(None);
    let overview = fixture.call(json!({"action": "overview"})).await;
    assert_eq!(overview["session"]["provider"], "opencode-go");
    assert_eq!(overview["session"]["model"], "glm-5");
    assert_eq!(overview["session"]["mode"], "plan");
    assert_eq!(overview["session"]["permissions"], "ask");
    assert!(overview["counts"]["models"].as_u64().unwrap() >= 3);

    let routes = fixture.call(json!({"action": "agent_routes"})).await;
    assert_eq!(routes["session_route"]["provider"], "opencode-go");
    let task_model = routes["task_model"].as_str().unwrap();
    for part in [
        "No Fleet is selected",
        "exact provider/model",
        "credential present",
        "paid work",
    ] {
        assert!(task_model.contains(part), "missing {part}: {task_model}");
    }
    assert!(
        routes["usable_providers"]
            .as_array()
            .unwrap()
            .contains(&json!("opencode-go"))
    );
    assert_eq!(routes["fleet_routes"], json!([]));

    crate::fleet::members::add_fleet_model(
        &fixture.context.workspace,
        "openrouter",
        "tencent/hy4.1-flash",
        &["scout".to_string()],
    )
    .unwrap();
    let routes = fixture.call(json!({"action": "agent_routes"})).await;
    let hy = &routes["fleet_routes"][0];
    assert_eq!(hy["selector"]["model"], HY);
    assert_eq!(hy["routable"], false);
    assert!(
        routes["task_model"]
            .as_str()
            .unwrap()
            .contains("fleet_routes")
    );
}

#[tokio::test]
async fn unusable_requests_name_what_is_missing() {
    let context = ToolContext::new(std::env::temp_dir());
    for (input, expected) in [
        (json!({}), "`action` must be one of"),
        (json!({"action": "models"}), "needs a `query`"),
        (json!({"action": "docs"}), "needs a `query`"),
        (json!({"action": "models", "query": 4}), "must be a string"),
        (json!({"action": "providers"}), "install configuration"),
    ] {
        let error = CodewhaleInfoTool
            .execute(input, &context)
            .await
            .unwrap_err();
        assert!(error.to_string().contains(expected), "{error}");
    }
}
