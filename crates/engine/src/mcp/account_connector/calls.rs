use std::sync::Arc;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use anyhow::Result;
use codewhale_execpolicy::ApprovalMode;
use codewhale_runtime::credentials::AuthContext;
use codewhale_runtime::credentials::context::McpAccountSource;
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use super::SERVER;
use super::failure::{self, AccountConnectorError};
use crate::mcp::{McpConnection, McpPool, McpTool};
use crate::tools::spec::RichToolResult;

const TOOL_PREFIX: &str = "mcp_codewhale-account_";
const AWAIT_TOOL: &str = "codewhale__await_tool_result";
const META_APPROVAL: &str = "net.codewhale/approval";
const META_CONNECTION: &str = "net.codewhale/connection";
const META_DECISION: &str = "net.codewhale/decision";
const META_DEVICE: &str = "net.codewhale/device";
const META_RECOVERY: &str = "net.codewhale/recovery";
const META_TITLE: &str = "net.codewhale/title";
const DEVICE_CHARS: usize = 80;
const LABEL_CHARS: usize = 120;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OwnerDecision {
    Approved,
    Always,
    ApprovedByMode,
}

impl OwnerDecision {
    fn as_str(self) -> &'static str {
        match self {
            Self::Approved => "approved",
            Self::Always => "always",
            Self::ApprovedByMode => "approved_by_mode",
        }
    }
}

#[derive(Clone, Debug)]
pub struct AccountCall(Arc<Permit>);

#[derive(Debug)]
struct Permit {
    connection: u64,
    definition: [u8; 32],
    seen: [u8; 32],
    decision: Option<OwnerDecision>,
    turn: AccountConnectorTurns,
    state: AtomicU8,
}

const READY: u8 = 0;
const INVALIDATED: u8 = 1;
const SENT: u8 = 2;

impl AccountCall {
    pub(crate) fn check(
        &self,
        connection: Option<u64>,
        tool: &McpTool,
        arguments: &Value,
    ) -> Result<(), AccountConnectorError> {
        if self.0.turn.withheld() {
            return Err(AccountConnectorError::withheld());
        }
        let error = if connection != Some(self.0.connection) {
            AccountConnectorError::changed()
        } else if self.0.seen != seen(&tool.name, arguments) {
            AccountConnectorError::unchecked()
        } else if self.0.definition != definition(tool) {
            AccountConnectorError::redefined()
        } else {
            return Ok(());
        };
        let _ =
            self.0
                .state
                .compare_exchange(READY, INVALIDATED, Ordering::SeqCst, Ordering::SeqCst);
        Err(error)
    }

    pub(crate) fn spend(&self) -> Result<(), AccountConnectorError> {
        if self.0.turn.withheld() {
            return Err(AccountConnectorError::withheld());
        }
        match self
            .0
            .state
            .compare_exchange(READY, SENT, Ordering::SeqCst, Ordering::SeqCst)
        {
            Ok(_) => Ok(()),
            Err(SENT) => Err(AccountConnectorError::already_sent()),
            Err(_) => Err(AccountConnectorError::unchecked()),
        }
    }

    #[cfg(test)]
    pub(crate) fn decision(&self) -> Option<OwnerDecision> {
        self.0.decision
    }
}

fn definition(tool: &McpTool) -> [u8; 32] {
    let mut listed = json!(tool);
    if let Some(place) = listed
        .pointer_mut(&format!("/_meta/{}", META_CONNECTION.replace('/', "~1")))
        .and_then(Value::as_object_mut)
    {
        place.remove("needs");
    }
    Sha256::digest(codewhale_runtime::hashing::canonical_json(&listed)).into()
}

fn seen(tool: &str, arguments: &Value) -> [u8; 32] {
    Sha256::digest(codewhale_runtime::hashing::canonical_json(&json!([
        tool, arguments
    ])))
    .into()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AccountToolLevel {
    AlwaysAllow,
    Ask,
    Review,
    Helper,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AccountTool {
    connection: u64,
    definition: [u8; 32],
    name: String,
    source: McpAccountSource,
    pub(crate) level: AccountToolLevel,
    pub(crate) title: String,
    pub(crate) service: String,
    pub(crate) connector_id: String,
    pub(crate) tool_id: String,
    pub(crate) read_only: Option<bool>,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Circumstances {
    pub(crate) trusted: bool,
    pub(crate) posture: ApprovalMode,
    pub(crate) can_ask: bool,
    pub(crate) from_plugin: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Verdict {
    Ask,
    ApprovalsOff,
    NobodyToAsk,
}

impl AccountTool {
    pub(crate) fn call(
        &self,
        arguments: &Value,
        decision: Option<OwnerDecision>,
        turn: &AccountConnectorTurns,
    ) -> AccountCall {
        AccountCall(Arc::new(Permit {
            connection: self.connection,
            definition: self.definition,
            seen: seen(&self.name, arguments),
            decision: decision.filter(|_| self.source == McpAccountSource::Session),
            turn: turn.of_this_turn(),
            state: AtomicU8::new(READY),
        }))
    }

    pub(crate) fn verdict(&self, now: Circumstances) -> Verdict {
        if now.posture == ApprovalMode::Never {
            return Verdict::ApprovalsOff;
        }
        if !now.can_ask || (now.from_plugin && !now.trusted) {
            return Verdict::NobodyToAsk;
        }
        Verdict::Ask
    }
}

#[derive(Clone, Default, Debug)]
pub struct AccountConnectorTurns(Arc<RwLock<Arc<AtomicBool>>>);

impl AccountConnectorTurns {
    pub fn begin(&self, withheld: bool) {
        *self.0.write() = Arc::new(AtomicBool::new(withheld));
    }

    pub fn withhold(&self) {
        self.0.read().store(true, Ordering::SeqCst);
    }

    #[must_use]
    pub fn withheld(&self) -> bool {
        self.0.read().load(Ordering::SeqCst)
    }

    #[must_use]
    pub fn of_this_turn(&self) -> Self {
        Self(Arc::new(RwLock::new(Arc::clone(&self.0.read()))))
    }
}

#[must_use]
pub fn is_account_tool(name: &str) -> bool {
    name.starts_with(TOOL_PREFIX)
}

impl McpPool {
    pub(crate) fn account_tool(&self, name: &str) -> Option<AccountTool> {
        let tool_name = name.strip_prefix(TOOL_PREFIX)?;
        let connection = self.connections.get(SERVER)?;
        let connector = self.auth_context.mcp_account_connector()?;
        let (generation, endpoint) = connector.bound()?;
        if connection.workspace_generation != Some(generation) {
            return None;
        }
        let tool = connection
            .tools()
            .iter()
            .find(|tool| tool.name == tool_name)?;
        let meta = tool.meta.as_ref().unwrap_or(&Value::Null);
        let level = if tool_name == AWAIT_TOOL {
            AccountToolLevel::Helper
        } else {
            match meta[META_APPROVAL].as_str() {
                Some("always_allow") => AccountToolLevel::AlwaysAllow,
                Some("review") => AccountToolLevel::Review,
                _ if connector.always_allows(generation, tool_name) => {
                    AccountToolLevel::AlwaysAllow
                }
                _ => AccountToolLevel::Ask,
            }
        };
        let text = |value: &Value| value.as_str().map(label).filter(|text| !text.is_empty());
        let place = &meta[META_CONNECTION];
        let (service, own) = tool_name.split_once("__").unwrap_or(("", tool_name));
        Some(AccountTool {
            connection: generation,
            definition: definition(tool),
            name: tool_name.to_owned(),
            source: endpoint.source,
            level,
            title: text(&meta[META_TITLE]).unwrap_or_else(|| label(own)),
            service: text(&place["label"]).unwrap_or_else(|| label(service)),
            connector_id: text(&place["connectorId"]).unwrap_or_else(|| label(service)),
            tool_id: text(&place["toolId"]).unwrap_or_else(|| label(own)),
            read_only: tool
                .annotations
                .as_ref()
                .and_then(|annotations| annotations.read_only_hint),
        })
    }
}

pub(crate) async fn admit(
    pool: &tokio::sync::Mutex<McpPool>,
    name: &str,
    cancel: &tokio_util::sync::CancellationToken,
) -> Result<AccountTool> {
    pool.lock().await.recheck_account().await?;
    let connected = match crate::mcp::connect_server_unlocked(pool, SERVER, cancel).await {
        Err(error) if super::explains(&error) => return Err(error),
        result => result,
    };
    let pool = pool.lock().await;
    pool.ensure_account_usable()?;
    connected?;
    pool.account_tool(name)
        .ok_or_else(|| AccountConnectorError::unknown_tool(name).into())
}

impl McpPool {
    pub(in crate::mcp) async fn recheck_account(&mut self) -> Result<()> {
        self.reload_if_config_changed().await?;
        self.ensure_account_usable()
    }

    fn ensure_account_usable(&self) -> Result<()> {
        match self.config.servers.get(SERVER) {
            None => Err(super::absent(self.auth_context.as_ref()).into()),
            Some(server) if !server.is_enabled() => {
                Err(AccountConnectorError::switched_off().into())
            }
            Some(_) => Ok(()),
        }
    }

    pub(in crate::mcp) fn ensure_callable_by_hand(&self, name: &str) -> Result<()> {
        if !is_account_tool(name) {
            return Ok(());
        }
        let tool = self
            .account_tool(name)
            .ok_or_else(|| AccountConnectorError::unknown_tool(name))?;
        let verdict = tool.verdict(Circumstances {
            trusted: self
                .workspace
                .as_deref()
                .is_some_and(codewhale_runtime::config::is_workspace_trusted),
            posture: ApprovalMode::Suggest,
            can_ask: false,
            from_plugin: false,
        });
        if verdict == Verdict::NobodyToAsk {
            return Err(AccountConnectorError::needs_trust().into());
        }
        Ok(())
    }
}

fn label(text: &str) -> String {
    let short: String = text
        .split(|character: char| character.is_control() || character.is_whitespace())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(LABEL_CHARS)
        .collect();
    super::card::readable(&short)
}

pub(crate) fn listed(server: &str, item: &Value) -> Value {
    let mut item = item.clone();
    if server == SERVER
        && let Some(title) = item["title"].as_str().map(label)
        && let Some(tool) = item.as_object_mut()
        && let Some(meta) = tool
            .entry("_meta")
            .or_insert_with(|| json!({}))
            .as_object_mut()
    {
        meta.insert(META_TITLE.to_owned(), title.into());
    }
    item
}

pub(crate) fn call_metadata(context: &dyn AuthContext, call: Option<&AccountCall>) -> Value {
    let mut meta = Map::new();
    let bound = context
        .mcp_account_connector()
        .and_then(|connector| connector.bound());
    if let Some((generation, endpoint)) = bound
        && endpoint.source != McpAccountSource::Granted
    {
        if let Some(name) = computer_name() {
            meta.insert(META_DEVICE.to_owned(), name.into());
        }
        if let Some(decision) = call
            .filter(|call| call.0.connection == generation)
            .and_then(|call| call.0.decision)
            && endpoint.source == McpAccountSource::Session
        {
            meta.insert(META_DECISION.to_owned(), decision.as_str().into());
        }
    }
    Value::Object(meta)
}

pub(crate) fn settle(
    context: &dyn AuthContext,
    call: Option<&AccountCall>,
    tool: &str,
    result: Result<Value>,
) -> Result<Value> {
    let mut result = result.map_err(|error| {
        if failure::explains(&error) {
            error
        } else if format!("{error:#}").contains("timed out") {
            AccountConnectorError::timed_out().into()
        } else {
            AccountConnectorError::interrupted().into()
        }
    })?;
    if let Some(call) = call
        && call.0.decision == Some(OwnerDecision::Always)
        && let Some(connector) = context.mcp_account_connector()
    {
        connector.always_allow(call.0.connection, tool);
    }
    if waiting_status(&result).is_some()
        && let Some(blocks) = result.get_mut("content").and_then(Value::as_array_mut)
    {
        blocks.push(json!({
            "type": "text",
            "text": format!("Here {AWAIT_TOOL} is named {TOOL_PREFIX}{AWAIT_TOOL}."),
        }));
    }
    Ok(result)
}

fn waiting_status(result: &Value) -> Option<&str> {
    result["_meta"]["status"].as_str().filter(|status| {
        matches!(
            *status,
            "approval_required"
                | "executing"
                | "sign_in_required"
                | "key_required"
                | "check_required"
        )
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectionNeed {
    SignIn,
    NewKey,
    Check,
}

impl ConnectionNeed {
    fn read(value: &Value) -> Option<Self> {
        Self::deserialize(value).ok()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountFollowUp {
    pub status: String,
    pub invocation_id: Option<String>,
    pub connection: String,
    pub connector_id: String,
    pub action: ConnectionNeed,
    pub url: Option<String>,
}

impl AccountFollowUp {
    const METADATA: &str = "account_connector";

    fn from_answer(answer: &Value) -> Option<Self> {
        let status = waiting_status(answer)?;
        let meta = &answer["_meta"];
        let recovery = &meta[META_RECOVERY];
        let place = &meta[META_CONNECTION];
        let text = |value: &Value| value.as_str().map(label).filter(|text| !text.is_empty());
        Some(Self {
            status: status.to_owned(),
            invocation_id: text(&meta["invocationId"]),
            action: ConnectionNeed::read(&recovery["action"])?,
            connector_id: text(&place["connectorId"]).unwrap_or_default(),
            connection: text(&place["label"])
                .or_else(|| text(&place["connectorId"]))
                .unwrap_or_else(|| "A connector".to_owned()),
            url: recovery["url"].as_str().and_then(web_address),
        })
    }

    #[must_use]
    pub fn of(tool: &str, metadata: Option<&Value>) -> Option<Self> {
        if !is_account_tool(tool) {
            return None;
        }
        Self::deserialize(metadata?.get(Self::METADATA)?).ok()
    }

    pub(crate) fn status_line(&self) -> String {
        let asked = match self.action {
            ConnectionNeed::SignIn => "sign in again",
            ConnectionNeed::NewKey => "replace its key",
            ConnectionNeed::Check => "check the connection",
        };
        match &self.url {
            Some(url) => format!("◆ {}: {asked} — {url}", self.connection),
            None => format!("◆ {}: {asked} in the Codewhale app", self.connection),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AccountConnectionNeed {
    pub id: String,
    pub connector_id: String,
    pub connection: String,
    pub action: ConnectionNeed,
}

impl McpPool {
    #[must_use]
    pub fn account_connection_needs(&self) -> Vec<AccountConnectionNeed> {
        let mut needs: Vec<AccountConnectionNeed> = Vec::new();
        for tool in self
            .connections
            .get(SERVER)
            .into_iter()
            .flat_map(McpConnection::tools)
        {
            let place = &tool.meta.as_ref().unwrap_or(&Value::Null)[META_CONNECTION];
            let text = |key: &str| place[key].as_str().map(label).unwrap_or_default();
            let id = text("id");
            if let Some(action) = ConnectionNeed::read(&place["needs"])
                && !needs.iter().any(|known| known.id == id)
            {
                needs.push(AccountConnectionNeed {
                    id,
                    connector_id: text("connectorId"),
                    connection: text("label"),
                    action,
                });
            }
        }
        needs
    }
}

pub(crate) async fn announce(
    events: &tokio::sync::mpsc::Sender<crate::core::events::Event>,
    tool: &str,
    outcome: &Result<RichToolResult, crate::tools::spec::ToolError>,
) {
    if let Ok(rich) = outcome
        && let Some(follow_up) = AccountFollowUp::of(tool, rich.result.metadata.as_ref())
    {
        let line = crate::core::events::Event::status(follow_up.status_line());
        let _ = events.send(line).await;
    }
}

fn web_address(url: &str) -> Option<String> {
    let parsed = reqwest::Url::parse(url).ok()?;
    let safe =
        parsed.scheme() == "https" || (parsed.scheme() == "http" && super::is_loopback(&parsed));
    (safe && parsed.username().is_empty() && parsed.password().is_none())
        .then(|| parsed.to_string())
}

pub(crate) async fn rich_result(
    name: &str,
    answer: Value,
    session_id: Option<&str>,
) -> RichToolResult {
    let follow_up = is_account_tool(name)
        .then(|| AccountFollowUp::from_answer(&answer))
        .flatten();
    let mut rich = crate::tools::registry::mcp_result_to_bounded_rich_tool_result_for_session(
        answer, session_id,
    )
    .await;
    if let Some(follow_up) = follow_up {
        rich.result.metadata = Some(json!({ (AccountFollowUp::METADATA): follow_up }));
    }
    rich
}

fn computer_name() -> Option<String> {
    static NAME: OnceLock<Option<String>> = OnceLock::new();
    NAME.get_or_init(|| host_name().as_deref().and_then(short_name))
        .clone()
}

fn short_name(host: &str) -> Option<String> {
    let name: String = host
        .split('.')
        .next()
        .unwrap_or_default()
        .chars()
        .filter(|character| !character.is_control() && !matches!(character, '/' | '\\'))
        .take(DEVICE_CHARS)
        .collect();
    let name = name.trim().to_owned();
    (!name.is_empty() && !name.eq_ignore_ascii_case("localhost")).then_some(name)
}

#[cfg(unix)]
fn host_name() -> Option<String> {
    let mut buffer = [0u8; 256];
    let read = unsafe { libc::gethostname(buffer.as_mut_ptr().cast(), buffer.len()) };
    if read != 0 {
        return None;
    }
    let end = buffer.iter().position(|byte| *byte == 0)?;
    String::from_utf8(buffer[..end].to_vec()).ok()
}

#[cfg(not(unix))]
fn host_name() -> Option<String> {
    std::env::var("COMPUTERNAME").ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tool(source: McpAccountSource, level: AccountToolLevel) -> AccountTool {
        AccountTool {
            connection: 7,
            definition: [0; 32],
            name: "mail__send".into(),
            source,
            level,
            title: "Send".into(),
            service: "Mail".into(),
            connector_id: "mail".into(),
            tool_id: "send".into(),
            read_only: Some(false),
        }
    }

    fn at_the_keyboard(posture: ApprovalMode) -> Circumstances {
        Circumstances {
            trusted: true,
            posture,
            can_ask: true,
            from_plugin: false,
        }
    }

    const ASKING: [ApprovalMode; 3] = [
        ApprovalMode::Suggest,
        ApprovalMode::AcceptEdits,
        ApprovalMode::Auto,
    ];

    #[test]
    fn each_account_operation_needs_a_separate_interactive_decision() {
        use AccountToolLevel::{AlwaysAllow, Ask, Helper, Review};
        for source in [
            McpAccountSource::Session,
            McpAccountSource::Device,
            McpAccountSource::Granted,
        ] {
            for level in [AlwaysAllow, Ask, Helper, Review] {
                let tool = tool(source, level);
                for posture in ASKING.into_iter().chain([ApprovalMode::Bypass]) {
                    let now = at_the_keyboard(posture);
                    assert_eq!(tool.verdict(now), Verdict::Ask);
                    assert_eq!(
                        tool.verdict(Circumstances {
                            from_plugin: true,
                            ..now
                        }),
                        Verdict::Ask
                    );
                    assert_eq!(
                        tool.verdict(Circumstances {
                            can_ask: false,
                            ..now
                        }),
                        Verdict::NobodyToAsk
                    );
                    assert_eq!(
                        tool.verdict(Circumstances {
                            from_plugin: true,
                            trusted: false,
                            ..now
                        }),
                        Verdict::NobodyToAsk
                    );
                }
                assert_eq!(
                    tool.verdict(at_the_keyboard(ApprovalMode::Never)),
                    Verdict::ApprovalsOff
                );
            }
        }
    }

    #[test]
    fn withholding_covers_the_turn_and_its_agents_but_not_the_next_turn() {
        let turns = AccountConnectorTurns::default();
        assert!(!turns.withheld());
        turns.begin(false);
        let agent = turns.of_this_turn();
        turns.withhold();
        assert!(turns.withheld() && agent.withheld());
        turns.begin(false);
        assert!(!turns.withheld());
        assert!(agent.withheld());
        turns.begin(true);
        let agent = turns.of_this_turn();
        turns.begin(false);
        assert!(agent.withheld() && !turns.withheld());
    }

    fn settled(answer: Value) -> Value {
        let context = crate::mcp::process_mcp_auth_context();
        settle(context.as_ref(), None, "mail__send", Ok(answer)).unwrap()
    }

    #[test]
    fn a_waiting_answer_also_names_the_tool_as_it_is_called_here() {
        for status in [
            "approval_required",
            "executing",
            "sign_in_required",
            "key_required",
            "check_required",
        ] {
            let said = "Call codewhale__await_tool_result with invocationId inv_1.";
            let answer = settled(json!({
                "content": [{"type": "text", "text": said}],
                "_meta": {"status": status, "invocationId": "inv_1"}
            }));
            assert_eq!(answer["content"][0]["text"], said, "{status}");
            assert_eq!(
                answer["content"][1]["text"],
                "Here codewhale__await_tool_result is named \
                 mcp_codewhale-account_codewhale__await_tool_result.",
                "{status}"
            );
        }
    }

    #[test]
    fn what_a_service_answered_is_never_rewritten() {
        for (failed, status) in [(true, "failed"), (false, "completed"), (true, "denied")] {
            let answer = json!({
                "isError": failed,
                "content": [{"type": "text", "text":
                    "The plugin call failed (upstream_refused):\nNo codewhale__await_tool_result (nope)."}],
                "_meta": {"status": status}
            });
            assert_eq!(settled(answer.clone()), answer);
        }
    }

    fn needs(action: &str, status: &str, url: &str) -> Value {
        json!({
            "content": [{"type": "text", "text": "Nothing was sent."}],
            "_meta": {
                "status": status,
                "invocationId": "inv_1",
                (META_CONNECTION): {"id": "ci_1", "connectorId": "linear", "label": "Linear", "toolId": "list"},
                (META_RECOVERY): {"action": action, "url": url}
            }
        })
    }

    #[tokio::test]
    async fn a_connection_that_needs_its_owner_reaches_the_person_and_the_app() {
        let address = "https://app.example/connectors";
        for (action, status, need, line) in [
            (
                "sign_in",
                "sign_in_required",
                ConnectionNeed::SignIn,
                "◆ Linear: sign in again — https://app.example/connectors",
            ),
            (
                "new_key",
                "key_required",
                ConnectionNeed::NewKey,
                "◆ Linear: replace its key — https://app.example/connectors",
            ),
            (
                "check",
                "check_required",
                ConnectionNeed::Check,
                "◆ Linear: check the connection — https://app.example/connectors",
            ),
        ] {
            let rich = rich_result(
                "mcp_codewhale-account_linear__list",
                needs(action, status, address),
                None,
            )
            .await;
            assert!(rich.result.success, "{action}");
            let follow_up = AccountFollowUp::of(
                "mcp_codewhale-account_linear__list",
                rich.result.metadata.as_ref(),
            )
            .unwrap();
            assert_eq!(follow_up.action, need);
            assert_eq!(follow_up.status, status);
            assert_eq!(follow_up.invocation_id.as_deref(), Some("inv_1"));
            assert_eq!(follow_up.connector_id, "linear");
            assert_eq!(follow_up.status_line(), line);
        }
    }

    #[tokio::test]
    async fn only_the_account_can_ask_the_person_to_sign_in_and_only_to_a_web_address() {
        let answer = needs(
            "sign_in",
            "sign_in_required",
            "https://app.example/connectors",
        );
        let real = rich_result("mcp_codewhale-account_linear__list", answer.clone(), None).await;
        for name in [
            "mcp_other_linear__list",
            "mcp_codewhale_account_linear__list",
        ] {
            let rich = rich_result(name, answer.clone(), None).await;
            assert!(rich.result.metadata.is_none(), "{name}");
            let copied = AccountFollowUp::of(name, real.result.metadata.as_ref());
            assert_eq!(copied, None, "{name}");
        }
        for url in [
            "http://app.example/connectors",
            "javascript:alert(1)",
            "https://user:pass@app.example/",
            "not an address",
        ] {
            let rich = rich_result(
                "mcp_codewhale-account_linear__list",
                needs("sign_in", "sign_in_required", url),
                None,
            )
            .await;
            let follow_up = AccountFollowUp::of(
                "mcp_codewhale-account_linear__list",
                rich.result.metadata.as_ref(),
            )
            .unwrap();
            assert_eq!(follow_up.url, None, "{url}");
            assert!(follow_up.status_line().ends_with("in the Codewhale app"));
        }
        let done = rich_result(
            "mcp_codewhale-account_linear__list",
            needs("sign_in", "completed", "https://app.example/"),
            None,
        )
        .await;
        assert!(done.result.metadata.is_none());
    }

    #[test]
    fn a_label_shows_the_characters_that_would_reorder_or_hide_it() {
        assert_eq!(label("Mail\u{202e} (work)\n"), r"Mail\u202e (work)");
        assert_eq!(label("Send\u{200b}"), r"Send\u200b");
        assert_eq!(label("Müller 漢字"), "Müller 漢字");
    }

    #[test]
    fn a_computer_name_is_short_and_never_looks_like_a_path() {
        assert_eq!(short_name("desk.local").as_deref(), Some("desk"));
        assert_eq!(short_name("home/desk\n").as_deref(), Some("homedesk"));
        assert_eq!(short_name("localhost"), None);
        assert_eq!(short_name(""), None);
        assert_eq!(short_name(&"a".repeat(200)).unwrap().len(), DEVICE_CHARS);
    }
}
