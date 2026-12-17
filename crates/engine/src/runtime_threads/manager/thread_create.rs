use anyhow::Result;
use serde_json::{Value, json};

use crate::runtime_threads::ThreadRecord;

pub(super) fn request_fingerprint(
    thread: &ThreadRecord,
    dynamic_tools: Value,
    environments: Value,
    route_selection: Option<Value>,
    (role, role_text): (Option<&str>, Option<&str>),
) -> Result<String> {
    let mut fingerprint_body = json!({
        "version": 1,
        "model": thread.model,
        "model_provider": thread.model_provider,
        "model_provider_id": thread.model_provider_id,
        "reasoning_effort": thread.reasoning_effort,
        "allowed_tools": thread.allowed_tools,
        "add_dirs": thread.add_dirs,
        "workspace": thread.workspace,
        "mode": thread.mode,
        "permission_posture": thread.permission_posture,
        "allow_shell": thread.allow_shell,
        "trust_mode": thread.trust_mode,
        "auto_approve": thread.auto_approve,
        "archived": thread.archived,
        "system_prompt": thread.system_prompt,
        "task_id": thread.task_id,
        "dynamic_tools": dynamic_tools,
        "environments": environments,
        "executor": thread.executor,
    });
    if let Some(preset) = thread.agent_preset.as_ref() {
        fingerprint_body["agent_preset"] = json!(preset);
    }
    if let Some(id) = &thread.whale_id {
        fingerprint_body["whale_id"] = json!(id);
    }
    if let Some(posture) = &thread.child_posture {
        fingerprint_body["child_posture"] = json!(posture);
    }
    if let Some(origin) = thread.origin {
        fingerprint_body["origin"] = json!(origin);
    }
    if !thread.disallowed_tools.is_empty() {
        fingerprint_body["disallowed_tools"] = json!(thread.disallowed_tools);
    }
    if let Some(selection) = route_selection {
        fingerprint_body["route_selection"] = selection;
    }
    if thread.session_role.is_some() {
        fingerprint_body["session_role"] = json!({ "role": role, "role_text": role_text });
    }
    Ok(codewhale_runtime::hashing::sha256_hex(serde_json::to_vec(
        &fingerprint_body,
    )?))
}
