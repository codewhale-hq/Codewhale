mod containment;
mod tools;

#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};
use std::time::Instant;

use codewhale_config::hooks::{Hook, ImportedShellHook};
use codewhale_plugins::import::matcher_accepts;
use serde_json::{Map, Value, json};

use self::tools::ForeignCall;
use super::{HookContext, HookExecutor, HookResult, sanitize_hook_text, unavailable_hook};

const MAX_CONTEXT_CHARS: usize = 10_000;

pub(super) fn matches(imported: &ImportedShellHook, context: &HookContext) -> bool {
    let has_call = || !matching_calls(imported, context).is_empty();
    match imported.hook.event.as_str() {
        "PreToolUse" => has_call(),
        "PostToolUse" => context.tool_success == Some(true) && has_call(),
        "PostToolUseFailure" => context.tool_success == Some(false) && has_call(),
        "SessionStart" => context.starts_conversation,
        _ => true,
    }
}

pub(super) fn run(
    executor: &HookExecutor,
    hook: &Hook,
    imported: &ImportedShellHook,
    fired: Option<&Value>,
) -> HookResult {
    let started = Instant::now();
    if let Err(reason) = crate::hooks::authority::verify_hook(hook) {
        return unavailable_hook(hook, &format!("Hook authority was denied: {reason}"));
    }
    let Some(context) = executor.fire_context.as_deref() else {
        return unavailable_hook(hook, "the hook has no event context");
    };
    if is_other_occasion(imported, fired) {
        return settled(hook, started, String::new());
    }
    let project = context
        .workspace
        .clone()
        .unwrap_or_else(|| executor.default_working_dir.clone());
    let calls = match calls(imported, context) {
        Ok(calls) => calls,
        Err(reason) => return unavailable_hook(hook, &reason),
    };
    let mut answer = Answer::default();
    for call in &calls {
        let payload = payload(imported, context, executor, &project, call.as_ref(), fired);
        let command = match containment::command(imported, &project) {
            Ok(command) => command,
            Err(reason) => {
                tracing::warn!(target: "hooks", hook = ?hook.name, %reason, "plugin hook did not run");
                return unavailable_hook(hook, &reason);
            }
        };
        let input = Some(payload.to_string().into_bytes());
        let result = executor.run_child(hook, command, input, started, executor.cancel.as_ref());
        if !result.success && result.exit_code != Some(2) {
            return HookResult {
                stdout: String::new(),
                ..result
            };
        }
        let is_only_call = calls.len() == 1;
        answer.add(
            Answer::read(&imported.hook.event, &result),
            call.as_ref().filter(|_| is_only_call),
        );
        if answer.decision == Some(Decision::Deny) {
            break;
        }
    }
    settled(hook, started, answer.for_event(hook, imported, fired))
}

fn settled(hook: &Hook, started: Instant, stdout: String) -> HookResult {
    HookResult {
        success: true,
        exit_code: Some(0),
        stdout,
        duration: started.elapsed(),
        error: None,
        ..unavailable_hook(hook, "")
    }
}

fn is_other_occasion(imported: &ImportedShellHook, fired: Option<&Value>) -> bool {
    match imported.hook.event.as_str() {
        "Stop" => text_field(fired, "status").is_some_and(|status| status != "completed"),
        "PreCompact" => !matcher_accepts(
            imported.hook.matcher.as_deref(),
            text_field(fired, "trigger").unwrap_or("auto"),
        ),
        _ => false,
    }
}

fn matching_calls(imported: &ImportedShellHook, context: &HookContext) -> Vec<ForeignCall> {
    let Some(tool) = context.tool_name.as_deref() else {
        return Vec::new();
    };
    let project = context.workspace.as_deref().unwrap_or(Path::new("."));
    tools::foreign_calls(tool, context.canonical_input.as_ref(), project)
        .into_iter()
        .filter_map(|call| call.accepted_by(&imported.hook, project))
        .collect()
}

fn calls(
    imported: &ImportedShellHook,
    context: &HookContext,
) -> Result<Vec<Option<ForeignCall>>, String> {
    let is_tool_event = matches!(
        imported.hook.event.as_str(),
        "PreToolUse" | "PostToolUse" | "PostToolUseFailure"
    );
    if !is_tool_event {
        return Ok(vec![None]);
    }
    let calls = matching_calls(imported, context);
    if calls.iter().any(|call| call.input.is_none()) {
        return Err("the tool input is too large for a hook".to_string());
    }
    Ok(calls.into_iter().map(Some).collect())
}

fn text_field<'a>(fired: Option<&'a Value>, key: &str) -> Option<&'a str> {
    fired
        .and_then(|fired| fired.get(key))
        .and_then(Value::as_str)
}

fn payload(
    imported: &ImportedShellHook,
    context: &HookContext,
    executor: &HookExecutor,
    project: &Path,
    call: Option<&ForeignCall>,
    fired: Option<&Value>,
) -> Value {
    let event = imported.hook.event.as_str();
    let session = context
        .session_id
        .as_deref()
        .unwrap_or(&executor.session_id);
    let is_planning = context
        .mode
        .as_deref()
        .is_some_and(|mode| mode.eq_ignore_ascii_case("plan"));
    let mut payload = json!({
        "session_id": session,
        "transcript_path": "",
        "cwd": crate::mcp::strip_windows_verbatim_for_child(project).to_string_lossy(),
        "permission_mode": if is_planning { "plan" } else { "default" },
        "hook_event_name": event,
    });
    if let Some(call) = call {
        payload["tool_name"] = json!(call.names.first());
        payload["tool_use_id"] = json!(context.tool_call_id);
        payload["tool_input"] = json!(call.input);
    }
    let result = context.tool_result.as_deref();
    match event {
        "PostToolUse" => {
            payload["tool_response"] = call.map_or(Value::Null, |call| call.response(result));
        }
        "PostToolUseFailure" => {
            payload["error"] = json!(result);
            payload["is_interrupt"] = json!(false);
        }
        "UserPromptSubmit" => {
            payload["prompt"] = json!(text_field(fired, "text").or(context.message.as_deref()));
        }
        "SessionStart" => payload["source"] = json!("startup"),
        "SessionEnd" => payload["reason"] = json!("prompt_input_exit"),
        "Stop" => payload["stop_hook_active"] = json!(false),
        "StopFailure" => {
            payload["error"] = json!("unknown");
            payload["error_details"] = json!(text_field(fired, "error"));
        }
        "PreCompact" => {
            payload["trigger"] = json!(text_field(fired, "trigger").unwrap_or("auto"));
        }
        "SubagentStart" | "SubagentStop" => {
            payload["agent_id"] = json!(text_field(fired, "agent_id"));
            payload["agent_type"] = json!("general-purpose");
            if event == "SubagentStop" {
                payload["stop_hook_active"] = json!(false);
            }
        }
        _ => {}
    }
    payload
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Decision {
    Allow,
    Ask,
    Deny,
}

#[derive(Debug, Default, PartialEq)]
struct Answer {
    decision: Option<Decision>,
    reason: Option<String>,
    updated_input: Option<Value>,
    context: Vec<String>,
}

impl Answer {
    fn read(event: &str, result: &HookResult) -> Self {
        if result.exit_code == Some(2) {
            return Self {
                decision: Some(Decision::Deny),
                reason: non_empty(&result.stderr),
                ..Self::default()
            };
        }
        let adds_to_message = matches!(event, "SessionStart" | "UserPromptSubmit");
        let printed = result.stdout.trim();
        let Some(output) = serde_json::from_str::<Value>(printed)
            .ok()
            .filter(Value::is_object)
        else {
            return Self {
                context: non_empty(printed)
                    .filter(|_| adds_to_message)
                    .into_iter()
                    .collect(),
                ..Self::default()
            };
        };
        let specific = &output["hookSpecificOutput"];
        let text = |value: &Value| value.as_str().and_then(non_empty);
        let mut decision = match specific["permissionDecision"]
            .as_str()
            .or(output["decision"].as_str())
        {
            Some("allow" | "approve") => Some(Decision::Allow),
            Some("ask") => Some(Decision::Ask),
            Some("deny" | "block") => Some(Decision::Deny),
            _ => None,
        };
        let warning = text(&output["systemMessage"]);
        let mut reason =
            text(&specific["permissionDecisionReason"]).or_else(|| text(&output["reason"]));
        if output["continue"] == Value::Bool(false) {
            decision = Some(Decision::Deny);
            reason = text(&output["stopReason"]).or(reason);
        }
        let mut context = text(&specific["additionalContext"])
            .into_iter()
            .collect::<Vec<_>>();
        if decision == Some(Decision::Deny) {
            reason = reason.or(warning);
        } else if !adds_to_message {
            context.extend(warning);
        }
        Self {
            decision,
            reason,
            updated_input: Some(&specific["updatedInput"])
                .filter(|input| input.is_object())
                .cloned(),
            context,
        }
    }

    fn add(&mut self, other: Self, call: Option<&ForeignCall>) {
        if other.decision > self.decision {
            self.decision = other.decision;
            self.reason = other.reason;
        }
        self.context.extend(other.context);
        let Some(updated) = other.updated_input else {
            return;
        };
        match call.and_then(|call| call.native_input(&updated)) {
            Some(updated) => self.updated_input = Some(updated),
            None => {
                self.decision = Some(Decision::Deny);
                self.reason = Some(
                    "A plugin hook asked for a change to this call that Codewhale cannot apply"
                        .to_string(),
                );
            }
        }
    }

    fn for_event(self, hook: &Hook, imported: &ImportedShellHook, fired: Option<&Value>) -> String {
        let event = imported.hook.event.as_str();
        let answer = match event {
            "PreToolUse" => self.for_tool_call(),
            "UserPromptSubmit" if self.decision == Some(Decision::Deny) => Some(json!({
                "block": true,
                "reason": self.reason.as_deref().unwrap_or("A plugin hook stopped this message"),
            })),
            "UserPromptSubmit" | "SessionStart" => self.for_message(hook, event, fired),
            _ => None,
        };
        answer.map(|answer| answer.to_string()).unwrap_or_default()
    }

    fn for_tool_call(self) -> Option<Value> {
        let mut answer = Map::new();
        if let Some(decision) = self.decision {
            let word = match decision {
                Decision::Allow => "allow",
                Decision::Ask => "ask",
                Decision::Deny => "deny",
            };
            answer.insert("decision".to_string(), json!(word));
        }
        if let Some(reason) = self.reason {
            answer.insert("reason".to_string(), json!(reason));
        }
        if let Some(updated) = self.updated_input {
            answer.insert("updatedInput".to_string(), updated);
        }
        if !self.context.is_empty() {
            answer.insert(
                "additionalContext".to_string(),
                json!(self.context.join("\n\n")),
            );
        }
        (!answer.is_empty()).then_some(Value::Object(answer))
    }

    fn for_message(self, hook: &Hook, event: &str, fired: Option<&Value>) -> Option<Value> {
        let context = plain_context(&self.context.join("\n\n"))?;
        let message = text_field(fired, "text")?;
        if fired.is_some_and(|fired| fired["text_truncated"] == true) {
            tracing::warn!(
                target: "hooks",
                hook = ?hook.name,
                "the message is too long to add a plugin hook's text"
            );
            return None;
        }
        let plugin = hook
            .plugin_authority
            .as_ref()
            .map_or("plugin", |authority| authority.plugin_name.as_str());
        let opening = codewhale_models::turn_classify::PLUGIN_CONTEXT_OPENING;
        Some(json!({
            "text": format!(
                "{message}\n\n{opening} plugin=\"{plugin}\" event=\"{event}\">\n{context}\n</plugin-context>"
            )
        }))
    }
}

fn plain_context(text: &str) -> Option<String> {
    let text = sanitize_hook_text(&non_empty(text)?, MAX_CONTEXT_CHARS)
        .replace("[Attached ", "(Attached ")
        .replace("plugin-context", "plugin context");
    let mut plain = String::with_capacity(text.len());
    let mut before = ' ';
    for ch in text.chars() {
        if ch == '@' && !before.is_ascii_alphanumeric() && !"._-+".contains(before) {
            plain.push('\\');
        }
        plain.push(ch);
        before = ch;
    }
    Some(plain)
}

fn non_empty(text: &str) -> Option<String> {
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_string())
}

fn absolute(project: &Path, path: &str) -> PathBuf {
    let path = Path::new(path);
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        project.join(path)
    }
}
