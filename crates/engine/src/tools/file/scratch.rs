use std::collections::BTreeMap;
use std::io::{self, Read};
use std::path::Path;

use codewhale_runtime::artifacts::{open_session_relative, session_artifact_absolute_path};
use serde_json::json;

use super::{
    ToolContext, ToolError, ToolResult, check_contract_cancelled, check_file_operation_cancelled,
    content_hash, contract_dry_run_result, enforce_read_denylist, verify_expected_snapshot,
    write_line_endings,
};

const STORE: &str = "scratch-v1.json";
const MAX_STORE: usize = 512 * 1024;
const MAX_NOTE: usize = 64 * 1024;
const MAX_NOTES: usize = 32;
type Notes = BTreeMap<String, String>;

fn valid_name(name: &str) -> bool {
    let Some(stem) = name
        .strip_suffix(".txt")
        .or_else(|| name.strip_suffix(".md"))
    else {
        return false;
    };
    name.len() <= 96
        && stem.starts_with(|c: char| c.is_ascii_alphanumeric())
        && stem
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
        && !matches!(
            stem.to_ascii_lowercase().as_str(),
            "credentials" | "secrets" | "auth" | "agents" | "skill" | "memory"
        )
}

fn note_name(path: &str) -> Result<String, ToolError> {
    path.strip_prefix("scratch://").filter(|name| valid_name(name)).map(str::to_owned)
        .ok_or_else(|| ToolError::invalid_input("Use scratch://name.md or scratch://name.txt with letters, digits, underscores and hyphens."))
}

fn validate(name: &str, text: &str) -> Result<(), ToolError> {
    if !valid_name(name)
        || text.len() > MAX_NOTE
        || text.contains('\0')
        || codewhale_config::persistence::redact_model_bound_secrets(text) != text
        || codewhale_config::persistence::redact_model_bound_secrets(name) != name
    {
        return Err(ToolError::invalid_input(
            "Scratch notes must be plain text up to 64 KiB without credentials.",
        ));
    }
    Ok(())
}

fn unavailable(_: io::Error) -> ToolError {
    ToolError::execution_failed("Cannot safely access session notes.")
}

fn load(id: &str) -> Result<Notes, ToolError> {
    let file = match open_session_relative(id, Path::new(STORE), false)
        .and_then(|target| target.open_file())
    {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Notes::new()),
        Err(error) => return Err(unavailable(error)),
    };
    let mut bytes = Vec::new();
    file.take((MAX_STORE + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(unavailable)?;
    if bytes.len() > MAX_STORE {
        return Err(ToolError::execution_failed("Oversized scratch store."));
    }
    let notes: Notes = serde_json::from_slice(&bytes)
        .map_err(|_| ToolError::execution_failed("Invalid scratch store."))?;
    if notes.len() > MAX_NOTES {
        return Err(ToolError::execution_failed("Too many scratch notes."));
    }
    for (name, text) in &notes {
        validate(name, text)?;
    }
    Ok(notes)
}

async fn access<T: Send + 'static>(
    context: &ToolContext,
    mutation: bool,
    operation: impl FnOnce(&mut Notes) -> Result<T, ToolError> + Send + 'static,
) -> Result<T, ToolError> {
    check_file_operation_cancelled(context)?;
    let id = context
        .scratch_session
        .as_ref()
        .filter(|id| {
            context.owner_agent_id.is_none()
                && context.child_host.is_none()
                && context.acp_host.is_none()
                && context.tool_authority.is_none()
                && context
                    .session_objects
                    .as_ref()
                    .is_some_and(|snapshot| &snapshot.session_id == *id)
        })
        .ok_or_else(|| ToolError::execution_failed("Session notes unavailable in this context."))?
        .clone();
    let cancel = context.cancel_token.clone();
    tokio::task::spawn_blocking(move || {
        let path = session_artifact_absolute_path(&id, Path::new(STORE))
            .ok_or_else(|| ToolError::execution_failed("No session note store."))?;
        enforce_read_denylist(&path, "scratch")?;
        check_contract_cancelled(cancel.as_ref())?;
        let _lock = if mutation {
            let lock = open_session_relative(&id, Path::new("scratch-v1.lock"), true)
                .and_then(|file| file.open_update(true, false))
                .map_err(unavailable)?;
            lock.try_lock()
                .map_err(|_| ToolError::execution_failed("Session notes busy. Retry the write."))?;
            Some(lock)
        } else {
            None
        };
        let mut notes = load(&id)?;
        let result = operation(&mut notes)?;
        if mutation {
            let bytes = serde_json::to_vec(&notes)
                .map_err(|_| ToolError::execution_failed("Cannot encode session notes."))?;
            if bytes.len() > MAX_STORE {
                return Err(ToolError::execution_failed(
                    "Scratch storage full (512 KiB). Shorten an existing note.",
                ));
            }
            check_contract_cancelled(cancel.as_ref())?;
            open_session_relative(&id, Path::new(STORE), false)
                .and_then(|target| target.replace(&bytes))
                .map_err(unavailable)?;
        }
        Ok(result)
    })
    .await
    .map_err(|_| ToolError::execution_failed("Scratch operation interrupted."))?
}

pub(super) async fn read(context: &ToolContext, path: &str) -> Result<Vec<u8>, ToolError> {
    let name = note_name(path)?;
    access(context, false, move |notes| {
        notes
            .remove(&name)
            .map(String::into_bytes)
            .ok_or_else(|| ToolError::execution_failed("Scratch note not found."))
    })
    .await
}

pub(super) async fn list(context: &ToolContext, path: &str) -> Result<ToolResult, ToolError> {
    if path != "scratch://" {
        return Err(ToolError::invalid_input(
            "List scratch:// without a subdirectory.",
        ));
    }
    access(context, false, |notes| {
        let entries = notes
            .keys()
            .map(|name| json!({"name":name, "is_dir":false}))
            .collect::<Vec<_>>();
        ToolResult::json(&entries).map_err(|err| ToolError::execution_failed(err.to_string()))
    })
    .await
}

pub(super) async fn write(
    context: &ToolContext,
    path: &str,
    text: &str,
    expected: Option<&str>,
    dry_run: bool,
    ending: Option<&'static str>,
) -> Result<ToolResult, ToolError> {
    let name = note_name(path)?;
    if text.len() > MAX_NOTE {
        return Err(ToolError::invalid_input(
            "Scratch notes are limited to 64 KiB.",
        ));
    }
    let text = text.to_owned();
    let path = path.to_owned();
    let expected = expected.map(str::to_owned);
    access(context, !dry_run, move |notes| {
        let prior = notes.get(&name).map(String::as_str);
        if prior.is_none() && notes.len() >= MAX_NOTES {
            return Err(ToolError::execution_failed(
                "Scratch is limited to 32 notes. Reuse an existing note.",
            ));
        }
        if let Some(expected) = expected {
            verify_expected_snapshot(&expected, prior.map(str::as_bytes), "write", &path)?;
        }
        let written = write_line_endings(&text, prior.unwrap_or_default(), ending, true)?;
        validate(&name, &written)?;
        if codewhale_config::persistence::redact_secrets(&written) != written {
            return Err(ToolError::invalid_input(
                "Remove credential assignments before saving a scratch note.",
            ));
        }
        if dry_run {
            return Ok(contract_dry_run_result(
                &path,
                prior.map(str::as_bytes),
                prior.unwrap_or_default(),
                &written,
                written.as_bytes(),
                "write",
            ));
        }
        let hash = content_hash(written.as_bytes());
        notes.insert(name, written);
        Ok(
            ToolResult::success(format!("Saved {path}"))
                .with_metadata(json!({"content_hash":hash})),
        )
    })
    .await
}
