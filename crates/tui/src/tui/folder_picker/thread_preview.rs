use std::cell::{Cell, Ref, RefCell};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crossterm::event::{KeyCode, KeyEvent, MouseButton, MouseEvent, MouseEventKind};
use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::Style,
    text::{Line, Span},
    widgets::{Paragraph, Widget},
};
use unicode_width::UnicodeWidthStr;

use super::threads::{FoundThreads, Speaker, Thread, ThreadText};
use crate::tui::session_picker::format_relative_time;
use crate::tui::views::rounded::{
    pad_selected_line, render_rounded_footer, render_rounded_surface,
};
use crate::tui::views::{ActionHint, render_panel_scroll_rail};
use crate::tui::workspace_context::truncate_left;
use crate::tui::worktree_setup_review::wrap_rows;
use codewhale_localization::{Locale, MessageId, tr};
use codewhale_palette as palette;
use codewhale_tui_kit::list_nav::{self, Motion};
use codewhale_tui_kit::menu_style;
use codewhale_tui_kit::ui_text::truncate_line_to_width;

const WHEEL_ROWS: usize = 3;

pub(super) enum Step {
    Stay,
    Leave,
    Read {
        thread: Thread,
        cancel: Arc<AtomicBool>,
    },
}

struct OpenThread {
    thread: Thread,
    cancel: Arc<AtomicBool>,
    text: Option<ThreadText>,
    top: Cell<usize>,
    last: Cell<usize>,
    page: Cell<usize>,
    lines: RefCell<Option<(usize, Locale, Vec<Line<'static>>)>>,
}

impl Drop for OpenThread {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

pub(super) struct ThreadPreview {
    folder: PathBuf,
    shown_folder: String,
    cancel: Arc<AtomicBool>,
    found: Option<FoundThreads>,
    selected: usize,
    scroll: Cell<usize>,
    page: Cell<usize>,
    hits: RefCell<Vec<(Rect, usize)>>,
    open: Option<OpenThread>,
}

impl Drop for ThreadPreview {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl ThreadPreview {
    pub(super) fn new(folder: PathBuf, shown_folder: String) -> Self {
        Self {
            folder,
            shown_folder,
            cancel: Arc::default(),
            found: None,
            selected: 0,
            scroll: Cell::new(0),
            page: Cell::new(1),
            hits: RefCell::default(),
            open: None,
        }
    }

    pub(super) fn request(&self) -> (PathBuf, Arc<AtomicBool>) {
        (self.folder.clone(), Arc::clone(&self.cancel))
    }

    pub(super) fn list(&mut self, cancel: &Arc<AtomicBool>, found: FoundThreads) {
        if Arc::ptr_eq(&self.cancel, cancel) {
            self.found = Some(found);
        }
    }

    pub(super) fn show(&mut self, cancel: &Arc<AtomicBool>, text: ThreadText) {
        if let Some(open) = self
            .open
            .as_mut()
            .filter(|open| Arc::ptr_eq(&open.cancel, cancel))
        {
            open.text = Some(text);
        }
    }

    pub(super) fn close_thread(&mut self) {
        self.open = None;
    }

    fn threads(&self) -> &[Thread] {
        self.found
            .as_ref()
            .map_or(&[], |found| found.threads.as_slice())
    }

    fn back(&mut self) -> Step {
        if self.open.take().is_some() {
            Step::Stay
        } else {
            Step::Leave
        }
    }

    fn read(&mut self) -> Step {
        let Some(thread) = self.threads().get(self.selected).cloned() else {
            return Step::Stay;
        };
        let cancel: Arc<AtomicBool> = Arc::default();
        self.open = Some(OpenThread {
            thread: thread.clone(),
            cancel: Arc::clone(&cancel),
            text: None,
            top: Cell::new(0),
            last: Cell::new(0),
            page: Cell::new(1),
            lines: RefCell::default(),
        });
        Step::Read { thread, cancel }
    }

    pub(super) fn handle_key(&mut self, key: KeyEvent) -> Step {
        match (key.code, list_nav::motion(&key)) {
            (KeyCode::Esc, _) | (_, Some(Motion::RegionPrev)) => self.back(),
            (KeyCode::Enter, _) | (_, Some(Motion::RegionNext)) if self.open.is_none() => {
                self.read()
            }
            (_, Some(motion)) => {
                if let Some(open) = &self.open {
                    open.travel(motion);
                } else if let Some(next) =
                    list_nav::apply(self.selected, self.threads().len(), self.page.get(), motion)
                {
                    self.selected = next;
                }
                Step::Stay
            }
            _ => Step::Stay,
        }
    }

    pub(super) fn handle_mouse(&mut self, mouse: MouseEvent) -> Step {
        let wheel = match mouse.kind {
            MouseEventKind::ScrollUp => Some(Motion::Prev),
            MouseEventKind::ScrollDown => Some(Motion::Next),
            _ => None,
        };
        if let Some(motion) = wheel {
            if let Some(open) = &self.open {
                for _ in 0..WHEEL_ROWS {
                    open.travel(motion);
                }
            } else if let Some(next) =
                list_nav::apply(self.selected, self.threads().len(), self.page.get(), motion)
            {
                self.selected = next;
            }
            return Step::Stay;
        }
        if self.open.is_some() || mouse.kind != MouseEventKind::Down(MouseButton::Left) {
            return Step::Stay;
        }
        let hit = self
            .hits
            .borrow()
            .iter()
            .find(|(area, _)| crate::tui::mouse_ui::mouse_hits_rect(mouse, Some(*area)))
            .map(|(_, index)| *index);
        match hit {
            Some(index) if index == self.selected => self.read(),
            Some(index) => {
                self.selected = index;
                Step::Stay
            }
            None => Step::Stay,
        }
    }

    pub(super) fn render(&self, area: Rect, buf: &mut Buffer, locale: Locale) {
        self.hits.borrow_mut().clear();
        match &self.open {
            Some(open) => open.render(area, buf, locale),
            None => self.render_list(area, buf, locale),
        }
    }

    fn render_list(&self, area: Rect, buf: &mut Buffer, locale: Locale) {
        let action = |id| tr(locale, id).into_owned();
        let inner = render_rounded_surface(
            area,
            buf,
            action(MessageId::WorkspacePickerThreads),
            Some(truncate_left(
                &self.shown_folder,
                usize::from(area.width / 2),
            )),
            true,
        );
        let mut hints = Vec::new();
        if !self.threads().is_empty() {
            hints.push(ActionHint::new(
                "Enter",
                action(MessageId::ThemeActionPreview),
            ));
        }
        hints.push(ActionHint::new("Esc", action(MessageId::SetupActionBack)));
        let content = render_rounded_footer(inner, buf, &hints);
        if content.height == 0 || content.width == 0 {
            return;
        }
        let Some(found) = &self.found else {
            paint_notice(
                content,
                buf,
                &action(MessageId::WorkspacePickerThreadsSearching),
            );
            return;
        };
        let mut list = content;
        for (shown, id) in [
            (
                found.unreadable,
                MessageId::WorkspacePickerProjectsUnreadable,
            ),
            (found.partial, MessageId::WorkspacePickerThreadsPartial),
            (
                found.threads.is_empty() && !found.unreadable,
                MessageId::WorkspacePickerThreadsNone,
            ),
        ] {
            if shown && (list.height > 1 || found.threads.is_empty()) {
                let room = if found.threads.is_empty() {
                    list
                } else {
                    Rect {
                        height: list.height - 1,
                        ..list
                    }
                };
                let used = paint_notice(room, buf, &action(id));
                list.y += used;
                list.height -= used;
            }
        }
        let height = usize::from(list.height);
        if height == 0 || found.threads.is_empty() {
            return;
        }
        self.page.set(height.saturating_sub(1).max(1));
        let scroll = self
            .scroll
            .get()
            .clamp((self.selected + 1).saturating_sub(height), self.selected)
            .min(found.threads.len().saturating_sub(height));
        self.scroll.set(scroll);
        let list = render_panel_scroll_rail(list, buf, found.threads.len(), scroll, height, true);
        let mut hits = self.hits.borrow_mut();
        for (offset, (index, thread)) in found
            .threads
            .iter()
            .enumerate()
            .skip(scroll)
            .take(height)
            .enumerate()
        {
            let area = Rect::new(list.x, list.y + offset as u16, list.width, 1);
            Paragraph::new(row_line(
                thread,
                index == self.selected,
                usize::from(list.width),
                locale,
            ))
            .render(area, buf);
            hits.push((area, index));
        }
    }
}

impl OpenThread {
    fn travel(&self, motion: Motion) {
        let (top, last, page) = (self.top.get(), self.last.get(), self.page.get());
        self.top.set(match motion {
            Motion::Prev => top.saturating_sub(1),
            Motion::Next => (top + 1).min(last),
            Motion::PagePrev => top.saturating_sub(page),
            Motion::PageNext => (top + page).min(last),
            Motion::First => 0,
            Motion::Last => last,
            Motion::RegionPrev | Motion::RegionNext => top,
        });
    }

    fn lines(&self, text: &ThreadText, width: usize, locale: Locale) -> Ref<'_, [Line<'static>]> {
        let fresh = self
            .lines
            .borrow()
            .as_ref()
            .is_some_and(|(at, language, _)| *at == width && *language == locale);
        if !fresh {
            let lines = self.compose(text, width, locale);
            *self.lines.borrow_mut() = Some((width, locale, lines));
        }
        Ref::map(self.lines.borrow(), |lines| {
            lines
                .as_ref()
                .map(|(_, _, lines)| lines.as_slice())
                .unwrap_or_default()
        })
    }

    fn compose(&self, text: &ThreadText, width: usize, locale: Locale) -> Vec<Line<'static>> {
        let mut out = Vec::new();
        let mut push = |words: &str, style: Style| {
            out.extend(
                wrap_rows(words, width)
                    .into_iter()
                    .map(|row| Line::from(Span::styled(row, style))),
            );
        };
        let quiet = Style::default().fg(palette::TEXT_MUTED);
        for (shown, id) in [
            (true, MessageId::WorkspacePickerThreadNote),
            (text.shortened, MessageId::WorkspacePickerThreadShortened),
            (
                text.unreadable,
                MessageId::WorkspacePickerProjectsUnreadable,
            ),
            (
                text.messages.is_empty() && !text.unreadable,
                MessageId::WorkspacePickerThreadEmpty,
            ),
        ] {
            if shown {
                push(&tr(locale, id), quiet);
            }
        }
        let mut last = None;
        for message in &text.messages {
            push(" ", quiet);
            if last != Some(message.speaker) {
                last = Some(message.speaker);
                let name = match message.speaker {
                    Speaker::User => tr(locale, MessageId::WorkspacePickerThreadYou).into_owned(),
                    Speaker::Assistant => self.thread.tool.name().to_string(),
                };
                push(&name, Style::default().fg(palette::WHALE_ACTION).bold());
            }
            push(&message.text, Style::default().fg(palette::TEXT_PRIMARY));
        }
        out
    }

    fn render(&self, area: Rect, buf: &mut Buffer, locale: Locale) {
        let action = |id| tr(locale, id).into_owned();
        let inner = render_rounded_surface(
            area,
            buf,
            self.thread.title.clone(),
            Some(origin(&self.thread, locale)),
            true,
        );
        let content = render_rounded_footer(
            inner,
            buf,
            &[
                ActionHint::new("↑↓", action(MessageId::PagerActionScroll)),
                ActionHint::new("PgUp/PgDn", action(MessageId::PagerActionPage)),
                ActionHint::new("Home/End", action(MessageId::PagerActionTopBottom)),
                ActionHint::new("Esc", action(MessageId::SetupActionBack)),
            ],
        );
        if content.height == 0 || content.width == 0 {
            return;
        }
        let Some(text) = &self.text else {
            paint_notice(
                content,
                buf,
                &action(MessageId::WorkspacePickerThreadReading),
            );
            return;
        };
        let lines = self.lines(
            text,
            usize::from(content.width).saturating_sub(1).max(1),
            locale,
        );
        let height = usize::from(content.height);
        let last = lines.len().saturating_sub(height);
        let top = self.top.get().min(last);
        self.top.set(top);
        self.last.set(last);
        self.page.set(height.saturating_sub(1).max(1));
        let body = render_panel_scroll_rail(content, buf, lines.len(), top, height, true);
        for (offset, line) in lines.iter().skip(top).take(height).enumerate() {
            Paragraph::new(line.clone()).render(
                Rect::new(body.x, body.y + offset as u16, body.width, 1),
                buf,
            );
        }
    }
}

fn origin(thread: &Thread, locale: Locale) -> String {
    let separator = if crate::tui::color_compat::ascii_safe_enabled() {
        "-"
    } else {
        "·"
    };
    let modified = chrono::DateTime::<chrono::Utc>::from(thread.modified);
    format!(
        "{} {separator} {}",
        thread.tool.name(),
        format_relative_time(&modified, locale)
    )
}

fn row_line(thread: &Thread, selected: bool, width: usize, locale: Locale) -> Line<'static> {
    let marker = format!("{} ", codewhale_tui_kit::glyphs::selection_marker(selected));
    let origin = origin(thread, locale);
    let room = width.saturating_sub(marker.width());
    let tail = if origin.width() + 12 <= room {
        format!("  {origin}")
    } else {
        String::new()
    };
    let room = room.saturating_sub(tail.width());
    let title = truncate_line_to_width(&thread.title, room);
    let gap = " ".repeat(room.saturating_sub(title.width()));
    if selected {
        let style = menu_style::selected_row_style();
        return pad_selected_line(
            Line::from(Span::styled(format!("{marker}{title}{gap}{tail}"), style)),
            width,
            style,
        );
    }
    let quiet = Style::default().fg(palette::TEXT_MUTED);
    Line::from(vec![
        Span::styled(marker, quiet),
        Span::styled(title, Style::default().fg(palette::TEXT_PRIMARY)),
        Span::raw(gap),
        Span::styled(tail, quiet),
    ])
}

fn paint_notice(area: Rect, buf: &mut Buffer, text: &str) -> u16 {
    let rows = wrap_rows(text, usize::from(area.width));
    let mut used = 0;
    for (y, row) in (area.y..area.bottom()).zip(rows) {
        Paragraph::new(Span::styled(row, Style::default().fg(palette::TEXT_MUTED)))
            .render(Rect::new(area.x, y, area.width, 1), buf);
        used += 1;
    }
    used
}

#[cfg(test)]
#[path = "thread_preview_tests.rs"]
mod tests;
