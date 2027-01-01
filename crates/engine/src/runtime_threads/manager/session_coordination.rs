use super::*;
use crate::tools::spec::RuntimeToolServices;
use crate::tools::spec::{
    ApprovalRequirement, ToolCapability, ToolContext, ToolError, ToolResult, ToolSpec,
};
use codewhale_protocol::agent_mail::AgentMailSender;
use codewhale_runtime::hashing::sha256_hex;

const TOOL: &str = "session_coordination";
const PIN: &str = "session.coordination.pin";

pub(super) fn services(
    manager: &RuntimeThreadManager,
    thread: &ThreadRecord,
    isolated: bool,
) -> RuntimeToolServices {
    let mut services = RuntimeToolServices::default();
    if !isolated {
        services.dynamic_tool_executor = Some(Arc::new(manager.clone()));
        if independent(thread) && thread.run_id.is_none() && thread.allowed_tools.is_none() {
            services.session_coordination = Some(Arc::new(Coordinator {
                manager: manager.clone(),
                source: thread.id.clone(),
            }));
        }
    }
    services
}

fn independent(thread: &ThreadRecord) -> bool {
    matches!(thread.origin, None | Some(ThreadOrigin::Conversation))
        && thread.parent_thread_id.is_none()
        && thread.executor.is_none()
        && thread.task_id.is_none()
        && thread.environment.is_none()
        && thread.whale_id.is_none()
}

const LIST_LIMIT: usize = 32;

#[derive(Default)]
struct SessionList {
    rows: Vec<Value>,
    pinned: usize,
    truncated: bool,
}

impl SessionList {
    fn push(&mut self, row: Value, pinned: bool) {
        if pinned {
            self.rows.insert(self.pinned, row);
            self.pinned = (self.pinned + 1).min(LIST_LIMIT);
        } else {
            self.rows.push(row);
        }
        if self.rows.len() > LIST_LIMIT {
            self.rows.truncate(LIST_LIMIT);
            self.truncated = true;
        }
    }
}

struct Coordinator {
    manager: RuntimeThreadManager,
    source: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    action: String,
    session: Option<String>,
    message_id: Option<String>,
    summary: Option<String>,
    placement: Option<String>,
    title: Option<String>,
    pinned: Option<bool>,
}

fn key(value: Option<&str>) -> Result<&str> {
    value
        .filter(|s| {
            !s.is_empty()
                && s.len() <= 40
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        })
        .context("Expected a short stable identifier")
}

fn scoped_prefix(owner: &str, source: &str, workspace: &Path) -> Result<String> {
    let workspace = workspace.to_str().context("Unsupported workspace")?;
    let digest = sha256_hex(serde_json::to_vec(&(owner, source, workspace))?);
    Ok(format!("coord_{digest}_"))
}

fn check_workspace(thread: &ThreadRecord, workspace: &Path) -> Result<()> {
    anyhow::ensure!(
        independent(thread) && thread.workspace == workspace,
        "Session unavailable"
    );
    Ok(())
}

async fn owner(ctx: &ToolContext) -> Result<String> {
    anyhow::ensure!(
        ctx.cancel_token.as_ref().is_none_or(|c| !c.is_cancelled()),
        "Operation cancelled"
    );
    ctx.account_fence
        .as_ref()
        .context("No account binding")?
        .coordination_owner()
        .await
        .context("Account changed or unavailable")
}

#[async_trait::async_trait]
impl ToolSpec for Coordinator {
    fn name(&self) -> &str {
        TOOL
    }
    fn description(&self) -> &str {
        "Coordinate independent local sessions created from this conversation in the same signed-in account and workspace. Every call needs personal approval. Use a unique session key. start creates a tool-free conversation and sends a bounded Agent Mail summary. Choose attached for a bounded wait, detached for a receipt, or queued for no turn. Use message for another summary, queue to store without waking, or repeat with message and identical fields to deliver. read or wait with the same message_id returns the answer. Reuse identifiers on retries. pin sorts this tool's list only."
    }
    fn input_schema(&self) -> Value {
        json!({"type":"object","properties":{
            "action":{"type":"string","enum":["list","start","read","message","queue","wait","rename","archive","restore","pin"]},
            "session":{"type":"string","pattern":"^[A-Za-z0-9_-]{1,40}$","description":"Required except for list. Local name assigned at start."},
            "message_id":{"type":"string","pattern":"^[A-Za-z0-9_-]{1,40}$","description":"Stable per-session key for start, message, queue, read and wait."},
            "summary":{"type":"string","maxLength":2048,"description":"Brief for start, message or queue. Omit secrets, paths and URLs. Agent Mail applies redaction."},
            "placement":{"type":"string","enum":["attached","detached","queued"],"description":"Required for start and message. Both run locally in this workspace."},
            "title":{"type":"string","maxLength":120},
            "pinned":{"type":"boolean"}
        },"required":["action"],"additionalProperties":false})
    }
    fn capabilities(&self) -> Vec<ToolCapability> {
        vec![ToolCapability::RequiresApproval]
    }
    fn approval_requirement(&self) -> ApprovalRequirement {
        ApprovalRequirement::Required
    }
    fn defer_loading(&self) -> bool {
        true
    }

    async fn execute(&self, input: Value, ctx: &ToolContext) -> Result<ToolResult, ToolError> {
        if ctx.runtime.active_thread_id.as_ref() != Some(&self.source)
            || ctx.owner_agent_id.is_some()
            || ctx.child_host.is_some()
            || ctx.tool_authority.is_some()
            || !ctx
                .human_decision
                .as_ref()
                .is_some_and(|d| d.authorizes(TOOL, &input))
        {
            return Err(ToolError::permission_denied(
                "Session coordination needs approval for this exact call in the originating conversation.",
            ));
        }
        let request: Request = serde_json::from_value(input)
            .map_err(|_| ToolError::invalid_input("Invalid session request"))?;
        let result = self.run(request, ctx).await.map_err(|_| {
            ToolError::execution_failed(
                "Session request unavailable. Check sign-in, workspace, session and message keys. Retry only with the same identifiers.",
            )
        })?;
        ToolResult::json(&result).map_err(|e| ToolError::execution_failed(e.to_string()))
    }
}

impl Coordinator {
    async fn target(&self, run: &str, workspace: &Path) -> Result<ThreadRecord> {
        let (id, committed) = self
            .manager
            .thread_create_reservation(run)
            .await?
            .context("Session unavailable")?;
        anyhow::ensure!(committed, "Session pending");
        let thread = self.manager.get_thread(&id).await?;
        check_workspace(&thread, workspace)?;
        anyhow::ensure!(
            thread.id != self.source
                && thread.run_id.as_deref() == Some(run)
                && thread.allowed_tools.as_ref().is_some_and(Vec::is_empty)
                && !thread.allow_shell
                && thread.permission_posture.as_deref() == Some("ask")
                && !thread.trust_mode
                && !thread.auto_approve
                && thread.add_dirs.is_empty(),
            "Session authority changed"
        );
        let store = self.manager.store.clone();
        let id = thread.id.clone();
        let source = self.source.clone();
        let scope = format!("{}:{run}", agent_mail_workspace_id(workspace)?);
        history::history_owner_work(move || {
            for turn in store.list_turns_for_thread(&id)? {
                let mail = AgentMailMessageId::parse(
                    turn.agent_mail_message_id.context("Unrelated turn")?,
                )?;
                let (envelope, binding) = store
                    .mail_store
                    .load_with_scope(&mail)?
                    .context("Missing handoff")?;
                anyhow::ensure!(
                    binding.as_ref() == Some(&scope)
                        && envelope.source.thread_id == source
                        && envelope.destination.thread_id == id
                        && turn.steer_count == 0,
                    "Session has other participants"
                );
            }
            Ok(())
        })
        .await?;
        Ok(thread)
    }

    async fn run(&self, request: Request, ctx: &ToolContext) -> Result<Value> {
        let manager = &self.manager;
        let workspace = tokio::fs::canonicalize(&ctx.workspace).await?;
        let source = manager.get_thread(&self.source).await?;
        check_workspace(&source, &workspace)?;
        anyhow::ensure!(
            !source.archived
                && source.run_id.is_none()
                && source.mode == "agent"
                && source.allowed_tools.is_none(),
            "Not an independent Work conversation"
        );
        let identity = owner(ctx).await?;
        let prefix = scoped_prefix(&identity, &self.source, &workspace)?;
        if request.action == "list" {
            let store = manager.store.clone();
            let rows = history::history_owner_work(move || store.list_threads()).await?;
            let mut sessions = SessionList::default();
            for row in rows {
                let Some(run) = row.run_id.as_deref() else {
                    continue;
                };
                let Some(session) = run.strip_prefix(&prefix) else {
                    continue;
                };
                if key(Some(session)).is_err()
                    || !self
                        .target(run, &workspace)
                        .await
                        .is_ok_and(|target| target.id == row.id)
                {
                    continue;
                }
                let pinned = manager
                    .events_since_async(&row.id, None)
                    .await?
                    .iter()
                    .rev()
                    .find(|e| e.event == PIN)
                    .and_then(|e| e.payload["pinned"].as_bool())
                    .unwrap_or(false);
                sessions.push(json!({"session":session,"thread_id":row.id,"archived":row.archived,"pinned":pinned}), pinned);
                if sessions.pinned == LIST_LIMIT && sessions.truncated {
                    break;
                }
            }
            anyhow::ensure!(owner(ctx).await? == identity, "Account changed");
            return Ok(json!({"sessions":sessions.rows,"truncated":sessions.truncated}));
        }
        let session = key(request.session.as_deref())?;
        let run = format!("{prefix}{session}");
        let action = request.action.as_str();
        let send = matches!(action, "start" | "message" | "queue");
        if send {
            key(request.message_id.as_deref())?;
            let summary = request.summary.as_deref().context("Missing summary")?;
            anyhow::ensure!(
                !summary.trim().is_empty()
                    && summary.len() <= 2048
                    && !agent_mail::agent_mail_looks_like_raw_transcript(summary),
                "Invalid summary"
            );
            anyhow::ensure!(
                action == "queue"
                    || matches!(
                        request.placement.as_deref(),
                        Some("attached" | "detached" | "queued")
                    ),
                "Missing placement"
            );
        }
        if action == "start" {
            manager
                .create_thread(CreateThreadRequest {
                    operation_key: Some(run.clone()),
                    run_id: Some(run.clone()),
                    origin: Some(ThreadOrigin::Conversation),
                    workspace: Some(workspace.clone()),
                    allowed_tools: Some(Vec::new()),
                    allow_shell: Some(false),
                    trust_mode: Some(false),
                    permission_posture: Some("ask".into()),
                    model: Some(source.model.clone()),
                    model_provider_id: source.model_provider_id.clone(),
                    model_provider: source.model_provider.clone(),
                    ..Default::default()
                })
                .await?;
        }
        let target = self.target(&run, &workspace).await?;
        anyhow::ensure!(owner(ctx).await? == identity, "Account changed");
        let mut result = json!({"action":action,"session":session,"thread_id":target.id});
        match action {
            "pin" => {
                let pinned = request.pinned.context("Missing pin selection")?;
                manager
                    .emit_event(&target.id, None, None, PIN, json!({"pinned":pinned}))
                    .await?;
                result["pinned"] = json!(pinned);
            }
            "rename" | "archive" | "restore" => {
                let mut patch = UpdateThreadRequest {
                    expected_workspace: Some(workspace),
                    expected_idle: Some(true),
                    ..Default::default()
                };
                if action == "rename" {
                    let title = request.title.as_deref().context("Missing title")?.trim();
                    anyhow::ensure!(
                        !title.is_empty()
                            && title.chars().count() <= 120
                            && !title.chars().any(char::is_control),
                        "Invalid title"
                    );
                    patch.title = Some(title.to_owned());
                } else {
                    patch.archived = Some(action == "archive");
                }
                let updated = manager
                    .update_thread_with_shell_policy(&target.id, patch, None, None)
                    .await?;
                result["archived"] = json!(updated.archived);
            }
            "start" | "message" | "queue" | "read" | "wait" => {
                anyhow::ensure!(!target.archived, "Restore the session first");
                let message = key(request.message_id.as_deref())?;
                let id = AgentMailMessageId::parse(format!(
                    "mail_{}",
                    sha256_hex(format!("{run}:{message}"))
                ))?;
                result["message_id"] = json!(message);
                let envelope = if send {
                    let receipt = manager
                        .queue_mission_agent_mail(
                            &workspace,
                            &run,
                            &source,
                            &target,
                            AgentMailSendRequest {
                                message_id: id.clone(),
                                source_thread_id: self.source.clone(),
                                destination_thread_id: target.id.clone(),
                                sender: AgentMailSender {
                                    identity: self.source.clone(),
                                    display_label: "Session handoff".into(),
                                },
                                summary: request.summary.context("Missing summary")?,
                                evidence: vec![],
                                delivery_mode: AgentMailDeliveryMode::QueueOnly,
                                trigger_turn: false,
                                reply_expires_at: None,
                                in_reply_to: None,
                                hop_count: 1,
                            },
                        )
                        .await?;
                    result["replay"] = json!(receipt.idempotent_replay);
                    if action == "queue" || request.placement.as_deref() == Some("queued") {
                        receipt.envelope
                    } else {
                        anyhow::ensure!(owner(ctx).await? == identity, "Account changed");
                        manager.deliver_agent_mail(&target.id, &id).await?.0
                    }
                } else {
                    manager
                        .list_agent_mail_for_thread(&target.id)
                        .await?
                        .into_iter()
                        .find(|mail| {
                            mail.message_id == id
                                && mail.source.thread_id == self.source
                                && mail.destination.thread_id == target.id
                        })
                        .context("No matching message")?
                };
                result["delivery"] = json!(envelope.status);
                if let Some(turn) = envelope.delivery_turn_id {
                    result["turn_id"] = json!(turn);
                    let wait = action == "wait"
                        || (send && request.placement.as_deref() == Some("attached"));
                    result["handback"] = self.handback(&target, &turn, &id, wait, ctx).await?;
                }
            }
            _ => bail!("Invalid action"),
        }
        anyhow::ensure!(owner(ctx).await? == identity, "Account changed");
        Ok(result)
    }

    async fn handback(
        &self,
        target: &ThreadRecord,
        turn: &str,
        id: &AgentMailMessageId,
        wait: bool,
        ctx: &ToolContext,
    ) -> Result<Value> {
        let mut events = self.manager.subscribe_events();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
        let stop = ctx.cancel_token.clone().unwrap_or_default();
        loop {
            let runtime = self.manager.clone();
            let turn_id = turn.to_owned();
            let record =
                history::history_owner_work(move || runtime.load_turn_record(&turn_id)).await?;
            anyhow::ensure!(
                record.thread_id == target.id
                    && record.agent_mail_message_id.as_deref() == Some(id.as_str()),
                "Unrelated turn"
            );
            if !record.status.is_active_work() {
                let runtime = self.manager.clone();
                let answer = history::history_owner_work(move || {
                    for item in record.item_ids.iter().rev() {
                        let item = runtime.load_item_record(item)?;
                        if item.turn_id == record.id && item.kind == TurnItemKind::AgentMessage {
                            return Ok(Some(
                                item.detail
                                    .as_deref()
                                    .unwrap_or(&item.summary)
                                    .chars()
                                    .take(4000)
                                    .collect::<String>(),
                            ));
                        }
                    }
                    Ok(None)
                })
                .await?;
                self.target(
                    target.run_id.as_deref().context("Missing scope")?,
                    &target.workspace,
                )
                .await?;
                return Ok(json!({"status":record.status,"answer":answer}));
            }
            if !wait || tokio::time::Instant::now() >= deadline {
                return Ok(
                    json!({"status":record.status,"resume":"Use wait with the same session and message_id."}),
                );
            }
            loop {
                tokio::select! {
                    _=stop.cancelled()=>bail!("Wait cancelled"),
                    _=tokio::time::sleep_until(deadline)=>break,
                    event=events.recv()=>match event {
                        Ok(e) if e.thread_id==target.id && e.turn_id.as_deref()==Some(turn) && e.event=="turn.completed"=>break,
                        Ok(_)=>{},
                        Err(broadcast::error::RecvError::Lagged(_))=>break,
                        Err(broadcast::error::RecvError::Closed)=>bail!("Runtime closed")
                    }
                }
            }
        }
    }
}

#[test]
fn older_pins_displace_unpinned_rows_before_the_session_limit() {
    let mut list = SessionList::default();
    for i in 0..LIST_LIMIT {
        list.push(json!(i), false);
    }
    assert!(!list.truncated);
    list.push(json!("older"), true);
    list.push(json!("oldest"), true);
    assert!(list.truncated);
    assert_eq!(list.rows.len(), LIST_LIMIT);
    assert_eq!(list.rows[..3], [json!("older"), json!("oldest"), json!(0)]);
    assert_eq!(list.rows[LIST_LIMIT - 1], json!(LIST_LIMIT - 3));
}

#[cfg(test)]
mod tests;
