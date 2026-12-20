use anyhow::Result;
use chrono::Utc;
use codewhale_engine::core::events::{Event, TurnOutcomeStatus};
use codewhale_engine::tools::subagent::{
    AgentRunUsage, load_subagent_transcript_artifact, subagent_status_name,
};
use codewhale_engine::tools::truncate::spillover_root;
use codewhale_models::{ContentBlock, Message, Usage};
use codewhale_runtime::artifacts::{
    artifact_sessions_root, is_valid_session_id, open_session_relative,
    session_artifact_relative_path,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};

mod v2;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, clap::ValueEnum)]
pub enum AtifVersion {
    #[default]
    #[value(name = "1")]
    V1,
    #[value(name = "2")]
    V2,
    #[value(name = "2-events")]
    V2Events,
}

pub(crate) struct ExecExport(Export);

enum Export {
    V1(Box<AtifRecorder>),
    V2(Box<v2::Recorder>),
}

pub(crate) struct ExecExportContext<'a> {
    pub session_id: &'a str,
    pub workspace: &'a Path,
    pub state_root: &'a Path,
    pub model: &'a str,
    pub client: &'a codewhale_engine::client::CodewhaleClient,
    pub prompt: &'a str,
    pub user_content: &'a str,
}

pub(crate) enum PendingExecExport {
    Legacy {
        path: PathBuf,
        session_id: String,
        state_root: PathBuf,
        model: String,
        prompt: String,
    },
    Ready(Option<ExecExport>),
}

impl PendingExecExport {
    pub(crate) async fn prepare(
        export: Option<(PathBuf, AtifVersion)>,
        context: ExecExportContext<'_>,
    ) -> Result<Self> {
        let Some((path, version)) = export else {
            return Ok(Self::Ready(None));
        };
        let session_id = context.session_id.to_owned();
        let state_root = context.state_root.to_owned();
        let model = context.model.to_owned();
        if version == AtifVersion::V1 {
            return Ok(Self::Legacy {
                path,
                session_id,
                state_root,
                model,
                prompt: context.prompt.to_owned(),
            });
        }
        let mut recorder = Box::new(v2::Recorder::new(
            path,
            version,
            session_id,
            context.workspace.to_owned(),
            model,
            context.user_content,
        ));
        let state_root = match tokio::fs::canonicalize(&state_root).await {
            Ok(root) => root,
            Err(error) => {
                tracing::debug!(%error, "could not resolve ATIF manager state root");
                state_root
            }
        };
        recorder.set_context(state_root, context.client.clone());
        recorder.start().await?;
        Ok(Self::Ready(Some(ExecExport(Export::V2(recorder)))))
    }

    pub(crate) fn submitted(self) -> Option<ExecExport> {
        match self {
            Self::Legacy {
                path,
                session_id,
                state_root,
                model,
                prompt,
            } => Some(ExecExport(Export::V1(Box::new(AtifRecorder::new(
                path, session_id, state_root, model, &prompt,
            ))))),
            Self::Ready(mut recorder) => {
                if let Some(ExecExport(Export::V2(recorder))) = &mut recorder {
                    recorder.arm();
                }
                recorder
            }
        }
    }
}

impl ExecExport {
    pub(crate) fn is_v2(&self) -> bool {
        matches!(self.0, Export::V2(_))
    }

    pub(crate) async fn observe(&mut self, event: &Event) {
        match &mut self.0 {
            Export::V1(recorder) => {
                if recorder.observe_event(event) {
                    recorder.checkpoint().await;
                }
            }
            Export::V2(recorder) => recorder.observe(event).await,
        }
    }

    pub(crate) async fn finalize(
        &mut self,
        partial_reason: Option<String>,
        error: Option<&str>,
    ) -> Result<()> {
        match &mut self.0 {
            Export::V1(recorder) => recorder.finalize(partial_reason).await,
            Export::V2(recorder) => recorder.finalize(partial_reason, error).await,
        }
    }
}

pub const ATIF_SCHEMA_VERSION: &str = "ATIF-v1.7";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AtifTrajectory {
    pub schema_version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trajectory_id: Option<String>,
    pub agent: AtifAgent,
    pub steps: Vec<AtifStep>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub final_metrics: Option<AtifFinalMetrics>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subagent_trajectories: Option<Vec<AtifTrajectory>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extra: Option<Map<String, Value>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AtifAgent {
    pub name: String,
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AtifStep {
    pub step_id: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timestamp: Option<String>,
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_name: Option<String>,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_content: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_calls: Option<Vec<AtifToolCall>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observation: Option<AtifObservation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metrics: Option<AtifMetrics>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extra: Option<Map<String, Value>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AtifToolCall {
    pub tool_call_id: String,
    pub function_name: String,
    pub arguments: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AtifObservation {
    pub results: Vec<AtifObservationResult>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AtifObservationResult {
    pub source_call_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subagent_trajectory_ref: Option<Vec<AtifSubagentRef>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extra: Option<Map<String, Value>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AtifSubagentRef {
    pub trajectory_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AtifMetrics {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completion_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cached_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost_usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extra: Option<Map<String, Value>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AtifFinalMetrics {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_prompt_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_completion_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_cached_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_cost_usd: Option<f64>,
    pub total_steps: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extra: Option<Map<String, Value>>,
}

#[derive(Debug, Clone)]
struct PendingAgentStep {
    timestamp: String,
    model_name: Option<String>,
    text: String,
    reasoning: String,
    tool_calls: Vec<AtifToolCall>,
    results: Vec<AtifObservationResult>,
    metrics: Option<AtifMetrics>,
    extra: Map<String, Value>,
    saw_tool_result: bool,
}

impl PendingAgentStep {
    fn new(model_name: Option<String>) -> Self {
        Self {
            timestamp: Utc::now().to_rfc3339(),
            model_name,
            text: String::new(),
            reasoning: String::new(),
            tool_calls: Vec::new(),
            results: Vec::new(),
            metrics: None,
            extra: Map::new(),
            saw_tool_result: false,
        }
    }

    fn has_content(&self) -> bool {
        !self.text.is_empty()
            || !self.reasoning.is_empty()
            || !self.tool_calls.is_empty()
            || !self.results.is_empty()
            || self.metrics.is_some()
    }

    fn into_step(self, step_id: usize) -> AtifStep {
        AtifStep {
            step_id,
            timestamp: Some(self.timestamp),
            source: "agent".to_string(),
            model_name: self.model_name,
            message: self.text,
            reasoning_content: (!self.reasoning.is_empty()).then_some(self.reasoning),
            tool_calls: (!self.tool_calls.is_empty()).then_some(self.tool_calls),
            observation: (!self.results.is_empty()).then_some(AtifObservation {
                results: self.results,
            }),
            metrics: self.metrics,
            extra: (!self.extra.is_empty()).then_some(self.extra),
        }
    }
}

#[derive(Debug, Clone)]
struct SubagentRecord {
    id: String,
    model: Option<String>,
    display_name: Option<String>,
    parent_run_id: Option<String>,
    spawn_depth: Option<u32>,
    route_source: Option<String>,
    prompt: Option<String>,
    result: Option<String>,
    outcome: Option<String>,
    limit_kind: Option<String>,
    usage: Option<AgentRunUsage>,
    started_at: Option<String>,
    completed_at: Option<String>,
}

#[derive(Debug, Clone)]
struct AtifSnapshot {
    session_id: String,
    state_root: PathBuf,
    model_name: Option<String>,
    version: String,
    steps: Vec<AtifStep>,
    subagents: Vec<SubagentRecord>,
    turn_status: Option<TurnOutcomeStatus>,
    turn_error: Option<String>,
    terminal_usage: Option<Usage>,
    saw_step_usage: bool,
    compaction_count: u64,
    pending_spillover: HashMap<String, Value>,
    partial_reason: Option<String>,
    load_subagents: bool,
}

pub struct AtifRecorder {
    output_path: PathBuf,
    session_id: String,
    state_root: PathBuf,
    model_name: Option<String>,
    version: String,
    steps: Vec<AtifStep>,
    current: Option<PendingAgentStep>,
    call_to_step: HashMap<String, usize>,
    subagents: Vec<SubagentRecord>,
    subagent_index: HashMap<String, usize>,
    turn_status: Option<TurnOutcomeStatus>,
    turn_error: Option<String>,
    terminal_usage: Option<Usage>,
    saw_step_usage: bool,
    compaction_count: u64,
    pending_spillover: HashMap<String, Value>,
    finalized: bool,
}

impl AtifRecorder {
    pub fn new(
        output_path: PathBuf,
        session_id: String,
        state_root: PathBuf,
        model_name: String,
        prompt: &str,
    ) -> Self {
        let mut recorder = Self {
            output_path,
            session_id,
            state_root,
            model_name: (!model_name.trim().is_empty()).then_some(model_name),
            version: env!("CARGO_PKG_VERSION").to_string(),
            steps: Vec::new(),
            current: None,
            call_to_step: HashMap::new(),
            subagents: Vec::new(),
            subagent_index: HashMap::new(),
            turn_status: None,
            turn_error: None,
            terminal_usage: None,
            saw_step_usage: false,
            compaction_count: 0,
            pending_spillover: HashMap::new(),
            finalized: false,
        };
        recorder.steps.push(AtifStep {
            step_id: 1,
            timestamp: Some(Utc::now().to_rfc3339()),
            source: "user".to_string(),
            model_name: None,
            message: prompt.to_string(),
            reasoning_content: None,
            tool_calls: None,
            observation: None,
            metrics: None,
            extra: None,
        });
        recorder
    }

    pub fn observe_event(&mut self, event: &Event) -> bool {
        match event {
            Event::SessionUpdated {
                session_id, model, ..
            } => {
                if !session_id.trim().is_empty() {
                    self.session_id = session_id.clone();
                }
                if !model.trim().is_empty() {
                    self.model_name = Some(model.clone());
                }
                false
            }
            Event::TurnStarted { .. } => {
                self.flush_current_step();
                false
            }
            Event::ThinkingDelta { content, .. } => {
                if !content.is_empty() {
                    self.flush_if_previous_step_settled();
                    self.ensure_current().reasoning.push_str(content);
                }
                false
            }
            Event::MessageDelta { content, .. } => {
                if !content.is_empty() {
                    self.flush_if_previous_step_settled();
                    self.ensure_current().text.push_str(content);
                }
                false
            }
            Event::ToolCallStarted {
                id, name, input, ..
            } => {
                self.flush_if_tool_results_received();
                let current = self.ensure_current();
                current.tool_calls.push(AtifToolCall {
                    tool_call_id: id.clone(),
                    function_name: name.clone(),
                    arguments: normalize_arguments(input),
                });
                false
            }
            Event::ToolCallComplete {
                id, name, result, ..
            } => {
                let (content, extra, subagent_ids, pending_meta) = match result {
                    Ok(output) => {
                        let mut extra = Map::new();
                        if !output.success {
                            extra.insert("is_error".to_string(), Value::Bool(true));
                        }
                        if let Some(artifact_id) = output
                            .metadata
                            .as_ref()
                            .and_then(|m| m.get("artifact_id"))
                            .and_then(Value::as_str)
                        {
                            extra.insert(
                                "artifact_id".to_string(),
                                Value::String(artifact_id.to_string()),
                            );
                        }
                        let pending_meta = output
                            .metadata
                            .as_ref()
                            .filter(|meta| needs_spillover_recovery(meta))
                            .cloned();
                        let subagent_ids = if is_subagent_tool_name(name) {
                            extract_subagent_ids_from_result(
                                output.metadata.as_ref(),
                                &output.content,
                            )
                        } else {
                            Vec::new()
                        };
                        (output.content.clone(), extra, subagent_ids, pending_meta)
                    }
                    Err(err) => {
                        let raw_error = err.to_string();
                        let mut extra = Map::new();
                        extra.insert("is_error".to_string(), Value::Bool(true));
                        let pending_meta = err
                            .metadata()
                            .filter(|meta| needs_spillover_recovery(meta))
                            .cloned();
                        (raw_error, extra, Vec::new(), pending_meta)
                    }
                };
                if let Some(meta) = pending_meta {
                    self.pending_spillover.insert(id.clone(), meta);
                }
                let mut result_extra = extra;
                if !subagent_ids.is_empty() {
                    result_extra.insert(
                        "subagent_ids".to_string(),
                        Value::Array(subagent_ids.iter().cloned().map(Value::String).collect()),
                    );
                }
                let obs = AtifObservationResult {
                    source_call_id: id.clone(),
                    content: Some(content),
                    subagent_trajectory_ref: None,
                    extra: (!result_extra.is_empty()).then_some(result_extra),
                };
                if let Some(&step_idx) = self.call_to_step.get(id)
                    && let Some(step) = self.steps.get_mut(step_idx)
                {
                    step.observation
                        .get_or_insert_with(|| AtifObservation {
                            results: Vec::new(),
                        })
                        .results
                        .push(obs);
                } else {
                    let current = self.ensure_current();
                    current.saw_tool_result = true;
                    current.results.push(obs);
                }
                false
            }
            Event::TurnUsage {
                usage,
                duration_ms,
                first_token_ms,
                request_ms,
                finish_reason,
                ..
            } => {
                self.saw_step_usage = true;
                let metrics = build_step_metrics(
                    usage,
                    *duration_ms,
                    *first_token_ms,
                    *request_ms,
                    finish_reason.as_deref(),
                );
                let current = self.ensure_current();
                if let Some(reason) = finish_reason {
                    current
                        .extra
                        .insert("stop_reason".to_string(), Value::String(reason.clone()));
                }
                current.metrics = Some(metrics);
                true
            }
            Event::CompactionCompleted {
                id,
                auto,
                messages_before,
                messages_after,
                ..
            } => {
                self.flush_current_step();
                self.compaction_count = self.compaction_count.saturating_add(1);
                let mut extra = Map::new();
                extra.insert("compaction".to_string(), Value::Bool(true));
                extra.insert("compaction_id".to_string(), Value::String(id.clone()));
                extra.insert("auto".to_string(), Value::Bool(*auto));
                if let Some(before) = messages_before {
                    extra.insert("messages_before".to_string(), json!(before));
                }
                if let Some(after) = messages_after {
                    extra.insert("messages_after".to_string(), json!(after));
                }
                let detail = match (messages_before, messages_after) {
                    (Some(before), Some(after)) => format!(" ({before} -> {after} messages)"),
                    _ => String::new(),
                };
                self.push_system_step(
                    format!("[COMPACTED HISTORY] Context compaction ran{detail}."),
                    extra,
                );
                true
            }
            Event::AgentSpawned {
                id,
                prompt,
                parent_run_id,
                spawn_depth,
                model,
                route_source,
                display_name,
                ..
            } => {
                let record = self.ensure_subagent(id);
                if !model.trim().is_empty() {
                    record.model = Some(model.clone());
                }
                record.display_name = display_name.clone().or(record.display_name.take());
                record.parent_run_id = parent_run_id.clone().or(record.parent_run_id.take());
                record.spawn_depth = Some(*spawn_depth);
                record.route_source = route_source.clone().or(record.route_source.take());
                if record.prompt.is_none() && !prompt.is_empty() {
                    record.prompt = Some(prompt.clone());
                }
                if record.started_at.is_none() {
                    record.started_at = Some(Utc::now().to_rfc3339());
                }
                false
            }
            Event::AgentComplete {
                id,
                result,
                outcome,
                limit_kind,
                parent_run_id,
                spawn_depth,
                usage,
                display_name,
                ..
            } => {
                let record = self.ensure_subagent(id);
                record.result = Some(result.clone());
                record.outcome = outcome
                    .as_ref()
                    .map(|status| subagent_status_name(status).to_string());
                record.limit_kind = limit_kind.as_ref().map(|kind| format!("{kind:?}"));
                if record.parent_run_id.is_none() {
                    record.parent_run_id = parent_run_id.clone();
                }
                if record.spawn_depth.is_none() {
                    record.spawn_depth = *spawn_depth;
                }
                if record.display_name.is_none() {
                    record.display_name = display_name.clone();
                }
                if let Some(usage) = usage.clone().filter(AgentRunUsage::has_measured_values) {
                    record.usage = Some(usage);
                }
                record.completed_at = Some(Utc::now().to_rfc3339());
                true
            }
            Event::TurnComplete {
                status,
                error,
                usage,
                ..
            } => {
                self.flush_current_step();
                self.turn_status = Some(*status);
                if let Some(error) = error.as_ref().filter(|text| !text.trim().is_empty()) {
                    self.turn_error = Some(error.clone());
                }
                self.terminal_usage = Some(usage.clone());
                true
            }
            Event::Error {
                envelope,
                recoverable,
            } => {
                if !recoverable {
                    self.turn_error = Some(envelope.message.clone());
                }
                false
            }
            _ => false,
        }
    }

    pub async fn checkpoint(&self) {
        let path = self.output_path.clone();
        let snapshot = self.snapshot(None, false);
        let result = tokio::task::spawn_blocking(move || {
            let trajectory = build_trajectory(snapshot, |candidate| candidate.canonicalize().ok());
            write_trajectory_atomic(&path, &trajectory)
        })
        .await;
        match result {
            Ok(Ok(())) => {}
            Ok(Err(error)) => {
                tracing::warn!(%error, path = %self.output_path.display(), "ATIF checkpoint write failed");
            }
            Err(error) => {
                tracing::warn!(%error, path = %self.output_path.display(), "ATIF checkpoint task failed");
            }
        }
    }

    pub async fn finalize(&mut self, partial_reason: Option<String>) -> Result<()> {
        self.flush_current_step();
        self.finalized = true;
        let path = self.output_path.clone();
        let snapshot = self.snapshot(partial_reason, true);
        tokio::task::spawn_blocking(move || {
            let trajectory = build_trajectory(snapshot, |candidate| candidate.canonicalize().ok());
            write_trajectory_atomic(&path, &trajectory)
        })
        .await
        .map_err(|error| anyhow::anyhow!("ATIF finalize task failed: {error}"))?
    }

    pub fn finalize_sync(&mut self, partial_reason: Option<String>) -> Result<()> {
        self.flush_current_step();
        self.finalized = true;
        let snapshot = self.snapshot(partial_reason, true);
        let trajectory = build_trajectory(snapshot, |_| None);
        write_trajectory_atomic(&self.output_path, &trajectory)
    }

    #[cfg(test)]
    pub fn build_trajectory_for_test(&mut self, partial_reason: Option<String>) -> AtifTrajectory {
        self.flush_current_step();
        build_trajectory(self.snapshot(partial_reason, true), |candidate| {
            candidate.canonicalize().ok()
        })
    }

    fn ensure_current(&mut self) -> &mut PendingAgentStep {
        let model = self.model_name.clone();
        self.current
            .get_or_insert_with(|| PendingAgentStep::new(model))
    }

    fn flush_if_previous_step_settled(&mut self) {
        if self
            .current
            .as_ref()
            .is_some_and(|step| step.saw_tool_result || step.metrics.is_some())
        {
            self.flush_current_step();
        }
    }

    fn flush_if_tool_results_received(&mut self) {
        if self
            .current
            .as_ref()
            .is_some_and(|step| step.saw_tool_result)
        {
            self.flush_current_step();
        }
    }

    fn flush_current_step(&mut self) {
        let Some(pending) = self.current.take() else {
            return;
        };
        if !pending.has_content() {
            return;
        }
        let step_idx = self.steps.len();
        let step_id = step_idx + 1;
        for call in &pending.tool_calls {
            self.call_to_step
                .insert(call.tool_call_id.clone(), step_idx);
        }
        let mut step = pending.into_step(step_id);
        if let Some(ref extra) = step.extra
            && extra.is_empty()
        {
            step.extra = None;
        }
        self.steps.push(step);
    }

    fn push_system_step(&mut self, message: String, extra: Map<String, Value>) {
        let step_id = self.steps.len() + 1;
        self.steps.push(AtifStep {
            step_id,
            timestamp: Some(Utc::now().to_rfc3339()),
            source: "system".to_string(),
            model_name: None,
            message,
            reasoning_content: None,
            tool_calls: None,
            observation: None,
            metrics: None,
            extra: (!extra.is_empty()).then_some(extra),
        });
    }

    fn ensure_subagent(&mut self, id: &str) -> &mut SubagentRecord {
        if let Some(&idx) = self.subagent_index.get(id) {
            return &mut self.subagents[idx];
        }
        let idx = self.subagents.len();
        self.subagent_index.insert(id.to_string(), idx);
        self.subagents.push(SubagentRecord {
            id: id.to_string(),
            model: None,
            display_name: None,
            parent_run_id: None,
            spawn_depth: None,
            route_source: None,
            prompt: None,
            result: None,
            outcome: None,
            limit_kind: None,
            usage: None,
            started_at: None,
            completed_at: None,
        });
        &mut self.subagents[idx]
    }

    fn snapshot(&self, partial_reason: Option<String>, load_subagents: bool) -> AtifSnapshot {
        let mut steps = self.steps.clone();
        if let Some(pending) = self.current.clone().filter(PendingAgentStep::has_content) {
            steps.push(pending.into_step(steps.len() + 1));
        }
        AtifSnapshot {
            session_id: self.session_id.clone(),
            state_root: self.state_root.clone(),
            model_name: self.model_name.clone(),
            version: self.version.clone(),
            steps,
            subagents: self.subagents.clone(),
            turn_status: self.turn_status,
            turn_error: self.turn_error.clone(),
            terminal_usage: self.terminal_usage.clone(),
            saw_step_usage: self.saw_step_usage,
            compaction_count: self.compaction_count,
            pending_spillover: self.pending_spillover.clone(),
            partial_reason,
            load_subagents,
        }
    }
}

impl Drop for AtifRecorder {
    fn drop(&mut self) {
        if self.finalized {
            return;
        }
        let reason = if self.turn_status.is_none() {
            Some("interrupted_before_finalize".to_string())
        } else {
            None
        };
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            if let Err(error) = self.finalize_sync(reason) {
                tracing::warn!(%error, path = %self.output_path.display(), "ATIF interrupted trajectory write failed");
            }
            return;
        };
        let path = self.output_path.clone();
        let snapshot = self.snapshot(reason, true);
        handle.spawn_blocking(move || {
            let trajectory = build_trajectory(snapshot, |candidate| candidate.canonicalize().ok());
            if let Err(error) = write_trajectory_atomic(&path, &trajectory) {
                tracing::warn!(%error, path = %path.display(), "ATIF interrupted trajectory write failed");
            }
        });
    }
}

fn build_trajectory<F>(mut snapshot: AtifSnapshot, canonicalize: F) -> AtifTrajectory
where
    F: Fn(&Path) -> Option<PathBuf>,
{
    let unrecovered_truncations = resolve_pending_spillovers(
        &mut snapshot.steps,
        &snapshot.pending_spillover,
        &snapshot.session_id,
        &canonicalize,
    );
    let mut subagent_trajectories = Vec::new();
    let mut unrecovered_subagents = 0_u64;
    let mut embedded_subagent_ids: BTreeSet<String> = BTreeSet::new();

    if snapshot.load_subagents && !snapshot.subagents.is_empty() {
        let known_subagent_ids: BTreeSet<String> = snapshot
            .subagents
            .iter()
            .map(|record| record.id.clone())
            .collect();
        for record in &snapshot.subagents {
            let (child, missing_transcript) = build_subagent_trajectory(
                &snapshot.state_root,
                &snapshot.version,
                snapshot.model_name.as_deref(),
                record,
                &known_subagent_ids,
            );
            if missing_transcript {
                unrecovered_subagents = unrecovered_subagents.saturating_add(1);
            }
            embedded_subagent_ids.insert(record.id.clone());
            subagent_trajectories.push(child);
        }
    }

    attach_subagent_refs(&mut snapshot.steps, &embedded_subagent_ids);

    let mut final_metrics = compute_final_metrics(&snapshot.steps, None, None);
    let mut extra = Map::new();
    if !snapshot.saw_step_usage
        && let Some(usage) = snapshot.terminal_usage.as_ref()
        && (usage.input_tokens > 0 || usage.output_tokens > 0)
    {
        final_metrics.total_prompt_tokens = Some(u64::from(usage.input_tokens));
        final_metrics.total_completion_tokens = Some(u64::from(usage.output_tokens));
        final_metrics.total_cached_tokens = usage.prompt_cache_hit_tokens.map(u64::from);
        let mut fm_extra = final_metrics.extra.take().unwrap_or_default();
        if let Some(reasoning) = usage.reasoning_tokens {
            fm_extra.insert("reasoning_tokens".to_string(), json!(reasoning));
        }
        if let Some(cache_write) = usage.prompt_cache_write_tokens {
            fm_extra.insert("cache_write_tokens".to_string(), json!(cache_write));
        }
        if !fm_extra.is_empty() {
            final_metrics.extra = Some(fm_extra);
        }
        extra.insert(
            "usage_source".to_string(),
            Value::String("turn_complete".to_string()),
        );
    }

    if let Some(status) = snapshot.turn_status {
        extra.insert(
            "status".to_string(),
            Value::String(format!("{status:?}").to_lowercase()),
        );
    }
    if let Some(error) = snapshot.turn_error {
        extra.insert("error".to_string(), Value::String(error));
    }
    if snapshot.compaction_count > 0 {
        extra.insert(
            "compaction_count".to_string(),
            json!(snapshot.compaction_count),
        );
    }
    if unrecovered_truncations > 0 {
        extra.insert(
            "truncated_tool_outputs_unrecovered".to_string(),
            json!(unrecovered_truncations),
        );
    }
    if unrecovered_subagents > 0 {
        extra.insert(
            "unrecovered_subagent_transcripts".to_string(),
            json!(unrecovered_subagents),
        );
    }
    let is_partial = snapshot.partial_reason.is_some()
        || unrecovered_truncations > 0
        || unrecovered_subagents > 0
        || matches!(
            snapshot.turn_status,
            Some(TurnOutcomeStatus::Failed | TurnOutcomeStatus::Interrupted)
        );
    if is_partial {
        extra.insert("partial".to_string(), Value::Bool(true));
        if let Some(reason) = snapshot.partial_reason {
            extra.insert("partial_reason".to_string(), Value::String(reason));
        }
    }

    AtifTrajectory {
        schema_version: ATIF_SCHEMA_VERSION.to_string(),
        session_id: (!snapshot.session_id.trim().is_empty()).then_some(snapshot.session_id),
        trajectory_id: None,
        agent: AtifAgent {
            name: "codewhale".to_string(),
            version: snapshot.version,
            model_name: snapshot.model_name,
        },
        steps: snapshot.steps,
        final_metrics: Some(final_metrics),
        subagent_trajectories: (!subagent_trajectories.is_empty()).then_some(subagent_trajectories),
        extra: (!extra.is_empty()).then_some(extra),
    }
}

fn build_subagent_trajectory(
    state_root: &Path,
    version: &str,
    fallback_model: Option<&str>,
    record: &SubagentRecord,
    known_subagent_ids: &BTreeSet<String>,
) -> (AtifTrajectory, bool) {
    let model_name = record
        .model
        .clone()
        .or_else(|| fallback_model.map(str::to_string));
    let mut extra = Map::new();
    if let Some(name) = record.display_name.as_ref() {
        extra.insert("display_name".to_string(), Value::String(name.clone()));
    }
    if let Some(parent) = record.parent_run_id.as_ref() {
        extra.insert("parent_run_id".to_string(), Value::String(parent.clone()));
    }
    if let Some(depth) = record.spawn_depth {
        extra.insert("spawn_depth".to_string(), json!(depth));
    }
    if let Some(route_source) = record.route_source.as_ref() {
        extra.insert(
            "route_source".to_string(),
            Value::String(route_source.clone()),
        );
    }
    if let Some(outcome) = record.outcome.as_ref() {
        extra.insert("outcome".to_string(), Value::String(outcome.clone()));
    }
    if let Some(limit_kind) = record.limit_kind.as_ref() {
        extra.insert("limit_kind".to_string(), Value::String(limit_kind.clone()));
    }

    let (mut steps, missing_transcript) =
        match load_subagent_transcript_artifact(state_root, &record.id) {
            Ok(messages) if !messages.is_empty() => (
                messages_to_steps(&messages, model_name.as_deref(), known_subagent_ids),
                false,
            ),
            _ => {
                let mut fallback = Vec::new();
                if let Some(prompt) = record.prompt.as_ref() {
                    fallback.push(AtifStep {
                        step_id: fallback.len() + 1,
                        timestamp: record.started_at.clone(),
                        source: "user".to_string(),
                        model_name: None,
                        message: prompt.clone(),
                        reasoning_content: None,
                        tool_calls: None,
                        observation: None,
                        metrics: None,
                        extra: None,
                    });
                }
                fallback.push(AtifStep {
                step_id: fallback.len() + 1,
                timestamp: record.completed_at.clone(),
                source: "system".to_string(),
                model_name: None,
                message:
                    "[COMPACTED HISTORY] Not recorded: subagent transcript artifact unavailable."
                        .to_string(),
                reasoning_content: None,
                tool_calls: None,
                observation: None,
                metrics: None,
                extra: Some(Map::from_iter([(
                    "reason".to_string(),
                    Value::String("subagent_transcript_unavailable".to_string()),
                )])),
            });
                if let Some(result) = record.result.as_ref() {
                    fallback.push(AtifStep {
                        step_id: fallback.len() + 1,
                        timestamp: record.completed_at.clone(),
                        source: "agent".to_string(),
                        model_name: model_name.clone(),
                        message: result.clone(),
                        reasoning_content: None,
                        tool_calls: None,
                        observation: None,
                        metrics: None,
                        extra: None,
                    });
                }
                extra.insert("partial".to_string(), Value::Bool(true));
                extra.insert(
                    "partial_reason".to_string(),
                    Value::String("subagent_transcript_unavailable".to_string()),
                );
                (fallback, true)
            }
        };

    attach_subagent_refs(&mut steps, known_subagent_ids);
    let final_metrics = compute_final_metrics(&steps, record.usage.as_ref(), None);

    (
        AtifTrajectory {
            schema_version: ATIF_SCHEMA_VERSION.to_string(),
            session_id: Some(record.id.clone()),
            trajectory_id: Some(record.id.clone()),
            agent: AtifAgent {
                name: "codewhale".to_string(),
                version: version.to_string(),
                model_name,
            },
            steps,
            final_metrics: Some(final_metrics),
            subagent_trajectories: None,
            extra: (!extra.is_empty()).then_some(extra),
        },
        missing_transcript,
    )
}

fn messages_to_steps(
    messages: &[Message],
    model_name: Option<&str>,
    known_subagent_ids: &BTreeSet<String>,
) -> Vec<AtifStep> {
    let mut steps: Vec<AtifStep> = Vec::new();
    let mut call_to_step: HashMap<String, usize> = HashMap::new();
    let mut call_to_name: HashMap<String, String> = HashMap::new();
    let mut id_to_canonical_call: HashMap<String, String> = HashMap::new();

    for message in messages {
        match message.role.as_str() {
            "user" => {
                let mut text_parts = Vec::new();
                for block in &message.content {
                    match block {
                        ContentBlock::Text { text, .. } => text_parts.push(text.as_str()),
                        ContentBlock::ToolResult {
                            tool_use_id,
                            execution_id,
                            content,
                            is_error,
                            ..
                        } => {
                            let call_key = execution_id
                                .as_deref()
                                .and_then(|id| id_to_canonical_call.get(id))
                                .or_else(|| id_to_canonical_call.get(tool_use_id.as_str()))
                                .map(String::as_str)
                                .unwrap_or_else(|| {
                                    execution_id.as_deref().unwrap_or(tool_use_id.as_str())
                                });
                            let mut extra = Map::new();
                            if *is_error == Some(true) {
                                extra.insert("is_error".to_string(), Value::Bool(true));
                            }
                            let tool_name = call_to_name
                                .get(call_key)
                                .map(String::as_str)
                                .unwrap_or_default();
                            if is_subagent_tool_name(tool_name) {
                                let ids = extract_subagent_ids_from_result(None, content);
                                if !ids.is_empty() {
                                    extra.insert(
                                        "subagent_ids".to_string(),
                                        Value::Array(ids.into_iter().map(Value::String).collect()),
                                    );
                                }
                            }
                            let obs = AtifObservationResult {
                                source_call_id: call_key.to_string(),
                                content: Some(content.clone()),
                                subagent_trajectory_ref: None,
                                extra: (!extra.is_empty()).then_some(extra),
                            };
                            attach_observation_result(&mut steps, &call_to_step, obs);
                        }
                        ContentBlock::ToolSearchToolResult {
                            tool_use_id,
                            content,
                        }
                        | ContentBlock::CodeExecutionToolResult {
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
                        } => {
                            let call_key = id_to_canonical_call
                                .get(tool_use_id.as_str())
                                .cloned()
                                .unwrap_or_else(|| tool_use_id.clone());
                            let obs = AtifObservationResult {
                                source_call_id: call_key,
                                content: Some(serde_json::to_string(content).unwrap_or_default()),
                                subagent_trajectory_ref: None,
                                extra: None,
                            };
                            attach_observation_result(&mut steps, &call_to_step, obs);
                        }
                        _ => {}
                    }
                }
                let joined = text_parts.join("\n");
                if !joined.is_empty() {
                    let step_id = steps.len() + 1;
                    steps.push(AtifStep {
                        step_id,
                        timestamp: None,
                        source: "user".to_string(),
                        model_name: None,
                        message: joined,
                        reasoning_content: None,
                        tool_calls: None,
                        observation: None,
                        metrics: None,
                        extra: None,
                    });
                }
            }
            "assistant" => {
                let mut text = String::new();
                let mut reasoning = String::new();
                let mut tool_calls = Vec::new();
                let mut extra = Map::new();
                let step_idx = steps.len();
                for block in &message.content {
                    match block {
                        ContentBlock::Text { text: part, .. } => text.push_str(part),
                        ContentBlock::Thinking {
                            thinking,
                            redacted_data,
                            ..
                        } => {
                            if !thinking.is_empty() {
                                reasoning.push_str(thinking);
                            } else if redacted_data.is_some() {
                                extra
                                    .insert("has_redacted_thinking".to_string(), Value::Bool(true));
                            }
                        }
                        ContentBlock::ToolUse {
                            id,
                            name,
                            input,
                            execution_id,
                            ..
                        } => {
                            let call_id = execution_id.clone().unwrap_or_else(|| id.clone());
                            id_to_canonical_call.insert(call_id.clone(), call_id.clone());
                            id_to_canonical_call.insert(id.clone(), call_id.clone());
                            call_to_step.insert(call_id.clone(), step_idx);
                            call_to_step.insert(id.clone(), step_idx);
                            call_to_name.insert(call_id.clone(), name.clone());
                            call_to_name.insert(id.clone(), name.clone());
                            tool_calls.push(AtifToolCall {
                                tool_call_id: call_id,
                                function_name: name.clone(),
                                arguments: normalize_arguments(input),
                            });
                        }
                        _ => {}
                    }
                }
                let step_id = step_idx + 1;
                steps.push(AtifStep {
                    step_id,
                    timestamp: None,
                    source: "agent".to_string(),
                    model_name: model_name.map(str::to_string),
                    message: text,
                    reasoning_content: (!reasoning.is_empty()).then_some(reasoning),
                    tool_calls: (!tool_calls.is_empty()).then_some(tool_calls),
                    observation: None,
                    metrics: None,
                    extra: (!extra.is_empty()).then_some(extra),
                });
            }
            _ => {}
        }
    }

    attach_subagent_refs(&mut steps, known_subagent_ids);
    steps
}

fn attach_observation_result(
    steps: &mut [AtifStep],
    call_to_step: &HashMap<String, usize>,
    obs: AtifObservationResult,
) {
    if let Some(&idx) = call_to_step.get(&obs.source_call_id)
        && let Some(step) = steps.get_mut(idx)
    {
        step.observation
            .get_or_insert_with(|| AtifObservation {
                results: Vec::new(),
            })
            .results
            .push(obs);
    }
}

fn attach_subagent_refs(steps: &mut [AtifStep], known_subagent_ids: &BTreeSet<String>) {
    for step in steps {
        let Some(observation) = step.observation.as_mut() else {
            continue;
        };
        for result in &mut observation.results {
            let Some(extra) = result.extra.as_mut() else {
                continue;
            };
            let Some(raw_ids) = extra.get("subagent_ids").and_then(Value::as_array) else {
                continue;
            };
            let refs: Vec<AtifSubagentRef> = raw_ids
                .iter()
                .filter_map(Value::as_str)
                .filter(|id| known_subagent_ids.contains(*id))
                .map(|id| AtifSubagentRef {
                    trajectory_id: id.to_string(),
                })
                .collect();
            extra.remove("subagent_ids");
            if !refs.is_empty() {
                result.subagent_trajectory_ref = Some(refs);
            }
            if extra.is_empty() {
                result.extra = None;
            }
        }
    }
}

fn build_step_metrics(
    usage: &Usage,
    duration_ms: u64,
    first_token_ms: Option<u64>,
    request_ms: Option<u64>,
    finish_reason: Option<&str>,
) -> AtifMetrics {
    let mut extra = Map::new();
    if let Some(reasoning) = usage.reasoning_tokens {
        extra.insert("reasoning_tokens".to_string(), json!(reasoning));
    }
    if let Some(cache_write) = usage.prompt_cache_write_tokens {
        extra.insert("cache_write_tokens".to_string(), json!(cache_write));
    }
    if let Some(cache_miss) = usage.prompt_cache_miss_tokens {
        extra.insert("cache_miss_tokens".to_string(), json!(cache_miss));
    }
    if let Some(replay) = usage.reasoning_replay_tokens {
        extra.insert("reasoning_replay_tokens".to_string(), json!(replay));
    }
    extra.insert("duration_ms".to_string(), json!(duration_ms));
    if let Some(ttft) = first_token_ms {
        extra.insert("first_token_ms".to_string(), json!(ttft));
    }
    if let Some(req_ms) = request_ms {
        extra.insert("request_ms".to_string(), json!(req_ms));
    }
    if let Some(reason) = finish_reason {
        extra.insert(
            "finish_reason".to_string(),
            Value::String(reason.to_string()),
        );
    }
    AtifMetrics {
        prompt_tokens: Some(u64::from(usage.input_tokens)),
        completion_tokens: Some(u64::from(usage.output_tokens)),
        cached_tokens: usage.prompt_cache_hit_tokens.map(u64::from),
        cost_usd: None,
        extra: (!extra.is_empty()).then_some(extra),
    }
}

fn compute_final_metrics(
    steps: &[AtifStep],
    subagent_usage: Option<&AgentRunUsage>,
    cost_override: Option<f64>,
) -> AtifFinalMetrics {
    let mut prompt_sum = 0_u64;
    let mut completion_sum = 0_u64;
    let mut cached_sum = 0_u64;
    let mut cost_sum = 0_f64;
    let mut reasoning_sum = 0_u64;
    let mut cache_write_sum = 0_u64;
    let mut saw_prompt = false;
    let mut saw_completion = false;
    let mut saw_cached = false;
    let mut saw_cost = false;
    let mut saw_reasoning = false;
    let mut saw_cache_write = false;

    for step in steps {
        let Some(metrics) = step.metrics.as_ref() else {
            continue;
        };
        if let Some(value) = metrics.prompt_tokens {
            prompt_sum = prompt_sum.saturating_add(value);
            saw_prompt = true;
        }
        if let Some(value) = metrics.completion_tokens {
            completion_sum = completion_sum.saturating_add(value);
            saw_completion = true;
        }
        if let Some(value) = metrics.cached_tokens {
            cached_sum = cached_sum.saturating_add(value);
            saw_cached = true;
        }
        if let Some(value) = metrics.cost_usd {
            cost_sum += value;
            saw_cost = true;
        }
        if let Some(extra) = metrics.extra.as_ref() {
            if let Some(value) = extra.get("reasoning_tokens").and_then(Value::as_u64) {
                reasoning_sum = reasoning_sum.saturating_add(value);
                saw_reasoning = true;
            }
            if let Some(value) = extra.get("cache_write_tokens").and_then(Value::as_u64) {
                cache_write_sum = cache_write_sum.saturating_add(value);
                saw_cache_write = true;
            }
        }
    }

    if let Some(usage) = subagent_usage {
        if !saw_prompt && let Some(value) = usage.input_tokens {
            prompt_sum = value;
            saw_prompt = true;
        }
        if !saw_completion && let Some(value) = usage.output_tokens {
            completion_sum = value;
            saw_completion = true;
        }
        if !saw_cost && let Some(microusd) = usage.cost_microusd {
            cost_sum = microusd as f64 / 1_000_000.0;
            saw_cost = true;
        }
    }

    if let Some(cost) = cost_override {
        cost_sum = cost;
        saw_cost = true;
    }

    let mut extra = Map::new();
    if saw_reasoning {
        extra.insert("reasoning_tokens".to_string(), json!(reasoning_sum));
    }
    if saw_cache_write {
        extra.insert("cache_write_tokens".to_string(), json!(cache_write_sum));
    }

    AtifFinalMetrics {
        total_prompt_tokens: saw_prompt.then_some(prompt_sum),
        total_completion_tokens: saw_completion.then_some(completion_sum),
        total_cached_tokens: saw_cached.then_some(cached_sum),
        total_cost_usd: saw_cost.then_some(cost_sum),
        total_steps: steps.len(),
        extra: (!extra.is_empty()).then_some(extra),
    }
}

fn normalize_arguments(input: &Value) -> Value {
    if input.is_object() {
        input.clone()
    } else if input.is_null() {
        Value::Object(Map::new())
    } else {
        json!({ "value": input })
    }
}

fn is_subagent_tool_name(name: &str) -> bool {
    matches!(
        name.trim().to_ascii_lowercase().as_str(),
        "agent" | "subagent" | "spawn_agent"
    )
}

fn extract_subagent_ids_from_result(metadata: Option<&Value>, content: &str) -> Vec<String> {
    let mut ids = Vec::new();
    let mut push_unique = |id: &str| {
        let trimmed = id.trim();
        if !trimmed.is_empty() && !ids.iter().any(|existing| existing == trimmed) {
            ids.push(trimmed.to_string());
        }
    };
    if let Some(id) = metadata
        .and_then(|value| value.get("agent_id"))
        .and_then(Value::as_str)
    {
        push_unique(id);
    }
    if let Ok(parsed) = serde_json::from_str::<Value>(content) {
        if let Some(id) = parsed.get("agent_id").and_then(Value::as_str) {
            push_unique(id);
        }
        for key in ["workers", "settled"] {
            if let Some(items) = parsed.get(key).and_then(Value::as_array) {
                for item in items {
                    if let Some(id) = item.get("agent_id").and_then(Value::as_str) {
                        push_unique(id);
                    }
                }
            }
        }
    }
    ids
}

fn is_safe_artifact_id(artifact_id: &str) -> bool {
    !artifact_id.is_empty()
        && artifact_id
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_')
}

fn read_session_artifact_text(session_id: &str, artifact_id: &str) -> Option<String> {
    if !is_valid_session_id(session_id) || !is_safe_artifact_id(artifact_id) {
        return None;
    }
    let relative = session_artifact_relative_path(artifact_id);
    let mut file = open_session_relative(session_id, &relative, false)
        .ok()?
        .open_file()
        .ok()?;
    let mut text = String::new();
    file.read_to_string(&mut text).ok()?;
    Some(text)
}

fn needs_spillover_recovery(metadata: &Value) -> bool {
    metadata["truncated"] == true
        && (metadata["output_persistence_failed"] == true
            || metadata.get("artifact_complete").is_some()
            || (metadata["evidence_routing"] != "inline"
                && ["artifact_id", "artifact_path", "spillover_path"]
                    .into_iter()
                    .any(|key| {
                        metadata[key]
                            .as_str()
                            .is_some_and(|value| !value.trim().is_empty())
                    })))
}

fn resolve_pending_spillovers<F>(
    steps: &mut [AtifStep],
    pending_spillover: &HashMap<String, Value>,
    session_id: &str,
    canonicalize: &F,
) -> u64
where
    F: Fn(&Path) -> Option<PathBuf>,
{
    if pending_spillover.is_empty() {
        return 0;
    }
    let mut unrecovered_count = 0_u64;
    for step in steps {
        let subagent_calls: BTreeSet<String> = step
            .tool_calls
            .as_ref()
            .into_iter()
            .flatten()
            .filter(|call| is_subagent_tool_name(&call.function_name))
            .map(|call| call.tool_call_id.clone())
            .collect();
        let Some(observation) = step.observation.as_mut() else {
            continue;
        };
        for result in &mut observation.results {
            let Some(meta) = pending_spillover.get(&result.source_call_id) else {
                continue;
            };
            let content = result.content.as_deref().unwrap_or_default();
            let (recovered, did_recover, unrecovered) =
                recover_full_tool_output(content, Some(meta), session_id, canonicalize);
            result.content = Some(recovered.clone());
            let mut extra = result.extra.take().unwrap_or_default();
            if did_recover {
                extra.insert("full_output_recovered".to_string(), Value::Bool(true));
            }
            if unrecovered {
                extra.insert("truncated_unrecovered".to_string(), Value::Bool(true));
                unrecovered_count = unrecovered_count.saturating_add(1);
            }
            if did_recover && subagent_calls.contains(&result.source_call_id) {
                let ids = extract_subagent_ids_from_result(Some(meta), &recovered);
                if !ids.is_empty() {
                    extra.insert(
                        "subagent_ids".to_string(),
                        Value::Array(ids.into_iter().map(Value::String).collect()),
                    );
                }
            }
            result.extra = (!extra.is_empty()).then_some(extra);
        }
    }
    unrecovered_count
}

fn read_confined_spillover_path<F>(raw: &str, session_id: &str, canonicalize: &F) -> Option<String>
where
    F: Fn(&Path) -> Option<PathBuf>,
{
    let candidate = PathBuf::from(raw);
    if !candidate.is_absolute()
        || candidate
            .components()
            .any(|component| matches!(component, Component::ParentDir))
    {
        return None;
    }
    if fs::symlink_metadata(&candidate)
        .ok()?
        .file_type()
        .is_symlink()
    {
        return None;
    }
    let canonical = canonicalize(&candidate)?;
    let session_root = artifact_sessions_root()
        .filter(|_| is_valid_session_id(session_id))
        .and_then(|root| canonicalize(&root))
        .map(|root| root.join(session_id).join("artifacts"));
    let legacy_root = spillover_root().and_then(|root| canonicalize(&root));
    for root in [session_root, legacy_root].into_iter().flatten() {
        if let Ok(relative) = canonical.strip_prefix(&root) {
            let mut file = codewhale_util::files::WorkspaceFile::open_delivery(&root, relative)
                .ok()?
                .open_file()
                .ok()?;
            let mut text = String::new();
            file.read_to_string(&mut text).ok()?;
            return Some(text);
        }
    }
    None
}

fn recover_full_tool_output<F>(
    content: &str,
    metadata: Option<&Value>,
    session_id: &str,
    canonicalize: &F,
) -> (String, bool, bool)
where
    F: Fn(&Path) -> Option<PathBuf>,
{
    let Some(metadata) = metadata.filter(|metadata| needs_spillover_recovery(metadata)) else {
        return (content.to_string(), false, false);
    };
    recover_spilled_output(content, metadata, session_id, canonicalize)
}

fn recover_spilled_output<F>(
    content: &str,
    metadata: &Value,
    session_id: &str,
    canonicalize: &F,
) -> (String, bool, bool)
where
    F: Fn(&Path) -> Option<PathBuf>,
{
    if metadata["output_persistence_failed"] == true || metadata["artifact_complete"] == false {
        return (content.to_string(), false, true);
    }
    let artifact_id = metadata
        .get("artifact_id")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty());
    let artifact_path = metadata
        .get("artifact_path")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty());
    let spillover_path = metadata
        .get("spillover_path")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty());
    if let Some(owner) = metadata.get("artifact_session_id").and_then(Value::as_str)
        && owner != session_id
    {
        return (content.to_string(), false, true);
    }
    if let Some(id) = artifact_id
        && let Some(full_text) = read_session_artifact_text(session_id, id)
    {
        return (full_text, true, false);
    }
    for raw_path in [artifact_path, spillover_path].into_iter().flatten() {
        if let Some(full_text) = read_confined_spillover_path(raw_path, session_id, canonicalize) {
            return (full_text, true, false);
        }
    }
    (content.to_string(), false, true)
}

pub fn write_trajectory_atomic(path: &Path, trajectory: &AtifTrajectory) -> Result<()> {
    let parent = match path.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir,
        _ => Path::new("."),
    };
    fs::create_dir_all(parent)?;
    let mut payload = serde_json::to_vec_pretty(trajectory)?;
    payload.push(b'\n');

    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    temp.write_all(&payload)?;
    temp.flush()?;
    temp.as_file().sync_all()?;
    temp.persist(path).map_err(|err| err.error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use codewhale_engine::tools::spec::ToolResult;
    use codewhale_engine::tools::subagent::SubAgentStatus;
    use codewhale_models::Role;
    use tempfile::tempdir;

    pub(super) fn write_subagent_transcript(
        state_root: &Path,
        agent_id: &str,
        messages: &[Message],
    ) {
        let digest = codewhale_runtime::hashing::sha256_hex(agent_id.as_bytes());
        let dir = state_root
            .join(".codewhale")
            .join("state")
            .join("subagent-transcripts");
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join(format!("{digest}.jsonl"));
        let mut out = String::new();
        let header = json!({
            "kind": "subagent_transcript_header",
            "schema_version": 2,
            "agent_id": agent_id,
        });
        out.push_str(&serde_json::to_string(&header).unwrap());
        out.push('\n');
        for (index, message) in messages.iter().enumerate() {
            let line = json!({
                "kind": "message",
                "index": index,
                "message": message,
            });
            out.push_str(&serde_json::to_string(&line).unwrap());
            out.push('\n');
        }
        fs::write(path, out).unwrap();
    }

    pub(super) struct TestArtifactRootGuard {
        prior: Option<PathBuf>,
    }

    impl TestArtifactRootGuard {
        pub(super) fn set(root: PathBuf) -> Self {
            Self {
                prior: codewhale_runtime::artifacts::set_test_artifact_sessions_root(Some(root)),
            }
        }
    }

    impl Drop for TestArtifactRootGuard {
        fn drop(&mut self) {
            codewhale_runtime::artifacts::set_test_artifact_sessions_root(self.prior.take());
        }
    }

    #[test]
    fn emits_full_untruncated_reasoning_tool_output_and_metrics() {
        let _guard = codewhale_runtime::artifacts::TEST_ARTIFACT_SESSIONS_GUARD
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        let tmp = tempdir().unwrap();
        let sessions_root = tmp.path().join("sessions");
        let _root = TestArtifactRootGuard::set(sessions_root);
        let trajectory_path = tmp.path().join("nested").join("trajectory.json");
        let full_output = "LINE\n".repeat(4000);
        let (artifact_path, _) =
            codewhale_runtime::artifacts::write_session_artifact("sess-1", "art-1", &full_output)
                .unwrap();

        let mut recorder = AtifRecorder::new(
            trajectory_path.clone(),
            "sess-1".to_string(),
            tmp.path().to_path_buf(),
            "deepseek-reasoner".to_string(),
            "Inspect the log file",
        );

        recorder.observe_event(&Event::ThinkingDelta {
            index: 0,
            content: "First I should ".to_string(),
        });
        recorder.observe_event(&Event::ThinkingDelta {
            index: 0,
            content: "read the full file.".to_string(),
        });
        recorder.observe_event(&Event::MessageDelta {
            index: 0,
            content: "Checking now.".to_string(),
        });
        recorder.observe_event(&Event::TurnUsage {
            accounting: None,
            max_output_tokens: Some(4096),
            usage: Usage {
                input_tokens: 120,
                output_tokens: 45,
                prompt_cache_hit_tokens: Some(30),
                prompt_cache_write_tokens: Some(10),
                reasoning_tokens: Some(25),
                ..Usage::default()
            },
            duration_ms: 850,
            first_token_ms: Some(120),
            request_ms: Some(900),
            finish_reason: Some("tool_use".to_string()),
        });
        recorder.observe_event(&Event::ToolCallStarted {
            id: "call-1".to_string(),
            model_call: None,
            name: "bash".to_string(),
            input: json!({ "command": "cat big.log" }),
        });

        let mut result = ToolResult::success("truncated preview...");
        result.metadata = Some(json!({
            "truncated": true,
            "artifact_id": "art-1",
            "artifact_session_id": "sess-1",
            "artifact_path": artifact_path.display().to_string(),
        }));
        recorder.observe_event(&Event::ToolCallComplete {
            id: "call-1".to_string(),
            model_call: None,
            name: "bash".to_string(),
            result: Ok(result),
        });
        recorder.observe_event(&Event::MessageDelta {
            index: 0,
            content: "Done reading 4000 lines.".to_string(),
        });
        recorder.observe_event(&Event::TurnUsage {
            accounting: None,
            max_output_tokens: Some(4096),
            usage: Usage {
                input_tokens: 200,
                output_tokens: 15,
                prompt_cache_hit_tokens: Some(50),
                ..Usage::default()
            },
            duration_ms: 300,
            first_token_ms: Some(80),
            request_ms: Some(320),
            finish_reason: Some("end_turn".to_string()),
        });
        recorder.observe_event(&Event::TurnComplete {
            turn_id: Some("turn-1".to_string()),
            submission_id: None,
            compaction_id: None,
            usage: Usage {
                input_tokens: 320,
                output_tokens: 60,
                prompt_cache_hit_tokens: Some(80),
                ..Usage::default()
            },
            parent_route_usage: Usage::default(),
            source_accounting: false,
            routed_usage_dropped_records: 0,
            status: TurnOutcomeStatus::Completed,
            error: None,
            error_source: None,
            tool_catalog: None,
            base_url: None,
        });

        recorder.finalize_sync(None).unwrap();

        let raw = fs::read_to_string(&trajectory_path).unwrap();
        let parsed: Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(parsed["schema_version"], "ATIF-v1.7");
        assert_eq!(parsed["session_id"], "sess-1");
        assert_eq!(parsed["agent"]["name"], "codewhale");
        assert_eq!(parsed["agent"]["model_name"], "deepseek-reasoner");
        assert_eq!(parsed["steps"].as_array().unwrap().len(), 3);
        assert_eq!(parsed["steps"][0]["step_id"], 1);
        assert_eq!(parsed["steps"][0]["source"], "user");
        assert_eq!(parsed["steps"][0]["message"], "Inspect the log file");

        let step2 = &parsed["steps"][1];
        assert_eq!(step2["step_id"], 2);
        assert_eq!(step2["source"], "agent");
        assert_eq!(
            step2["reasoning_content"],
            "First I should read the full file."
        );
        assert_eq!(step2["message"], "Checking now.");
        assert_eq!(step2["tool_calls"][0]["tool_call_id"], "call-1");
        assert_eq!(
            step2["observation"]["results"][0]["source_call_id"],
            "call-1"
        );
        assert_eq!(step2["observation"]["results"][0]["content"], full_output);
        assert_eq!(
            step2["observation"]["results"][0]["extra"]["full_output_recovered"],
            true
        );
        assert_eq!(step2["metrics"]["prompt_tokens"], 120);
        assert_eq!(step2["metrics"]["completion_tokens"], 45);
        assert_eq!(step2["metrics"]["cached_tokens"], 30);
        assert_eq!(step2["metrics"]["extra"]["reasoning_tokens"], 25);
        assert_eq!(step2["metrics"]["extra"]["cache_write_tokens"], 10);

        let fm = &parsed["final_metrics"];
        assert_eq!(fm["total_prompt_tokens"], 320);
        assert_eq!(fm["total_completion_tokens"], 60);
        assert_eq!(fm["total_cached_tokens"], 80);
        assert_eq!(fm["total_steps"], 3);
        assert!(parsed["extra"].get("partial").is_none());
    }

    #[tokio::test]
    async fn links_subagent_trajectory_and_ref() {
        let tmp = tempdir().unwrap();
        let trajectory_path = tmp.path().join("trajectory.json");
        let agent_id = "sub-agent-42";

        let child_messages = vec![
            Message {
                role: Role::User,
                content: vec![ContentBlock::Text {
                    text: "Find the bug".to_string(),
                    cache_control: None,
                }],
            },
            Message {
                role: Role::Assistant,
                content: vec![
                    ContentBlock::Thinking {
                        thinking: "Checking src/lib.rs".to_string(),
                        signature: None,
                        state: None,
                        redacted_data: None,
                    },
                    ContentBlock::ToolUse {
                        id: "child-call-1".to_string(),
                        name: "read".to_string(),
                        input: json!({ "path": "src/lib.rs" }),
                        execution_id: None,
                        caller: None,
                        thought_signature: None,
                    },
                ],
            },
            Message {
                role: Role::User,
                content: vec![ContentBlock::ToolResult {
                    execution: None,
                    tool_use_id: "child-call-1".to_string(),
                    content: "fn main() {}".to_string(),
                    execution_id: None,
                    is_error: Some(false),
                    content_blocks: None,
                }],
            },
            Message {
                role: Role::Assistant,
                content: vec![ContentBlock::Text {
                    text: "Found it.".to_string(),
                    cache_control: None,
                }],
            },
        ];
        write_subagent_transcript(tmp.path(), agent_id, &child_messages);

        let mut recorder = AtifRecorder::new(
            trajectory_path.clone(),
            "sess-parent".to_string(),
            tmp.path().to_path_buf(),
            "parent-model".to_string(),
            "Delegate investigation",
        );
        recorder.observe_event(&Event::ToolCallStarted {
            id: "parent-agent-call".to_string(),
            model_call: None,
            name: "agent".to_string(),
            input: json!({ "action": "start", "prompt": "Find the bug" }),
        });
        recorder.observe_event(&Event::AgentSpawned {
            owner_session_id: "sess-parent".to_string(),
            id: agent_id.to_string(),
            prompt: "Find the bug".to_string(),
            worker_status: None,
            parent_run_id: None,
            spawn_depth: 1,
            model: "child-model".to_string(),
            route_source: Some("task.model".to_string()),
            display_name: Some("Explorer".to_string()),
        });
        recorder.observe_event(&Event::AgentComplete {
            owner_session_id: "sess-parent".to_string(),
            id: agent_id.to_string(),
            result: "Found it.".to_string(),
            outcome: Some(SubAgentStatus::Completed),
            limit_kind: None,
            parent_run_id: None,
            spawn_depth: Some(1),
            continuable: Some(false),
            usage: Some(AgentRunUsage {
                status: "complete".to_string(),
                input_tokens: Some(80),
                output_tokens: Some(20),
                total_tokens: Some(100),
                cost_microusd: Some(2500),
                note: String::new(),
            }),
            display_name: Some("Explorer".to_string()),
        });
        let mut agent_result = ToolResult::success(
            json!({ "action": "start", "agent_id": agent_id, "status": "completed" }).to_string(),
        );
        agent_result.metadata = Some(json!({ "action": "start", "agent_id": agent_id }));
        recorder.observe_event(&Event::ToolCallComplete {
            id: "parent-agent-call".to_string(),
            model_call: None,
            name: "agent".to_string(),
            result: Ok(agent_result),
        });
        recorder.observe_event(&Event::TurnComplete {
            turn_id: Some("turn-1".to_string()),
            submission_id: None,
            compaction_id: None,
            usage: Usage {
                input_tokens: 100,
                output_tokens: 30,
                ..Usage::default()
            },
            parent_route_usage: Usage::default(),
            source_accounting: false,
            routed_usage_dropped_records: 0,
            status: TurnOutcomeStatus::Completed,
            error: None,
            error_source: None,
            tool_catalog: None,
            base_url: None,
        });

        recorder.finalize(None).await.unwrap();
        let parsed: Value =
            serde_json::from_str(&fs::read_to_string(&trajectory_path).unwrap()).unwrap();

        let subagents = parsed["subagent_trajectories"].as_array().unwrap();
        assert_eq!(subagents.len(), 1);
        assert_eq!(subagents[0]["trajectory_id"], agent_id);
        assert_eq!(subagents[0]["agent"]["model_name"], "child-model");
        assert_eq!(subagents[0]["steps"].as_array().unwrap().len(), 3);
        assert_eq!(
            subagents[0]["steps"][1]["reasoning_content"],
            "Checking src/lib.rs"
        );
        assert_eq!(
            subagents[0]["steps"][1]["observation"]["results"][0]["content"],
            "fn main() {}"
        );
        assert_eq!(subagents[0]["final_metrics"]["total_prompt_tokens"], 80);
        assert_eq!(subagents[0]["final_metrics"]["total_completion_tokens"], 20);
        assert_eq!(subagents[0]["final_metrics"]["total_cost_usd"], 0.0025);
        assert_eq!(
            parsed["steps"][1]["observation"]["results"][0]["subagent_trajectory_ref"][0]["trajectory_id"],
            agent_id
        );
        assert!(parsed["extra"].get("partial").is_none());
    }

    #[test]
    fn marks_compaction_and_unrecovered_truncation_and_missing_subagent() {
        let tmp = tempdir().unwrap();
        let mut recorder = AtifRecorder::new(
            tmp.path().join("t.json"),
            "sess-2".to_string(),
            tmp.path().to_path_buf(),
            "model-x".to_string(),
            "Run task",
        );
        recorder.observe_event(&Event::ToolCallStarted {
            id: "c1".to_string(),
            model_call: None,
            name: "bash".to_string(),
            input: json!(["raw", "array"]),
        });
        let mut truncated = ToolResult::success("partial output");
        truncated.metadata = Some(json!({
            "truncated": true,
            "artifact_path": tmp.path().join("does-not-exist.txt").display().to_string(),
        }));
        recorder.observe_event(&Event::ToolCallComplete {
            id: "c1".to_string(),
            model_call: None,
            name: "bash".to_string(),
            result: Ok(truncated),
        });
        recorder.observe_event(&Event::CompactionCompleted {
            id: "cmp-1".to_string(),
            auto: true,
            message: "Compacted".to_string(),
            messages_before: Some(40),
            messages_after: Some(12),
            summary_prompt: None,
            post_input_tokens: None,
        });
        recorder.observe_event(&Event::AgentSpawned {
            owner_session_id: "sess-2".to_string(),
            id: "missing-child".to_string(),
            prompt: "Do work".to_string(),
            worker_status: None,
            parent_run_id: None,
            spawn_depth: 1,
            model: "child-m".to_string(),
            route_source: None,
            display_name: None,
        });

        let traj = recorder.build_trajectory_for_test(None);
        let value = serde_json::to_value(&traj).unwrap();
        assert_eq!(
            value["steps"][1]["tool_calls"][0]["arguments"],
            json!({ "value": ["raw", "array"] })
        );
        assert_eq!(
            value["steps"][1]["observation"]["results"][0]["extra"]["truncated_unrecovered"],
            true
        );
        assert_eq!(value["steps"][2]["source"], "system");
        assert!(
            value["steps"][2]["message"]
                .as_str()
                .unwrap()
                .starts_with("[COMPACTED HISTORY]")
        );
        assert_eq!(value["extra"]["partial"], true);
        assert_eq!(value["extra"]["compaction_count"], 1);
        assert_eq!(value["extra"]["truncated_tool_outputs_unrecovered"], 1);
        assert_eq!(value["extra"]["unrecovered_subagent_transcripts"], 1);
        assert_eq!(value["subagent_trajectories"][0]["extra"]["partial"], true);
    }

    #[test]
    fn drop_emits_valid_partial_trajectory_file() {
        let tmp = tempdir().unwrap();
        let path = tmp.path().join("dropped.json");
        {
            let mut recorder = AtifRecorder::new(
                path.clone(),
                "sess-drop".to_string(),
                tmp.path().to_path_buf(),
                "m".to_string(),
                "Interrupted prompt",
            );
            recorder.observe_event(&Event::ThinkingDelta {
                index: 0,
                content: "partial thought".to_string(),
            });
        }
        let parsed: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(parsed["schema_version"], "ATIF-v1.7");
        assert_eq!(parsed["extra"]["partial"], true);
        assert_eq!(
            parsed["extra"]["partial_reason"],
            "interrupted_before_finalize"
        );
        assert_eq!(parsed["steps"][1]["reasoning_content"], "partial thought");
        let entries: Vec<_> = fs::read_dir(tmp.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(entries.len(), 1);
    }

    #[test]
    fn refuses_symlink_out_of_root_and_cross_session_artifact_reads() {
        let _guard = codewhale_runtime::artifacts::TEST_ARTIFACT_SESSIONS_GUARD
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        let tmp = tempdir().unwrap();
        let sessions_root = tmp.path().join("sessions");
        let _root = TestArtifactRootGuard::set(sessions_root.clone());

        let secret = tmp.path().join("secret.txt");
        fs::write(&secret, "TOP SECRET").unwrap();

        let (other_path, _) = codewhale_runtime::artifacts::write_session_artifact(
            "other-sess",
            "art-other",
            "OTHER",
        )
        .unwrap();

        let active_dir = sessions_root.join("sess-active").join("artifacts");
        fs::create_dir_all(&active_dir).unwrap();
        let parent_dir_escape = format!("{}/../../secret.txt", active_dir.display());

        let canon = |candidate: &Path| candidate.canonicalize().ok();
        let (recovered, did_recover, unrecovered) = recover_full_tool_output(
            "preview",
            Some(&json!({
                "truncated": true,
                "artifact_path": secret.display().to_string(),
            })),
            "sess-active",
            &canon,
        );
        assert_eq!(recovered, "preview");
        assert!(!did_recover);
        assert!(unrecovered);

        let (recovered, did_recover, unrecovered) = recover_full_tool_output(
            "preview",
            Some(&json!({
                "truncated": true,
                "artifact_path": parent_dir_escape,
            })),
            "sess-active",
            &canon,
        );
        assert_eq!(recovered, "preview");
        assert!(!did_recover);
        assert!(unrecovered);

        let (recovered, did_recover, unrecovered) = recover_full_tool_output(
            "preview",
            Some(&json!({
                "truncated": true,
                "artifact_id": "art-other",
                "artifact_session_id": "other-sess",
                "artifact_path": other_path.display().to_string(),
            })),
            "sess-active",
            &canon,
        );
        assert_eq!(recovered, "preview");
        assert!(!did_recover);
        assert!(unrecovered);

        #[cfg(unix)]
        {
            let link_path = active_dir.join("sym-art.txt");
            std::os::unix::fs::symlink(&secret, &link_path).unwrap();
            let (recovered, did_recover, unrecovered) = recover_full_tool_output(
                "preview",
                Some(&json!({
                    "truncated": true,
                    "artifact_id": "sym-art",
                    "artifact_path": link_path.display().to_string(),
                })),
                "sess-active",
                &canon,
            );
            assert_eq!(recovered, "preview");
            assert!(!did_recover);
            assert!(unrecovered);
        }
    }

    #[test]
    fn inline_paging_truncated_metadata_does_not_mark_partial() {
        let tmp = tempdir().unwrap();
        let mut recorder = AtifRecorder::new(
            tmp.path().join("inline.json"),
            "sess-inline".to_string(),
            tmp.path().to_path_buf(),
            "model-x".to_string(),
            "Read slice",
        );
        recorder.observe_event(&Event::ToolCallStarted {
            id: "c1".to_string(),
            model_call: None,
            name: "read".to_string(),
            input: json!({ "path": "big.rs" }),
        });
        let mut inline_paged = ToolResult::success("lines 1..100");
        inline_paged.metadata = Some(json!({
            "truncated": true,
            "evidence_routing": "inline",
        }));
        recorder.observe_event(&Event::ToolCallComplete {
            id: "c1".to_string(),
            model_call: None,
            name: "read".to_string(),
            result: Ok(inline_paged),
        });
        recorder.observe_event(&Event::ToolCallStarted {
            id: "c2".to_string(),
            model_call: None,
            name: "read".to_string(),
            input: json!({ "path": "big.rs" }),
        });
        let mut no_spill_keys = ToolResult::success("lines 101..200");
        no_spill_keys.metadata = Some(json!({
            "truncated": true,
        }));
        recorder.observe_event(&Event::ToolCallComplete {
            id: "c2".to_string(),
            model_call: None,
            name: "read".to_string(),
            result: Ok(no_spill_keys),
        });
        let value = serde_json::to_value(recorder.build_trajectory_for_test(None)).unwrap();
        assert!(
            value
                .get("extra")
                .and_then(|extra| extra.get("partial"))
                .is_none()
        );
        assert!(
            value["steps"][1]["observation"]["results"][0]
                .get("extra")
                .is_none()
        );
        assert!(
            value["steps"][2]["observation"]["results"][0]
                .get("extra")
                .is_none()
        );
    }

    #[test]
    fn messages_to_steps_matches_canonical_execution_id_when_result_omits_it() {
        let messages = vec![
            Message {
                role: Role::Assistant,
                content: vec![ContentBlock::ToolUse {
                    id: "wire-1".to_string(),
                    name: "read".to_string(),
                    input: json!({ "path": "lib.rs" }),
                    execution_id: Some("exec-1".to_string()),
                    caller: None,
                    thought_signature: None,
                }],
            },
            Message {
                role: Role::User,
                content: vec![ContentBlock::ToolResult {
                    execution: None,
                    tool_use_id: "wire-1".to_string(),
                    content: "ok".to_string(),
                    execution_id: None,
                    is_error: Some(false),
                    content_blocks: None,
                }],
            },
        ];
        let steps = messages_to_steps(&messages, Some("m"), &BTreeSet::new());
        assert_eq!(steps.len(), 1);
        let call_id = &steps[0].tool_calls.as_ref().unwrap()[0].tool_call_id;
        let source_call_id = &steps[0].observation.as_ref().unwrap().results[0].source_call_id;
        assert_eq!(call_id, "exec-1");
        assert_eq!(source_call_id, "exec-1");
    }
}
