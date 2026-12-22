use anyhow::{Context as _, Result, bail};
use serde_json::{Map, Value, json};

use super::UpdateThreadRequest;
use crate::runtime_threads::ThreadRecord;
use crate::session_roles::{SessionRole, resolve_request};

pub(super) async fn for_update(
    thread_id: &str,
    req: &UpdateThreadRequest,
    saved: Option<&ThreadRecord>,
) -> Result<Option<Option<SessionRole>>> {
    let (role, text) = (req.role.as_deref(), req.role_text.as_deref());
    if role.is_none() && text.is_none() {
        return Ok(None);
    }
    let workspace = req
        .workspace
        .as_ref()
        .or(saved.map(|thread| &thread.workspace))
        .with_context(|| format!("Thread not found: {thread_id}"))?;
    Ok(Some(resolve_request(role, text, workspace).await?))
}

pub(super) fn apply(
    thread: &mut ThreadRecord,
    requested: Option<SessionRole>,
    changes: &mut Map<String, Value>,
) -> Result<()> {
    if thread.latest_turn_id.is_some() {
        bail!(
            "The session role is fixed once the thread has its first turn; start a new thread to choose a different role"
        );
    }
    if thread.session_role != requested {
        let id = requested.as_ref().map(|role| role.id.clone());
        thread.session_role = requested;
        changes.insert("session_role".to_string(), json!(id));
    }
    Ok(())
}
