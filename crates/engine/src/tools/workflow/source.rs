//! Loading of Workflow source from an inline script or a saved file.

use std::io::Read;
use std::path::{Path, PathBuf};

use serde_json::Value;
use sha2::{Digest as _, Sha256};

use crate::tools::spec::{ToolContext, ToolError, optional_str};

const WORKFLOW_SOURCE_MAX_BYTES: usize = 1024 * 1024;

#[derive(Debug)]
pub(super) struct WorkflowSource {
    pub(super) source: String,
    pub(super) path: Option<PathBuf>,
}

pub(super) fn workflow_source(
    input: &Value,
    context: &ToolContext,
) -> Result<WorkflowSource, ToolError> {
    let script = match optional_str(input, "script")? {
        Some(script) => Some(script),
        None => optional_str(input, "source")?,
    };
    let source_path = match optional_str(input, "source_path")? {
        Some(path) => Some(path),
        None => optional_str(input, "path")?,
    };

    let provided = [
        script.as_ref().is_some_and(|s| !s.trim().is_empty()),
        source_path.is_some(),
    ]
    .into_iter()
    .filter(|present| *present)
    .count();
    if provided > 1 {
        return Err(ToolError::invalid_input(
            "Use exactly one of script or source_path",
        ));
    }
    if script.is_some_and(|source| source.len() > WORKFLOW_SOURCE_MAX_BYTES) {
        return Err(ToolError::invalid_input(format!(
            "workflow source exceeds {WORKFLOW_SOURCE_MAX_BYTES} bytes"
        )));
    }
    let script = script.map(str::to_string);

    let reviewed_sha256 = optional_str(input, "source_sha256")?;
    match (script, source_path) {
        (Some(_), None) if reviewed_sha256.is_some() => Err(ToolError::invalid_input(
            "source_sha256 applies only to source_path",
        )),
        (Some(source), None) if !source.trim().is_empty() => workflow_source_from_raw(source, None),
        (None, Some(path)) => {
            let loaded = read_workflow_source_path(path, &context.workspace, context.trust_mode)?;
            if reviewed_sha256
                .is_some_and(|expected| !expected.eq_ignore_ascii_case(&sha256_hex(&loaded.source)))
            {
                return Err(ToolError::permission_denied(format!(
                    "workflow source_path '{path}' changed after it was reviewed; draft it again with /workflow run"
                )));
            }
            Ok(loaded)
        }
        _ => Err(ToolError::missing_field("script")),
    }
}

fn sha256_hex(source: &str) -> String {
    hex::encode(Sha256::digest(source.as_bytes()))
}

/// Fingerprint of a saved Workflow, read with the same containment, size and
/// syntax checks as a run.
pub fn workflow_source_sha256(path: &str, workspace: &Path) -> Result<String, String> {
    read_workflow_source_path(path, workspace, false)
        .map(|loaded| sha256_hex(&loaded.source))
        .map_err(|error| error.to_string())
}

fn read_workflow_source_path(
    path: &str,
    workspace: &Path,
    trust_mode: bool,
) -> Result<WorkflowSource, ToolError> {
    let raw = Path::new(path);
    let joined = if raw.is_absolute() {
        raw.to_path_buf()
    } else {
        workspace.join(raw)
    };
    let canonical = joined.canonicalize().map_err(|err| {
        ToolError::invalid_input(format!(
            "Failed to resolve workflow source_path '{path}': {err}"
        ))
    })?;
    if !trust_mode {
        let workspace = workspace
            .canonicalize()
            .unwrap_or_else(|_| workspace.to_path_buf());
        let home_store = codewhale_paths::user_home()
            .map(|home| home.join(".codewhale").join("workflows"))
            .and_then(|dir| dir.canonicalize().ok());
        let inside_home_store = home_store
            .as_deref()
            .is_some_and(|dir| canonical.starts_with(dir));
        if !canonical.starts_with(&workspace) && !inside_home_store {
            return Err(ToolError::permission_denied(format!(
                "workflow source_path must stay inside the workspace or ~/.codewhale/workflows: {}",
                canonical.display()
            )));
        }
    }
    let file = std::fs::File::open(&canonical).map_err(|err| {
        ToolError::execution_failed(format!(
            "Failed to read workflow source_path '{}': {err}",
            canonical.display()
        ))
    })?;
    if file
        .metadata()
        .is_ok_and(|metadata| metadata.len() > WORKFLOW_SOURCE_MAX_BYTES as u64)
    {
        return Err(ToolError::invalid_input(format!(
            "workflow source_path '{}' exceeds {WORKFLOW_SOURCE_MAX_BYTES} bytes",
            canonical.display()
        )));
    }
    let mut source = String::new();
    let mut reader = file.take(WORKFLOW_SOURCE_MAX_BYTES as u64 + 1);
    reader.read_to_string(&mut source).map_err(|err| {
        ToolError::execution_failed(format!(
            "Failed to read workflow source_path '{}': {err}",
            canonical.display()
        ))
    })?;
    if source.len() > WORKFLOW_SOURCE_MAX_BYTES {
        return Err(ToolError::invalid_input(format!(
            "workflow source_path '{}' exceeds {WORKFLOW_SOURCE_MAX_BYTES} bytes",
            canonical.display()
        )));
    }
    workflow_source_from_raw(source, Some(canonical))
}

fn workflow_source_from_raw(
    source: String,
    path: Option<PathBuf>,
) -> Result<WorkflowSource, ToolError> {
    codewhale_workflow_py::validate_workflow_source(&source).map_err(|err| {
        ToolError::invalid_input(format!("Invalid Python workflow source: {err}"))
    })?;
    Ok(WorkflowSource { source, path })
}
