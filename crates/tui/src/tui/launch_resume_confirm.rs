//! Confirmation popup for resuming a session from the launch card.
//!
//! Resuming replaces the whole session context, and a single click used to do
//! it instantly — founder live-test: "you just click it and boom you're there
//! ... you don't realize it's happening". The first attempt at a fix put an
//! arming line over the composer dock, which read as one more piece of chrome
//! rather than as a question ("that's even more confusing tbh"). This is the
//! question, as a popup, with the session it is about named in it.

use crossterm::event::{
    KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::layout::Rect;
use ratatui::prelude::*;
use ratatui::widgets::{Paragraph, Widget, Wrap};

use crate::tui::views::rounded::render_rounded_modal;
use crate::tui::views::{ModalKind, ModalView, ViewAction, ViewEvent, centered_modal_area};
use codewhale_localization::{Locale, MessageId, tr};
use codewhale_palette as palette;

const MIN_HEIGHT: u16 = 7;
pub(crate) const MIN_CANVAS_HEIGHT: u16 = MIN_HEIGHT + 2;

enum Question {
    Resume { session_id: String },
    RemoteControl { conversation: Option<String> },
}

pub struct LaunchResumeConfirmView {
    question: Question,
    title: String,
    detail: String,
    locale: Locale,
    /// The painted popup, so a click outside it can dismiss.
    last_area: std::cell::Cell<Option<Rect>>,
    buttons: std::cell::Cell<[Rect; 2]>,
    selected: usize,
    hovered: Option<usize>,
    scroll: u16,
    reading: std::cell::Cell<Reading>,
}

#[derive(Clone, Copy, Default)]
struct Reading {
    width: u16,
    page: u16,
    lines: u16,
    seen: u16,
    done: bool,
}

impl LaunchResumeConfirmView {
    #[must_use]
    pub fn new(session_id: String, title: String, detail: String, locale: Locale) -> Self {
        Self {
            question: Question::Resume { session_id },
            title,
            detail,
            locale,
            last_area: std::cell::Cell::new(None),
            buttons: std::cell::Cell::new([Rect::default(); 2]),
            selected: 0,
            hovered: None,
            scroll: 0,
            reading: std::cell::Cell::new(Reading::default()),
        }
    }

    #[must_use]
    pub fn remote_control(locale: Locale, conversation: Option<String>) -> Self {
        Self {
            question: Question::RemoteControl { conversation },
            ..Self::new(String::new(), String::new(), String::new(), locale)
        }
    }

    fn must_read(&self) -> bool {
        matches!(self.question, Question::RemoteControl { .. }) && !self.reading.get().done
    }

    fn scroll_by(&mut self, lines: i32) -> ViewAction {
        let reading = self.reading.get();
        let last = reading.lines.saturating_sub(reading.page);
        self.scroll = self
            .scroll
            .min(last)
            .saturating_add_signed(lines.clamp(-4096, 4096) as i16)
            .min(last);
        ViewAction::None
    }

    fn confirm(&mut self) -> ViewAction {
        if self.must_read() {
            let reading = self.reading.get();
            self.scroll = reading.seen.min(reading.lines.saturating_sub(reading.page));
            return ViewAction::None;
        }
        ViewAction::EmitAndClose(match &self.question {
            Question::Resume { session_id } => ViewEvent::LaunchResumeConfirmed {
                session_id: session_id.clone(),
            },
            Question::RemoteControl { conversation } => {
                ViewEvent::RemoteControlAccepted(conversation.clone())
            }
        })
    }

    fn words(&self) -> [MessageId; 3] {
        match self.question {
            Question::Resume { .. } => [
                MessageId::LaunchResumeConfirmTitle,
                MessageId::LaunchResumeConfirmBody,
                MessageId::LaunchResumeConfirmResume,
            ],
            Question::RemoteControl { .. } => [
                MessageId::RemoteControlConfirmTitle,
                MessageId::RemoteControlConfirmBody,
                MessageId::RemoteControlConfirmStart,
            ],
        }
    }
}

impl ModalView for LaunchResumeConfirmView {
    fn kind(&self) -> ModalKind {
        ModalKind::LaunchResumeConfirm
    }

    fn handle_key(&mut self, key: KeyEvent) -> ViewAction {
        // Resuming replaces the whole session, so only a plain press answers:
        // a release/repeat, or a Ctrl/Alt/Super/Meta/Hyper chord that happens
        // to end in Enter or `y`, is not a confirmation (U01-05). Shift stays
        // allowed for `Y`.
        if key.kind != KeyEventKind::Press {
            return ViewAction::None;
        }
        let chord = key.modifiers.intersects(
            KeyModifiers::CONTROL
                | KeyModifiers::ALT
                | KeyModifiers::SUPER
                | KeyModifiers::META
                | KeyModifiers::HYPER,
        );
        match key.code {
            KeyCode::Enter if !chord => {
                if self.selected == 0 {
                    self.confirm()
                } else {
                    ViewAction::Close
                }
            }
            KeyCode::Tab | KeyCode::BackTab | KeyCode::Left | KeyCode::Right => {
                self.selected = 1 - self.selected;
                ViewAction::None
            }
            KeyCode::Up => self.scroll_by(-1),
            KeyCode::Down => self.scroll_by(1),
            KeyCode::PageUp => self.scroll_by(-i32::from(self.reading.get().page)),
            KeyCode::PageDown => self.scroll_by(i32::from(self.reading.get().page)),
            KeyCode::Home => self.scroll_by(-4096),
            KeyCode::End => self.scroll_by(4096),
            // `y` is the habit every terminal confirmation teaches; Esc and
            // `n` both back out. Nothing else acts, so a stray keystroke
            // cannot resume a session by accident.
            KeyCode::Char('y') | KeyCode::Char('Y') if !chord => self.confirm(),
            KeyCode::Esc | KeyCode::Char('n') | KeyCode::Char('N') => ViewAction::Close,
            _ => ViewAction::None,
        }
    }

    fn handle_mouse(&mut self, mouse: MouseEvent) -> ViewAction {
        let target = self
            .buttons
            .get()
            .iter()
            .position(|rect| crate::tui::mouse_ui::mouse_hits_rect(mouse, Some(*rect)));
        if matches!(mouse.kind, MouseEventKind::Moved) {
            self.hovered = target;
            return ViewAction::None;
        }
        match mouse.kind {
            MouseEventKind::ScrollUp => return self.scroll_by(-1),
            MouseEventKind::ScrollDown => return self.scroll_by(1),
            _ => {}
        }
        if !matches!(mouse.kind, MouseEventKind::Down(MouseButton::Left)) {
            return ViewAction::None;
        }
        if let Some(index) = target {
            return if index == 0 {
                self.confirm()
            } else {
                ViewAction::Close
            };
        }
        // A click outside the popup is a dismissal, never a confirmation:
        // the whole point is that resuming needs a deliberate act.
        match self.last_area.get() {
            Some(area) if crate::tui::mouse_ui::mouse_hits_rect(mouse, Some(area)) => {
                ViewAction::None
            }
            Some(_) => ViewAction::Close,
            None => ViewAction::None,
        }
    }

    fn occupied_region(&self, area: Rect) -> Rect {
        centered_modal_area(area, 64, 11, 32, MIN_HEIGHT)
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }

    fn render(&self, area: Rect, buf: &mut Buffer) {
        let [title, body, confirm] = self.words();
        let popup = self.occupied_region(area);
        self.last_area.set(Some(popup));
        let inner = render_rounded_modal(area, popup, buf, tr(self.locale, title), None, true);

        let body_height = inner.height.saturating_sub(1);
        let warning = Paragraph::new(tr(self.locale, body))
            .style(Style::default().fg(palette::TEXT_SOFT))
            .wrap(Wrap { trim: true });
        let lines = u16::try_from(warning.line_count(inner.width)).unwrap_or(u16::MAX);
        let warning_height = lines.min(body_height);
        let last = lines - warning_height;
        let scroll = self.scroll.min(last);
        let mut reading = self.reading.get();
        if reading.width != inner.width {
            reading.seen = 0;
        }
        reading.width = inner.width;
        reading.page = warning_height;
        reading.lines = lines;
        if warning_height > 0 && scroll <= reading.seen {
            reading.seen = reading.seen.max(scroll + warning_height);
        }
        reading.done |= warning_height > 0 && reading.seen >= lines;
        self.reading.set(reading);
        let spare = body_height.saturating_sub(warning_height);
        let mut y = inner.y;
        if spare > 0 && !self.title.is_empty() {
            Paragraph::new(codewhale_tui_kit::ui_text::truncate_line_to_width(
                &self.title,
                usize::from(inner.width),
            ))
            .style(Style::default().fg(palette::TEXT_PRIMARY).bold())
            .render(Rect::new(inner.x, y, inner.width, 1), buf);
            y += 1;
        }
        if spare > 1 && !self.detail.is_empty() {
            Paragraph::new(codewhale_tui_kit::ui_text::truncate_line_to_width(
                &self.detail,
                usize::from(inner.width),
            ))
            .style(Style::default().fg(palette::TEXT_MUTED))
            .render(Rect::new(inner.x, y, inner.width, 1), buf);
            y += 1;
        }
        if spare > 2 && !self.title.is_empty() {
            y += 1;
        }
        warning
            .scroll((scroll, 0))
            .render(Rect::new(inner.x, y, inner.width, warning_height), buf);
        if last > 0 && warning_height > 0 && popup.width > 0 {
            let ascii = crate::tui::color_compat::ascii_safe_enabled();
            let (up, down) = if ascii { ("^", "v") } else { ("▲", "▼") };
            let style = Style::default().fg(palette::TEXT_PRIMARY).bold();
            let edge = popup.right() - 1;
            if scroll < last {
                buf.set_string(edge, y + warning_height - 1, down, style);
            }
            if scroll > 0 {
                let row = if warning_height > 1 || scroll == last {
                    y
                } else {
                    popup.y
                };
                buf.set_string(edge, row, up, style);
            }
        }

        let button_width = inner.width.saturating_sub(1) / 2;
        let y = inner.bottom().saturating_sub(1);
        let buttons = [
            Rect::new(inner.x, y, button_width, u16::from(inner.height > 0)),
            Rect::new(
                inner.x + button_width + 1,
                y,
                button_width,
                u16::from(inner.height > 0),
            ),
        ];
        self.buttons.set(buttons);
        for (index, id) in [confirm, MessageId::LaunchResumeConfirmCancel]
            .into_iter()
            .enumerate()
        {
            let must_read = index == 0 && self.must_read();
            let label = if must_read {
                let ascii = crate::tui::color_compat::ascii_safe_enabled();
                let arrow = if ascii { "v" } else { "↓" };
                format!("{arrow} {}", tr(self.locale, MessageId::PagerActionScroll)).into()
            } else {
                tr(self.locale, id)
            };
            let key = if self.selected == index {
                "Enter"
            } else if index == 1 {
                "Esc"
            } else {
                ""
            };
            let text = if !key.is_empty()
                && unicode_width::UnicodeWidthStr::width(label.as_ref()) + key.len() + 3
                    <= usize::from(button_width)
            {
                format!("{label}  {key}")
            } else {
                label.into_owned()
            };
            let style = if self.selected == index {
                codewhale_tui_kit::menu_style::selected_row_style()
            } else if self.hovered == Some(index) {
                codewhale_tui_kit::menu_style::hovered_row_style().fg(palette::TEXT_PRIMARY)
            } else {
                Style::default()
                    .bg(palette::SURFACE_ELEVATED)
                    .fg(palette::TEXT_PRIMARY)
            };
            Paragraph::new(text)
                .centered()
                .style(style)
                .render(buttons[index], buf);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::KeyModifiers;

    fn view() -> LaunchResumeConfirmView {
        LaunchResumeConfirmView::new(
            "sess-1".to_string(),
            "refactor the parser".to_string(),
            "3h ago · 12 msgs".to_string(),
            Locale::En,
        )
    }

    fn remote(locale: Locale) -> LaunchResumeConfirmView {
        LaunchResumeConfirmView::remote_control(locale, Some("asked".into()))
    }

    fn press(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn click(rect: Rect) -> MouseEvent {
        MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: rect.x,
            row: rect.y,
            modifiers: KeyModifiers::NONE,
        }
    }

    fn paint(ask: &LaunchResumeConfirmView, area: Rect) -> Buffer {
        let mut buf = Buffer::empty(area);
        ask.render(area, &mut buf);
        buf
    }

    fn page(ask: &LaunchResumeConfirmView, area: Rect) -> Vec<String> {
        let buf = paint(ask, area);
        let popup = ask.last_area.get().unwrap();
        let pad = if popup.width >= 20 { 2 } else { 1 };
        (popup.y + 1..popup.bottom() - 2)
            .map(|y| {
                (popup.x + pad..popup.right() - pad)
                    .map(|x| buf[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect()
    }

    fn letters(text: &str) -> String {
        text.chars().filter(|ch| !ch.is_whitespace()).collect()
    }

    #[test]
    fn remote_control_is_accepted_only_after_the_whole_notice_was_shown() {
        for locale in Locale::shipped() {
            let body = letters(&tr(*locale, MessageId::RemoteControlConfirmBody));
            for (width, height) in [(24, 7), (30, 8), (36, 10), (40, 12), (80, 24)] {
                let area = Rect::new(0, 0, width, height);
                for accept in ["enter", "y", "mouse"] {
                    let mut ask = remote(*locale);
                    let mut read = Vec::new();
                    let mut accepted = false;
                    for _ in 0..40 {
                        let rows = page(&ask, area);
                        let at = usize::from(ask.scroll);
                        for (index, row) in rows.iter().enumerate() {
                            if read.len() == at + index {
                                read.push(row.clone());
                            }
                        }
                        let text = letters(&read.concat());
                        let action = match accept {
                            "enter" => ask.handle_key(press(KeyCode::Enter)),
                            "y" => ask.handle_key(press(KeyCode::Char('y'))),
                            _ => {
                                let button = ask.buttons.get()[0];
                                ask.handle_mouse(click(button))
                            }
                        };
                        match action {
                            ViewAction::EmitAndClose(ViewEvent::RemoteControlAccepted(asked)) => {
                                assert_eq!(asked.as_deref(), Some("asked"));
                                assert_eq!(text, body, "{locale:?} {width}x{height} {accept}");
                                accepted = true;
                                break;
                            }
                            ViewAction::None => assert_ne!(text, body),
                            other => panic!("{other:?}"),
                        }
                    }
                    assert!(accepted, "{locale:?} {width}x{height} {accept}");
                }

                let mut ask = remote(*locale);
                let buf = paint(&ask, area);
                let marked = buf.content.iter().any(|cell| cell.symbol() == "▼");
                assert_eq!(marked, ask.must_read(), "{locale:?} {width}x{height}");
                let cancel = ask.buttons.get()[1];
                assert!(matches!(ask.handle_mouse(click(cancel)), ViewAction::Close));
                for key in [KeyCode::Esc, KeyCode::Char('n')] {
                    assert!(matches!(ask.handle_key(press(key)), ViewAction::Close));
                }
                ask.handle_key(press(KeyCode::Tab));
                assert!(matches!(
                    ask.handle_key(press(KeyCode::Enter)),
                    ViewAction::Close
                ));
            }
        }
    }

    #[test]
    fn jumping_to_the_end_or_typing_ahead_does_not_accept_the_notice() {
        let area = Rect::new(0, 0, 24, 7);
        let mut ask = remote(Locale::En);
        assert!(matches!(
            ask.handle_key(press(KeyCode::Enter)),
            ViewAction::None
        ));
        paint(&ask, area);
        for _ in 0..40 {
            assert!(matches!(
                ask.handle_key(press(KeyCode::Enter)),
                ViewAction::None
            ));
        }
        ask.handle_key(press(KeyCode::End));
        paint(&ask, area);
        assert!(ask.must_read());
        ask.handle_key(press(KeyCode::Home));
        for _ in 0..40 {
            paint(&ask, area);
            ask.handle_key(press(KeyCode::Down));
        }
        assert!(!ask.must_read());
        let wheel = MouseEvent {
            kind: MouseEventKind::ScrollUp,
            ..click(Rect::default())
        };
        let bottom = ask.scroll;
        ask.handle_mouse(wheel);
        assert_eq!(ask.scroll, bottom - 1);
        assert!(matches!(
            ask.handle_key(press(KeyCode::Enter)),
            ViewAction::EmitAndClose(ViewEvent::RemoteControlAccepted(_))
        ));
    }

    #[test]
    fn enter_confirms_and_esc_walks_away() {
        let mut confirm = view();
        match confirm.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)) {
            ViewAction::EmitAndClose(ViewEvent::LaunchResumeConfirmed { session_id }) => {
                assert_eq!(session_id, "sess-1");
            }
            other => panic!("Enter must confirm, got {other:?}"),
        }

        let mut confirm = view();
        assert!(matches!(
            confirm.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)),
            ViewAction::Close
        ));

        // A stray keystroke resumes nothing: the whole point is that this
        // takes a deliberate act.
        let mut confirm = view();
        assert!(matches!(
            confirm.handle_key(KeyEvent::new(KeyCode::Char('k'), KeyModifiers::NONE)),
            ViewAction::None
        ));

        // U01-05: a chord that ends in Enter or `y`, and a key release, are
        // not a confirmation.
        let dispatched = |code, modifiers| {
            KeyEvent::new(
                code,
                crate::tui::composer_ui::normalize_macos_modifiers(modifiers),
            )
        };
        for key in [
            KeyEvent::new(KeyCode::Enter, KeyModifiers::CONTROL),
            KeyEvent::new(KeyCode::Char('y'), KeyModifiers::ALT),
            KeyEvent::new(KeyCode::Char('y'), KeyModifiers::SUPER),
            dispatched(KeyCode::Char('y'), KeyModifiers::SUPER),
            dispatched(KeyCode::Enter, KeyModifiers::META),
            dispatched(KeyCode::Char('y'), KeyModifiers::META),
            dispatched(KeyCode::Enter, KeyModifiers::HYPER),
            dispatched(
                KeyCode::Char('Y'),
                KeyModifiers::HYPER | KeyModifiers::SHIFT,
            ),
            dispatched(KeyCode::Char('y'), KeyModifiers::META | KeyModifiers::SHIFT),
            KeyEvent::new_with_kind(
                KeyCode::Enter,
                KeyModifiers::NONE,
                crossterm::event::KeyEventKind::Release,
            ),
            KeyEvent::new_with_kind(
                KeyCode::Char('y'),
                KeyModifiers::NONE,
                crossterm::event::KeyEventKind::Repeat,
            ),
        ] {
            let mut confirm = view();
            assert!(
                matches!(confirm.handle_key(key), ViewAction::None),
                "{key:?} must not resume"
            );
        }

        for key in [
            dispatched(KeyCode::Enter, KeyModifiers::NONE),
            dispatched(KeyCode::Char('y'), KeyModifiers::NONE),
            dispatched(KeyCode::Char('Y'), KeyModifiers::SHIFT),
        ] {
            let mut confirm = view();
            assert!(
                matches!(
                    confirm.handle_key(key),
                    ViewAction::EmitAndClose(ViewEvent::LaunchResumeConfirmed { .. })
                ),
                "{key:?} must still confirm"
            );
        }

        for modifiers in [
            KeyModifiers::META,
            KeyModifiers::HYPER,
            KeyModifiers::CONTROL,
        ] {
            let mut confirm = view();
            assert!(
                matches!(
                    confirm.handle_key(dispatched(KeyCode::Esc, modifiers)),
                    ViewAction::Close
                ),
                "{modifiers:?}+Esc must still back out"
            );
        }
    }

    #[test]
    fn the_popup_stays_above_the_composer_on_a_short_terminal() {
        let area = Rect::new(0, 0, 60, 20);
        let composer_top = 14;
        let mut stack = crate::tui::views::ViewStack::new();
        stack.push(view());
        assert_eq!(
            stack.top_occupied_region(area).map(|popup| popup.bottom()),
            Some(15),
            "centered in the whole frame, the popup's border lands on the composer's"
        );
        stack.set_composer_top(Some(composer_top));
        let popup = stack.top_occupied_region(area).expect("a popup is open");
        assert!(popup.bottom() <= composer_top, "{popup:?}");
        let mut buf = Buffer::empty(area);
        stack.render(area, &mut buf);
        for y in composer_top..area.height {
            let row: String = (0..area.width).map(|x| buf[(x, y)].symbol()).collect();
            assert!(row.trim().is_empty(), "row {y} is the composer's: {row:?}");
        }
        let painted: String = (0..composer_top)
            .flat_map(|y| (0..area.width).map(move |x| (x, y)))
            .map(|at| buf[at].symbol())
            .collect();
        assert!(
            painted.contains("12 msgs") && painted.contains("Esc"),
            "{painted}"
        );

        stack.set_composer_top(Some(MIN_CANVAS_HEIGHT - 1));
        assert_eq!(
            stack.top_occupied_region(area).map(|popup| popup.bottom()),
            Some(15),
            "too little room above the composer keeps the popup readable over it"
        );
    }

    #[test]
    fn the_popup_names_the_session_it_is_asking_about() {
        let confirm = view();
        let area = Rect::new(0, 0, 100, 30);
        let mut buf = Buffer::empty(area);
        confirm.render(area, &mut buf);
        let painted: String = (0..area.height)
            .map(|y| {
                (0..area.width)
                    .map(|x| buf[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            painted.contains("refactor the parser"),
            "the session title is in the popup:\n{painted}"
        );
        assert!(
            painted.contains("12 msgs"),
            "so is enough detail to recognise it:\n{painted}"
        );
    }
}
