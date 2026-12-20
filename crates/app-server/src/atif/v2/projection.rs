use super::{Recorder, actions, document};
use codewhale_config::persistence::{redact_json_model_bound_secrets, redact_model_bound_secrets};
use codewhale_core::prefix_cache::is_context_update_envelope;
use codewhale_engine::client::CodewhaleClient;
use codewhale_models::{
    ContentBlock, Message, Role,
    turn_classify::{
        is_runtime_owned_user_message, is_wire_compaction_checkpoint_message, turn_metadata_text,
    },
};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;

#[derive(Default)]
pub(super) struct Redactor {
    pub(super) client: Option<CodewhaleClient>,
}

impl Redactor {
    pub(super) fn scrub(&self, text: &str) -> String {
        self.client.as_ref().map_or_else(
            || redact_model_bound_secrets(text),
            |client| client.redact_tool_output_for_transcript(text),
        )
    }

    pub(super) fn field(&self, object: &mut Value, path: &str, raw: &str) -> String {
        let safe = self.scrub(raw);
        if safe != raw {
            redacted(object, path);
        }
        safe
    }

    pub(super) fn text(&self, text: &str) -> Value {
        let mut part = document::text("");
        part["text"] = json!(self.field(&mut part, "text", text));
        part
    }

    pub(super) fn reasoning(&self, text: &str) -> Value {
        let mut part = document::reasoning("");
        part["reasoning"]["text"] = json!(self.field(&mut part, "reasoning.text", text));
        part
    }

    pub(super) fn action(&self, id: &str, name: &str, input: &Value) -> Value {
        let mut safe = redact_json_model_bound_secrets(input);
        self.scrub_strings(&mut safe);
        let mut action = actions::action(id, name, &safe);
        if &safe != input {
            redacted(&mut action, "arguments");
        }
        action
    }

    fn scrub_strings(&self, value: &mut Value) {
        match value {
            Value::String(text) => *text = self.scrub(text),
            Value::Array(values) => {
                for value in values {
                    self.scrub_strings(value);
                }
            }
            Value::Object(values) => {
                for value in values.values_mut() {
                    self.scrub_strings(value);
                }
            }
            _ => {}
        }
    }
}

fn redacted(object: &mut Value, path: &str) {
    object["modified_fields"][path]["redactions"] =
        json!([{"strategy": "masked", "reason": "secret"}]);
}

pub(super) fn input_step(message: &Message, redactor: &Redactor) -> Option<Value> {
    if is_wire_compaction_checkpoint_message(message) {
        let ContentBlock::Text { text, .. } = &message.content[0] else {
            unreachable!();
        };
        let mut step = json!({"source": "system", "compaction": {"boundary": "replace"}});
        step["compaction"]["summary"] =
            json!(redactor.field(&mut step, "compaction.summary", text));
        step["compaction"]["extensions"][document::EXT]["usage_unavailable"] = json!(true);
        return Some(step);
    }
    let context_update = message.role == Role::User
        && matches!(message.content.as_slice(), [ContentBlock::Text { text, cache_control: None }]
            if is_context_update_envelope(text));
    let runtime = context_update || is_runtime_owned_user_message(message);
    let source = match message.role {
        Role::User if !runtime => "user",
        Role::User | Role::System | Role::Developer | Role::LatestReminder => "system",
        _ => return None,
    };
    let content = message
        .content
        .iter()
        .filter_map(|block| match block {
            ContentBlock::Text { text, .. } => Some(redactor.text(text)),
            _ => None,
        })
        .collect::<Vec<_>>();
    if content.is_empty() {
        return None;
    }
    let mut step = json!({"source": source, "content": content});
    if runtime {
        let provenance = turn_metadata_text(message)
            .and_then(|(_, meta)| {
                meta.lines()
                    .find_map(|line| line.strip_prefix("Input provenance: "))
            })
            .unwrap_or(if context_update {
                "context_update"
            } else {
                "runtime"
            });
        step["extensions"][document::EXT]["input_provenance"] = json!(redactor.scrub(provenance));
        step["extensions"][document::EXT]["wire_role"] = json!(message.role.as_str());
    }
    Some(step)
}

#[derive(Default)]
pub(super) struct ResponseContent {
    blocks: BTreeMap<usize, Vec<(bool, String)>>,
    pub(super) actions: Vec<(String, Value)>,
}

impl ResponseContent {
    pub(super) fn text(&mut self, index: usize, reasoning: bool, delta: &str) {
        let blocks = self.blocks.entry(index).or_default();
        if let Some((kind, text)) = blocks.last_mut()
            && *kind == reasoning
        {
            text.push_str(delta);
        } else {
            blocks.push((reasoning, delta.to_owned()));
        }
    }

    pub(super) fn project(self, redactor: &Redactor) -> (Vec<Value>, Vec<(String, Value)>, bool) {
        let mut markers = self
            .actions
            .iter()
            .map(|(_, action)| json!({"type": "action", "action_id": action["action_id"]}));
        let (holes, gaps, _) = self.blocks.keys().fold((0_usize, 0, 0), |state, &index| {
            let (holes, gaps, next) = state;
            let gap = index.saturating_sub(next);
            (
                holes.saturating_add(gap),
                gaps + usize::from(gap > 0),
                index.saturating_add(1),
            )
        });
        let ambiguous = !self.actions.is_empty() && gaps > 1 && self.actions.len() < holes;
        let mut parts = Vec::new();
        let mut next = 0_usize;
        for (index, blocks) in self.blocks {
            if !ambiguous {
                parts.extend(markers.by_ref().take(index.saturating_sub(next)));
            }
            next = index.saturating_add(1);
            for (reasoning, text) in blocks {
                if !text.is_empty() {
                    parts.push(if reasoning {
                        redactor.reasoning(&text)
                    } else {
                        redactor.text(&text)
                    });
                }
            }
        }
        parts.extend(markers);
        (parts, self.actions, ambiguous)
    }
}

impl Recorder {
    pub(super) fn session_updated(&mut self, messages: &Arc<Vec<Message>>, at: &str) {
        let previous = std::mem::replace(&mut self.history, Arc::clone(messages));
        if !self.turn_started
            || !self.active_compactions.is_empty()
            || Arc::ptr_eq(&previous, messages)
        {
            return;
        }
        let common = previous
            .iter()
            .zip(messages.iter())
            .take_while(|(a, b)| a == b)
            .count();
        if common < previous.len() {
            return;
        }
        for message in &messages[common..] {
            if message.role.is_assistant_like() {
                self.flush_response(at);
                if message.role == Role::Assistant {
                    self.inference_settled = true;
                }
            } else if !is_wire_compaction_checkpoint_message(message)
                && let Some(mut step) = input_step(message, &self.redactor)
            {
                if step["source"] == "user"
                    && let Some(prompt) = self.initial_prompt.as_deref()
                {
                    let metadata = turn_metadata_text(message);
                    let matching_prompt =
                        message
                            .content
                            .iter()
                            .enumerate()
                            .find_map(|(index, block)| match block {
                                ContentBlock::Text { text, .. }
                                    if metadata.is_none_or(|(meta, _)| index != meta) =>
                                {
                                    Some(text.as_str())
                                }
                                _ => None,
                            })
                            == Some(prompt);
                    if matching_prompt {
                        self.initial_prompt = None;
                        continue;
                    }
                    if metadata.is_some() {
                        self.initial_prompt = None;
                        step["extensions"][document::EXT]["submitted_prompt_rewritten"] =
                            json!(true);
                    }
                }
                self.flush_response(at);
                self.new_response();
                self.push_root_step(step, at);
            }
        }
    }
}
