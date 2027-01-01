use codewhale_localization::MessageId;
use codewhale_palette as palette;
use codewhale_ratatui::{Role, StatusMark, Theme};
use codewhale_tui_kit::ui_text::{text_display_width, truncate_line_to_width};
use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Paragraph, Widget},
};
use unicode_width::UnicodeWidthChar;

use super::conversation::{ConversationPane, LineKind};
use super::model::{ConversationGroup, ConversationKind, ConversationRow};
use super::{AgentView, AgentViewLayout, InputMode};
use crate::tui::agent_board::BoardState;
use crate::tui::views::{
    ActionHint, SurfaceFrame, render_modal_footer, render_surface_frame, render_vertical_divider,
};

const SPLIT_MIN_WIDTH: u16 = 72;
const ROW_HEIGHT: u16 = 2;

pub(super) fn effective_layout(view: &AgentView, width: u16) -> AgentViewLayout {
    match view.layout {
        AgentViewLayout::Split if width < SPLIT_MIN_WIDTH => AgentViewLayout::ListOnly,
        layout => layout,
    }
}

fn theme(view: &AgentView) -> Theme {
    let mut caps = view.caps;
    if crate::tui::color_compat::ascii_safe_enabled() {
        caps.ascii = true;
    }
    Theme::new(caps)
}

fn group_role(group: ConversationGroup) -> Role {
    match group {
        ConversationGroup::Pinned | ConversationGroup::Unread => Role::Accent,
        ConversationGroup::NeedsYou => Role::Attention,
        ConversationGroup::Working => Role::Live,
        ConversationGroup::Date(_) => Role::Muted,
    }
}

pub(super) fn render(view: &AgentView, area: Rect, buf: &mut Buffer) {
    if area.width < 20 || area.height < 6 {
        return;
    }
    let theme = theme(view);
    let needs = view.needs_you();
    let mut frame = SurfaceFrame::new(view.tr(MessageId::AgentViewTitle));
    let pill;
    if needs > 0 {
        pill = view
            .tr(MessageId::AgentViewNeedsYouCount)
            .replace("{count}", &needs.to_string());
        frame = frame.right_pill(
            pill.as_str(),
            theme.fg(Role::Attention).add_modifier(Modifier::BOLD),
        );
    }
    if let Some(notice) = view.notice.as_deref() {
        frame = frame.bottom_right(notice, theme.fg(Role::Accent));
    }
    let (inner, _) = render_surface_frame(area, buf, frame);
    let hints = footer_hints(view);
    let body = render_modal_footer(inner, buf, &hints);
    if body.width == 0 || body.height == 0 {
        view.row_hitboxes.borrow_mut().clear();
        return;
    }
    match effective_layout(view, body.width) {
        AgentViewLayout::ListOnly => {
            render_list(view, body, buf, &theme);
        }
        AgentViewLayout::ConversationOnly => {
            view.row_hitboxes.borrow_mut().clear();
            render_conversation(view, body, buf, &theme);
        }
        AgentViewLayout::Split => {
            let list_width = (body.width * 2 / 5).clamp(30, 56).min(body.width);
            let list = Rect::new(body.x, body.y, list_width, body.height);
            let divider = Rect::new(body.x + list_width, body.y, 1, body.height);
            let detail_x = body.x + list_width + 2;
            let detail = Rect::new(
                detail_x,
                body.y,
                body.right().saturating_sub(detail_x),
                body.height,
            );
            render_list(view, list, buf, &theme);
            render_vertical_divider(divider, buf, palette::BORDER_COLOR);
            render_conversation(view, detail, buf, &theme);
        }
    }
}

fn footer_hints(view: &AgentView) -> Vec<ActionHint> {
    match view.mode {
        InputMode::Search | InputMode::Rename => vec![
            ActionHint::new("Enter", view.tr(MessageId::AgentViewHintDone)),
            ActionHint::new("Esc", view.tr(MessageId::AgentViewHintCancel)),
        ],
        InputMode::Normal => {
            let mut hints = vec![
                ActionHint::new("↑↓", view.tr(MessageId::AgentViewHintSelect)),
                ActionHint::new("Enter", view.tr(MessageId::AgentViewHintOpen)),
                ActionHint::new("Tab", view.tr(MessageId::AgentViewHintLayout)),
            ];
            if view
                .selected_row()
                .is_some_and(|row| !row.decisions.is_empty())
            {
                hints.push(ActionHint::new(
                    "a",
                    view.tr(MessageId::AgentViewHintApprove),
                ));
                hints.push(ActionHint::new("d", view.tr(MessageId::AgentViewHintDeny)));
            }
            hints.extend([
                ActionHint::new("/", view.tr(MessageId::AgentViewHintSearch)),
                ActionHint::new("p", view.tr(MessageId::AgentViewHintPin)),
                ActionHint::new("u", view.tr(MessageId::AgentViewHintUnread)),
                ActionHint::new("r", view.tr(MessageId::AgentViewHintRename)),
                ActionHint::new("s", view.tr(MessageId::AgentViewHintStop)),
                ActionHint::new("e", view.tr(MessageId::AgentViewHintArchive)),
                ActionHint::new("Esc", view.tr(MessageId::AgentViewHintClose)),
            ]);
            hints
        }
    }
}

fn paint_line(area: Rect, y: u16, buf: &mut Buffer, line: Line<'_>) {
    if y >= area.bottom() {
        return;
    }
    Paragraph::new(line).render(Rect::new(area.x, y, area.width, 1), buf);
}

fn render_list(view: &AgentView, area: Rect, buf: &mut Buffer, theme: &Theme) {
    let mut hitboxes = view.row_hitboxes.borrow_mut();
    hitboxes.clear();
    let mut y = area.y;
    let show_search = view.mode == InputMode::Search || !view.query.is_empty();
    if show_search {
        let cursor = if view.mode == InputMode::Search {
            "▏"
        } else {
            ""
        };
        let text = format!("/{}{}", view.query, cursor);
        paint_line(
            area,
            y,
            buf,
            Line::from(Span::styled(
                truncate_line_to_width(&text, usize::from(area.width)),
                theme.fg(Role::Accent),
            )),
        );
        y = y.saturating_add(1);
    }
    let ordered = view.ordered();
    if ordered.is_empty() {
        let message = if view.query.trim().is_empty() {
            view.tr(MessageId::AgentViewEmpty).replace("{key}", "n")
        } else {
            view.tr(MessageId::AgentViewNoMatch)
        };
        paint_line(
            area,
            y,
            buf,
            Line::from(Span::styled(
                truncate_line_to_width(&message, usize::from(area.width)),
                Style::default().fg(palette::TEXT_MUTED),
            )),
        );
        return;
    }

    struct Entry<'a> {
        header: Option<(ConversationGroup, usize)>,
        row: Option<(&'a ConversationRow, bool)>,
    }
    let mut entries: Vec<Entry<'_>> = Vec::new();
    let mut previous_group = None;
    for grouped in &ordered {
        if previous_group != Some(grouped.group) {
            let count = ordered.iter().filter(|g| g.group == grouped.group).count();
            entries.push(Entry {
                header: Some((grouped.group, count)),
                row: None,
            });
            previous_group = Some(grouped.group);
        }
        entries.push(Entry {
            header: None,
            row: Some((&view.rows[grouped.row_index], grouped.nested)),
        });
    }
    let heights: Vec<u16> = entries
        .iter()
        .map(|entry| {
            if entry.header.is_some() {
                1
            } else {
                ROW_HEIGHT
            }
        })
        .collect();
    let selected_pos = entries.iter().position(|entry| {
        entry
            .row
            .is_some_and(|(row, _)| Some(row.id()) == view.selected_id.as_deref())
    });
    let available = area.bottom().saturating_sub(y);
    let mut start = 0usize;
    if let Some(pos) = selected_pos {
        let mut used: u16 = heights[..=pos].iter().sum();
        while used > available && start < pos {
            used = used.saturating_sub(heights[start]);
            start += 1;
        }
        if start > 0 && entries[start].header.is_none() {
            let header_back = entries[..start]
                .iter()
                .rposition(|entry| entry.header.is_some());
            if let Some(header) = header_back
                && heights[header..=pos].iter().sum::<u16>() <= available
            {
                start = header;
            }
        }
    }

    let width = usize::from(area.width);
    for entry in entries.iter().skip(start) {
        if y >= area.bottom() {
            break;
        }
        if let Some((group, count)) = entry.header {
            let mut label = group.label(view.locale);
            if !matches!(group, ConversationGroup::Date(_)) {
                label.push_str(&format!(" · {count}"));
            }
            paint_line(
                area,
                y,
                buf,
                Line::from(Span::styled(
                    truncate_line_to_width(&label, width),
                    theme.fg(group_role(group)).add_modifier(Modifier::BOLD),
                )),
            );
            y = y.saturating_add(1);
            continue;
        }
        let Some((row, nested)) = entry.row else {
            continue;
        };
        let selected = Some(row.id()) == view.selected_id.as_deref();
        let row_rect = Rect::new(area.x, y, area.width, ROW_HEIGHT.min(area.bottom() - y));
        hitboxes.push((row_rect, row.id().to_string()));
        render_row(view, row, nested, selected, row_rect, buf, theme);
        y = y.saturating_add(ROW_HEIGHT);
    }
}

fn render_row(
    view: &AgentView,
    row: &ConversationRow,
    nested: bool,
    selected: bool,
    rect: Rect,
    buf: &mut Buffer,
    theme: &Theme,
) {
    let ascii = theme.ascii();
    let width = usize::from(rect.width);
    let base = if selected {
        Style::default()
            .fg(palette::TEXT_PRIMARY)
            .bg(palette::SURFACE_ELEVATED)
    } else {
        Style::default().fg(palette::TEXT_PRIMARY)
    };
    if selected {
        for dy in 0..rect.height {
            for x in rect.x..rect.right() {
                buf[(x, rect.y + dy)].set_style(base);
            }
        }
    }
    let focus = if selected {
        if ascii { ">" } else { "▌" }
    } else {
        " "
    };
    let indent = if nested {
        if ascii { "  \\ " } else { "  └ " }
    } else {
        ""
    };
    let state = row.effective_state();
    let mark = StatusMark::new(crate::tui::agent_board::ratatui_state(state));
    let glyph = mark.glyph(theme);
    let glyph_style = theme.fg(state_role(row));
    let unread = view.marks.is_unread(row);
    let unread_mark = if unread {
        if ascii { "* " } else { "• " }
    } else {
        ""
    };
    let meta = row_meta(view, row);
    let lead = format!("{focus}{indent}");
    let lead_w = text_display_width(&lead) + text_display_width(glyph) + 1;
    let meta_w = text_display_width(&meta);
    let title_budget = width.saturating_sub(lead_w + text_display_width(unread_mark));
    let title = truncate_line_to_width(&row.item.title, title_budget);
    let title_style = if unread || selected {
        base.add_modifier(Modifier::BOLD)
    } else {
        base
    };
    let mut spans = vec![
        Span::styled(lead.clone(), base.patch(theme.fg(Role::Accent))),
        Span::styled(glyph.to_string(), base.patch(glyph_style)),
        Span::styled(" ", base),
    ];
    if unread {
        spans.push(Span::styled(
            unread_mark,
            base.patch(theme.fg(Role::Accent)),
        ));
    }
    spans.push(Span::styled(title.clone(), title_style));
    let used = lead_w + text_display_width(unread_mark) + text_display_width(&title);
    let pad = width.saturating_sub(used + meta_w);
    if pad > 0 && meta_w > 0 {
        spans.push(Span::styled(" ".repeat(pad), base));
        spans.push(Span::styled(meta, base.fg(palette::TEXT_MUTED)));
    }
    paint_line(rect, rect.y, buf, Line::from(spans));

    if rect.height > 1 {
        let digest_indent = " ".repeat(text_display_width(&lead) + 2);
        let digest = row.digest();
        let digest_role = if row.needs_you() {
            theme.fg(Role::Attention)
        } else {
            Style::default().fg(palette::TEXT_MUTED)
        };
        let text = truncate_line_to_width(
            &digest,
            width.saturating_sub(text_display_width(&digest_indent)),
        );
        paint_line(
            rect,
            rect.y + 1,
            buf,
            Line::from(vec![
                Span::styled(digest_indent, base),
                Span::styled(text, base.patch(digest_role)),
            ]),
        );
    }
}

fn state_label_id(state: BoardState) -> MessageId {
    match state {
        BoardState::NeedsYou => MessageId::AgentViewGroupNeedsYou,
        BoardState::Working => MessageId::AgentViewGroupWorking,
        BoardState::Completed => MessageId::SubagentsStatusCompleted,
        BoardState::Failed => MessageId::SubagentsStatusFailed,
        BoardState::Idle => MessageId::WhaleStateResting,
    }
}

fn state_role(row: &ConversationRow) -> Role {
    crate::tui::agent_board::ratatui_state(row.effective_state()).role()
}

fn row_meta(view: &AgentView, row: &ConversationRow) -> String {
    if row.is_current {
        return view.tr(MessageId::AgentViewHere);
    }
    match row.kind {
        ConversationKind::FleetWorker | ConversationKind::SubAgent => {
            row.item.elapsed_label.clone().unwrap_or_default()
        }
        _ => relative_age(view.now_ts, row.updated_ts),
    }
}

pub(super) fn relative_age(now: i64, then: i64) -> String {
    let secs = now.saturating_sub(then).max(0);
    if secs < 60 {
        "<1m".to_string()
    } else if secs < 3600 {
        format!("{}m", secs / 60)
    } else if secs < 86_400 {
        format!("{}h", secs / 3600)
    } else {
        format!("{}d", secs / 86_400)
    }
}

fn render_conversation(view: &AgentView, area: Rect, buf: &mut Buffer, theme: &Theme) {
    let Some(row) = view.selected_row() else {
        paint_line(
            area,
            area.y,
            buf,
            Line::from(Span::styled(
                view.tr(MessageId::AgentViewSelectHint),
                Style::default().fg(palette::TEXT_MUTED),
            )),
        );
        return;
    };
    let width = usize::from(area.width);
    let mut y = area.y;
    let title = if view.mode == InputMode::Rename {
        format!("{}▏", view.rename_input)
    } else {
        row.item.title.clone()
    };
    paint_line(
        area,
        y,
        buf,
        Line::from(Span::styled(
            truncate_line_to_width(&title, width),
            Style::default()
                .fg(palette::TEXT_PRIMARY)
                .add_modifier(Modifier::BOLD),
        )),
    );
    y += 1;
    let state = row.effective_state();
    let mut meta: Vec<String> = Vec::new();
    meta.push(view.tr(state_label_id(state)));
    if let Some(model) = row.item.model.as_deref().filter(|m| !m.is_empty()) {
        meta.push(model.to_string());
    }
    if let Some(role) = row
        .role
        .as_deref()
        .filter(|role| row.kind != ConversationKind::Session && !role.is_empty())
    {
        meta.push(role.to_string());
    }
    if let Some(branch) = row.item.branch.as_deref().filter(|b| !b.is_empty()) {
        meta.push(branch.to_string());
    }
    let mark = StatusMark::new(crate::tui::agent_board::ratatui_state(state));
    let mut meta_spans = vec![
        Span::styled(mark.glyph(theme).to_string(), theme.fg(state_role(row))),
        Span::raw(" "),
    ];
    meta_spans.push(Span::styled(
        truncate_line_to_width(&meta.join(" · "), width.saturating_sub(2)),
        Style::default().fg(palette::TEXT_MUTED),
    ));
    paint_line(area, y, buf, Line::from(meta_spans));
    y += 1;

    for decision in row.decisions.iter().take(3) {
        if y >= area.bottom() {
            return;
        }
        let summary = if decision.summary.is_empty() {
            crate::tui::widgets::tool_card::tool_display_label(&decision.tool_name).into_owned()
        } else {
            decision.summary.clone()
        };
        let text = view
            .tr(MessageId::AgentViewApprovalPrompt)
            .replace("{summary}", &summary);
        paint_line(
            area,
            y,
            buf,
            Line::from(Span::styled(
                truncate_line_to_width(&text, width),
                theme.fg(Role::Attention).add_modifier(Modifier::BOLD),
            )),
        );
        y += 1;
    }
    if y < area.bottom() {
        y += 1;
    }
    let body = Rect::new(area.x, y, area.width, area.bottom().saturating_sub(y));
    if body.height == 0 {
        return;
    }
    let pane = view.conversation_for_selected().unwrap_or_default();
    render_transcript(view, &pane, body, buf, theme);
}

fn render_transcript(
    view: &AgentView,
    pane: &ConversationPane,
    area: Rect,
    buf: &mut Buffer,
    theme: &Theme,
) {
    let width = usize::from(area.width).max(4);
    let ascii = theme.ascii();
    let mut lines: Vec<Line<'static>> = Vec::new();
    if pane.omitted > 0 {
        lines.push(Line::from(Span::styled(
            view.tr(MessageId::AgentViewEarlierOmitted)
                .replace("{count}", &pane.omitted.to_string()),
            Style::default().fg(palette::TEXT_MUTED),
        )));
    }
    let mut previous_kind = None;
    for line in &pane.lines {
        let (prefix, style) = match line.kind {
            LineKind::User => (
                if previous_kind == Some(LineKind::User) {
                    "  "
                } else if ascii {
                    "> "
                } else {
                    "› "
                },
                theme.fg(Role::Accent),
            ),
            LineKind::Assistant => ("", Style::default().fg(palette::TEXT_PRIMARY)),
            LineKind::Tool => (
                if ascii { "  - " } else { "  · " },
                Style::default().fg(palette::TEXT_MUTED),
            ),
            LineKind::ToolError => ("  ! ", theme.fg(Role::Danger)),
            LineKind::Note => ("", Style::default().fg(palette::TEXT_MUTED)),
        };
        previous_kind = Some(line.kind);
        let prefix_w = text_display_width(prefix);
        let wrapped = wrap(&line.text, width.saturating_sub(prefix_w).max(1));
        for (idx, piece) in wrapped.into_iter().enumerate() {
            let lead = if idx == 0 {
                prefix.to_string()
            } else {
                " ".repeat(prefix_w)
            };
            lines.push(Line::from(vec![
                Span::styled(lead, style),
                Span::styled(piece, style),
            ]));
        }
    }
    let height = usize::from(area.height);
    let max_scroll = lines.len().saturating_sub(height);
    let scroll = view.conversation_scroll.min(max_scroll);
    let end = lines.len().saturating_sub(scroll);
    let start = end.saturating_sub(height);
    for (offset, line) in lines[start..end].iter().enumerate() {
        paint_line(area, area.y + offset as u16, buf, line.clone());
    }
}

pub(super) fn wrap(text: &str, width: usize) -> Vec<String> {
    if text.is_empty() {
        return vec![String::new()];
    }
    let mut out = Vec::new();
    let mut current = String::new();
    let mut current_w = 0usize;
    for word in text.split_inclusive(' ') {
        let word_w = text_display_width(word);
        if current_w + word_w > width && !current.is_empty() {
            out.push(current.trim_end().to_string());
            current.clear();
            current_w = 0;
        }
        if word_w > width {
            for ch in word.chars() {
                let ch_w = UnicodeWidthChar::width(ch).unwrap_or(0);
                if current_w + ch_w > width && !current.is_empty() {
                    out.push(std::mem::take(&mut current));
                    current_w = 0;
                }
                current.push(ch);
                current_w += ch_w;
            }
        } else {
            current.push_str(word);
            current_w += word_w;
        }
    }
    if !current.is_empty() || out.is_empty() {
        out.push(current.trim_end().to_string());
    }
    out
}
