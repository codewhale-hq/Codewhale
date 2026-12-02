use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use axum::Json;
use serde_json::{Value, json};
use tokio::io::{AsyncWriteExt, BufReader};
use tokio::task::JoinSet;

const PROBE_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_CONCURRENT_PROBES: usize = 4;
static PROBES: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(MAX_CONCURRENT_PROBES);
const MAX_PROBE_LINE_BYTES: usize = 256 * 1024;
const MAX_TEXT_CHARS: usize = 80;
const MAX_AUTH_METHODS: usize = 8;
const PROBE_REAP_TIMEOUT: Duration = Duration::from_secs(2);
const SILENT_HANDSHAKE: &str = "It did not answer the Agent Client Protocol handshake.";

use codewhale_engine::fleet::agents::{
    AGENTS, AgentQuota, CustomExternalAgent, ExecutorUnavailable, ExternalAgent, QuotaGate,
    QuotaSource, QuotaUnknown, available_direct_cli, below_minimum, cli_version_with_env,
    custom_agents, foreign_command, local_signin_quota, not_installed, preferred_cli, resolve,
    resolve_custom_binary,
};
use codewhale_runtime::process_tree::ProcessTree;
use codewhale_runtime::settings::{AgentSettings, Settings};

#[derive(Debug)]
enum Handshake {
    Answered(Value),
    Refused(String),
    Silent,
}

fn clean(text: &str) -> String {
    text.chars()
        .filter(|ch| !ch.is_control())
        .take(MAX_TEXT_CHARS)
        .collect::<String>()
        .trim()
        .to_string()
}

async fn acp_initialize(path: &Path, args: &[&str], env: &BTreeMap<String, String>) -> Handshake {
    let mut command = foreign_command(path, args);
    command.envs(env);
    #[cfg(unix)]
    command.process_group(0);
    let Ok(mut child) = command.spawn() else {
        return Handshake::Silent;
    };
    let Ok(tree) = ProcessTree::attach_tokio(&child) else {
        return Handshake::Silent;
    };
    let (Some(mut stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        return Handshake::Silent;
    };
    let request = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": 1,
            "clientCapabilities": {
                "fs": { "readTextFile": false, "writeTextFile": false },
                "terminal": false
            },
            "clientInfo": {
                "name": "codewhale",
                "title": "Codewhale",
                "version": env!("CARGO_PKG_VERSION")
            }
        }
    });
    let mut line = request.to_string();
    line.push('\n');
    let mut lines = crate::stdio::BoundedLines::new(BufReader::new(stdout));
    let handshake = tokio::time::timeout(PROBE_TIMEOUT, async {
        if stdin.write_all(line.as_bytes()).await.is_err() || stdin.flush().await.is_err() {
            return Handshake::Silent;
        }
        while let Ok(Some(line)) = lines.next_line().await {
            if line.len() > MAX_PROBE_LINE_BYTES {
                return Handshake::Refused(
                    "It answered the Agent Client Protocol handshake with a line larger than Codewhale reads."
                        .to_string(),
                );
            }
            let Ok(message) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            if message.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
                return Handshake::Refused(
                    "It answered without JSON-RPC 2.0, which the Agent Client Protocol requires."
                        .to_string(),
                );
            }
            if message.get("id") != Some(&json!(1)) {
                continue;
            }
            let Some(result) = message.get("result") else {
                return Handshake::Refused(
                    "It refused the Agent Client Protocol handshake.".to_string(),
                );
            };
            return match result.get("protocolVersion").and_then(Value::as_u64) {
                Some(1) => Handshake::Answered(result.clone()),
                Some(version) => Handshake::Refused(format!(
                    "It speaks Agent Client Protocol version {version}; Codewhale drives version 1."
                )),
                None => Handshake::Refused(
                    "It answered the Agent Client Protocol handshake without a protocol version."
                        .to_string(),
                ),
            };
        }
        Handshake::Silent
    })
    .await
    .unwrap_or(Handshake::Silent);
    drop(stdin);
    drop(tree);
    let _ = child.start_kill();
    let _ = tokio::time::timeout(PROBE_REAP_TIMEOUT, child.wait()).await;
    handshake
}

fn auth_methods(result: &Value) -> Vec<Value> {
    result
        .get("authMethods")
        .and_then(Value::as_array)
        .map(|methods| {
            methods
                .iter()
                .take(MAX_AUTH_METHODS)
                .filter_map(|method| {
                    let id = clean(method.get("id")?.as_str()?);
                    let name = method
                        .get("name")
                        .and_then(Value::as_str)
                        .map_or_else(|| id.clone(), clean);
                    let kind = method
                        .get("type")
                        .and_then(Value::as_str)
                        .map_or("agent", clean_kind);
                    Some(json!({ "id": id, "name": name, "type": kind }))
                })
                .collect()
        })
        .unwrap_or_default()
}

fn clean_kind(kind: &str) -> &'static str {
    if kind == "terminal" {
        "terminal"
    } else {
        "agent"
    }
}

#[derive(Clone, Copy)]
enum Discovery {
    Inventory,
    Selected,
}

impl Discovery {
    async fn native_acp(
        self,
        path: &Path,
        args: &[&str],
        env: &BTreeMap<String, String>,
    ) -> (Option<&'static str>, Option<Value>, Option<String>) {
        if matches!(self, Self::Inventory) {
            return (None, None, None);
        }
        match acp_initialize(path, args, env).await {
            Handshake::Answered(result) => (Some("native"), Some(result), None),
            Handshake::Refused(reason) => (Some("unreachable"), None, Some(reason)),
            Handshake::Silent => (
                Some("unreachable"),
                None,
                Some(SILENT_HANDSHAKE.to_string()),
            ),
        }
    }
}

async fn describe_custom(agent: CustomExternalAgent, discovery: Discovery) -> Value {
    let Some(path) = resolve_custom_binary(&agent.binary).await else {
        return json!({
            "id": agent.id,
            "name": agent.name,
            "state": "not_installed",
            "version": null,
            "acp": null,
            "transport": null,
            "transports": [],
            "auth_methods": [],
            "website": agent.website,
            "min_version": null,
            "upgrade": null,
            "login": null,
            "adapter": null,
            "adapter_installed": false,
            "needs_update": false,
            "runnable": false,
            "depth": null,
            "auth_status": "unknown",
            "custom": true,
            "reason_code": ExecutorUnavailable::NOT_INSTALLED,
            "reason": format!("{} (`{}`) is not installed.", agent.name, agent.binary),
        });
    };
    let _permit = PROBES.acquire().await;
    if agent.transport.as_deref().map(str::trim) == Some("cli") {
        let version = cli_version_with_env(&path, &agent.env).await;
        return json!({
            "id": agent.id,
            "name": agent.name,
            "state": "installed",
            "needs_update": false,
            "min_version": null,
            "upgrade": null,
            "login": null,
            "adapter": null,
            "version": version,
            "acp": null,
            "transport": "cli",
            "transports": ["cli"],
            "auth_methods": [],
            "website": agent.website,
            "adapter_installed": false,
            "runnable": true,
            "depth": "driven",
            "auth_status": codewhale_engine::fleet::agents::sign_in_status(&agent.id),
            "custom": true,
            "reason_code": null,
            "reason": null,
        });
    }
    let arg_refs: Vec<&str> = agent.args.iter().map(String::as_str).collect();
    let (version, (acp, initialized, refusal)) = tokio::join!(
        cli_version_with_env(&path, &agent.env),
        discovery.native_acp(&path, &arg_refs, &agent.env),
    );
    let reported = initialized
        .as_ref()
        .and_then(|result| result.pointer("/agentInfo/version"))
        .and_then(Value::as_str)
        .map(clean);
    let version = version.or(reported);
    let runnable = refusal.is_none();
    let transports: Vec<&'static str> = if runnable { vec!["acp"] } else { Vec::new() };
    let transport = transports.first().copied();
    let reason_code = refusal.as_ref().map(|_| ExecutorUnavailable::NO_ACP);
    json!({
        "id": agent.id,
        "name": agent.name,
        "state": "installed",
        "needs_update": false,
        "min_version": null,
        "upgrade": null,
        "login": null,
        "adapter": null,
        "version": version,
        "acp": acp,
        "transport": transport,
        "transports": transports,
        "auth_methods": initialized.as_ref().map(auth_methods).unwrap_or_default(),
        "website": agent.website,
        "adapter_installed": false,
        "runnable": runnable,
        "depth": if runnable { "driven" } else { "observed" },
        "auth_status": codewhale_engine::fleet::agents::sign_in_status(&agent.id),
        "custom": true,
        "reason_code": reason_code,
        "reason": refusal,
    })
}

async fn describe(agent: &'static ExternalAgent, discovery: Discovery) -> Value {
    let Some(path) = resolve(agent.binary).await else {
        return json!({
            "id": agent.id,
            "name": agent.name,
            "state": "not_installed",
            "version": null,
            "acp": null,
            "transport": null,
            "transports": [],
            "auth_methods": [],
            "website": agent.website,
            "min_version": agent.min_version,
            "upgrade": agent.upgrade,
            "login": agent.login,
            "adapter": agent.adapter,
            "adapter_installed": false,
            "needs_update": false,
            "runnable": false,
            "depth": null,
            "auth_status": "unknown",
            "reason_code": ExecutorUnavailable::NOT_INSTALLED,
            "reason": not_installed(agent).message,
        });
    };
    let env = agent.process_env();
    let _permit = PROBES.acquire().await;
    let ((selected, version), adapter_installed) =
        tokio::join!(preferred_cli(agent, &path, &env), async {
            match agent.adapter_binary {
                Some(binary) => resolve(binary).await.is_some(),
                None => false,
            }
        });
    let (acp, initialized, refusal) = match agent.acp_args {
        Some(args) => discovery.native_acp(&selected, args, &env).await,
        None => (Some("adapter"), None, None),
    };
    let reported = initialized
        .as_ref()
        .and_then(|result| result.pointer("/agentInfo/version"))
        .and_then(Value::as_str)
        .map(clean);
    let version = version.or(reported);
    let needs_update = below_minimum(version.as_deref(), agent.min_version);
    let acp_runnable = match agent.acp_args {
        Some(_) => refusal.is_none(),
        None => adapter_installed,
    };
    let cli_runnable = available_direct_cli(agent);
    let mut transports: Vec<&'static str> = Vec::new();
    if !needs_update {
        if acp_runnable {
            transports.push("acp");
        }
        if cli_runnable {
            transports.push("cli");
        }
    }
    let transport = transports.first().copied();
    let runnable = !needs_update && (acp_runnable || cli_runnable);
    let (reason_code, reason) = if needs_update {
        (
            Some(ExecutorUnavailable::BELOW_MIN_VERSION),
            Some(format!(
                "Version {} is installed; Codewhale needs {} or newer to drive it.",
                version.as_deref().unwrap_or("unknown"),
                agent.min_version.unwrap_or("a newer one")
            )),
        )
    } else if runnable {
        (None, None)
    } else if version.is_none() && agent.min_version.is_some() && acp == Some("unreachable") {
        (
            Some(ExecutorUnavailable::VERSION_UNKNOWN),
            Some(format!(
                "Codewhale could not read its version, so it cannot check the {} minimum. {}",
                agent.min_version.unwrap_or_default(),
                refusal.unwrap_or_else(|| SILENT_HANDSHAKE.to_string())
            )),
        )
    } else if acp == Some("unreachable") {
        (Some(ExecutorUnavailable::NO_ACP), refusal)
    } else if acp == Some("adapter") && !adapter_installed {
        let adapter = agent.adapter.unwrap_or("its ACP adapter");
        (
            Some(ExecutorUnavailable::ADAPTER_MISSING),
            Some(format!(
                "It runs through the ACP adapter {adapter}, which is not installed. Install it with `npm i -g {adapter}`."
            )),
        )
    } else {
        (None, None)
    };
    json!({
        "id": agent.id,
        "name": agent.name,
        "state": "installed",
        "needs_update": needs_update,
        "min_version": agent.min_version,
        "upgrade": agent.upgrade,
        "login": agent.login,
        "adapter": agent.adapter,
        "version": version,
        "acp": acp,
        "transport": transport,
        "transports": transports,
        "auth_methods": initialized.as_ref().map(auth_methods).unwrap_or_default(),
        "website": agent.website,
        "adapter_installed": adapter_installed,
        "runnable": runnable,
        "depth": if runnable { "driven" } else { "observed" },
        "auth_status": codewhale_engine::fleet::agents::sign_in_status(agent.id),
        "reason_code": reason_code,
        "reason": reason,
    })
}

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ExternalAgentDiscoveryRow {
    pub id: String,
    pub name: String,
    pub state: String,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub acp: Option<String>,
    #[serde(default)]
    pub transport: Option<String>,
    #[serde(default)]
    pub transports: Vec<String>,
    #[serde(default)]
    pub website: String,
    #[serde(default)]
    pub min_version: Option<String>,
    #[serde(default)]
    pub upgrade: Option<String>,
    #[serde(default)]
    pub login: Option<String>,
    #[serde(default)]
    pub adapter: Option<String>,
    #[serde(default)]
    pub adapter_installed: bool,
    #[serde(default)]
    pub needs_update: bool,
    #[serde(default)]
    pub runnable: bool,
    #[serde(default)]
    pub custom: bool,
    #[serde(default)]
    pub reason_code: Option<String>,
    #[serde(default)]
    pub reason: Option<String>,
}

pub async fn discover_external_agents() -> Vec<ExternalAgentDiscoveryRow> {
    let Json(value) = list_external_agents().await;
    value
        .get("agents")
        .cloned()
        .and_then(|agents| serde_json::from_value(agents).ok())
        .unwrap_or_default()
}

pub async fn discover_external_agent(id: &str) -> Option<ExternalAgentDiscoveryRow> {
    let id = id.trim();
    if id == codewhale_engine::fleet::agents::FIXTURE_AGENT_ID {
        let agent = codewhale_engine::fleet::agents::find(id)?;
        let row = match codewhale_engine::fleet::agents::launch(id).await {
            Ok(launch) => ExternalAgentDiscoveryRow {
                id: agent.id.to_string(),
                name: agent.name.to_string(),
                state: "installed".to_string(),
                version: None,
                acp: Some("native".to_string()),
                transport: Some(launch.transport.as_str().to_string()),
                transports: vec![launch.transport.as_str().to_string()],
                website: agent.website.to_string(),
                min_version: None,
                upgrade: None,
                login: None,
                adapter: None,
                adapter_installed: false,
                needs_update: false,
                runnable: true,
                custom: false,
                reason_code: None,
                reason: None,
            },
            Err(unavailable) => ExternalAgentDiscoveryRow {
                id: agent.id.to_string(),
                name: agent.name.to_string(),
                state: "not_installed".to_string(),
                version: None,
                acp: None,
                transport: None,
                transports: Vec::new(),
                website: agent.website.to_string(),
                min_version: None,
                upgrade: None,
                login: None,
                adapter: None,
                adapter_installed: false,
                needs_update: false,
                runnable: false,
                custom: false,
                reason_code: Some(unavailable.code.to_string()),
                reason: Some(unavailable.message),
            },
        };
        return Some(row);
    }
    if let Some(agent) = AGENTS.iter().find(|agent| agent.id == id) {
        return serde_json::from_value(describe(agent, Discovery::Selected).await).ok();
    }
    if let Some(custom) = codewhale_engine::fleet::agents::find_custom(id) {
        return serde_json::from_value(describe_custom(custom, Discovery::Selected).await).ok();
    }
    None
}

pub(super) async fn list_external_agents() -> Json<Value> {
    let customs = custom_agents();
    let custom_ids: Vec<String> = customs.iter().map(|c| c.id.clone()).collect();
    let mut tasks = JoinSet::new();
    for agent in AGENTS {
        tasks.spawn(describe(agent, Discovery::Inventory));
    }
    for custom in customs {
        tasks.spawn(describe_custom(custom, Discovery::Inventory));
    }
    let mut found = Vec::with_capacity(AGENTS.len() + custom_ids.len());
    while let Some(result) = tasks.join_next().await {
        if let Ok(entry) = result {
            found.push(entry);
        }
    }
    found.sort_by_key(|entry| {
        let id = entry.get("id").and_then(Value::as_str).unwrap_or_default();
        AGENTS
            .iter()
            .position(|agent| agent.id == id)
            .or_else(|| {
                custom_ids
                    .iter()
                    .position(|cid| cid == id)
                    .map(|idx| AGENTS.len() + idx)
            })
            .unwrap_or(usize::MAX)
    });
    Json(json!({ "agents": found }))
}

fn quota_json(quota: &AgentQuota) -> Value {
    match quota {
        AgentQuota::Known { source, windows } => json!({
            "status": "known",
            "source": source.as_str(),
            "windows": windows
                .iter()
                .map(|window| json!({
                    "name": window.name,
                    "used_percent": window.used_percent,
                    "resets_at": window.resets_at,
                }))
                .collect::<Vec<_>>(),
        }),
        AgentQuota::Unknown(reason) => json!({
            "status": "unknown",
            "reason": reason.as_str(),
        }),
    }
}

async fn agent_quota_report(agents: &AgentSettings) -> Value {
    let mut entries = Vec::with_capacity(AGENTS.len());
    for agent in AGENTS {
        let choice = agents.quota(agent.id);
        let gate = QuotaGate {
            enabled: choice.enabled,
            consented: choice.consented_at.is_some(),
        };
        let quota = local_signin_quota(agent, gate).await;
        entries.push(json!({
            "id": agent.id,
            "name": agent.name,
            "quota": quota_json(&quota),
        }));
    }
    for id in agents
        .quota
        .keys()
        .filter(|id| !AGENTS.iter().any(|agent| agent.id == id.as_str()))
    {
        entries.push(json!({
            "id": id,
            "name": null,
            "quota": quota_json(&AgentQuota::Unknown(QuotaUnknown::UnknownAgent)),
        }));
    }
    json!({
        "default_source": QuotaSource::AgentReported.as_str(),
        "agents": entries,
    })
}

pub(super) async fn get_external_agent_quota() -> Json<Value> {
    #[cfg(any(test, feature = "test-support"))]
    let env_ticket = codewhale_engine::test_support::env_scope_ticket();
    let agents = tokio::task::spawn_blocking(move || {
        #[cfg(any(test, feature = "test-support"))]
        let _membership = codewhale_engine::test_support::join_env_scope(env_ticket);
        Settings::load_read_only()
    })
    .await
    .ok()
    .and_then(Result::ok)
    .map(|settings| settings.agents)
    .unwrap_or_default();
    Json(agent_quota_report(&agents).await)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::time::Instant;

    fn script(dir: &Path, name: &str, body: &str) -> std::path::PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join(name);
        std::fs::write(&path, format!("#!/bin/sh\nread request\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    #[tokio::test]
    async fn selected_agent_passes_registered_env_to_version_and_initialize() {
        let root = tempfile::tempdir().unwrap();
        let path = script(
            root.path(),
            "agent",
            r#"
            test "$AUGMENT_DISABLE_AUTO_UPDATE" = 1 || exit 3
            test "$DROID_DISABLE_AUTO_UPDATE" = true || exit 4
            test "$FACTORY_DROID_AUTO_UPDATE_ENABLED" = false || exit 5
            if [ "$1" = --version ]; then echo "agent 1.2.3"; exit; fi
            test "$1" = acp || exit 6
            echo '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1}}'
        "#,
        );
        let mut env = codewhale_engine::fleet::agents::find("auggie")
            .unwrap()
            .process_env();
        env.extend(
            codewhale_engine::fleet::agents::find("factory-droid")
                .unwrap()
                .process_env(),
        );
        let row = describe_custom(
            CustomExternalAgent {
                id: "local".into(),
                name: "Local".into(),
                binary: path.display().to_string(),
                args: vec!["acp".into()],
                transport: None,
                website: String::new(),
                env,
            },
            Discovery::Selected,
        )
        .await;
        assert_eq!(row["version"], "1.2.3");
        assert_eq!(row["runnable"], true);
        assert_eq!(row["transport"], "acp");
        assert_eq!(row["transports"], json!(["acp"]));
    }

    #[tokio::test]
    async fn listing_only_checks_versions_then_selection_verifies_one_agent() {
        use codewhale_engine::test_support::{EnvVarGuard, lock_test_env};

        let _env = lock_test_env();
        let root = tempfile::tempdir().unwrap();
        let bin = root.path();
        let body = r#"
            echo "$*" >> "$0.calls"
            if [ "$1" = --version ]; then echo 999.0.0; exit; fi
            echo '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1}}'
        "#;
        for agent in AGENTS {
            script(bin, agent.binary, body);
        }
        let custom_path = script(bin, "test-custom", body);
        let custom = json!([{
            "id": "test-custom", "name": "Custom agent", "binary": custom_path, "args": ["acp"]
        }]);
        let _path = EnvVarGuard::set("PATH", bin.to_str().unwrap());
        let _home = EnvVarGuard::set("HOME", bin.to_str().unwrap());
        let _cw_home = EnvVarGuard::set("CODEWHALE_HOME", bin.to_str().unwrap());
        let _custom = EnvVarGuard::set("CODEWHALE_CUSTOM_ACP_AGENTS", &custom.to_string());

        let Json(list) = list_external_agents().await;
        let calls = |id: &str| std::fs::read_to_string(bin.join(format!("{id}.calls"))).unwrap();
        for id in ["opencode", "test-custom"] {
            let row = list["agents"]
                .as_array()
                .unwrap()
                .iter()
                .find(|row| row["id"] == id)
                .unwrap();
            assert_eq!(row["runnable"], true);
            assert_eq!(row["transport"], "acp");
            assert_eq!(row["acp"], Value::Null);
            assert_eq!(row["auth_methods"], json!([]));
            assert_eq!(calls(id), "--version\n");
        }
        for id in ["opencode", "test-custom"] {
            let row = discover_external_agent(id).await.unwrap();
            assert_eq!(row.acp.as_deref(), Some("native"));
            assert_eq!(calls(id).lines().filter(|args| *args == "acp").count(), 1);
        }
    }

    #[tokio::test]
    async fn installed_claude_without_adapter_is_runnable_via_cli_transport() {
        let _env = codewhale_engine::test_support::lock_test_env();
        let root = tempfile::tempdir().unwrap();
        let bin_dir = root.path().join("bin");
        std::fs::create_dir_all(&bin_dir).unwrap();
        let claude_path = bin_dir.join("claude");
        std::fs::write(&claude_path, "#!/bin/sh\necho '2.5.0'\n").unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&claude_path, std::fs::Permissions::from_mode(0o755)).unwrap();
        let _path =
            codewhale_engine::test_support::EnvVarGuard::set("PATH", bin_dir.to_str().unwrap());
        let _home =
            codewhale_engine::test_support::EnvVarGuard::set("HOME", root.path().to_str().unwrap());

        let claude = codewhale_engine::fleet::agents::find("claude").unwrap();
        let row = describe(claude, Discovery::Inventory).await;
        assert_eq!(row["state"], "installed");
        assert_eq!(row["acp"], "adapter");
        assert_eq!(row["adapter"], "@agentclientprotocol/claude-agent-acp");
        assert_eq!(row["adapter_installed"], false);
        assert_eq!(row["runnable"], true);
        assert_eq!(row["depth"], "driven");
        assert_eq!(row["transport"], "cli");
        assert_eq!(row["transports"], json!(["cli"]));
        assert_eq!(row["reason_code"], Value::Null);
        assert_eq!(row["reason"], Value::Null);

        let cli_custom = describe_custom(
            CustomExternalAgent {
                id: "my-cli".into(),
                name: "My CLI".into(),
                binary: claude_path.display().to_string(),
                args: vec!["--flag".into()],
                transport: Some("cli".into()),
                website: String::new(),
                env: BTreeMap::new(),
            },
            Discovery::Inventory,
        )
        .await;
        assert_eq!(cli_custom["runnable"], true);
        assert_eq!(cli_custom["depth"], "driven");
        assert_eq!(cli_custom["transport"], "cli");
        assert_eq!(cli_custom["transports"], json!(["cli"]));
        assert_eq!(cli_custom["reason_code"], Value::Null);
    }

    #[tokio::test]
    async fn handshake_keeps_answered_unsupported_and_silent_agents_distinct() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("agent dir ünï");
        std::fs::create_dir_all(&dir).unwrap();
        let answer = |reply: &str| format!("echo 'log line'; echo '{reply}'; sleep 30");
        let native = script(
            &dir,
            "native",
            &answer(
                r#"{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1,"agentInfo":{"version":"2.0.0"},"authMethods":[{"id":"login","name":"Log in","type":"terminal"}]}}"#,
            ),
        );
        let Handshake::Answered(result) = acp_initialize(&native, &["acp"], &BTreeMap::new()).await
        else {
            panic!("a v1 answer must count as native ACP");
        };
        assert_eq!(auth_methods(&result)[0]["type"], "terminal");

        let cases = [
            (
                r#"{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":2}}"#,
                "It speaks Agent Client Protocol version 2; Codewhale drives version 1.",
            ),
            (
                r#"{"id":1,"result":{"protocolVersion":1}}"#,
                "It answered without JSON-RPC 2.0, which the Agent Client Protocol requires.",
            ),
            (
                r#"{"jsonrpc":"2.0","id":1,"error":{"code":-32601,"message":"no"}}"#,
                "It refused the Agent Client Protocol handshake.",
            ),
        ];
        for (index, (reply, expected)) in cases.into_iter().enumerate() {
            let agent = script(&dir, &format!("refusing {index}"), &answer(reply));
            match acp_initialize(&agent, &[], &BTreeMap::new()).await {
                Handshake::Refused(reason) => assert_eq!(reason, expected),
                other => panic!("{reply}: {other:?}"),
            }
        }
    }

    #[tokio::test]
    async fn silent_handshake_is_bounded_and_kills_the_agent_tree() {
        let root = tempfile::tempdir().unwrap();
        let pid_file = root.path().join("grandchild.pid");
        let silent = script(
            root.path(),
            "silent",
            &format!("sleep 300 & echo $! > '{}'; sleep 300", pid_file.display()),
        );
        let started = Instant::now();
        assert!(matches!(
            acp_initialize(&silent, &[], &BTreeMap::new()).await,
            Handshake::Silent
        ));
        assert!(started.elapsed() < PROBE_TIMEOUT + PROBE_REAP_TIMEOUT + Duration::from_secs(2));
        let grandchild =
            codewhale_runtime::process_tree::read_pid_file(&pid_file, Duration::from_secs(5));
        assert!(codewhale_runtime::process_tree::wait_for_pid_exit(
            grandchild,
            Duration::from_secs(5)
        ));
    }
}
