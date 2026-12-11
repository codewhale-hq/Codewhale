//! Model-facing file tools: the small-contract `read`, `write`, and `edit`
//! primitives.

use async_trait::async_trait;
use serde_json::{Value, json};

use super::file::{
    EditFileTool, READ_MIN_REQUEST_BYTES, READ_RESULT_ABSOLUTE_MAX_BYTES, ReadFileTool,
    WriteFileTool,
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
        "Read a file. Returns a header with line range, total lines, byte size, and truncated flag followed by 1-based numbered lines (`N: <line>`), up to 2000 lines per call with a default 51200-byte window. Use offset and limit for line ranges and max_bytes for a smaller numbered-text window. The footer gives the first omitted line as the next offset. Lines longer than 2000 chars or a first line exceeding the byte budget show a marked prefix. For PDFs, text is extracted when pdftotext is installed and optional pages (e.g. \"1-5\" or \"10\") selects a page range. PNG/JPEG/GIF/WebP return as visible image content on vision-capable routes (large images downscaled); read an image instead of OCR or screenshots, and use `read_media` for crop regions or explicit detail levels."
    }

    fn input_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "path": {
                    "type": "string",
                    "description": "Path to the file to read (relative or absolute)."
                },
                "offset": {
                    "type": "number",
                    "description": "Line number to start reading from (1-indexed)."
                },
                "limit": {
                    "type": "number",
                    "description": "Maximum number of lines to return. Defaults to 2000."
                },
                "max_bytes": {
                    "type": "integer",
                    "minimum": READ_MIN_REQUEST_BYTES,
                    "maximum": READ_RESULT_ABSOLUTE_MAX_BYTES,
                    "description": "Optional byte cap for numbered text, including line breaks and truncation markers. Excludes header, footer and images. Cannot raise the operator's cap."
                },
                "pages": {
                    "type": "string",
                    "description": "Optional PDF page range (e.g. \"1-5\" or \"10\"); ignored for non-PDF files."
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
                "line_ending": write["properties"]["line_ending"]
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
        "Edit one file with targeted text replacements. Every edits[].oldText must identify a unique, non-overlapping region of the original file. Merge nearby or overlapping changes into one edit."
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
                }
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
