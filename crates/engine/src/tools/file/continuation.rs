use serde_json::Value;

use super::{ContractReadWindow, optional_str};
use crate::tools::spec::ToolError;

pub(in crate::tools) const READ_EXPECTED_HASH_DESCRIPTION: &str =
    "From a read footer: refuse a changed file.";

pub(super) const READ_FIELDS: &[&str] = &[
    "path",
    "offset",
    "limit",
    "pages",
    "max_bytes",
    "column",
    "expected_hash",
];

pub(super) fn expected_read_hash(input: &Value) -> Result<Option<&str>, ToolError> {
    let expected = optional_str(input, "expected_hash")?;
    if let Some(expected) = expected {
        let well_formed = expected.strip_prefix("sha256:").is_some_and(|digest| {
            digest.len() == 64
                && digest
                    .bytes()
                    .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
        });
        if !well_formed {
            return Err(ToolError::invalid_input(
                "expected_hash must be sha256: followed by 64 lowercase hexadecimal digits, copied from a read footer",
            ));
        }
    }
    Ok(expected)
}

pub(super) fn verify_read_snapshot(
    expected: Option<&str>,
    actual: &str,
    path: &str,
) -> Result<(), ToolError> {
    if expected.is_none_or(|expected| expected == actual) {
        return Ok(());
    }
    Err(ToolError::execution_failed(format!(
        "Read refused: {path} changed since the window that gave this expected_hash, so its offsets may point at different lines. Read {path} again without expected_hash or the old offset to start from the current contents."
    )))
}

pub(super) struct ReadContinuation<'a> {
    pub(super) window: &'a ContractReadWindow,
    pub(super) first_line: usize,
    pub(super) selected_lines: usize,
    pub(super) line_count: usize,
    pub(super) explicit_limit: bool,
    pub(super) hash: &'a str,
}

impl ReadContinuation<'_> {
    pub(super) fn footer(&self) -> Option<String> {
        let last_line = self.first_line + self.window.shown_lines.saturating_sub(1);
        let next_line = last_line + 1;
        let guard = format!("Add expected_hash={} to refuse a changed file.", self.hash);
        let column_hint = self
            .window
            .continue_at
            .map_or(String::new(), |(line, column)| {
                format!(" Line {line} continues at offset={line} limit=1 column={column}.")
            });
        if self.window.truncated_by_bytes {
            let remaining = self.selected_lines - self.window.shown_lines;
            let limit = if self.explicit_limit {
                format!(" limit={remaining}")
            } else {
                String::new()
            };
            return Some(format!(
                "\n\n[Showing lines {}-{last_line} of {}; output cap reached.{column_hint} Continue with offset={next_line}{limit}. {guard}]",
                self.first_line, self.line_count
            ));
        }
        if last_line < self.line_count && self.selected_lines > 0 {
            return Some(format!(
                "\n\n[Showing lines {}-{last_line} of {}.{column_hint} Continue with offset={next_line}. {guard}]",
                self.first_line, self.line_count
            ));
        }
        self.window.continue_at.map(|(line, column)| {
            format!(
                "\n\n[Line {line} is truncated. Continue with offset={line} limit=1 column={column}. {guard}]"
            )
        })
    }
}
