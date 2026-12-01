use std::any::Any;

use crossterm::event::{KeyCode, KeyEvent, MouseEvent};
use ratatui::{buffer::Buffer, layout::Rect};

use crate::tui::app::App;
use crate::tui::views::{ModalKind, ModalView, ViewAction};

pub(crate) struct PlanArtifactView;

impl ModalView for PlanArtifactView {
    fn kind(&self) -> ModalKind {
        ModalKind::PlanArtifact
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn handle_key(&mut self, key: KeyEvent) -> ViewAction {
        if matches!(key.code, KeyCode::Esc) {
            ViewAction::Close
        } else {
            ViewAction::None
        }
    }

    fn handle_mouse(&mut self, _mouse: MouseEvent) -> ViewAction {
        ViewAction::None
    }

    fn render(&self, _area: Rect, _buf: &mut Buffer) {}
}

pub(crate) fn open_from_app(app: &mut App, _arg: Option<&str>) {
    if app.view_stack.top_kind() != Some(ModalKind::PlanArtifact) {
        app.view_stack.push(PlanArtifactView);
    }
}
