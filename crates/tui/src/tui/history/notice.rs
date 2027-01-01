use std::borrow::Cow;
use std::sync::Arc;

use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use unicode_width::UnicodeWidthStr;

use codewhale_localization::{Locale, MessageId, tr, truncate_to_width};
use codewhale_palette as palette;
use codewhale_tui_kit::glyphs;
use codewhale_tui_kit::markdown_render::{normalized_http_link_target, trailing_url_end};
use codewhale_tui_kit::osc8::LineLink;
use codewhale_tui_kit::ui_text::CopyLineSeparator;

use super::message::{
    RenderedTranscriptLine, escape_note_backslashes, render_message, system_body_style,
    system_label_style,
};
use super::tool_output::{for_each_wrapped_text, wrap_plain_line};
use super::{HistoryCell, details_affordance_line};

const LABEL_GAP: &str = "  ";
const INDENT: &str = "  ";
const MIN_TITLE_WIDTH: usize = 12;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoticeKind {
    Information,
    MadeRoom,
    NeedsAction,
    Error,
}

impl NoticeKind {
    #[must_use]
    pub fn word(self, locale: Locale) -> Cow<'static, str> {
        tr(
            locale,
            match self {
                Self::Information => MessageId::NoticeWordNote,
                Self::MadeRoom => MessageId::NoticeMadeRoom,
                Self::NeedsAction => MessageId::NoticeWordNeedsYou,
                Self::Error => MessageId::NoticeWordError,
            },
        )
    }

    pub(super) fn lead(self, locale: Locale) -> String {
        format!("{} {} ", self.glyph(), self.word(locale))
    }

    #[must_use]
    pub const fn glyph(self) -> &'static str {
        match self {
            Self::Information => glyphs::NEUTRAL,
            Self::MadeRoom => "›",
            Self::NeedsAction => glyphs::ATTENTION,
            Self::Error => glyphs::FAILED,
        }
    }

    fn label_style(self) -> Style {
        Style::default()
            .fg(match self {
                Self::Information => palette::TEXT_ACCENT,
                Self::MadeRoom => palette::TEXT_MUTED,
                Self::NeedsAction => palette::STATUS_WARNING,
                Self::Error => palette::STATUS_ERROR,
            })
            .add_modifier(Modifier::BOLD)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CompactionReceipt {
    id: String,
    summary: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoticeCell {
    pub kind: NoticeKind,
    pub title: String,
    pub body: String,
    pub hint: String,
    pub detail: String,
    compaction: Option<Arc<CompactionReceipt>>,
}

impl NoticeCell {
    #[must_use]
    pub fn new(kind: NoticeKind, title: impl Into<String>, body: impl Into<String>) -> Self {
        Self {
            kind,
            title: title.into(),
            body: body.into(),
            hint: String::new(),
            detail: String::new(),
            compaction: None,
        }
    }

    pub(crate) fn made_room(id: &str, message: String, summary: Option<String>) -> Self {
        let mut notice = Self::new(NoticeKind::MadeRoom, message, "");
        notice.compaction = Some(Arc::new(CompactionReceipt {
            id: id.to_owned(),
            summary: summary.filter(|text| !text.trim().is_empty()),
        }));
        notice
    }

    pub(crate) fn compaction_id(&self) -> Option<&str> {
        self.compaction.as_ref().map(|receipt| receipt.id.as_str())
    }

    pub(crate) fn compaction_detail(&self) -> Option<(Cow<'_, str>, usize)> {
        let receipt = self.compaction.as_ref()?;
        let Some(summary) = &receipt.summary else {
            return Some((Cow::Borrowed(&self.title), 0));
        };
        let first_line = summary
            .split_once("\n\n")
            .filter(|(header, body)| {
                *header == codewhale_engine::compaction::SUMMARY_HEADER && !body.trim().is_empty()
            })
            .map_or(0, |(header, _)| header.lines().count() + 1);
        Some((
            Cow::Owned(format!("{summary}\n\n{}", self.title)),
            first_line,
        ))
    }

    #[must_use]
    pub fn with_hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = hint.into();
        self
    }

    #[must_use]
    pub fn with_detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = detail.into();
        self
    }

    #[must_use]
    pub fn source_text(&self) -> String {
        [&self.title, &self.body, &self.hint, &self.detail]
            .into_iter()
            .map(String::as_str)
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join("\n")
    }

    pub(super) fn lines(&self, width: u16, locale: Locale) -> Vec<Line<'static>> {
        self.render(width, locale)
            .into_iter()
            .map(|rendered| rendered.line)
            .collect()
    }

    pub(super) fn render(&self, width: u16, locale: Locale) -> Vec<RenderedTranscriptLine> {
        let width = usize::from(width).max(1);
        if self.kind == NoticeKind::MadeRoom {
            let mark = if crate::tui::color_compat::ascii_safe_enabled() {
                ">"
            } else {
                self.kind.glyph()
            };
            let indent = INDENT.len().min(width.saturating_sub(3));
            let label =
                truncate_to_width(&self.kind.word(locale), width.saturating_sub(indent + 2));
            let words = if label.is_empty() {
                mark.to_string()
            } else {
                format!("{label} {mark}")
            };
            return vec![RenderedTranscriptLine {
                line: Line::from(vec![
                    Span::raw(&INDENT[..indent]),
                    Span::styled(words, Style::default().fg(palette::TEXT_MUTED)),
                ]),
                links: Vec::new(),
                copy_prefix_width: indent,
                copy_separator_after: CopyLineSeparator::Newline,
            }];
        }
        let body_width = width.saturating_sub(INDENT.len()).max(1);
        let label = truncate_to_width(
            &format!("{} {}", self.kind.glyph(), self.kind.word(locale)),
            width,
        );
        let label = Span::styled(label, self.kind.label_style());
        let title = InlineText::parse(&self.title);
        let title_style = Style::default()
            .fg(palette::TEXT_PRIMARY)
            .add_modifier(Modifier::BOLD);
        let title_width = width.saturating_sub(label.width() + LABEL_GAP.len());
        let wanted = MIN_TITLE_WIDTH.min(UnicodeWidthStr::width(title.text.as_str()));

        let mut lines = Vec::new();
        if title_width >= wanted.max(1) {
            title.paint(
                &mut lines,
                title_style,
                vec![label, Span::raw(LABEL_GAP)],
                title_width,
                body_width,
            );
        } else {
            let copy_prefix_width = label.width();
            lines.push(RenderedTranscriptLine {
                line: Line::from(label),
                links: Vec::new(),
                copy_prefix_width,
                copy_separator_after: CopyLineSeparator::None,
            });
            title.paint(&mut lines, title_style, Vec::new(), body_width, body_width);
        }
        for (text, color) in [
            (&self.body, palette::TEXT_SOFT),
            (&self.hint, palette::TEXT_PRIMARY),
            (&self.detail, palette::TEXT_MUTED),
        ] {
            for line in text.lines() {
                InlineText::parse(line).paint(
                    &mut lines,
                    Style::default().fg(color),
                    Vec::new(),
                    body_width,
                    body_width,
                );
            }
        }
        lines
    }
}

struct InlineText {
    text: String,
    code: Vec<(usize, usize)>,
    links: Vec<(usize, usize, String)>,
}

impl InlineText {
    fn parse(raw: &str) -> Self {
        let line = visible_line(raw);
        let mut text = String::with_capacity(line.len());
        let mut code = Vec::new();
        let mut rest = line.as_str();
        while let Some(open) = rest.find('`') {
            let after = &rest[open + 1..];
            let Some(close) = after.find('`') else {
                break;
            };
            text.push_str(&rest[..open]);
            if close == 0 {
                text.push_str("``");
            } else {
                let start = text.len();
                text.push_str(&after[..close]);
                code.push((start, text.len()));
            }
            rest = &after[close + 1..];
        }
        text.push_str(rest);
        let links = web_links(&text);
        Self { text, code, links }
    }

    fn rows(&self, first_width: usize, width: usize) -> Vec<(usize, usize)> {
        let mut head = None;
        for_each_wrapped_text(&self.text, first_width, |part| {
            head.get_or_insert(part.len());
        });
        let mut start = head.unwrap_or(self.text.len());
        let mut rows = vec![(0, start)];
        if start < self.text.len() {
            for_each_wrapped_text(&self.text[start..], width, |part| {
                rows.push((start, start + part.len()));
                start += part.len();
            });
        }
        rows
    }

    fn paint(
        &self,
        lines: &mut Vec<RenderedTranscriptLine>,
        style: Style,
        lead: Vec<Span<'static>>,
        first_width: usize,
        width: usize,
    ) {
        let rows = self.rows(first_width, width);
        let last = rows.len() - 1;
        let mut lead = Some(lead).filter(|spans| !spans.is_empty());
        for (index, (start, mut end)) in rows.into_iter().enumerate() {
            let mut separator = CopyLineSeparator::Newline;
            if index < last {
                separator = CopyLineSeparator::None;
                if let Some(trimmed) = self.text[start..end].strip_suffix(' ')
                    && !trimmed.ends_with(' ')
                {
                    end = start + trimmed.len();
                    separator = CopyLineSeparator::Space;
                }
            }
            let (mut spans, copy_prefix_width) = match lead.take() {
                Some(spans) => {
                    let width = spans.iter().map(Span::width).sum::<usize>();
                    (spans, width)
                }
                None => (vec![Span::raw(INDENT)], INDENT.len()),
            };
            let left = spans.iter().map(Span::width).sum::<usize>();
            spans.extend(self.spans(start, end, style));
            lines.push(RenderedTranscriptLine {
                line: Line::from(spans),
                links: self.row_links(start, end, left),
                copy_prefix_width,
                copy_separator_after: separator,
            });
        }
    }

    fn spans(&self, start: usize, end: usize, style: Style) -> Vec<Span<'static>> {
        let mut cuts = vec![start, end];
        let ranges = self.links.iter().map(|(from, to, _)| (*from, *to));
        for (from, to) in self.code.iter().copied().chain(ranges) {
            cuts.extend(
                [from, to]
                    .into_iter()
                    .filter(|at| (start..end).contains(at)),
            );
        }
        cuts.sort_unstable();
        cuts.dedup();
        cuts.windows(2)
            .map(|cut| {
                let mut piece = style;
                if self
                    .code
                    .iter()
                    .any(|(from, to)| (*from..*to).contains(&cut[0]))
                {
                    piece = piece
                        .add_modifier(Modifier::ITALIC)
                        .bg(palette::SURFACE_ELEVATED);
                }
                if self
                    .links
                    .iter()
                    .any(|(from, to, _)| (*from..*to).contains(&cut[0]))
                {
                    piece = piece
                        .fg(palette::WHALE_ACTION)
                        .add_modifier(Modifier::UNDERLINED);
                }
                Span::styled(self.text[cut[0]..cut[1]].to_string(), piece)
            })
            .collect()
    }

    fn row_links(&self, start: usize, end: usize, left: usize) -> Vec<LineLink> {
        self.links
            .iter()
            .filter_map(|(from, to, target)| {
                let from = (*from).max(start);
                let to = (*to).min(end);
                if from >= to {
                    return None;
                }
                let col_start = left + UnicodeWidthStr::width(&self.text[start..from]);
                let columns = UnicodeWidthStr::width(&self.text[from..to]);
                (columns > 0).then(|| LineLink {
                    col_start,
                    col_end: col_start + columns - 1,
                    target: target.clone(),
                    line: None,
                })
            })
            .collect()
    }
}

fn visible_line(raw: &str) -> String {
    let mut line = String::with_capacity(raw.len());
    let mut before = None;
    let mut buffer = [0; 4];
    for ch in raw.replace('\t', "    ").chars() {
        let hidden = is_hidden(ch, before);
        if hidden {
            let written = ch.encode_utf8(&mut buffer);
            line.push_str(&codewhale_ratatui::visible_text(written, false));
        } else {
            line.push(ch);
        }
        before = (!hidden).then_some(ch);
    }
    line
}

fn is_hidden(ch: char, before: Option<char>) -> bool {
    match ch {
        '\u{200B}' | '\u{2060}'..='\u{2064}' | '\u{FEFF}' => true,
        '\u{200C}' | '\u{200D}' => before.is_none_or(|ch| ch.is_ascii()),
        _ => codewhale_ratatui::text::display_safe(ch.encode_utf8(&mut [0; 4])).is_empty(),
    }
}

fn web_links(text: &str) -> Vec<(usize, usize, String)> {
    let mut links = Vec::new();
    let mut from = 0;
    while let Some(offset) = text[from..].find("http") {
        let start = from + offset;
        let rest = &text[start..];
        from = start + "http".len();
        if !rest.starts_with("http://") && !rest.starts_with("https://") {
            continue;
        }
        let token_end = rest
            .find(|ch: char| {
                ch.is_whitespace() || "。，、；：！？（）「」『』【】《》〈〉“”‘’<>\"".contains(ch)
            })
            .unwrap_or(rest.len());
        let end = trailing_url_end(&rest[..token_end]);
        if let Some(target) = normalized_http_link_target(&rest[..end]) {
            links.push((start, start + end, target));
            from = start + end;
        }
    }
    links
}

impl HistoryCell {
    pub(crate) fn reports_failure(&self) -> bool {
        match self {
            Self::Error { .. } => true,
            Self::Notice(notice) => notice.kind == NoticeKind::Error,
            _ => false,
        }
    }
}

pub(crate) fn command_result_cell(message: String, is_error: bool) -> HistoryCell {
    if !is_error {
        return HistoryCell::System { content: message };
    }
    let text = message
        .strip_prefix("Error: ")
        .unwrap_or(&message)
        .trim_end()
        .trim_start_matches('\n');
    let (title, body) = text.split_once('\n').unwrap_or((text, ""));
    HistoryCell::Notice(NoticeCell::new(
        NoticeKind::Error,
        title.trim(),
        body.trim_start_matches('\n'),
    ))
}

pub(super) fn render_system_note(content: &str, width: u16, locale: Locale) -> Vec<Line<'static>> {
    render_message(
        &NoticeKind::Information.lead(locale),
        system_label_style(),
        system_body_style(),
        &escape_note_backslashes(content),
        width,
    )
}

/// Label glyph for an error cell. `Critical`/`Error` get the loudest marker;
/// `Warning` is softer; `Info` is neutral. A word, not a symbol, so it
/// survives any terminal font fallback.
fn error_label_text(severity: codewhale_error_taxonomy::ErrorSeverity, locale: Locale) -> String {
    let (kind, word) = match severity {
        codewhale_error_taxonomy::ErrorSeverity::Critical
        | codewhale_error_taxonomy::ErrorSeverity::Error => {
            (NoticeKind::Error, NoticeKind::Error.word(locale))
        }
        codewhale_error_taxonomy::ErrorSeverity::Warning => (
            NoticeKind::NeedsAction,
            tr(locale, MessageId::NoticeWordWarning),
        ),
        codewhale_error_taxonomy::ErrorSeverity::Info => (
            NoticeKind::Information,
            tr(locale, MessageId::NoticeWordInfo),
        ),
    };
    format!("{} {word} ", kind.glyph())
}

/// Label color for an error cell — drives the leading rail glyph.
fn error_label_style(severity: codewhale_error_taxonomy::ErrorSeverity) -> Style {
    let color = match severity {
        codewhale_error_taxonomy::ErrorSeverity::Critical
        | codewhale_error_taxonomy::ErrorSeverity::Error => palette::STATUS_ERROR,
        codewhale_error_taxonomy::ErrorSeverity::Warning => palette::STATUS_WARNING,
        codewhale_error_taxonomy::ErrorSeverity::Info => palette::TEXT_DIM,
    };
    Style::default().fg(color).add_modifier(Modifier::BOLD)
}

/// Body color for an error cell — softer than the label so the rail draws
/// the eye but the prose stays readable.
fn error_body_style(severity: codewhale_error_taxonomy::ErrorSeverity) -> Style {
    let color = match severity {
        codewhale_error_taxonomy::ErrorSeverity::Critical
        | codewhale_error_taxonomy::ErrorSeverity::Error => palette::STATUS_ERROR,
        codewhale_error_taxonomy::ErrorSeverity::Warning => palette::STATUS_WARNING,
        codewhale_error_taxonomy::ErrorSeverity::Info => palette::TEXT_MUTED,
    };
    Style::default().fg(color)
}

pub(crate) fn normalize_error_code(code: &str) -> Option<String> {
    let trimmed = code.trim().trim_matches(['[', ']']).trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

pub(crate) fn display_error_code<'a>(message: &str, code: Option<&'a str>) -> Option<&'a str> {
    let code = code?.trim().trim_matches(['[', ']']).trim();
    if code.is_empty() || contains_code_token(message, code) {
        return None;
    }
    Some(code)
}

fn contains_code_token(message: &str, code: &str) -> bool {
    let lower_message = message.to_ascii_lowercase();
    let lower_code = code.to_ascii_lowercase();
    let is_token_char = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
    let bytes = lower_message.as_bytes();
    let mut start = 0;
    while let Some(offset) = lower_message[start..].find(&lower_code) {
        let match_start = start + offset;
        let match_end = match_start + lower_code.len();
        let left_ok = match_start == 0 || !is_token_char(bytes[match_start - 1]);
        let right_ok = match_end == bytes.len() || !is_token_char(bytes[match_end]);
        if left_ok && right_ok {
            return true;
        }
        start = match_start
            + lower_message[match_start..]
                .chars()
                .next()
                .map_or(1, char::len_utf8);
    }
    false
}

/// Render an engine error without markdown interpretation. The live transcript
/// advertises the dedicated full-error pager once the error wraps past four
/// rows: terminal height, scroll position, and adjacent tool cards can
/// otherwise make a multiline recovery instruction look like a clipped
/// one-line failure. Transcript/pager mode omits the recursive affordance
/// while preserving every character.
pub(super) fn render_error_message(
    message: &str,
    severity: codewhale_error_taxonomy::ErrorSeverity,
    code: Option<&str>,
    width: u16,
    show_full_error_affordance: bool,
    locale: Locale,
) -> Vec<Line<'static>> {
    // Error messages are machine-generated and should not be run through
    // markdown rendering, which would mangle env-var names containing
    // underscores (e.g. CODEWHALE_ALLOW_INSECURE_HTTP would lose them as
    // italic markers).
    let label = error_label_text(severity, locale);
    let label_style = error_label_style(severity);
    let body_style = error_body_style(severity);
    let badge = display_error_code(message, code).map(|value| format!("[{value}]"));
    let prefix_width = UnicodeWidthStr::width(label.as_str());
    let content_width = width.saturating_sub(2 + prefix_width as u16).max(1);
    let mut lines: Vec<Line<'static>> = match badge {
        None => message
            .split('\n')
            .flat_map(|line| wrap_plain_line(line, body_style, content_width))
            .collect(),
        Some(badge) => {
            let badge_style = Style::default().fg(palette::TEXT_MUTED);
            let badge_width = UnicodeWidthStr::width(badge.as_str());
            let mut raw_lines = message.split('\n');
            let first_raw = raw_lines.next().unwrap_or("");
            let mut lines = Vec::new();
            let remaining_on_first = (content_width as usize).saturating_sub(badge_width + 1);
            if remaining_on_first >= 12 {
                let mut head_len = None;
                for_each_wrapped_text(first_raw, remaining_on_first, |part| {
                    if head_len.is_none() {
                        head_len = Some(part.len());
                    }
                });
                let split = head_len.unwrap_or(first_raw.len());
                let head = &first_raw[..split];
                let tail = &first_raw[split..];
                let mut first_spans = vec![Span::styled(badge, badge_style)];
                if !head.is_empty() {
                    first_spans.push(Span::raw(" "));
                    first_spans.push(Span::styled(head.to_string(), body_style));
                }
                lines.push(Line::from(first_spans));
                if !tail.is_empty() {
                    lines.extend(wrap_plain_line(tail, body_style, content_width));
                }
            } else {
                lines.push(Line::from(Span::styled(badge, badge_style)));
                if !first_raw.is_empty() {
                    lines.extend(wrap_plain_line(first_raw, body_style, content_width));
                }
            }
            for line in raw_lines {
                lines.extend(wrap_plain_line(line, body_style, content_width));
            }
            lines
        }
    };
    if let Some(first) = lines.get_mut(0) {
        first.spans.insert(0, Span::raw(" "));
        first.spans.insert(0, Span::styled(label, label_style));
    }
    let indent = " ".repeat(prefix_width + 1);
    for line in lines.iter_mut().skip(1) {
        line.spans.insert(0, Span::raw(indent.clone()));
    }
    if show_full_error_affordance && lines.len() > 4 {
        lines.push(details_affordance_line(
            &crate::tui::key_shortcuts::tool_details_shortcut_action_hint("full error"),
            Style::default().fg(palette::TEXT_MUTED).italic(),
        ));
    }
    lines
}

#[cfg(test)]
mod tests;
