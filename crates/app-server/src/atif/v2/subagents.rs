use super::super::{SubagentRecord, extract_subagent_ids_from_result};
use super::{Locator, Recorder, Trace, actions, document};
use super::{projection, transcript};
use codewhale_engine::core::events::Event;
use codewhale_engine::tools::subagent::{AgentRunUsage, SubAgentStatus};
use codewhale_models::{ContentBlock, ToolCallKey};
use document::{EXT, event_step, push_id, push_part, timestamp};
use serde_json::{Value, json};
use std::collections::HashMap;

pub(super) struct Child {
    pub(super) trace: Trace,
    native: SubagentRecord,
    fork_source: Option<String>,
    copy: Option<CopyBoundary>,
    loaded: bool,
}

struct CopyBoundary {
    fingerprint: String,
    prefix_fingerprint: Option<String>,
    last_message_step: Option<usize>,
    has_nudges: bool,
}

impl Recorder {
    pub(super) async fn observe_child(&mut self, event: &Event, at: &str) {
        match event {
            Event::AgentSpawned {
                id,
                prompt,
                model,
                parent_run_id,
                display_name,
                spawn_depth,
                route_source,
                ..
            } => {
                let index = self.child(id, parent_run_id.as_deref(), at);
                let child = &mut self.children[index];
                if !model.trim().is_empty() {
                    child.native.model = Some(model.clone());
                    child.trace.header["agent"]["model"] = json!({"name": model});
                }
                child.native.display_name.clone_from(display_name);
                child.native.route_source.clone_from(route_source);
                child.native.spawn_depth = Some(*spawn_depth);
                if !prompt.is_empty() {
                    child.native.prompt = Some(prompt.clone());
                }
                let extra = &mut child.trace.header["extensions"][EXT];
                if let Some(name) = display_name {
                    extra["display_name"] = json!(name);
                }
                if let Some(source) = route_source {
                    extra["route_source"] = json!(source);
                }
                extra["spawn_depth"] = json!(spawn_depth);
                let patch = json!({"agent": child.trace.header["agent"], "extensions": child.trace.header["extensions"]});
                self.event(Some(index), "trajectory", patch, None, at);
                self.link_children(at);
            }
            Event::AgentComplete {
                id,
                result,
                outcome,
                parent_run_id,
                usage,
                continuable,
                ..
            } => {
                let index = self.child(id, parent_run_id.as_deref(), at);
                let child = &mut self.children[index];
                child.native.result = Some(result.clone());
                child.native.completed_at = Some(at.to_owned());
                child.native.usage = usage.clone().filter(AgentRunUsage::has_measured_values);
                let status = match outcome {
                    Some(SubAgentStatus::Completed) => "completed",
                    Some(SubAgentStatus::Failed(_)) => "failed",
                    Some(SubAgentStatus::Interrupted(_) | SubAgentStatus::Cancelled) => "cancelled",
                    Some(SubAgentStatus::BudgetExhausted) => "budget_exhausted",
                    Some(SubAgentStatus::Running) => "running",
                    None => "unknown",
                };
                let mut patch = json!({"status": status});
                if let Some(
                    SubAgentStatus::Failed(message) | SubAgentStatus::Interrupted(message),
                ) = outcome
                {
                    let safe = self.redactor.field(&mut patch, "error.message", message);
                    patch["error"] = json!({"message": safe});
                    child.trace.header["error"] = patch["error"].clone();
                    if let Some(modifications) = patch.get("modified_fields") {
                        child.trace.header["modified_fields"] = modifications.clone();
                    }
                }
                child.trace.header["status"] = json!(status);
                self.event(Some(index), "trajectory", patch, None, at);
                self.link_children(at);
                if self.children[index]
                    .trace
                    .header
                    .get("parent_action_id")
                    .is_some()
                    && (matches!(status, "completed" | "failed" | "budget_exhausted")
                        || (status == "cancelled" && *continuable == Some(false)))
                {
                    self.load_child(index, at).await;
                }
            }
            _ => {}
        }
    }

    fn child(&mut self, id: &str, parent: Option<&str>, at: &str) -> usize {
        if let Some(&index) = self.child_index.get(id) {
            if self.children[index].native.parent_run_id.is_none()
                && let Some(parent) = parent.filter(|p| !p.is_empty() && *p != id)
            {
                let parent_id = self.child_id(parent);
                let child = &mut self.children[index];
                child.native.parent_run_id = Some(parent.to_owned());
                child.trace.header["parent_trajectory_id"] = json!(parent_id);
                self.event(
                    Some(index),
                    "trajectory",
                    json!({"parent_trajectory_id": parent_id}),
                    None,
                    at,
                );
            }
            return index;
        }
        let mut trace = Trace::new(self.child_id(id), "");
        let parent = parent.filter(|p| !p.is_empty() && *p != id);
        trace.header["parent_trajectory_id"] =
            json!(parent.map_or_else(|| self.root.id.clone(), |p| self.child_id(p)));
        trace.header["parent_reason"] = json!("subagent");
        trace.header["extensions"][EXT]["native_agent_id"] = json!(id);
        let header = trace.header.clone();
        let index = self.children.len();
        self.child_index.insert(id.to_owned(), index);
        self.children.push(Child {
            trace,
            native: SubagentRecord {
                id: id.to_owned(),
                model: None,
                display_name: None,
                parent_run_id: parent.map(str::to_owned),
                spawn_depth: None,
                route_source: None,
                prompt: None,
                result: None,
                outcome: None,
                limit_kind: None,
                usage: None,
                started_at: Some(at.to_owned()),
                completed_at: None,
            },
            fork_source: None,
            copy: None,
            loaded: false,
        });
        self.event(Some(index), "trajectory", header, None, at);
        index
    }

    fn child_id(&self, id: &str) -> String {
        format!("{}#subagent:{id}", self.root.id)
    }

    pub(super) fn link_children(&mut self, at: &str) {
        let mut updates = HashMap::<String, (Locator, Vec<String>)>::new();
        for idx in 0..self.children.len() {
            let child = &self.children[idx];
            if child.native.parent_run_id.is_some() {
                continue;
            }
            let Some(&loc) = self.pending_links.get(&child.native.id) else {
                continue;
            };
            let action = self.action(loc);
            let fork_source = self.fork_source_for_action(action);
            let action_id = action["action_id"].clone();
            let event_id = action["event_ids"].get(0).cloned();
            let child = &mut self.children[idx];
            let changed = child.trace.header.get("parent_action_id").is_none();
            if changed {
                child.fork_source = fork_source;
            }
            updates
                .entry(action_id.as_str().expect("ATIF action ID").to_owned())
                .or_insert_with(|| (loc, Vec::new()))
                .1
                .push(child.trace.id.clone());
            if changed {
                child.trace.header["parent_action_id"] = action_id;
                child.trace.header["parent_step_id"] = json!(loc.step + 1);
                if let Some(id) = event_id {
                    child.trace.header["parent_event_id"] = id;
                }
            }
        }
        let mut updates = updates.into_values().collect::<Vec<_>>();
        updates.sort_by_key(|(loc, _)| (loc.step, loc.action));
        for (loc, ids) in updates {
            if let Some(canonical) = actions::subagents(&ids)
                && self.action(loc)["canonical"] != canonical
            {
                self.update_action(loc, json!({"canonical": canonical}), at);
            }
        }
    }

    fn fork_source_for_action(&self, action: &Value) -> Option<String> {
        let args = &action["arguments"];
        let reference = args["resume_from"]
            .as_str()
            .or_else(|| args["resumeFrom"].as_str())
            .or_else(|| {
                args["fork"]
                    .as_str()
                    .filter(|s| !s.eq_ignore_ascii_case("coordinator"))
            })?
            .trim();
        if reference.is_empty() {
            return None;
        }
        let target = self.child_index.get(reference).copied().or_else(|| {
            let mut matches = self
                .children
                .iter()
                .enumerate()
                .filter(|(_, child)| child.native.display_name.as_deref() == Some(reference));
            let (index, _) = matches.next()?;
            matches.next().is_none().then_some(index)
        });
        Some(target.map_or_else(
            || "(unknown)".to_owned(),
            |index| self.children[index].trace.id.clone(),
        ))
    }

    async fn load_child(&mut self, idx: usize, at: &str) {
        let child = &self.children[idx];
        if child.loaded {
            return;
        }
        let result = transcript::load(&self.state_root, &child.native.id).await;
        let mut partial = self.children[idx].trace.header["status"] != "completed";
        match result {
            Ok(transcript) => self.add_child_steps(idx, transcript, at),
            Err(error) => {
                tracing::debug!(error = %self.redactor.scrub(&error.to_string()), "ATIF subagent transcript unavailable");
                self.children[idx].trace.header["extensions"][EXT]["partial_reason"] =
                    json!("subagent_transcript_unavailable");
                partial = true;
                self.fallback_child_steps(idx, at);
            }
        }
        let child = &mut self.children[idx];
        child.loaded = true;
        let mut patch = json!({});
        if let Some(usage) = child.native.usage.as_ref() {
            let mut metrics =
                document::token_metrics(usage.input_tokens, usage.output_tokens, None, None, None);
            if let Some(tokens) = usage.total_tokens {
                metrics["total_tokens"] = json!(tokens);
            }
            if let Some(cost) = usage.cost_microusd {
                child.trace.header["extensions"][EXT]["reported_cost_microusd"] = json!(cost);
            }
            child.trace.header["extensions"][EXT]["usage_status"] = json!(usage.status);
            if metrics.as_object().is_some_and(|fields| !fields.is_empty()) {
                child.trace.header["extensions"][EXT]["reported_usage"] = metrics;
            }
        }
        if partial {
            child.trace.header["extensions"][EXT]["partial"] = json!(true);
        }
        if let Some(extra) = child.trace.header.get("extensions") {
            patch["extensions"] = extra.clone();
        }
        self.event(Some(idx), "trajectory", patch, None, at);
    }

    fn fallback_child_steps(&mut self, idx: usize, at: &str) {
        let native = &self.children[idx].native;
        let mut steps = Vec::new();
        if let Some(prompt) = &native.prompt {
            steps.push(json!({"source": "user", "content": [self.redactor.text(prompt)]}));
        }
        if let Some(result) = &native.result {
            steps.push(json!({
                "source": "system",
                "content": [self.redactor.text(result)],
                "extensions": {(EXT): {"terminal_report_only": true}},
            }));
        }
        for value in steps {
            self.push_child_step(idx, value, at);
        }
    }

    fn add_child_steps(&mut self, idx: usize, transcript: transcript::Transcript, at: &str) {
        let prefix = transcript.fork_prefix.as_ref().map(|(end, _)| *end);
        let child = &self.children[idx];
        let source_id = child.fork_source.as_ref().map_or_else(
            || child.trace.header["parent_trajectory_id"].clone(),
            |id| json!(id),
        );
        if let Some(prefix) = prefix {
            let header = &mut self.children[idx].trace.header;
            header["extensions"][EXT]["fork_prefix_message_count"] = json!(prefix);
            header["extensions"][EXT]["fork_source_trajectory_id"] = source_id.clone();
            if !self.stream {
                header["parent_steps_excluded"] = json!(false);
            }
        }
        let mut projected = Vec::<Value>::new();
        let mut calls = HashMap::new();
        let mut anchors = Vec::new();
        let mut nudges = transcript.nudges.iter().peekable();
        let mut last_message_step = None;
        for (index, message) in transcript
            .messages
            .iter()
            .map(Some)
            .chain([None])
            .enumerate()
        {
            while let Some(nudge) = nudges.next_if(|nudge| nudge.after_message_count == index) {
                projected.push(json!({
                    "source": "system",
                    "content": [self.redactor.text(&nudge.text)],
                    "extensions": {(EXT): {
                        "input_provenance": "request_nudge",
                        "turn_id": self.redactor.scrub(&nudge.turn_id),
                        "request_index": nudge.request_index,
                        "after_message_count": nudge.after_message_count,
                    }},
                }));
            }
            let Some(message) = message else { break };
            let inherited = prefix.is_some_and(|end| index < end);
            if self.stream && inherited {
                continue;
            }
            if prefix == Some(index) {
                calls.clear();
            }
            let mut step = if message.role.is_assistant_like() {
                let step_number = projected.len() + 1;
                let mut value = json!({"source": "agent"});
                if !inherited && let Some(model) = &self.children[idx].native.model {
                    value["model"] = json!({"name": model});
                }
                for block in &message.content {
                    match block {
                        ContentBlock::Text { text, .. } => {
                            push_part(&mut value, "content", self.redactor.text(text));
                        }
                        ContentBlock::Thinking {
                            thinking,
                            redacted_data,
                            ..
                        } => {
                            let part = if let Some(data) =
                                redacted_data.as_ref().filter(|data| !data.is_empty())
                            {
                                json!({"type": "reasoning", "reasoning": {"signature": data}})
                            } else if !thinking.is_empty() {
                                self.redactor.reasoning(thinking)
                            } else {
                                continue;
                            };
                            push_part(&mut value, "content", part);
                        }
                        ContentBlock::ToolUse {
                            id,
                            name,
                            input,
                            execution_id,
                            ..
                        }
                        | ContentBlock::ServerToolUse {
                            id,
                            name,
                            input,
                            kind: execution_id,
                            ..
                        } => {
                            let server = matches!(block, ContentBlock::ServerToolUse { .. });
                            let action_index = value["actions"].as_array().map_or(0, Vec::len);
                            let action_id = format!("s{step_number}-a{}", action_index + 1);
                            let mut action = self.redactor.action(&action_id, name, input);
                            let key = if server {
                                action["executor"] = json!("provider");
                                ToolCallKey::LegacyProvider(id)
                            } else if let Some(execution_id) = execution_id {
                                actions::add_execution_id(&mut action, execution_id);
                                ToolCallKey::Execution(execution_id)
                            } else {
                                ToolCallKey::LegacyProvider(id)
                            };
                            calls.insert(key, (projected.len(), action_index));
                            push_part(
                                &mut value,
                                "content",
                                json!({"type": "action", "action_id": action_id}),
                            );
                            value
                                .as_object_mut()
                                .expect("ATIF child step")
                                .entry("actions")
                                .or_insert_with(|| json!([]))
                                .as_array_mut()
                                .expect("ATIF child actions")
                                .push(action);
                        }
                        _ => {}
                    }
                }
                if message.role == codewhale_models::Role::InterruptedAssistant {
                    value["extensions"][EXT]["interrupted_response"] = json!(true);
                }
                value
            } else {
                for block in &message.content {
                    let (key, content, failed) = match block {
                        ContentBlock::ToolResult {
                            content, is_error, ..
                        } => (
                            block.tool_call_key().expect("tool result key"),
                            self.redactor.text(content),
                            *is_error == Some(true),
                        ),
                        ContentBlock::CodeExecutionToolResult {
                            tool_use_id,
                            content,
                        }
                        | ContentBlock::ToolSearchToolResult {
                            tool_use_id,
                            content,
                        }
                        | ContentBlock::WebSearchToolResult {
                            tool_use_id,
                            content,
                            ..
                        }
                        | ContentBlock::WebFetchToolResult {
                            tool_use_id,
                            content,
                            ..
                        } => (
                            ToolCallKey::LegacyProvider(tool_use_id),
                            self.redactor.text(&content.to_string()),
                            false,
                        ),
                        _ => continue,
                    };
                    if let Some(&(step, action_index)) = calls.get(&key) {
                        let action = &mut projected[step]["actions"][action_index];
                        if !inherited
                            && actions::is_spawn(action)
                            && let ContentBlock::ToolResult { content, .. } = block
                        {
                            let ids = extract_subagent_ids_from_result(None, content);
                            self.prepare_nested_links(idx, action, &ids, step, &mut anchors);
                        }
                        push_part(action, "output", content);
                        if failed {
                            action["errored"] = json!(true);
                        }
                    }
                }
                let Some(value) = projection::input_step(message, &self.redactor) else {
                    continue;
                };
                value
            };
            if inherited {
                step["original_trajectory_id"] = source_id.clone();
                step["original_trajectory_reason"] = json!("subagent");
            }
            if step["compaction"]["extensions"][EXT]["usage_unavailable"] == true {
                self.children[idx].trace.header["extensions"][EXT]["llm_call_count_incomplete"] =
                    json!(true);
            }
            last_message_step = Some(projected.len());
            projected.push(step);
        }
        self.children[idx].copy = Some(CopyBoundary {
            fingerprint: transcript.fingerprint,
            prefix_fingerprint: transcript
                .fork_prefix
                .filter(|(end, _)| *end > 0)
                .map(|(_, digest)| digest),
            last_message_step,
            has_nudges: !transcript.nudges.is_empty(),
        });
        let mut event_ids = Vec::new();
        for value in projected {
            event_ids.push(self.push_child_step(idx, value, at));
        }
        for (target, action_id, step, source) in anchors {
            let event_id = &event_ids[step];
            let header = &mut self.children[target].trace.header;
            if header.get("parent_action_id").is_some() {
                continue;
            }
            header["parent_action_id"] = json!(action_id);
            header["parent_event_id"] = json!(event_id);
            header["parent_step_id"] = json!(step + 1);
            self.children[target].fork_source = source;
        }
    }

    fn prepare_nested_links(
        &self,
        idx: usize,
        action: &mut Value,
        ids: &[String],
        step: usize,
        anchors: &mut Vec<(usize, Value, usize, Option<String>)>,
    ) {
        let mut children = Vec::new();
        for id in ids {
            let Some(&target) = self.child_index.get(id) else {
                continue;
            };
            let child = &self.children[target];
            if child.trace.header["parent_trajectory_id"] == self.children[idx].trace.id
                && child.trace.header.get("parent_action_id").is_none()
                && !children.contains(&child.trace.id)
            {
                children.push(child.trace.id.clone());
                anchors.push((
                    target,
                    action["action_id"].clone(),
                    step,
                    self.fork_source_for_action(action),
                ));
            }
        }
        if let Some(canonical) = actions::subagents(&children) {
            action["canonical"] = canonical;
        }
    }

    fn push_child_step(&mut self, idx: usize, mut value: Value, at: &str) -> String {
        let step_number = self.children[idx].trace.steps.len() + 1;
        value["step_id"] = json!(step_number);
        let response = (value["source"] == "agent").then_some(step_number - 1);
        let event_id = self.event(Some(idx), "step", event_step(value.clone()), response, at);
        if value.get("original_trajectory_id").is_none() {
            push_id(&mut value, event_id.clone());
            if let Some(actions) = value.get_mut("actions").and_then(Value::as_array_mut) {
                for action in actions {
                    push_id(action, event_id.clone());
                }
            }
        }
        self.children[idx].trace.steps.push(value);
        event_id
    }

    pub(super) async fn finish_children(&mut self) {
        let at = timestamp();
        for idx in self.child_order() {
            self.load_child(idx, &at).await;
        }
    }

    pub(super) fn finish_live_lineage(&mut self) {
        if !self.stream {
            return;
        }
        let at = timestamp();
        for idx in 0..self.children.len() {
            let child = &self.children[idx];
            let mut patch = json!({});
            let has_prefix = child
                .copy
                .as_ref()
                .is_some_and(|copy| copy.prefix_fingerprint.is_some());
            if has_prefix || child.fork_source.is_some() {
                let source = child.fork_source.as_ref().and_then(|id| {
                    self.children
                        .iter()
                        .find(|source| source.trace.id == *id && source.trace.id != child.trace.id)
                });
                let mut boundary = None;
                let mut delta = false;
                if let Some(source) = source {
                    patch["parent_trajectory_id"] = json!(source.trace.id);
                    patch["parent_reason"] = json!("fork");
                    if let Some(copy) = source.copy.as_ref()
                        && child
                            .copy
                            .as_ref()
                            .and_then(|copy| copy.prefix_fingerprint.as_ref())
                            == Some(&copy.fingerprint)
                        && let Some(step) = copy.last_message_step
                        && let Some(event_id) = source.trace.steps[step]["event_ids"][0].as_str()
                    {
                        patch["parent_event_id"] = json!(event_id);
                        boundary = Some(step + 1);
                        delta = !copy.has_nudges && copy.prefix_fingerprint.is_none();
                        if delta {
                            patch["parent_steps_excluded"] = json!(true);
                        }
                    }
                }
                let header = &mut self.children[idx].trace.header;
                header["extensions"][EXT]["spawn"]["parent_trajectory_id"] =
                    header["parent_trajectory_id"].clone();
                let fields = header.as_object_mut().expect("ATIF trajectory");
                for key in ["parent_action_id", "parent_event_id", "parent_step_id"] {
                    if let Some(value) = fields.remove(key) {
                        fields.entry("extensions").or_insert_with(|| json!({}))[EXT]["spawn"]
                            [key] = value;
                    }
                }
                if let Some(step) = boundary {
                    header["parent_step_id"] = json!(step);
                }
                if !delta && (has_prefix || self.children[idx].copy.is_none()) {
                    self.children[idx].trace.header["extensions"][EXT]["partial"] = json!(true);
                    self.children[idx].trace.header["extensions"][EXT]["fork_prefix_unavailable"] =
                        json!(true);
                }
                patch["extensions"] = self.children[idx].trace.header["extensions"].clone();
            } else {
                for key in ["parent_action_id", "parent_event_id"] {
                    if let Some(value) = child.trace.header.get(key) {
                        patch[key] = value.clone();
                    }
                }
            }
            let fields = patch.as_object().expect("ATIF lineage patch");
            if !fields.is_empty() {
                let header = &mut self.children[idx].trace.header;
                for (field, value) in fields {
                    header[field] = value.clone();
                }
                self.event(Some(idx), "trajectory", patch, None, &at);
            }
        }
    }

    pub(super) fn mark_open_children(&mut self) {
        for idx in 0..self.children.len() {
            if !self.children[idx].loaded {
                let header = &mut self.children[idx].trace.header;
                header["extensions"][EXT]["partial"] = json!(true);
                header["extensions"][EXT]["partial_reason"] =
                    json!("interrupted_before_transcript_export");
                let patch = json!({"extensions": header["extensions"]});
                self.event(Some(idx), "trajectory", patch, None, &timestamp());
            }
        }
    }

    pub(super) fn child_order(&self) -> Vec<usize> {
        let mut visited = vec![false; self.children.len()];
        let mut order = Vec::with_capacity(self.children.len());
        for idx in 0..self.children.len() {
            let mut path = Vec::new();
            let mut cursor = Some(idx);
            while let Some(parent) = cursor.filter(|&parent| !visited[parent]) {
                visited[parent] = true;
                path.push(parent);
                cursor = self.parent(parent);
            }
            order.extend(path.into_iter().rev());
        }
        order
    }

    fn parent(&self, child: usize) -> Option<usize> {
        self.children[child]
            .native
            .parent_run_id
            .as_ref()
            .and_then(|id| self.child_index.get(id))
            .copied()
    }

    pub(super) fn derive_lineage(&self, header: &mut Value, child: Option<usize>) {
        let trace = child.map_or(&self.root, |idx| &self.children[idx].trace);
        let mut ancestors = Vec::new();
        let mut cursor = child;
        while let Some(idx) = cursor {
            if ancestors.len() >= self.children.len() {
                return;
            }
            let Some(parent_id) = self.children[idx].trace.header["parent_trajectory_id"].as_str()
            else {
                return;
            };
            ancestors.push(parent_id);
            cursor = self.parent(idx);
            if cursor.is_none() && parent_id != self.root.id {
                return;
            }
        }
        ancestors.reverse();
        header["trajectory_depth"] = json!(ancestors.len());
        header["ancestor_trajectory_ids"] = json!(ancestors);
        let children = self
            .children
            .iter()
            .filter(|child| child.trace.header["parent_trajectory_id"] == trace.id)
            .map(|child| &child.trace.id)
            .collect::<Vec<_>>();
        if !children.is_empty() {
            header["child_trajectory_ids"] = json!(children);
        }
    }
}
