use std::collections::HashSet;
use std::path::PathBuf;

use async_trait::async_trait;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::spec::{
    ToolCapability, ToolContext, ToolError, ToolResult, ToolSpec, optional_str, type_mismatch,
};

const MAX_FILES: usize = 32;
const READ_BUFFER_BYTES: usize = 64 * 1024;

pub struct PresentTool;

#[async_trait]
impl ToolSpec for PresentTool {
    fn name(&self) -> &'static str {
        "present"
    }

    fn description(&self) -> &'static str {
        "Declare existing workspace files as final deliverables and return a handoff receipt. \
         Read-only: the files are not modified, moved, copied, or uploaded. For each of 1-32 \
         workspace-relative paths it records the display path, byte length, and SHA-256. Call \
         it after finishing an artifact so the tool call is the presentation point. It does \
         not create a delivery folder or a second artifact store."
    }

    fn input_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "files": {
                    "type": "array",
                    "description": "Workspace-relative paths of existing regular files to present (1-32, no duplicates).",
                    "items": { "type": "string", "minLength": 1 },
                    "minItems": 1,
                    "maxItems": MAX_FILES
                },
                "note": {
                    "type": "string",
                    "description": "Optional short note about the presented artifacts."
                }
            },
            "required": ["files"]
        })
    }

    fn capabilities(&self) -> Vec<ToolCapability> {
        vec![ToolCapability::ReadOnly]
    }

    async fn execute(&self, input: Value, context: &ToolContext) -> Result<ToolResult, ToolError> {
        let paths = match input.get("files") {
            Some(Value::Array(paths)) => paths,
            Some(other) => {
                return Err(type_mismatch("files", other, "an array of paths"));
            }
            None => return Err(ToolError::missing_field("files")),
        };
        if paths.is_empty() {
            return Err(ToolError::invalid_input(
                "`files` must contain at least one path",
            ));
        }
        if paths.len() > MAX_FILES {
            return Err(ToolError::invalid_input(format!(
                "`files` contains {} paths; present at most {MAX_FILES} per call",
                paths.len()
            )));
        }
        let note = optional_str(&input, "note")?
            .map(str::trim)
            .filter(|note| !note.is_empty());
        let workspace = tokio::fs::canonicalize(&context.workspace)
            .await
            .unwrap_or_else(|_| context.workspace.clone());
        let mut seen = HashSet::with_capacity(paths.len());
        let mut presented = Vec::with_capacity(paths.len());

        for (index, value) in paths.iter().enumerate() {
            let Some(raw) = value.as_str() else {
                let field = format!("files[{index}]");
                return Err(type_mismatch(&field, value, "a path string"));
            };
            if raw.trim().is_empty() {
                return Err(ToolError::invalid_input(format!(
                    "`files[{index}]` must not be empty"
                )));
            }
            let plan =
                crate::tools::file::resolve_read_open_plan(context, raw, "present", false, false)
                    .await?;
            let resolved = plan.file_path.clone();
            if !seen.insert(resolved.clone()) {
                return Err(ToolError::invalid_input(format!(
                    "`files` names the same file more than once: {raw}"
                )));
            }
            let display = resolved
                .strip_prefix(&workspace)
                .unwrap_or(resolved.as_path())
                .to_string_lossy()
                .into_owned();
            let (bytes, sha256, fd_path) = hash_verified_file(plan, display.clone()).await?;
            if fd_path != resolved && !seen.insert(fd_path) {
                return Err(ToolError::invalid_input(format!(
                    "`files` names the same file more than once: {raw}"
                )));
            }
            presented.push((display, bytes, sha256));
        }

        let entries = presented
            .iter()
            .map(|(path, bytes, sha256)| json!({ "path": path, "bytes": bytes, "sha256": sha256 }))
            .collect::<Vec<_>>();
        let mut metadata = json!({ "presented": entries });
        if let Some(note) = note {
            metadata["note"] = Value::String(note.to_string());
        }

        let mut summary = format!(
            "Presented {} file{}. Handoff receipt only; nothing was written, moved, copied, or uploaded.",
            presented.len(),
            if presented.len() == 1 { "" } else { "s" }
        );
        for (path, bytes, sha256) in &presented {
            summary.push_str(&format!("\n- {path} ({bytes} bytes, sha256 {sha256})"));
        }
        if let Some(note) = note {
            summary.push_str(&format!("\nNote: {note}"));
        }

        Ok(ToolResult::success(summary).with_metadata(metadata))
    }
}

async fn hash_verified_file(
    plan: crate::tools::file::ReadOpenPlan,
    display: String,
) -> Result<(u64, String, PathBuf), ToolError> {
    let display_for_join = display.clone();
    tokio::task::spawn_blocking(move || -> Result<(u64, String, PathBuf), ToolError> {
        use std::io::Read as _;

        let (mut file, fd_path) =
            match crate::tools::file::open_verified_read_handle(&plan, true, true, false) {
                Ok(Some(opened)) => opened,
                Ok(None) => {
                    return Err(ToolError::invalid_input(format!(
                        "cannot present {display}: file not found"
                    )));
                }
                Err(ToolError::ExecutionFailed { message, .. })
                    if message.contains("path is a directory") =>
                {
                    return Err(ToolError::invalid_input(format!(
                        "cannot present {display}: not a regular file"
                    )));
                }
                Err(error) => return Err(error),
            };
        let metadata = file.metadata().map_err(|error| {
            ToolError::execution_failed(format!("failed to inspect {display}: {error}"))
        })?;
        if !metadata.is_file() {
            return Err(ToolError::invalid_input(format!(
                "cannot present {display}: not a regular file"
            )));
        }
        let mut hasher = Sha256::new();
        let mut bytes = 0_u64;
        let mut buffer = vec![0_u8; READ_BUFFER_BYTES];
        loop {
            let read = file.read(&mut buffer).map_err(|error| {
                ToolError::execution_failed(format!("failed to read {display}: {error}"))
            })?;
            if read == 0 {
                break;
            }
            hasher.update(&buffer[..read]);
            bytes += read as u64;
        }
        Ok((
            bytes,
            codewhale_runtime::hashing::hex_bytes(hasher.finalize()),
            fd_path,
        ))
    })
    .await
    .map_err(|error| {
        ToolError::execution_failed(format!(
            "failed to read {display_for_join}: worker failed: {error}"
        ))
    })?
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{EnvVarGuard, lock_test_env};
    use std::fs;
    use tempfile::tempdir;

    #[allow(clippy::await_holding_lock)]
    #[tokio::test]
    async fn present_hashes_regular_file_and_refuses_denied_credential_ro_and_hardlink() {
        let _lock = lock_test_env();
        let workspace = tempdir().expect("workspace");
        let ws_canon = workspace.path().canonicalize().expect("canon ws");
        let cw_home = ws_canon.join("cw-home");
        fs::create_dir_all(&cw_home).expect("mkdir cw-home");
        fs::create_dir_all(ws_canon.join("subdir")).expect("mkdir subdir");
        let _cw_home_guard = EnvVarGuard::set("CODEWHALE_HOME", &cw_home);
        let _cfg_guard = EnvVarGuard::remove("CODEWHALE_CONFIG_PATH");
        let _legacy_cfg_guard = EnvVarGuard::remove("DEEPSEEK_CONFIG_PATH");

        fs::write(ws_canon.join("report.txt"), "hello world\n").expect("write report");
        fs::write(ws_canon.join(".env"), "SECRET=1\n").expect("write .env");
        fs::write(cw_home.join("config.toml"), "api_key = \"secret\"\n").expect("write config");

        let ctx = ToolContext::new(&ws_canon);
        let ok = PresentTool
            .execute(json!({"files": ["report.txt"]}), &ctx)
            .await
            .expect("regular workspace file succeeds");
        assert!(ok.success);
        let entry = &ok.metadata.as_ref().expect("metadata")["presented"][0];
        assert_eq!(entry["bytes"], json!(12));
        assert_eq!(
            entry["sha256"],
            json!(codewhale_runtime::hashing::sha256_hex(b"hello world\n"))
        );

        let missing_err = PresentTool
            .execute(json!({"files": ["missing.txt"]}), &ctx)
            .await
            .expect_err("missing file must fail");
        assert!(
            matches!(missing_err, ToolError::InvalidInput { .. })
                && missing_err.to_string().contains("cannot present"),
            "{missing_err:?}"
        );

        let dir_err = PresentTool
            .execute(json!({"files": ["subdir"]}), &ctx)
            .await
            .expect_err("directory must fail");
        assert!(
            matches!(dir_err, ToolError::InvalidInput { .. })
                && dir_err.to_string().contains("not a regular file"),
            "{dir_err:?}"
        );

        let env_err = PresentTool
            .execute(json!({"files": [".env"]}), &ctx)
            .await
            .expect_err(".env must be refused");
        assert!(
            matches!(env_err, ToolError::PermissionDenied { .. }),
            "{env_err:?}"
        );

        let trusted_ctx = ToolContext::new(&ws_canon).with_trust_mode(true);
        let cred_err = PresentTool
            .execute(
                json!({"files": [cw_home.join("config.toml").to_string_lossy()]}),
                &trusted_ctx,
            )
            .await
            .expect_err("credential file must be refused");
        assert!(
            matches!(cred_err, ToolError::PermissionDenied { .. }),
            "{cred_err:?}"
        );

        let ro_root = tempdir().expect("ro_root");
        let ro_file = ro_root.path().join("ro.txt");
        fs::write(&ro_file, "readonly\n").expect("write ro");
        let ro_canon = ro_root.path().canonicalize().expect("canon ro");
        let ro_ctx = ToolContext::new(&ws_canon).with_read_only_roots(vec![ro_canon]);
        let ro_err = PresentTool
            .execute(json!({"files": [ro_file.to_string_lossy()]}), &ro_ctx)
            .await
            .expect_err("present must not read read_only_roots");
        assert!(matches!(ro_err, ToolError::PathEscape { .. }), "{ro_err:?}");

        #[cfg(unix)]
        {
            let outside = tempdir().expect("outside");
            let orig = outside.path().join("orig.txt");
            let linked = outside.path().join("alias.txt");
            fs::write(&orig, "secret\n").expect("write orig");
            fs::hard_link(&orig, &linked).expect("hardlink");
            let link_err = PresentTool
                .execute(json!({"files": [linked.to_string_lossy()]}), &trusted_ctx)
                .await
                .expect_err("outside hardlink must be refused");
            assert!(
                matches!(link_err, ToolError::PermissionDenied { .. }),
                "{link_err:?}"
            );
        }
    }
}
