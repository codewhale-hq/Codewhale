use crossterm::event::{
    KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::layout::Rect;
use ratatui::prelude::*;
use ratatui::widgets::{Paragraph, Widget, Wrap};

use crate::tui::mouse_ui::mouse_hits_rect;
use crate::tui::views::rounded::render_rounded_modal;
use crate::tui::views::{ModalKind, ModalView, ViewAction, ViewEvent, centered_modal_area};
use codewhale_localization::{Locale, MessageId, tr};
use codewhale_palette as palette;

const PROJECT: usize = 0;
const MACHINE: usize = 1;
const CHOICES: [MessageId; 2] = [
    MessageId::FileScopeChoiceProject,
    MessageId::FileScopeChoiceMachine,
];

pub struct FileScopeConfirmView {
    folder: String,
    save: bool,
    locale: Locale,
    area: std::cell::Cell<Rect>,
    rows: std::cell::Cell<[Rect; 2]>,
    selected: usize,
    hovered: Option<usize>,
}

impl FileScopeConfirmView {
    #[must_use]
    pub fn new(folder: String, save: bool, locale: Locale) -> Self {
        Self {
            folder,
            save,
            locale,
            area: std::cell::Cell::new(Rect::default()),
            rows: std::cell::Cell::new([Rect::default(); 2]),
            selected: PROJECT,
            hovered: None,
        }
    }

    fn answer(&self, choice: usize) -> ViewAction {
        if choice == MACHINE {
            ViewAction::EmitAndClose(ViewEvent::MachineFileScopeConfirmed { save: self.save })
        } else {
            ViewAction::Close
        }
    }
}

impl ModalView for FileScopeConfirmView {
    fn kind(&self) -> ModalKind {
        ModalKind::FileScopeConfirm
    }

    fn handle_key(&mut self, key: KeyEvent) -> ViewAction {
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
            KeyCode::Esc => ViewAction::Close,
            KeyCode::Enter if !chord => self.answer(self.selected),
            KeyCode::Up | KeyCode::Down | KeyCode::Tab | KeyCode::BackTab if !chord => {
                self.selected = 1 - self.selected;
                ViewAction::None
            }
            _ => ViewAction::None,
        }
    }

    fn handle_mouse(&mut self, mouse: MouseEvent) -> ViewAction {
        let target = self
            .rows
            .get()
            .iter()
            .position(|row| mouse_hits_rect(mouse, Some(*row)));
        match mouse.kind {
            MouseEventKind::Moved => {
                self.hovered = target;
                ViewAction::None
            }
            MouseEventKind::Down(MouseButton::Left) => match target {
                Some(choice) => self.answer(choice),
                None if mouse_hits_rect(mouse, Some(self.area.get())) => ViewAction::None,
                None => ViewAction::Close,
            },
            _ => ViewAction::None,
        }
    }

    fn occupied_region(&self, area: Rect) -> Rect {
        centered_modal_area(area, 68, 10, 32, 8)
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }

    fn render(&self, area: Rect, buf: &mut Buffer) {
        let popup = self.occupied_region(area);
        self.area.set(popup);
        let inner = render_rounded_modal(
            area,
            popup,
            buf,
            tr(self.locale, MessageId::FileScopeConfirmTitle),
            None,
            true,
        );
        let choices = inner.height.min(2);
        let body_height = inner.height - choices;
        let body = Paragraph::new(tr(self.locale, MessageId::FileScopeConfirmBody))
            .style(Style::default().fg(palette::TEXT_SOFT))
            .wrap(Wrap { trim: true });
        let wanted = body.line_count(inner.width).min(usize::from(body_height)) as u16;
        let folder_height = u16::from(body_height > wanted);
        if folder_height > 0 {
            Paragraph::new(codewhale_tui_kit::ui_text::truncate_line_to_width(
                &self.folder,
                usize::from(inner.width),
            ))
            .style(Style::default().fg(palette::TEXT_PRIMARY).bold())
            .render(Rect::new(inner.x, inner.y, inner.width, 1), buf);
        }
        body.render(
            Rect::new(inner.x, inner.y + folder_height, inner.width, wanted),
            buf,
        );

        let top = inner.bottom() - choices;
        let mut rows = [Rect::default(); 2];
        for (index, id) in CHOICES.into_iter().enumerate().take(usize::from(choices)) {
            let row = Rect::new(inner.x, top + index as u16, inner.width, 1);
            rows[index] = row;
            let marker = if self.selected == index { ">" } else { " " };
            let label = format!("{marker} {}", tr(self.locale, id));
            let style = if self.selected == index {
                codewhale_tui_kit::menu_style::selected_row_style()
            } else if self.hovered == Some(index) {
                codewhale_tui_kit::menu_style::hovered_row_style().fg(palette::TEXT_PRIMARY)
            } else {
                Style::default().fg(palette::TEXT_PRIMARY)
            };
            Paragraph::new(codewhale_tui_kit::ui_text::truncate_line_to_width(
                &label,
                usize::from(row.width),
            ))
            .style(style)
            .render(row, buf);
        }
        self.rows.set(rows);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view() -> FileScopeConfirmView {
        FileScopeConfirmView::new("~/fixture".to_string(), false, Locale::En)
    }

    fn press(view: &mut FileScopeConfirmView, code: KeyCode) -> ViewAction {
        view.handle_key(KeyEvent::new(code, KeyModifiers::NONE))
    }

    fn click(view: &mut FileScopeConfirmView, column: u16, row: u16) -> ViewAction {
        view.handle_mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column,
            row,
            modifiers: KeyModifiers::NONE,
        })
    }

    fn confirmed(action: &ViewAction) -> bool {
        matches!(
            action,
            ViewAction::EmitAndClose(ViewEvent::MachineFileScopeConfirmed { save: false })
        )
    }

    #[test]
    fn project_is_preselected_and_machine_needs_its_own_choice() {
        assert!(matches!(
            press(&mut view(), KeyCode::Enter),
            ViewAction::Close
        ));
        assert!(matches!(
            press(&mut view(), KeyCode::Esc),
            ViewAction::Close
        ));
        assert!(matches!(
            press(&mut view(), KeyCode::Char('y')),
            ViewAction::None
        ));

        let mut chosen = view();
        assert!(matches!(
            press(&mut chosen, KeyCode::Down),
            ViewAction::None
        ));
        for ignored in [
            KeyEvent::new(KeyCode::Enter, KeyModifiers::CONTROL),
            KeyEvent::new_with_kind(KeyCode::Enter, KeyModifiers::NONE, KeyEventKind::Repeat),
        ] {
            assert!(matches!(chosen.handle_key(ignored), ViewAction::None));
        }
        assert!(confirmed(&press(&mut chosen, KeyCode::Enter)));
    }

    #[test]
    fn every_language_fits_a_compact_terminal_and_both_rows_take_clicks() {
        for (width, height) in [(40, 12), (60, 16), (80, 24)] {
            let area = Rect::new(0, 0, width, height);
            for &locale in Locale::shipped() {
                let mut view = FileScopeConfirmView::new("~/fixture".into(), false, locale);
                let mut buf = Buffer::empty(area);
                view.render(area, &mut buf);
                let area = view.area.get();
                let title = tr(locale, MessageId::FileScopeConfirmTitle);
                let heading = (area.x..area.right())
                    .map(|x| buf[(x, area.y)].symbol())
                    .collect::<String>();
                assert!(
                    !heading.contains('…')
                        && unicode_width::UnicodeWidthStr::width(title.as_ref()) + 6
                            <= usize::from(area.width),
                    "{locale:?} title is cut at {width}x{height}: {heading}"
                );
                let rows = view.rows.get();
                let body = Paragraph::new(tr(locale, MessageId::FileScopeConfirmBody))
                    .wrap(Wrap { trim: true });
                assert!(
                    body.line_count(rows[PROJECT].width) <= usize::from(view.area.get().height - 4),
                    "{locale:?} body is cut at {width}x{height}"
                );
                for (row, id) in rows.iter().zip(CHOICES) {
                    assert!(
                        unicode_width::UnicodeWidthStr::width(tr(locale, id).as_ref()) + 2
                            <= usize::from(row.width),
                        "{locale:?} {id:?} is cut at {width}x{height}"
                    );
                }
                assert!(matches!(
                    click(&mut view, rows[PROJECT].x, rows[PROJECT].y),
                    ViewAction::Close
                ));
                assert!(confirmed(&click(
                    &mut view,
                    rows[MACHINE].x,
                    rows[MACHINE].y
                )));
            }
        }
    }

    #[test]
    fn a_click_outside_never_confirms() {
        let area = Rect::new(0, 0, 80, 24);
        let mut view = view();
        view.render(area, &mut Buffer::empty(area));
        assert!(matches!(click(&mut view, 0, 0), ViewAction::Close));
        let popup = view.area.get();
        assert!(matches!(
            click(&mut view, popup.x, popup.y),
            ViewAction::None
        ));
    }
}
