use super::key_entry::RunningKeyCheck;
use super::list_view::at;
use super::*;
use crate::tui::views::setup_window::SetupText;
use tokio::task::AbortHandle;

impl ProviderPickerView {
    pub(super) fn begin_connection_check(&mut self, identity: ProviderIdentity) -> ViewAction {
        self.connection_check = Some(RunningKeyCheck::begin());
        ViewAction::Emit(ViewEvent::ProviderPickerTestConnection { identity })
    }

    pub(crate) fn connection_check_id(&self) -> Option<u64> {
        self.connection_check.as_ref().map(|check| check.id)
    }

    pub(crate) fn watch_connection_check(&mut self, task: AbortHandle, proves_key: bool) {
        match self.connection_check.as_mut() {
            Some(check) => {
                check.task = Some(task);
                check.proves_key = proves_key;
            }
            None => task.abort(),
        }
    }

    pub(crate) fn stop_connection_check(&mut self) {
        self.connection_check = None;
    }

    pub(crate) fn finish_connection_check(&mut self, fresh: Self) {
        self.connection_check = None;
        let selected = self.rows[self.selected_idx].provider_id.clone();
        let Some(idx) = fresh
            .rows
            .iter()
            .position(|row| row.provider_id == selected)
        else {
            return;
        };
        self.route_config = fresh.route_config;
        self.rows = fresh.rows;
        self.selected_idx = idx;
        self.hovered_list_idx = None;
        self.last_list_mouse_selected = None;
        self.list_row_hitboxes.get_mut().clear();
    }

    pub(super) fn connection_check_words(&self) -> Option<SetupText> {
        let check = self.connection_check.as_ref()?;
        Some(self.busy_text(self.for_provider(if check.proves_key {
            MessageId::KeyEntryChecking
        } else {
            MessageId::KeyEntryContacting
        })))
    }

    pub(super) fn cancel_check_action(&self) -> ActionHint {
        ActionHint::new("Esc", self.tr(MessageId::SetupActionCancel))
    }

    pub(super) fn connection_check_key(&mut self, key: KeyEvent) -> Option<ViewAction> {
        self.connection_check.as_ref()?;
        if key.code == KeyCode::Esc {
            self.stop_connection_check();
        }
        Some(ViewAction::None)
    }

    pub(super) fn connection_check_mouse(&mut self, mouse: MouseEvent) -> Option<ViewAction> {
        self.connection_check.as_ref()?;
        if mouse.kind == MouseEventKind::Down(MouseButton::Left) {
            let position = Position::new(mouse.column, mouse.row);
            if let Some(key) = at(&self.list_screen.actions, position) {
                return self.connection_check_key(key);
            }
        }
        Some(ViewAction::None)
    }
}
