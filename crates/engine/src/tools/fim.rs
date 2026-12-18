//! FIM (Fill-in-the-Middle) edit tool.
//!
//! Reads a file, finds `prefix_anchor` and `suffix_anchor`, calls the active
//! route's `/beta/completions` FIM endpoint, and writes the generated middle
//! content back into the file. The URL is built from the session's own base URL
//! (`crates/engine/src/client.rs:3484`), so this works on any ChatCompletions
//! provider — it is not DeepSeek-specific.

use async_trait::async_trait;
use serde_json::{Value, json};
use thiserror::Error;

use crate::client::CodewhaleClient;

use super::spec::{
    ApprovalRequirement, ToolCapability, ToolContext, ToolError, ToolResult, ToolSpec,
    optional_u64, required_str,
};

/// Result of a FIM edit operation
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct FimEditResult {
    pub success: bool,
    pub path: String,
    pub generated_text: String,
    pub prefix_end: usize,
    pub suffix_start: usize,
    pub message: String,
}

/// Tool for performing Fill-in-the-Middle edits via the active route's FIM API.
/// (`CodewhaleClient` is the historical name of the shared provider client; it is
/// not a DeepSeek-only type.)
pub struct FimEditTool {
    pub client: Option<CodewhaleClient>,
    pub model: String,
}

impl FimEditTool {
    #[must_use]
    pub fn new(client: Option<CodewhaleClient>, model: String) -> Self {
        Self { client, model }
    }
}

// === Errors ===

#[derive(Debug, Error)]
enum FimError {
    #[error("Prefix anchor not found in file: '{0}'")]
    PrefixNotFound(String),
    #[error(
        "Prefix anchor matches {1} locations in the file: '{0}'. Use a longer anchor that appears exactly once."
    )]
    PrefixAmbiguous(String, usize),
    #[error("Suffix anchor not found after prefix anchor: '{0}'")]
    SuffixNotFound(String),
    #[error(
        "Suffix anchor matches {1} locations after the prefix anchor: '{0}'. Use a longer anchor that appears exactly once."
    )]
    SuffixAmbiguous(String, usize),
    #[error("Prefix and suffix anchors overlap (suffix starts at {0}, prefix ends at {1})")]
    AnchorsOverlap(usize, usize),
    #[error("FIM API call failed: {0}")]
    ApiFailed(String),
}

#[async_trait]
impl ToolSpec for FimEditTool {
    fn name(&self) -> &'static str {
        "fim_edit"
    }

    fn description(&self) -> &'static str {
        "Edit a file using Fill-in-the-Middle (FIM) completion. Provide a file path, \
         prefix_anchor (text that appears before the section to replace), and \
         suffix_anchor (text that appears after the section to replace). The tool \
         calls the active route's fill-in-the-middle completion endpoint to \
         generate replacement content. A non-empty anchor must appear exactly \
         once in its region — the prefix anywhere in the file, the suffix after \
         the prefix — and ambiguous anchors are refused with their match count \
         (occurrences are counted without overlap). An empty prefix anchors at \
         the start of the file and an empty suffix immediately after the prefix."
    }

    fn input_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "path": {
                    "type": "string",
                    "description": "Path to the file to edit (relative to workspace)"
                },
                "prefix_anchor": {
                    "type": "string",
                    "description": "Text anchor marking the end of the prefix. Everything up to and including this anchor is kept as-is before the generated middle. A non-empty anchor must appear exactly once in the file (counted without overlap); an empty prefix anchors at the start of the file."
                },
                "suffix_anchor": {
                    "type": "string",
                    "description": "Text anchor marking the start of the suffix. Everything from this anchor onward is kept as-is after the generated middle. A non-empty anchor must appear exactly once after the prefix anchor (counted without overlap); an empty suffix anchors immediately after the prefix."
                },
                "max_tokens": {
                    "type": "integer",
                    "description": "Maximum tokens to generate (default: 1024)"
                }
            },
            "required": ["path", "prefix_anchor", "suffix_anchor"]
        })
    }

    fn capabilities(&self) -> Vec<ToolCapability> {
        vec![
            ToolCapability::WritesFiles,
            ToolCapability::RequiresApproval,
        ]
    }

    fn approval_requirement(&self) -> ApprovalRequirement {
        ApprovalRequirement::Suggest
    }

    async fn execute(&self, input: Value, context: &ToolContext) -> Result<ToolResult, ToolError> {
        let path = required_str(&input, "path")?;
        let prefix_anchor = required_str(&input, "prefix_anchor")?;
        let suffix_anchor = required_str(&input, "suffix_anchor")?;
        let max_tokens = u32::try_from(optional_u64(&input, "max_tokens", 1024)?)
            .ok()
            .filter(|value| *value > 0)
            .ok_or_else(|| {
                ToolError::invalid_input("max_tokens must be a positive 32-bit integer")
            })?;

        let plan =
            crate::tools::file::resolve_read_open_plan(context, path, "fim_edit", false, false)
                .await?;
        let resolved = plan.file_path.clone();
        let (content_bytes, _fd_path) = crate::tools::file::open_and_read_verified_bytes(
            plan.clone(),
            None,
            false,
            "Failed to read",
        )
        .await?
        .ok_or_else(|| {
            ToolError::execution_failed(format!(
                "Failed to read {}: file not found",
                resolved.display()
            ))
        })?;
        let content = String::from_utf8(content_bytes).map_err(|e| {
            ToolError::execution_failed(format!("Failed to read {}: {}", resolved.display(), e))
        })?;

        // 2. Find prefix anchor
        let prefix_pos = content.find(prefix_anchor).ok_or_else(|| {
            ToolError::execution_failed(
                FimError::PrefixNotFound(prefix_anchor.to_string()).to_string(),
            )
        })?;
        // Without this check an anchor that repeats would be matched only at
        // its first occurrence and silently generate the middle at the wrong
        // site, so ambiguity is refused instead of guessed. An empty anchor
        // matches at every boundary and keeps its existing handling.
        if !prefix_anchor.is_empty() {
            let prefix_matches = content.matches(prefix_anchor).count();
            if prefix_matches > 1 {
                return Err(ToolError::execution_failed(
                    FimError::PrefixAmbiguous(prefix_anchor.to_string(), prefix_matches)
                        .to_string(),
                ));
            }
        }
        let prefix_end = prefix_pos + prefix_anchor.len();

        // 3. Find suffix anchor (after prefix anchor)
        let suffix_region = &content[prefix_end..];
        let suffix_pos = suffix_region.find(suffix_anchor).ok_or_else(|| {
            ToolError::execution_failed(
                FimError::SuffixNotFound(suffix_anchor.to_string()).to_string(),
            )
        })?;
        // Same uniqueness rule for the suffix, scoped to the region after the
        // prefix; empty anchors keep their existing handling.
        if !suffix_anchor.is_empty() {
            let suffix_matches = suffix_region.matches(suffix_anchor).count();
            if suffix_matches > 1 {
                return Err(ToolError::execution_failed(
                    FimError::SuffixAmbiguous(suffix_anchor.to_string(), suffix_matches)
                        .to_string(),
                ));
            }
        }
        let suffix_start = prefix_end + suffix_pos;

        // 4. Validate anchors don't overlap
        if suffix_start < prefix_end {
            return Err(ToolError::execution_failed(
                FimError::AnchorsOverlap(suffix_start, prefix_end).to_string(),
            ));
        }

        // 5. Extract prefix and suffix for the FIM API
        let fim_prompt = content[..prefix_end].to_string();
        let fim_suffix = content[suffix_start..].to_string();

        // 6. Call FIM API
        let generated_text = match self.client.as_ref() {
            Some(client) => client
                .fim_completion(&self.model, &fim_prompt, &fim_suffix, max_tokens)
                .await
                .map_err(|e| {
                    ToolError::execution_failed(FimError::ApiFailed(e.to_string()).to_string())
                })?,
            None => {
                return Err(ToolError::execution_failed(
                    "FIM API client not available".to_string(),
                ));
            }
        };

        let (current_bytes, _fd_path) =
            crate::tools::file::open_and_read_verified_bytes(plan, None, true, "Failed to re-read")
                .await?
                .ok_or_else(|| {
                    ToolError::execution_failed(format!(
                        "Failed to re-read {}: file not found",
                        resolved.display()
                    ))
                })?;
        let current = String::from_utf8(current_bytes).map_err(|e| {
            ToolError::execution_failed(format!("Failed to re-read {}: {}", resolved.display(), e))
        })?;
        if current != content {
            return Err(ToolError::execution_failed(format!(
                "Refusing fim_edit for {path}: the file changed while the FIM completion was running. Nothing was written. Recovery: read the file again and retry."
            )));
        }

        // 7. Build the new content and write it back
        let generated_len = generated_text.len();
        let new_content = format!("{fim_prompt}{generated_text}{fim_suffix}");
        super::syntax_check::guard_edit(&resolved, path, Some(&content), &new_content)?;
        // Deliberately not rustfmt-normalized (#6205): this result reports
        // `prefix_end`/`suffix_start` as byte offsets into the written file,
        // and reformatting would move them. The syntax gate applies; the
        // formatting normalization does not.
        codewhale_util::utils::write_atomic_workspace(&resolved, new_content.as_bytes()).map_err(
            |e| {
                ToolError::execution_failed(format!(
                    "Failed to write {}: {}",
                    resolved.display(),
                    e
                ))
            },
        )?;
        context.note_file_read(&resolved);

        let result = FimEditResult {
            success: true,
            path: path.to_string(),
            generated_text,
            prefix_end,
            suffix_start,
            message: format!(
                "FIM edit applied to `{path}`. Generated {generated_len} chars between prefix_anchor end (byte {prefix_end}) and suffix_anchor start (byte {suffix_start}).",
            ),
        };

        ToolResult::json(&result).map_err(|e| ToolError::execution_failed(e.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fim_edit_is_write_capable_but_not_read_only() {
        let tool = FimEditTool::new(None, "fim-model".to_string());
        let capabilities = tool.capabilities();

        assert!(capabilities.contains(&ToolCapability::WritesFiles));
        assert!(!capabilities.contains(&ToolCapability::ReadOnly));
        assert!(!tool.is_read_only());
    }

    fn workspace_with(content: &str) -> (tempfile::TempDir, ToolContext) {
        let tmp = tempfile::tempdir().expect("tempdir");
        let context = ToolContext::new(tmp.path().to_path_buf());
        std::fs::write(tmp.path().join("sample.txt"), content).expect("write fixture");
        (tmp, context)
    }

    /// Run `execute` and return the error text; every caller asserts on the
    /// specific error it expects.
    async fn execution_error(input: serde_json::Value, context: &ToolContext) -> String {
        FimEditTool::new(None, "fim-model".to_string())
            .execute(input, context)
            .await
            .expect_err("expected the fim_edit call to fail")
            .to_string()
    }

    #[tokio::test]
    async fn fim_edit_rejects_overflow_before_reading_a_file() {
        let (_root, ctx) = workspace_with("");
        for maximum in [0, u64::MAX] {
            let err = execution_error(serde_json::json!({"path":"absent","prefix_anchor":"a","suffix_anchor":"b","max_tokens":maximum}), &ctx).await;
            assert!(err.contains("max_tokens"), "{err}");
        }
    }

    #[tokio::test]
    async fn fim_edit_refuses_ambiguous_prefix_anchor() {
        let (_tmp, context) = workspace_with("fn a() {}\nfn main() {}\nfn a() {}\nlet _ = a;\n");
        let message = execution_error(
            json!({
                "path": "sample.txt",
                "prefix_anchor": "fn a() {}",
                "suffix_anchor": "let _ = a;",
            }),
            &context,
        )
        .await;
        assert!(message.contains("matches 2 locations"), "{message}");
        assert!(message.contains("exactly once"), "{message}");
    }

    #[tokio::test]
    async fn fim_edit_refuses_ambiguous_suffix_after_prefix() {
        let (_tmp, context) = workspace_with("head\nreturn 1\nmid\nreturn 1\ntail\n");
        let message = execution_error(
            json!({
                "path": "sample.txt",
                "prefix_anchor": "head",
                "suffix_anchor": "return 1",
            }),
            &context,
        )
        .await;
        assert!(
            message.contains("Suffix anchor matches 2 locations"),
            "{message}"
        );
    }

    #[tokio::test]
    async fn fim_edit_unique_anchors_reach_the_api_boundary() {
        let (_tmp, context) = workspace_with("head\nmid\ntail\n");
        // With no client configured the call fails at the API boundary; that
        // error proves the anchor validation accepted the unique anchors.
        let message = execution_error(
            json!({
                "path": "sample.txt",
                "prefix_anchor": "head",
                "suffix_anchor": "tail",
            }),
            &context,
        )
        .await;
        assert!(
            message.contains("FIM API client not available"),
            "unique anchors must reach the API boundary: {message}"
        );
    }

    #[tokio::test]
    async fn fim_edit_suffix_occurrences_before_the_prefix_do_not_count() {
        // Only the region after the prefix participates in the uniqueness
        // check: an earlier occurrence is invisible, and one suffix after
        // the prefix passes validation.
        let (_tmp, context) = workspace_with("return 1\nhead\nmid\nreturn 1\ntail\n");
        let message = execution_error(
            json!({
                "path": "sample.txt",
                "prefix_anchor": "head",
                "suffix_anchor": "return 1",
            }),
            &context,
        )
        .await;
        assert!(
            message.contains("FIM API client not available"),
            "one suffix after the prefix must pass validation: {message}"
        );
    }

    #[tokio::test]
    async fn fim_edit_refuses_read_only_root_and_outside_hardlink() {
        let workspace = tempfile::tempdir().expect("workspace");
        let ro_root = tempfile::tempdir().expect("read-only root");
        let ro_file = ro_root.path().join("sample.rs");
        std::fs::write(&ro_file, "fn a() {}\nfn b() {}\n").expect("write ro");
        let ro_canon = ro_root.path().canonicalize().expect("canon ro");
        let ctx = ToolContext::new(workspace.path()).with_read_only_roots(vec![ro_canon]);
        let tool = FimEditTool::new(None, "fim-model".to_string());

        let ro_err = tool
            .execute(
                json!({
                    "path": ro_file.to_string_lossy(),
                    "prefix_anchor": "fn a()",
                    "suffix_anchor": "fn b()",
                }),
                &ctx,
            )
            .await
            .expect_err("fim_edit must never read from read_only_roots");
        assert!(matches!(ro_err, ToolError::PathEscape { .. }), "{ro_err:?}");

        #[cfg(unix)]
        {
            let outside = tempfile::tempdir().expect("outside");
            let original = outside.path().join("orig.rs");
            let linked = outside.path().join("alias.rs");
            std::fs::write(&original, "fn a() {}\nfn b() {}\n").expect("write orig");
            std::fs::hard_link(&original, &linked).expect("hardlink");
            let trusted_ctx = ToolContext::new(workspace.path()).with_trust_mode(true);
            let link_err = tool
                .execute(
                    json!({
                        "path": linked.to_string_lossy(),
                        "prefix_anchor": "fn a()",
                        "suffix_anchor": "fn b()",
                    }),
                    &trusted_ctx,
                )
                .await
                .expect_err("outside hardlink must be refused by verified-handle reader");
            assert!(
                matches!(link_err, ToolError::PermissionDenied { .. }),
                "{link_err:?}"
            );
        }
    }
}
