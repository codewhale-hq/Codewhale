use std::borrow::Cow;

use codewhale_localization::Locale;
use ratatui::text::Line;

use super::constants::TOOL_FAILURE_PREVIEW_LINES;
use super::tool_output::{OutputPreview, render_output_preview};
use super::{
    GenericToolCell, RenderMode, ToolStatus, is_truncated_output_preview,
    render_spillover_annotation, render_tool_header_with_family_and_summary, wrap_card_rail,
};

const LEGACY_EVIDENCE_RECEIPT: &str = "[Exact evidence retained";
const VALIDATION_FEEDBACK: &str = "Tool validation feedback: ";
const MISSING_TOOL: &str = "is not available in the current tool catalog";
const MISSING_TOOL_PREFIXES: [&str; 2] = ["Error: ", "Failed to locate tool: "];

pub(super) fn render_status_output(
    output: &str,
    status: ToolStatus,
    width: u16,
    line_limit: usize,
    mode: RenderMode,
    label: Option<&str>,
    locale: Locale,
) -> Vec<Line<'static>> {
    if mode != RenderMode::Live {
        let preview = OutputPreview::Result;
        return render_output_preview(output, width, line_limit, mode, label, preview, locale);
    }
    let (reason, preview) = if status == ToolStatus::Failed {
        let (reason, retained) = failure_reason(output);
        (reason, OutputPreview::Failure { retained })
    } else if is_truncated_output_preview(output) {
        return vec![render_spillover_annotation(width, locale)];
    } else {
        (Cow::Borrowed(output), OutputPreview::Result)
    };
    if preview == (OutputPreview::Failure { retained: true }) && reason.trim().is_empty() {
        return vec![render_spillover_annotation(width, locale)];
    }
    render_output_preview(&reason, width, line_limit, mode, label, preview, locale)
}

pub(super) fn render_error_output(
    error: &str,
    width: u16,
    mode: RenderMode,
    locale: Locale,
) -> Vec<Line<'static>> {
    render_status_output(
        error,
        ToolStatus::Failed,
        width,
        TOOL_FAILURE_PREVIEW_LINES,
        mode,
        Some("result"),
        locale,
    )
}

pub(super) fn render_missing_tool(
    cell: &GenericToolCell,
    width: u16,
    low_motion: bool,
    mode: RenderMode,
    locale: Locale,
) -> Option<Vec<Line<'static>>> {
    if mode == RenderMode::Source || cell.status != ToolStatus::Failed {
        return None;
    }
    let mut reason = cell.output.as_deref()?.trim();
    if !reason.contains(MISSING_TOOL) {
        return None;
    }
    for prefix in MISSING_TOOL_PREFIXES {
        reason = reason.strip_prefix(prefix).unwrap_or(reason);
    }
    let family = crate::tui::widgets::tool_card::tool_family_for_name(&cell.name);
    let mut lines = vec![render_tool_header_with_family_and_summary(
        family,
        None,
        None,
        cell.status,
        None,
        low_motion,
        locale,
    )];
    lines.extend(render_status_output(
        reason,
        cell.status,
        width,
        TOOL_FAILURE_PREVIEW_LINES,
        mode,
        None,
        locale,
    ));
    Some(wrap_card_rail(lines, cell.status))
}

fn failure_reason(output: &str) -> (Cow<'_, str>, bool) {
    let retained = is_truncated_output_preview(output);
    if retained && output.trim_start().starts_with(LEGACY_EVIDENCE_RECEIPT) {
        return (Cow::Borrowed(""), true);
    }
    let body = output.trim_end();
    let body = match body.rsplit_once('\n') {
        Some((reason, last)) if last.starts_with(VALIDATION_FEEDBACK) => reason,
        _ => body,
    };
    if !retained {
        return (Cow::Borrowed(body), false);
    }
    let kept = body
        .lines()
        .filter(|line| !is_truncated_output_preview(line) && line.trim() != "\u{2026}")
        .collect::<Vec<_>>()
        .join("\n");
    (Cow::Owned(kept), true)
}

#[cfg(test)]
#[path = "tool_failure/tests.rs"]
mod tests;
