use codewhale_localization::{Locale, MessageId, tr};
use codewhale_palette as palette;
use codewhale_tui_kit::ui_text::truncate_line_to_width;
use ratatui::style::Style;
use ratatui::text::{Line, Span};

use super::tool_run::counted;
use super::turn_fold::{turn_fold_failed, turn_fold_files, turn_fold_headline};
use super::{
    HistoryCell, SubAgentCell, TOOL_DONE_SYMBOL, TOOL_FAILED_SYMBOL, ToolCell, ToolStatus,
    TranscriptFold, TranscriptRenderOptions, TurnFold, command_header_summary,
    is_tool_status_glyph, normalize_header_summary,
};
use crate::tui::color_compat::ascii_safe_enabled;
use crate::tui::widgets::agent_card::AgentLifecycle;

const LATEST_STEPS: usize = 12;
const STEP_ROOM: u16 = 240;
const SEPARATOR: &str = " \u{00B7} ";
const CLOSED: &str = " \u{203A}";
const OPEN: &str = " \u{25BE}";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurnWorkRow {
    Fold,
    Earlier,
    Step(usize),
    Changes,
}

#[derive(Debug, Clone)]
pub struct TurnWorkCell {
    rows: Vec<(TurnWorkRow, Line<'static>)>,
}

impl TurnWorkCell {
    #[must_use]
    pub fn closed(turn: &TurnFold, locale: Locale) -> Self {
        Self {
            rows: vec![(TurnWorkRow::Fold, header(turn, CLOSED, locale))],
        }
    }

    #[must_use]
    pub fn opened<'a>(
        turn: &TurnFold,
        cells: impl Fn(usize) -> Option<&'a HistoryCell>,
        options: TranscriptRenderOptions,
    ) -> Self {
        let earlier = turn.members.len().saturating_sub(LATEST_STEPS);
        let mut rows = vec![(TurnWorkRow::Fold, header(turn, OPEN, options.locale))];
        if earlier > 0 {
            let steps = counted(
                earlier,
                options.locale,
                MessageId::TurnStepOne,
                MessageId::TurnStepMany,
            );
            rows.push((
                TurnWorkRow::Earlier,
                Line::styled(format!("    +{steps}{CLOSED}"), muted()),
            ));
        }
        for &index in &turn.members[earlier..] {
            let Some(cell) = cells(index) else { continue };
            let mut spans = step(cell, false, options);
            spans.insert(0, Span::raw("  "));
            rows.push((TurnWorkRow::Step(index), Line::from(spans)));
        }
        if turn_fold_files(turn, options.locale).is_some() {
            let words = tr(options.locale, MessageId::TurnReviewChanges);
            rows.push((
                TurnWorkRow::Changes,
                Line::styled(format!("    {words}{CLOSED}"), muted()),
            ));
        }
        Self { rows }
    }

    #[must_use]
    pub fn alone(index: usize, cell: &HistoryCell, options: TranscriptRenderOptions) -> Self {
        let mut spans = step(cell, true, options);
        spans.push(Span::styled(CLOSED, muted()));
        Self {
            rows: vec![(TurnWorkRow::Step(index), Line::from(spans))],
        }
    }

    #[must_use]
    pub fn rows_added(turn: &TurnFold) -> usize {
        turn.members.len().min(LATEST_STEPS)
            + usize::from(turn.members.len() > LATEST_STEPS)
            + usize::from(turn.files > 0)
    }

    #[must_use]
    pub fn row(&self, line: usize) -> Option<TurnWorkRow> {
        self.rows.get(line).map(|(row, _)| *row)
    }

    #[must_use]
    pub fn render(&self, width: u16) -> Vec<Line<'static>> {
        self.rows
            .iter()
            .map(|(_, line)| fit(line, usize::from(width).max(1)))
            .collect()
    }

    #[must_use]
    pub fn words(&self) -> String {
        self.rows
            .iter()
            .map(|(_, line)| {
                line.spans
                    .iter()
                    .filter(|span| !is_turner(span))
                    .map(|span| span.content.as_ref())
                    .collect::<String>()
                    .trim_end()
                    .to_owned()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}

impl SubAgentCell {
    pub(super) fn lifecycle(&self) -> AgentLifecycle {
        match self {
            Self::Delegate(card) => card.status,
            Self::Fanout(card) => card.aggregate_status_public(),
        }
    }

    pub(super) fn needs_attention(&self) -> bool {
        matches!(
            self.lifecycle(),
            AgentLifecycle::Failed | AgentLifecycle::Interrupted
        )
    }
}

fn agent_words(agent: &SubAgentCell, locale: Locale) -> (String, String) {
    let mut rest = String::new();
    let mut add = |words: &str| {
        rest.push_str(SEPARATOR);
        rest.push_str(words);
    };
    let name = match agent {
        SubAgentCell::Delegate(card) => {
            add(&card.status.label_in(locale));
            if let (Some(started), Some(finished)) = (card.started_at, card.finished_at) {
                add(&codewhale_command_contract::elapsed::format_elapsed_ms(
                    finished.duration_since(started).as_millis() as u64,
                ));
            }
            if let Some(line) = card
                .summary
                .as_deref()
                .and_then(|summary| summary.trim().lines().next())
            {
                add(line);
            }
            codewhale_agent_contract::role::public_role_label(&card.agent_type)
        }
        SubAgentCell::Fanout(card) => {
            add(&card.workers.len().to_string());
            add(&card.aggregate_status_public().label_in(locale));
            card.kind.clone()
        }
    };
    (name, rest)
}

fn header(turn: &TurnFold, mark: &'static str, locale: Locale) -> Line<'static> {
    let faint = Style::default().fg(palette::TEXT_DIM);
    let mut spans = vec![
        Span::raw("  "),
        Span::styled(turn_fold_headline(turn, locale), muted()),
    ];
    if let Some(files) = turn_fold_files(turn, locale) {
        spans.push(Span::styled(SEPARATOR, faint));
        spans.push(Span::styled(files, muted()));
        if let (Some(added), Some(deleted)) = (turn.added, turn.deleted) {
            spans.extend(counts(added, deleted));
        }
    }
    if let Some(failed) = turn_fold_failed(turn, locale) {
        spans.push(Span::styled(SEPARATOR, faint));
        spans.push(Span::styled(
            failed,
            Style::default().fg(palette::STATUS_ERROR),
        ));
    }
    spans.push(Span::styled(mark, muted()));
    Line::from(spans)
}

fn counts(added: usize, deleted: usize) -> [Span<'static>; 2] {
    let minus = if ascii_safe_enabled() {
        "-"
    } else {
        "\u{2212}"
    };
    [
        Span::styled(
            format!(" +{added}"),
            Style::default().fg(palette::DIFF_ADDED),
        ),
        Span::styled(
            format!(" {minus}{deleted}"),
            Style::default().fg(palette::STATUS_ERROR),
        ),
    ]
}

fn step(cell: &HistoryCell, alone: bool, options: TranscriptRenderOptions) -> Vec<Span<'static>> {
    if let HistoryCell::SubAgent(agent) = cell {
        let (role, rest) = agent_words(agent, options.locale);
        let mark = if agent.needs_attention() {
            Span::styled(
                format!("{TOOL_FAILED_SYMBOL} "),
                Style::default().fg(palette::STATUS_ERROR),
            )
        } else {
            Span::raw("  ")
        };
        return vec![
            mark,
            Span::styled(role, Style::default().fg(palette::TEXT_SOFT)),
            Span::styled(rest, muted()),
        ];
    }
    if let HistoryCell::Tool(ToolCell::WebSearch(search)) = cell
        && search.images
        && !search.status.is_active()
    {
        let mark = if search.status == ToolStatus::Failed {
            Span::styled(
                format!("{TOOL_FAILED_SYMBOL} "),
                Style::default().fg(palette::STATUS_ERROR),
            )
        } else {
            Span::raw("  ")
        };
        return vec![mark, Span::styled(search.image_activity(), muted())];
    }
    if let HistoryCell::Tool(ToolCell::PatchSummary(patch)) = cell
        && patch.status == ToolStatus::Success
        && let Some(receipt) = patch.receipt.as_ref()
    {
        let words = receipt
            .outcome_label_with_external_paths(options.locale, options.inline_diff_external_paths);
        let mut spans = vec![
            Span::raw("  "),
            Span::styled(words, Style::default().fg(palette::TEXT_SOFT)),
        ];
        spans.extend(counts(receipt.added, receipt.deleted));
        return spans;
    }
    let options = TranscriptRenderOptions {
        calm_mode: true,
        low_motion: true,
        show_tool_details: false,
        verbose: false,
        inline_diff_mode: codewhale_runtime::settings::InlineDiffMode::Off,
        ..options
    };
    let fold = matches!(cell, HistoryCell::Thinking { .. }).then_some(TranscriptFold::Collapsed);
    let (lines, _) = cell.lines_with_options_folded(STEP_ROOM, options, fold);
    let mut spans = lines
        .into_iter()
        .find(|line| line.width() > 0)
        .map(|line| line.spans)
        .unwrap_or_default();
    while spans
        .first()
        .is_some_and(|span| span.content.trim().is_empty())
    {
        spans.remove(0);
    }
    while spans.last().is_some_and(is_turner) {
        spans.pop();
    }
    if let HistoryCell::Tool(tool) = cell {
        if let Some(at) = spans.iter().position(|span| span.content == SEPARATOR) {
            if tool.is_failed() {
                spans.truncate(at);
            } else if tool.is_running() {
                spans.truncate(if alone { at + 2 } else { at });
            }
        }
        if tool.is_failed() {
            if let Some(reason) = reason(tool) {
                spans.push(Span::styled(format!("  {reason}"), muted()));
            }
        } else if let ToolCell::Exec(exec) = tool
            && exec.description_text().is_some()
            && let Some(command) = plain_line(&command_header_summary(&exec.command))
        {
            let at = spans.iter().position(|span| span.content == SEPARATOR);
            spans.insert(
                at.unwrap_or(spans.len()),
                Span::styled(
                    format!("  {command}"),
                    Style::default().fg(palette::TEXT_DIM),
                ),
            );
        }
    }
    match spans.first() {
        Some(mark) if mark.content.trim_end() == TOOL_DONE_SYMBOL => {
            spans[0] = Span::raw("  ");
        }
        Some(mark) if is_tool_status_glyph(mark.content.trim_end()) => {}
        _ => spans.insert(0, Span::raw("  ")),
    }
    spans
}

fn reason(tool: &ToolCell) -> Option<String> {
    let useful = |line: &&str| {
        let line = line.trim();
        !line.is_empty() && !line.starts_with("Command exited with")
    };
    let line = match tool {
        ToolCell::Exec(cell) => cell
            .output
            .as_deref()
            .or(cell.live_output.as_deref())?
            .lines()
            .rev()
            .find(useful)?,
        ToolCell::Generic(cell) => cell.output.as_deref()?.lines().find(useful)?,
        ToolCell::PatchSummary(cell) => {
            let text = cell.error.as_deref().unwrap_or(&cell.summary);
            text.lines().find(useful)?
        }
        _ => return None,
    };
    plain_line(line.trim_start_matches("Failed to execute tool: "))
}

fn plain_line(line: &str) -> Option<String> {
    let mut plain = String::new();
    codewhale_sanitize::sanitize::strip_ansi_into(line, &mut plain);
    normalize_header_summary(&plain)
}

fn fit(line: &Line<'static>, width: usize) -> Line<'static> {
    if line.width() <= width {
        return line.clone();
    }
    let turner = line.spans.last().filter(|span| is_turner(span));
    let words = &line.spans[..line.spans.len() - usize::from(turner.is_some())];
    let mut room = width.saturating_sub(turner.map_or(0, Span::width));
    let mut spans = Vec::with_capacity(line.spans.len());
    for span in words {
        if span.width() > room {
            spans.push(Span::styled(
                truncate_line_to_width(&span.content, room),
                span.style,
            ));
            break;
        }
        room -= span.width();
        spans.push(span.clone());
    }
    spans.extend(turner.cloned());
    Line::from(spans)
}

fn muted() -> Style {
    Style::default().fg(palette::TEXT_MUTED)
}

fn is_turner(span: &Span<'static>) -> bool {
    [CLOSED, OPEN].contains(&span.content.as_ref())
}
