use codewhale_localization::{Locale, MessageId, tr};
use codewhale_palette as palette;
use ratatui::style::Style;
use ratatui::text::{Line, Span};

use super::tool_run::sentence_case_activity;
use super::{
    TOOL_DONE_SYMBOL, TOOL_HEADER_SUMMARY_LIMIT, ToolStatus, is_tool_status_glyph,
    normalize_header_summary, tool_glyph_color, tool_status_label, tool_title_style, truncate_text,
};
use crate::tui::widgets::tool_card::{ToolFamily, family_label};

fn named(
    label: Option<&str>,
    family: ToolFamily,
    summary: Option<&str>,
    locale: Locale,
) -> (String, Option<String>) {
    let summary = summary
        .and_then(normalize_header_summary)
        .map(|summary| target(&summary, locale).to_owned());
    let (name, object) = match (label, family, summary) {
        (Some(label), _, object) => (label.to_owned(), object),
        (None, ToolFamily::Generic, Some(summary)) => match summary.split_once(" · ") {
            Some((name, rest)) => (name.to_owned(), Some(rest.to_owned())),
            None => (summary, None),
        },
        (None, _, object) => (
            sentence_case_activity(family_label(family, locale).into_owned()),
            object,
        ),
    };
    let object = object
        .filter(|object| !object.eq_ignore_ascii_case(&name))
        .map(|object| format!("  {}", truncate_text(&object, TOOL_HEADER_SUMMARY_LIMIT)));
    (name, object)
}

pub(super) fn open(
    mark: &str,
    label: Option<&str>,
    family: ToolFamily,
    summary: Option<&str>,
    status: ToolStatus,
    (state, elapsed): (&str, Option<String>),
    locale: Locale,
) -> Line<'static> {
    let (name, object) = named(label, family, summary, locale);
    let ink = Style::default().fg(tool_glyph_color(status, family));
    let mut spans = vec![
        Span::styled(format!("{mark} "), ink),
        Span::styled(name, tool_title_style(status)),
    ];
    if let Some(object) = object {
        spans.push(Span::styled(
            object,
            Style::default().fg(palette::TEXT_MUTED),
        ));
    }
    if !state.is_empty() {
        spans.push(Span::styled(
            " \u{00B7} ",
            Style::default().fg(palette::TEXT_DIM),
        ));
        spans.push(Span::styled(state.to_owned(), ink));
    }
    if let Some(elapsed) = elapsed {
        spans.push(Span::styled(
            format!("  {elapsed}"),
            Style::default().fg(palette::TEXT_DIM),
        ));
    }
    Line::from(spans)
}

pub(super) fn settled(
    label: Option<&str>,
    family: ToolFamily,
    summary: Option<&str>,
    receipt: Option<&str>,
    locale: Locale,
) -> Line<'static> {
    let (name, object) = named(label, family, summary, locale);
    let mut spans = vec![
        done_mark(),
        Span::styled(name, Style::default().fg(palette::TEXT_SOFT)),
    ];
    if let Some(object) = object {
        spans.push(Span::styled(
            object,
            Style::default().fg(palette::TEXT_MUTED),
        ));
    }
    let done = tool_status_label(ToolStatus::Success, locale);
    if let Some(receipt) = receipt.filter(|receipt| !receipt.is_empty() && *receipt != done) {
        spans.push(Span::styled(
            format!("  {receipt}"),
            Style::default().fg(palette::TEXT_DIM),
        ));
    }
    Line::from(spans)
}

pub(super) fn done_mark() -> Span<'static> {
    let mark = tool_glyph_color(ToolStatus::Success, ToolFamily::Generic);
    Span::styled(format!("{TOOL_DONE_SYMBOL} "), Style::default().fg(mark))
}

pub(crate) fn target(label: &str, locale: Locale) -> &str {
    for (id, slot) in [
        (MessageId::ToolExploringReading, "{path}"),
        (MessageId::ToolExploringListing, "{path}"),
        (MessageId::ToolExploringSearching, "{pattern}"),
    ] {
        let words = tr(locale, id);
        if let Some((before, after)) = words.split_once(slot)
            && let Some(target) = label
                .strip_prefix(before)
                .and_then(|rest| rest.strip_suffix(after))
        {
            return target;
        }
    }
    label
}

pub(super) fn is_settled(spans: &[Span<'static>]) -> bool {
    let mark = tool_glyph_color(ToolStatus::Success, ToolFamily::Generic);
    spans.len() > 1
        && spans[0].content.trim_end() == TOOL_DONE_SYMBOL
        && spans[0].style.fg == Some(mark)
        && spans[1].style.fg == Some(palette::TEXT_SOFT)
}

pub(super) fn is_open(spans: &[Span<'static>]) -> bool {
    let [mark, name, ..] = spans else {
        return false;
    };
    mark.content.ends_with(' ')
        && is_tool_status_glyph(mark.content.trim_end())
        && name.style == tool_title_style(ToolStatus::Running)
}

pub(super) fn tasks_label(locale: Locale) -> std::borrow::Cow<'static, str> {
    tr(locale, MessageId::ConfigChoiceRailTasks)
}

pub(super) fn question_label(locale: Locale) -> std::borrow::Cow<'static, str> {
    tr(locale, MessageId::CloudCardQuestion)
}
