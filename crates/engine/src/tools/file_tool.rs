//! Model-facing file tools: the small-contract `read`, `write`, and `edit`
//! primitives.

use async_trait::async_trait;
use serde_json::{Value, json};

use super::file::{
    DRY_RUN_DESCRIPTION, EXPECTED_HASH_DESCRIPTION, EditFileTool, READ_COLUMN_DESCRIPTION,
    READ_EXPECTED_HASH_DESCRIPTION, READ_MIN_REQUEST_BYTES, READ_RESULT_ABSOLUTE_MAX_BYTES,
    ReadFileTool, WriteFileTool,
};
use super::spec::{
    ApprovalRequirement, RichToolResult, ToolCapability, ToolContext, ToolError, ToolResult,
    ToolSpec,
};

/// Small model-facing reader with the same public contract as the small-contract built-in
/// `read` tool. [`ReadFileTool`] stays registered as `read_file` for protocol
/// clients that call it by name.
pub struct ReadTool;

#[async_trait]
impl ToolSpec for ReadTool {
    fn name(&self) -> &'static str {
        "read"
    }

    fn description(&self) -> &'static str {
        "Read text as 1-based numbered lines (`N: <line>`). The header gives the range, total lines, file bytes and truncation. Continue at the footer's offset. Lines over 2000 chars or an oversized first line show a marked prefix. PDF text requires pdftotext. PNG/JPEG/GIF/WebP return as images on vision routes and may be downscaled. Use `read_media` for crops or detail."
    }

    fn input_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "path": {
                    "type": "string",
                    "description": "Relative or absolute path."
                },
                "offset": {
                    "type": "number",
                    "description": "Start line (1-based)."
                },
                "limit": {
                    "type": "number",
                    "description": "Maximum lines, default 2000."
                },
                "column": {
                    "type": "number",
                    "description": READ_COLUMN_DESCRIPTION
                },
                "max_bytes": {
                    "type": "integer",
                    "minimum": READ_MIN_REQUEST_BYTES,
                    "maximum": READ_RESULT_ABSOLUTE_MAX_BYTES,
                    "description": "Narrow the text cap (default 51200 bytes), excluding header, footer and images."
                },
                "pages": {
                    "type": "string",
                    "description": "PDF-only page range, e.g. \"1-5\"."
                },
                "expected_hash": {
                    "type": "string",
                    "description": READ_EXPECTED_HASH_DESCRIPTION
                }
            },
            "required": ["path"],
            "additionalProperties": false
        })
    }

    fn capabilities(&self) -> Vec<ToolCapability> {
        ReadFileTool.capabilities()
    }

    fn supports_parallel(&self) -> bool {
        true
    }

    async fn execute(&self, input: Value, context: &ToolContext) -> Result<ToolResult, ToolError> {
        ReadFileTool::execute_contract_read(input, context)
            .await
            .map(RichToolResult::into_result)
    }

    async fn execute_rich(
        &self,
        input: Value,
        context: &ToolContext,
    ) -> Result<RichToolResult, ToolError> {
        ReadFileTool::execute_contract_read(input, context).await
    }
}

/// Small model-facing whole-file writer backed by [`WriteFileTool`].
pub struct WriteTool;

#[async_trait]
impl ToolSpec for WriteTool {
    fn name(&self) -> &'static str {
        "write"
    }

    fn description(&self) -> &'static str {
        "Write content to a file. Creates the file if it does not exist, overwrites it if it does, and creates parent directories automatically."
    }

    fn input_schema(&self) -> Value {
        let write = WriteFileTool.input_schema();
        json!({
            "type": "object",
            "properties": {
                "path": {
                    "type": "string",
                    "description": "Path to the file to write (relative or absolute)."
                },
                "content": { "type": "string", "description": "Content to write to the file." },
                "line_ending": write["properties"]["line_ending"],
                "expected_hash": { "type": "string", "description": EXPECTED_HASH_DESCRIPTION },
                "dry_run": { "type": "boolean", "description": DRY_RUN_DESCRIPTION }
            },
            "required": ["path", "content"],
            "additionalProperties": false
        })
    }

    fn capabilities(&self) -> Vec<ToolCapability> {
        WriteFileTool.capabilities()
    }

    fn approval_requirement(&self) -> ApprovalRequirement {
        WriteFileTool.approval_requirement()
    }

    async fn execute(&self, input: Value, context: &ToolContext) -> Result<ToolResult, ToolError> {
        WriteFileTool::execute_contract_write(input, context).await
    }
}

/// small-contract-style multi-edit surface. Every `oldText` is resolved against the same
/// original file and ranges must be unique and non-overlapping.
pub struct EditTool;

#[async_trait]
impl ToolSpec for EditTool {
    fn name(&self) -> &'static str {
        "edit"
    }

    fn description(&self) -> &'static str {
        "Edit one file. Each edits[].oldText must match one unique, non-overlapping original region. If exact matching fails, normalize NFKC, punctuation, Unicode spaces, line endings and trailing whitespace but indentation is preserved."
    }

    fn input_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "path": {
                    "type": "string",
                    "description": "Path to the file to edit (relative or absolute)."
                },
                "edits": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "properties": {
                            "oldText": { "type": "string", "description": "Text identifying one unique region to replace." },
                            "newText": {
                                "type": "string",
                                "description": "Replacement text; may be empty to delete the matched span."
                            }
                        },
                        "required": ["oldText", "newText"],
                        "additionalProperties": false
                    },
                    "description": "One or more disjoint replacements, all matched against the original file."
                },
                "expected_hash": { "type": "string", "description": EXPECTED_HASH_DESCRIPTION },
                "dry_run": { "type": "boolean", "description": DRY_RUN_DESCRIPTION }
            },
            "required": ["path", "edits"],
            "additionalProperties": false
        })
    }

    fn capabilities(&self) -> Vec<ToolCapability> {
        EditFileTool.capabilities()
    }

    fn approval_requirement(&self) -> ApprovalRequirement {
        EditFileTool.approval_requirement()
    }

    async fn execute(&self, input: Value, context: &ToolContext) -> Result<ToolResult, ToolError> {
        EditFileTool::execute_contract_edits(input, context).await
    }
}

#[cfg(test)]
mod tests;
