mod actions;
mod document;
mod output;
mod projection;
mod subagents;
mod transcript;

#[cfg(test)]
mod tests;

use super::{AtifVersion, build_step_metrics, recover_spilled_output};
use anyhow::Result;
use codewhale_engine::core::events::{
    Event, REQUEST_NUDGE_RECEIPT_PREFIX, TurnErrorSource, TurnOutcomeStatus,
};
use codewhale_models::{Message, Usage};
use document::{EXT, envelope, event_action, event_step, meta, push_id, push_part, timestamp};
use projection::{Redactor, ResponseContent};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

pub(super) struct Recorder {
    path: PathBuf,
    state_root: PathBuf,
    session: Option<String>,
    root: Trace,
    model: String,
    children: Vec<subagents::Child>,
    child_index: HashMap<String, usize>,
    pending_links: HashMap<String, Locator>,
    calls: HashMap<String, Locator>,
    active_compactions: Vec<String>,
    compaction_metrics: HashMap<String, Value>,
    redactor: Redactor,
    response: ResponseContent,
    history: Arc<Vec<Message>>,
    turn_started: bool,
    initial_prompt: Option<String>,
    inference_settled: bool,
    terminal_model_failure: bool,
    current: Option<usize>,
    usage_seen: bool,
    result_seen: bool,
    terminal: Option<TurnOutcomeStatus>,
    terminal_error: Option<String>,
    run_usage: Value,
    seq: u64,
    stream: bool,
    rows: Vec<Value>,
    file: Option<output::EventFile>,
    write_error: Option<anyhow::Error>,
    armed: bool,
    finalized: bool,
}

struct Trace {
    id: String,
    header: Value,
    steps: Vec<Value>,
}

impl Trace {
    fn new(id: String, model: &str) -> Self {
        let mut header = json!({"agent": {"name": "codewhale", "version": env!("CARGO_PKG_VERSION")},
            "status": "running"});
        if !model.trim().is_empty() {
            header["agent"]["model"] = json!({"name": model});
        }
        Self {
            id,
            header,
            steps: Vec::new(),
        }
    }

    fn header(&self) -> Value {
        let mut result = self.header.clone();
        result["step_count"] = json!(self.steps.len());
        if !self.steps.is_empty() {
            result["first_step_id"] = json!(1);
        }
        for (key, time) in [
            (
                "start_time",
                self.steps
                    .iter()
                    .filter_map(|s| s["start_time"].as_str())
                    .min(),
            ),
            (
                "end_time",
                self.steps
                    .iter()
                    .filter_map(|s| s["end_time"].as_str())
                    .max(),
            ),
        ] {
            if let Some(time) = time {
                result[key] = json!(time);
            }
        }
        result["final_metrics"] = document::rollup(&self.steps, &result);
        result
    }
}

#[derive(Clone, Copy)]
struct Locator {
    step: usize,
    action: usize,
}

impl Recorder {
    pub(super) fn new(
        path: PathBuf,
        version: AtifVersion,
        session: String,
        workspace: PathBuf,
        model: String,
        prompt: &str,
    ) -> Self {
        let stream = version == AtifVersion::V2Events;
        let mut root = Trace::new(uuid::Uuid::new_v4().to_string(), &model);
        root.header["environments"] = json!([{"cwd": workspace.to_string_lossy()}]);
        let mut result = Self {
            path,
            state_root: workspace,
            session: (!session.trim().is_empty()).then_some(session),
            root,
            model,
            children: Vec::new(),
            child_index: HashMap::new(),
            pending_links: HashMap::new(),
            calls: HashMap::new(),
            active_compactions: Vec::new(),
            compaction_metrics: HashMap::new(),
            redactor: Redactor::default(),
            response: ResponseContent::default(),
            history: Arc::default(),
            turn_started: false,
            initial_prompt: Some(prompt.to_owned()),
            inference_settled: false,
            terminal_model_failure: false,
            current: None,
            usage_seen: false,
            result_seen: false,
            terminal: None,
            terminal_error: None,
            run_usage: Value::Null,
            seq: 0,
            stream,
            rows: if stream {
                vec![meta("events")]
            } else {
                Vec::new()
            },
            file: None,
            write_error: None,
            armed: false,
            finalized: false,
        };
        result.event(
            None,
            "trajectory",
            result.root.header.clone(),
            None,
            &timestamp(),
        );
        result
    }

    pub(super) fn set_context(
        &mut self,
        state_root: PathBuf,
        client: codewhale_engine::client::CodewhaleClient,
    ) {
        self.state_root = state_root;
        self.redactor.client = Some(client);
    }

    pub(super) async fn start(&mut self) -> Result<()> {
        if let Some(prompt) = self.initial_prompt.as_deref() {
            let part = self.redactor.text(prompt);
            self.push_root_step(json!({"source": "user", "content": [part]}), &timestamp());
        }
        if self.stream {
            self.file =
                Some(output::EventFile::open(&self.path, std::mem::take(&mut self.rows)).await?);
            self.arm();
        }
        Ok(())
    }

    pub(super) fn arm(&mut self) {
        self.armed = true;
    }

    fn event(
        &mut self,
        child: Option<usize>,
        field: &str,
        data: Value,
        step: Option<usize>,
        at: &str,
    ) -> String {
        self.seq += 1;
        let id = format!("e{}", self.seq);
        if self.stream && self.write_error.is_none() {
            let trajectory = child.map_or(&self.root, |idx| &self.children[idx].trace);
            let mut event =
                json!({"event_id": id, "seq": self.seq, "timestamp": at, (field): data});
            if let Some(step) = step {
                event["response_id"] = json!(format!("codewhale-step-{}", step + 1));
            }
            self.rows.push(envelope(
                "event",
                self.session.as_deref(),
                Some(&trajectory.id),
                event,
            ));
        }
        id
    }

    fn push_root_step(&mut self, mut value: Value, at: &str) -> usize {
        let idx = self.root.steps.len();
        value["step_id"] = json!(idx + 1);
        value["start_time"] = json!(at);
        value["end_time"] = json!(at);
        let response = (value["source"] == "agent").then_some(idx);
        let id = self.event(None, "step", event_step(value.clone()), response, at);
        push_id(&mut value, id);
        self.root.steps.push(value);
        idx
    }

    fn current(&mut self, at: &str) -> usize {
        if let Some(index) = self.current {
            return index;
        }
        let mut step = json!({"source": "agent"});
        if !self.model.trim().is_empty() {
            step["model"] = json!({"name": self.model});
        }
        let index = self.push_root_step(step, at);
        self.current = Some(index);
        index
    }

    fn new_response(&mut self) {
        self.current = None;
        self.usage_seen = false;
        self.result_seen = false;
        self.inference_settled = false;
    }

    fn update_step(&mut self, index: usize, patch: Value, at: &str) {
        let id = self.event(None, "step", event_step(patch.clone()), Some(index), at);
        let step = &mut self.root.steps[index];
        for (key, value) in patch.as_object().expect("ATIF step patch") {
            if key == "content" {
                for part in value.as_array().expect("ATIF step parts") {
                    push_part(step, "content", part.clone());
                }
            } else {
                step[key] = value.clone();
            }
        }
        if step["end_time"].as_str().is_none_or(|time| at > time) {
            step["end_time"] = json!(at);
        }
        push_id(step, id);
    }

    fn queue_action(&mut self, raw_id: &str, name: &str, input: &Value, at: &str) {
        let step = self.current(at);
        let declared = self.root.steps[step]["actions"]
            .as_array()
            .map_or(0, Vec::len);
        let index = declared + self.response.actions.len();
        let action_id = format!("s{}-a{}", step + 1, index + 1);
        let mut action = self.redactor.action(&action_id, name, input);
        actions::add_execution_id(&mut action, raw_id);
        self.response.actions.push((raw_id.to_owned(), action));
    }

    fn flush_response(&mut self, at: &str) {
        let Some(step) = self.current else { return };
        let (parts, declarations, ambiguous) =
            std::mem::take(&mut self.response).project(&self.redactor);
        if parts.is_empty() && declarations.is_empty() {
            return;
        }
        let mut patch = json!({"source": "agent", "content": parts});
        if !declarations.is_empty() {
            patch["actions"] = json!(
                declarations
                    .iter()
                    .map(|(_, action)| action)
                    .collect::<Vec<_>>()
            );
        }
        if ambiguous {
            patch["extensions"][EXT]["incomplete_block_order"] = json!(true);
            self.root.header["extensions"][EXT]["partial"] = json!(true);
        }
        let id = self.event(None, "step", event_step(patch.clone()), Some(step), at);
        let target = &mut self.root.steps[step];
        for part in parts {
            push_part(target, "content", part);
        }
        if ambiguous {
            target["extensions"] = patch["extensions"].take();
        }
        if target["end_time"].as_str().is_none_or(|end| at > end) {
            target["end_time"] = json!(at);
        }
        push_id(target, id.clone());
        if !declarations.is_empty() {
            let actions = target
                .as_object_mut()
                .expect("ATIF step")
                .entry("actions")
                .or_insert_with(|| json!([]))
                .as_array_mut()
                .expect("ATIF actions");
            for (raw_id, mut action) in declarations {
                push_id(&mut action, id.clone());
                self.calls.insert(
                    raw_id,
                    Locator {
                        step,
                        action: actions.len(),
                    },
                );
                actions.push(action);
            }
        }
    }

    fn action(&self, loc: Locator) -> &Value {
        &self.root.steps[loc.step]["actions"][loc.action]
    }

    fn update_action(&mut self, loc: Locator, mut patch: Value, at: &str) {
        patch["action_id"] = self.action(loc)["action_id"].clone();
        let id = self.event(None, "action", event_action(patch.clone()), None, at);
        let step = &mut self.root.steps[loc.step];
        let action = &mut step["actions"][loc.action];
        let changes = patch.as_object_mut().expect("ATIF action patch");
        if let Some(parts) = changes.remove("output") {
            for part in parts.as_array().expect("ATIF action parts") {
                push_part(action, "output", part.clone());
            }
        }
        if let Some(time) = patch["end_time"].as_str()
            && step["end_time"].as_str().is_none_or(|old| time > old)
        {
            step["end_time"] = json!(time);
        }
        let action = &mut step["actions"][loc.action];
        for (key, value) in patch.as_object().expect("ATIF action patch") {
            if matches!(key.as_str(), "extensions" | "modified_fields") {
                for (name, entry) in value.as_object().expect("ATIF action map") {
                    action[key][name] = entry.clone();
                }
            } else {
                action[key] = value.clone();
            }
        }
        push_id(action, id);
    }

    pub(super) async fn observe(&mut self, event: &Event) {
        let at = timestamp();
        let durable = !matches!(
            event,
            Event::MessageDelta { .. } | Event::ThinkingDelta { .. }
        );
        match event {
            Event::TurnStarted { .. } => {
                self.flush_response(&at);
                self.new_response();
                self.turn_started = true;
                self.terminal = None;
                self.terminal_error = None;
                self.terminal_model_failure = false;
                self.run_usage = Value::Null;
            }
            Event::SessionUpdated {
                session_id,
                messages,
                ..
            } if self.session.as_deref() == Some(session_id.as_str()) => {
                self.session_updated(messages, &at);
            }
            Event::Status { message } => {
                if let Some(nudge) = message.strip_prefix(REQUEST_NUDGE_RECEIPT_PREFIX) {
                    self.flush_response(&at);
                    self.new_response();
                    self.push_root_step(
                        json!({
                            "source": "system",
                            "content": [self.redactor.text(nudge)],
                            "extensions": {(EXT): {"input_provenance": "request_nudge"}},
                        }),
                        &at,
                    );
                }
            }
            Event::ToolRequestSnapshot { snapshot } if snapshot.terminal.is_some() => {}
            Event::ToolRequestSnapshot { .. } | Event::RouteDispatched { .. } => {
                self.flush_response(&at);
                self.new_response();
                if let Event::RouteDispatched { route, .. } = event {
                    self.model.clone_from(&route.model);
                }
            }
            Event::MessageStarted { index }
            | Event::ThinkingStarted { index }
            | Event::MessageDelta { index, .. }
            | Event::ThinkingDelta { index, .. } => {
                if self.usage_seen || self.result_seen {
                    self.flush_response(&at);
                    self.new_response();
                }
                self.current(&at);
                let reasoning = matches!(
                    event,
                    Event::ThinkingStarted { .. } | Event::ThinkingDelta { .. }
                );
                let delta = match event {
                    Event::MessageDelta { content, .. } | Event::ThinkingDelta { content, .. } => {
                        content.as_str()
                    }
                    _ => "",
                };
                self.response.text(*index, reasoning, delta);
            }
            Event::MessageComplete { .. } => {
                self.flush_response(&at);
                self.inference_settled = true;
            }
            Event::ToolCallStarted {
                id, name, input, ..
            } => {
                if self.result_seen {
                    self.flush_response(&at);
                    self.new_response();
                }
                self.queue_action(id, name, input, &at);
            }
            Event::ToolExecutionStarted { id } => {
                self.flush_response(&at);
                if let Some(&loc) = self.calls.get(id) {
                    self.update_action(loc, json!({"start_time": at}), &at);
                }
            }
            Event::ToolCallComplete {
                id, name, result, ..
            } => {
                let (content, failed, metadata, error) = match result {
                    Ok(output) => (
                        output.content.clone(),
                        !output.success,
                        output.metadata.clone(),
                        None,
                    ),
                    Err(error) => (
                        error.to_string(),
                        true,
                        error.metadata().cloned(),
                        Some(error.to_string()),
                    ),
                };
                self.complete_action(id, name, content, failed, metadata, error, &at)
                    .await;
            }
            Event::TurnUsage {
                usage,
                duration_ms,
                first_token_ms,
                request_ms,
                finish_reason,
                ..
            } => {
                if self.usage_seen {
                    self.flush_response(&at);
                    self.new_response();
                }
                let step = self.current(&at);
                self.usage_seen = true;
                let metrics = document::metrics(&build_step_metrics(
                    usage,
                    *duration_ms,
                    *first_token_ms,
                    *request_ms,
                    finish_reason.as_deref(),
                ));
                let mut patch = json!({"source": "agent", "metrics": metrics});
                if let Some(reason) = finish_reason.as_deref().and_then(stop_reason) {
                    patch["stop_reason"] = json!(reason);
                }
                self.update_step(step, patch, &at);
            }
            Event::RoutedTurnUsage {
                usage,
                duration_ms,
                first_token_ms,
                request_ms,
            } => {
                if let Some(id) = self.active_compactions.last() {
                    self.compaction_metrics.insert(
                        id.clone(),
                        document::metrics(&build_step_metrics(
                            usage,
                            *duration_ms,
                            *first_token_ms,
                            *request_ms,
                            None,
                        )),
                    );
                }
            }
            Event::CompactionStarted {
                id, auto, message, ..
            } => {
                if !self.active_compactions.contains(id) {
                    self.active_compactions.push(id.clone());
                }
                self.compaction(id, *auto, "started", message, None, None, &at);
            }
            Event::CompactionCompleted {
                id,
                auto,
                message,
                summary_prompt,
                post_input_tokens,
                ..
            } => {
                self.active_compactions.retain(|active| active != id);
                self.compaction(
                    id,
                    *auto,
                    "completed",
                    message,
                    summary_prompt.as_deref(),
                    *post_input_tokens,
                    &at,
                );
            }
            Event::CompactionCancelled { id, auto, message }
            | Event::CompactionFailed { id, auto, message } => {
                self.active_compactions.retain(|active| active != id);
                let status = if matches!(event, Event::CompactionFailed { .. }) {
                    "failed"
                } else {
                    "cancelled"
                };
                self.compaction(id, *auto, status, message, None, None, &at);
            }
            Event::AgentSpawned { .. } | Event::AgentComplete { .. } => {
                self.observe_child(event, &at).await;
            }
            Event::TurnComplete {
                status,
                error,
                error_source,
                usage,
                ..
            } => {
                self.flush_response(&at);
                self.terminal_model_failure = matches!(error_source, Some(TurnErrorSource::Model));
                self.terminal = Some(*status);
                self.terminal_error.clone_from(error);
                self.run_usage = total_usage(usage);
            }
            Event::Error {
                envelope,
                recoverable: false,
            } => {
                self.terminal_error = Some(envelope.message.clone());
            }
            _ => {}
        }
        if self.write_error.is_none()
            && let Err(error) = self.flush(durable).await
        {
            self.write_error = Some(error);
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn complete_action(
        &mut self,
        id: &str,
        name: &str,
        content: String,
        failed: bool,
        metadata: Option<Value>,
        error: Option<String>,
        at: &str,
    ) {
        self.flush_response(at);
        let loc = if let Some(&loc) = self.calls.get(id) {
            loc
        } else {
            self.queue_action(id, name, &Value::Null, at);
            self.flush_response(at);
            self.calls[id]
        };
        let session = self.session.clone().unwrap_or_default();
        let shell = ["bash", "shell", "task_shell_wait"]
            .into_iter()
            .any(|shell| name.eq_ignore_ascii_case(shell));
        let (content, recovered, unrecovered) = if let Some(spillover) =
            metadata.as_ref().filter(|meta| {
                super::needs_spillover_recovery(meta)
                    || (shell
                        && ["truncated", "stdout_truncated", "stderr_truncated"]
                            .into_iter()
                            .any(|flag| meta[flag] == true))
            }) {
            let preview = content.clone();
            let spillover = spillover.clone();
            match tokio::task::spawn_blocking(move || {
                recover_spilled_output(&content, &spillover, &session, &|p: &std::path::Path| {
                    p.canonicalize().ok()
                })
            })
            .await
            {
                Ok(result) => result,
                Err(error) => {
                    tracing::warn!(%error, "ATIF spillover recovery task failed");
                    (preview, false, true)
                }
            }
        } else {
            (content, false, false)
        };
        let metadata = metadata.as_ref();
        let child_ids = actions::is_spawn(self.action(loc))
            .then(|| super::extract_subagent_ids_from_result(metadata, &content));
        let output = self.redactor.text(&content);
        let redacted_output = output.get("modified_fields").is_some();
        let mut patch = json!({"output": [output], "end_time": at});
        let mut canonical = self.action(loc)["canonical"].clone();
        if let Some(code) = metadata.and_then(|m| m["exit_code"].as_i64())
            && canonical["type"] == "shell_command"
        {
            canonical["shell_command"]["exit_code"] = json!(code);
            if code != 0 {
                patch["errored"] = json!(true);
            }
        }
        if failed {
            patch["errored"] = json!(true);
        }
        if let Some(error) = error {
            let message = self.redactor.field(&mut patch, "error.message", &error);
            patch["error"] = json!({"message": message});
        }
        if recovered {
            patch["extensions"][EXT] = self.action(loc)["extensions"][EXT].clone();
            patch["extensions"][EXT]["full_output_recovered"] = json!(true);
        } else if unrecovered {
            actions::record_truncation(&mut patch["output"][0], metadata, !redacted_output);
            self.root.header["extensions"][EXT]["partial"] = json!(true);
        }
        if let Some(ids) = child_ids {
            let observed = ids
                .iter()
                .filter_map(|id| {
                    self.child_index
                        .get(id)
                        .map(|&idx| self.children[idx].trace.id.clone())
                })
                .collect::<Vec<_>>();
            if let Some(link) = actions::subagents(&observed) {
                canonical = link;
            }
            for id in ids {
                self.pending_links.entry(id).or_insert(loc);
            }
        }
        if !canonical.is_null() {
            patch["canonical"] = canonical;
        }
        self.update_action(loc, patch, at);
        self.result_seen |= self.current == Some(loc.step);
        self.link_children(at);
    }

    #[allow(clippy::too_many_arguments)]
    fn compaction(
        &mut self,
        id: &str,
        auto: bool,
        status: &str,
        message: &str,
        summary: Option<&str>,
        tokens_after: Option<u64>,
        at: &str,
    ) {
        self.flush_response(at);
        self.new_response();
        let mut step = json!({
            "source": "system", "content": [self.redactor.text(message)],
            "compaction": {
                "trigger": if auto { "limit" } else { "manual" },
                "extensions": {(EXT): {"id": id, "status": status}}
            }
        });
        if status == "completed" {
            step["compaction"]["boundary"] = json!("replace");
            if let Some(summary) = summary {
                let summary = self
                    .redactor
                    .field(&mut step, "compaction.summary", summary);
                step["compaction"]["summary"] = json!(summary);
            }
            if let Some(tokens) = tokens_after {
                step["compaction"]["tokens_after"] = json!(tokens);
                step["compaction"]["extensions"][EXT]["tokens_after_estimated"] = json!(true);
            }
        }
        if status != "started"
            && let Some(metrics) = self.compaction_metrics.remove(id)
        {
            step["metrics"] = metrics;
        }
        self.push_root_step(step, at);
    }

    async fn flush(&mut self, durable: bool) -> Result<()> {
        if let Some(file) = &self.file {
            file.append(std::mem::take(&mut self.rows), durable).await?;
        }
        Ok(())
    }

    fn finish_root(&mut self, reason: Option<String>, error: Option<&str>) {
        let at = timestamp();
        let status = match (self.terminal, reason.as_deref(), error) {
            (Some(TurnOutcomeStatus::Interrupted), _, _)
            | (_, Some("canceled" | "cancelled" | "interrupted"), _) => "cancelled",
            (Some(TurnOutcomeStatus::Completed), None, None) => "completed",
            _ => "failed",
        };
        let mut patch = json!({"status": status});
        if let Some(reason) = reason.as_deref().or(match self.terminal {
            None => Some("missing_terminal_event"),
            _ if status != "completed" => Some(status),
            _ => None,
        }) {
            patch["extensions"][EXT]["partial"] = json!(true);
            patch["extensions"][EXT]["partial_reason"] = json!(reason);
        }
        let message = error
            .or(self.terminal_error.as_deref())
            .filter(|e| !e.trim().is_empty() && status != "completed");
        if let Some(message) = message {
            let message = self.redactor.field(&mut patch, "error.message", message);
            patch["error"] = json!({"message": message});
        }
        self.flush_response(&at);
        if let Some(index) = self.current
            && self.root.steps[index].get("stop_reason").is_none()
        {
            let stop =
                if self.inference_settled || self.terminal == Some(TurnOutcomeStatus::Completed) {
                    Some(if self.root.steps[index].get("actions").is_some() {
                        "tools"
                    } else {
                        "completed"
                    })
                } else if !self.usage_seen && !self.result_seen {
                    if self.terminal_model_failure {
                        Some("errored")
                    } else if self.terminal == Some(TurnOutcomeStatus::Interrupted) {
                        Some("cancelled")
                    } else {
                        None
                    }
                } else {
                    None
                };
            if let Some(stop) = stop {
                self.update_step(index, json!({"source": "agent", "stop_reason": stop}), &at);
            }
        }
        if self.terminal.is_none() {
            patch["extensions"][EXT]["missing_terminal_event"] = json!(true);
        }
        for id in self.active_compactions.clone() {
            if self.compaction_metrics.contains_key(&id) {
                let auto = self
                    .root
                    .steps
                    .iter()
                    .rev()
                    .find(|step| step["compaction"]["extensions"][EXT]["id"] == id)
                    .is_some_and(|step| step["compaction"]["trigger"] == "limit");
                self.compaction(
                    &id,
                    auto,
                    "unsettled",
                    "Compaction outcome unavailable",
                    None,
                    None,
                    &at,
                );
            }
        }
        let unfinished = self
            .root
            .steps
            .iter()
            .flat_map(|step| step["actions"].as_array().into_iter().flatten())
            .filter(|action| action.get("end_time").is_none())
            .filter_map(|action| action["action_id"].as_str())
            .collect::<Vec<_>>();
        if !unfinished.is_empty() {
            patch["extensions"][EXT]["partial"] = json!(true);
            patch["extensions"][EXT]["unsettled_action_ids"] = json!(unfinished);
        }
        if !self.active_compactions.is_empty() {
            patch["extensions"][EXT]["partial"] = json!(true);
            patch["extensions"][EXT]["unsettled_compaction_ids"] = json!(self.active_compactions);
        }
        if self.root.header["extensions"][EXT]["partial"] == true
            || self
                .children
                .iter()
                .any(|c| c.trace.header["extensions"][EXT]["partial"] == true)
        {
            patch["extensions"][EXT]["partial"] = json!(true);
        }
        if !self.run_usage.is_null() {
            patch["extensions"][EXT]["exec_turn_usage"] = self.run_usage.clone();
        }
        if let Some(modifications) = patch.get("modified_fields") {
            self.root.header["modified_fields"] = modifications.clone();
        }
        self.root.header["status"] = patch["status"].clone();
        if let Some(extensions) = patch.get("extensions") {
            self.root.header["extensions"] = extensions.clone();
        }
        if let Some(error) = patch.get("error") {
            self.root.header["error"] = error.clone();
        }
        self.event(None, "trajectory", patch, None, &at);
    }

    fn document(&self) -> Vec<Value> {
        let session = self.session.as_deref();
        let mut records = vec![meta("trajectories")];
        let mut manifest = Vec::new();
        let mut groups = Vec::with_capacity(self.children.len() + 1);
        groups.push((&self.root, None));
        let order = self.child_order();
        groups.extend(
            order
                .into_iter()
                .map(|idx| (&self.children[idx].trace, Some(idx))),
        );
        for (trace, child) in groups {
            let mut header = trace.header();
            self.derive_lineage(&mut header, child);
            let record = envelope("trajectory", session, Some(&trace.id), header);
            let mut preview = record.clone();
            preview["trajectory"]
                .as_object_mut()
                .expect("ATIF trajectory header")
                .remove("extensions");
            manifest.push(preview);
            records.push(record);
            records.extend(
                trace
                    .steps
                    .iter()
                    .cloned()
                    .map(|step| envelope("step", session, Some(&trace.id), step)),
            );
        }
        records[0]["meta"]["manifest"] = json!({"trajectories": manifest});
        records
    }

    pub(super) async fn finalize(
        &mut self,
        reason: Option<String>,
        error: Option<&str>,
    ) -> Result<()> {
        self.finish_children().await;
        self.finish_live_lineage();
        self.finish_root(reason, error);
        self.finalized = true;
        if let Some(error) = self.write_error.take() {
            return Err(error);
        }
        if self.stream {
            self.flush(true).await
        } else {
            let rows = self.document();
            let path = self.path.clone();
            tokio::task::spawn_blocking(move || output::write_document(&path, rows)).await?
        }
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        if !self.armed || self.finalized || self.write_error.is_some() {
            return;
        }
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            self.mark_open_children();
            self.finish_live_lineage();
            self.finish_root(Some("interrupted_before_finalize".to_owned()), None);
            if let Some(file) = &self.file {
                file.finish_on_drop(std::mem::take(&mut self.rows));
            } else {
                let rows = self.document();
                let path = self.path.clone();
                handle.spawn_blocking(move || {
                    if let Err(error) = output::write_document(&path, rows) {
                        tracing::warn!(%error, "could not write interrupted ATIF trajectory");
                    }
                });
            }
        }
    }
}

fn total_usage(usage: &Usage) -> Value {
    if usage.input_tokens == 0
        && usage.output_tokens == 0
        && usage.prompt_cache_hit_tokens.is_none()
        && usage.prompt_cache_write_tokens.is_none()
        && usage.reasoning_tokens.is_none()
    {
        return Value::Null;
    }
    document::token_metrics(
        Some(usage.input_tokens.into()),
        Some(usage.output_tokens.into()),
        usage.prompt_cache_hit_tokens.map(u64::from),
        usage.prompt_cache_write_tokens.map(u64::from),
        usage.reasoning_tokens.map(u64::from),
    )
}

fn stop_reason(reason: &str) -> Option<&str> {
    match reason {
        "stop" | "end_turn" | "stop_sequence" => Some("completed"),
        "tool_calls" | "tool_use" | "function_call" => Some("tools"),
        "length" | "max_tokens" | "incomplete:max_output_tokens" => Some("max_tokens"),
        "content_filter" | "safety" => Some("refused"),
        "" => None,
        other => Some(other),
    }
}
