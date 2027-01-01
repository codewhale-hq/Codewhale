use super::*;
use crate::tui::history_dates::HistoryDate;
use chrono::{Local, NaiveDate};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    Pinned,
    Open,
    Date(HistoryDate),
}

impl Section {
    fn label(self, locale: Locale) -> String {
        match self {
            Self::Pinned => tr(locale, MessageId::AgentViewGroupPinned).into_owned(),
            Self::Open => tr(locale, MessageId::SessionsOpenCompact).into_owned(),
            Self::Date(date) => date.label(locale),
        }
    }
}

impl SessionPickerView {
    fn section(&self, index: usize, today: NaiveDate) -> Option<Section> {
        let row = self.filtered.get(index)?;
        if self.open_rows.is_open(row) {
            return Some(if self.open_rows.is_pinned(&row.id) {
                Section::Pinned
            } else {
                Section::Open
            });
        }
        (self.sort_mode == SessionSortMode::Recent && self.search_input.is_empty())
            .then(|| Section::Date(HistoryDate::at(row.updated_at, today)))
    }

    fn sections(&self, height: usize) -> Vec<Option<Section>> {
        self.update_list_viewport(height);
        if self.filtered.is_empty() {
            return Vec::new();
        }
        if self.search_mode || self.rename_mode || self.open_rows.only {
            return vec![None; height.min(self.filtered.len() - self.list_scroll.get())];
        }
        let today = Local::now().date_naive();
        let mut start = self.selected;
        let mut used = 1;
        let mut group = self.section(start, today);
        while start > self.list_scroll.get() {
            let previous = self.section(start - 1, today);
            used += 1 + usize::from(group.is_some() && group != previous);
            if used > height {
                break;
            }
            group = previous;
            start -= 1;
        }
        self.list_scroll.set(start);
        let mut groups = vec![group];
        used = 1;
        for index in start + 1..self.filtered.len() {
            let next = self.section(index, today);
            let heading = next.filter(|_| next != group);
            used += 1 + usize::from(heading.is_some());
            if used > height {
                break;
            }
            groups.push(heading);
            group = next;
        }
        self.list_visible_rows.set(groups.len());
        groups
    }

    pub(super) fn render_list(&self, area: Rect, buf: &mut Buffer, cues: &HashMap<String, String>) {
        let header_rows = 1 + usize::from(self.confirm_delete || self.status.is_some());
        let footer_rows =
            usize::from(!self.filtered.is_empty() && usize::from(area.height) > header_rows + 1);
        let height = usize::from(area.height)
            .saturating_sub(header_rows + footer_rows)
            .max(1);
        let sections = self.sections(height);
        let scroll = self.list_scroll.get();
        let visible = sections.len().max(1);
        let content =
            render_panel_scroll_rail(area, buf, self.filtered.len(), scroll, visible, true);
        let mut lines = build_list_lines(
            &self.filtered,
            self.selected,
            content.width,
            scroll,
            visible,
            self.search_mode,
            &self.search_input,
            &self.sort_label(),
            self.confirm_delete,
            self.rename_mode,
            &self.rename_input,
            self.status.as_deref(),
            self.list_notice(),
            self.current_session_id.as_deref(),
            &self.recovery_sessions,
            cues,
            self.locale,
        );
        let mut row = header_rows;
        let mut hits = self.last_row_hitboxes.borrow_mut();
        hits.clear();
        for (slot, section) in sections.into_iter().enumerate() {
            if let Some(section) = section {
                let label = truncate(&section.label(self.locale), content.width);
                let heading = Line::from(Span::styled(
                    label,
                    Style::default()
                        .fg(palette::TEXT_MUTED)
                        .add_modifier(Modifier::BOLD),
                ));
                if slot == 0 {
                    lines[0] = heading;
                } else {
                    lines.insert(row, heading);
                    row += 1;
                }
            }
            if row < usize::from(content.height) {
                hits.push((content.y + row as u16, scroll + slot));
            }
            row += 1;
        }
        Paragraph::new(lines).render(content, buf);
    }
}

pub(super) fn session_row(
    session: &SessionMetadata,
    prefix: &str,
    current: bool,
    interrupted: bool,
    selected: bool,
    width: u16,
    locale: Locale,
) -> Line<'static> {
    let sep = if crate::tui::color_compat::ascii_safe_enabled() {
        " | "
    } else {
        " · "
    };
    let mut text = prefix.to_owned();
    if interrupted {
        text.push_str(recovery_badge());
        text.push_str(sep);
    }
    for (enabled, id) in [
        (current, MessageId::SessionsCurrentCompact),
        (
            session.parent_session_id.is_some(),
            MessageId::SessionsForkCompact,
        ),
        (session.archived, MessageId::SessionsArchivedCompact),
    ] {
        if enabled {
            text.push_str(&tr(locale, id));
            text.push_str(sep);
        }
    }
    let short_id = codewhale_engine::session_manager::truncate_id(&session.id);
    let raw = extract_title(&session.title);
    let has_title = !raw.trim().is_empty() && raw != "Session";
    let title = if has_title { raw } else { short_id };
    text.push_str(title);
    let mut text = truncate(&text, width);
    let used = text.width();
    let mut remaining = usize::from(width).saturating_sub(used);
    let mut details = String::new();
    let mut push = |detail: &str| {
        let cost = sep.width() + detail.width();
        if !detail.is_empty() && cost <= remaining {
            details.push_str(sep);
            details.push_str(detail);
            remaining -= cost;
        }
    };
    if has_title {
        push(short_id);
    }
    if selected {
        push(&format_message_count(session.message_count, locale));
        push(&session_mode(session, locale));
        if session.model != "unknown" {
            push(&session.model);
        }
    }
    if let Some(workspace) = session_workspace_label(session) {
        push(workspace);
    }
    if selected {
        let age = format_relative_time(&session.updated_at, locale);
        let updated =
            codewhale_engine::session_manager::format_session_updated_at(&session.updated_at, &age);
        if updated.width() + sep.width() <= remaining {
            details.push_str(sep);
            details.push_str(&updated);
        } else if age.width() + sep.width() <= remaining {
            details.push_str(sep);
            details.push_str(&age);
        }
        text.push_str(&details);
        text.push_str(&" ".repeat(usize::from(width).saturating_sub(text.width())));
        return Line::from(Span::styled(text, menu_style::selected_row_style()));
    }
    let style = if interrupted {
        Style::default().fg(palette::STATUS_WARNING)
    } else if current {
        Style::default()
            .fg(palette::WHALE_ACTION)
            .add_modifier(Modifier::BOLD)
    } else if session.archived {
        Style::default().fg(palette::TEXT_MUTED)
    } else {
        Style::default().fg(palette::TEXT_PRIMARY)
    };
    Line::from(vec![
        Span::styled(text, style),
        Span::styled(details, Style::default().fg(palette::TEXT_MUTED)),
    ])
}
