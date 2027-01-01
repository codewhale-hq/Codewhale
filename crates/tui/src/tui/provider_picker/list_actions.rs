use super::*;
use std::cell::Cell;

#[derive(Default)]
pub(super) struct ListUsage {
    shown: Cell<bool>,
    pub(super) selection: Option<bool>,
}

impl ListUsage {
    pub(super) fn show(&self, area: Rect) {
        if !area.is_empty() {
            self.shown.set(true);
        }
    }

    pub(super) fn observe_close(&mut self, action: ViewAction) -> ViewAction {
        if matches!(action, ViewAction::Close | ViewAction::EmitAndClose(_)) {
            self.finish(false);
        }
        action
    }

    fn finish(&mut self, selected: bool) {
        if self.shown.get() && self.selection.is_none() {
            self.selection = Some(selected);
            codewhale_telemetry::local::picker_closed(selected);
        }
    }
}

impl ProviderPickerView {
    pub(super) fn click_list_row(&mut self, mouse: MouseEvent) -> ViewAction {
        let Some(idx) = self.list_hit_at(mouse) else {
            return ViewAction::None;
        };
        self.toggle_row_selected = false;
        let activate = self.last_list_mouse_selected == Some(idx) && self.selected_idx == idx;
        self.selected_idx = idx;
        self.last_list_mouse_selected = Some(idx);
        if activate {
            self.activate_selected_row()
        } else {
            ViewAction::None
        }
    }

    /// Activate a visible row by keyboard or double-click.
    pub(super) fn activate_selected_row(&mut self) -> ViewAction {
        if !self.row_visible(self.selected_idx) {
            return ViewAction::None;
        }
        let action = self.apply_visible_row();
        if self.stage != Stage::List || matches!(action, ViewAction::EmitAndClose(_)) {
            self.list_usage.finish(true);
        }
        action
    }

    pub(super) fn can_apply_directly(&self) -> bool {
        self.everyday_list()
            && !self.on_last_row()
            && self.row_visible(self.selected_idx)
            && self.selected_identity().is_some()
            && self.selected_route_is_valid()
            && self.selected_has_key()
            && !self.selected_credential_rejected()
            && self.selected_plugin_provider().is_none()
            && !(self.selected_provider() == ProviderKind::Custom
                && !self.rows[self.selected_idx].is_configured)
    }

    pub(super) fn apply_directly(&mut self) -> ViewAction {
        self.list_usage.finish(true);
        ViewAction::EmitAndClose(ViewEvent::ProviderPickerApplied {
            identity: self.selected_identity().expect("checked admitted row"),
        })
    }

    fn apply_visible_row(&mut self) -> ViewAction {
        if let Some(provider) = self.selected_plugin_provider() {
            return if self.selected_has_key() && !self.selected_credential_rejected() {
                ViewAction::EmitAndClose(ViewEvent::ProviderPickerOpenModels {
                    identity: self.selected_identity().expect("admitted plugin provider"),
                })
            } else {
                ViewAction::EmitAndClose(ViewEvent::ProviderPickerPluginOAuthRequested { provider })
            };
        }
        let provider = self.selected_provider();
        if provider == ProviderKind::Custom && !self.rows[self.selected_idx].is_configured {
            // A bundled-descriptor row already knows the host; only the blank
            // `Custom` placeholder starts from an empty form.
            match provider_descriptor(&self.rows[self.selected_idx].provider_id) {
                Some(descriptor) => self.enter_descriptor_form(descriptor),
                None => self.enter_custom_form(),
            }
            ViewAction::None
        } else if self.selected_identity().is_none() {
            ViewAction::None
        } else if provider == ProviderKind::OpenaiCodex
            && (self.everyday_list() || !self.selected_has_key())
        {
            self.enter_chatgpt_auth_choice();
            ViewAction::None
        } else if !self.selected_route_allows_setup() {
            ViewAction::None
        } else if self.selected_has_key() && !self.selected_credential_rejected() {
            if self.onboarding_mode {
                self.apply_directly()
            } else {
                ViewAction::EmitAndClose(ViewEvent::ProviderPickerOpenModels {
                    identity: self.selected_identity().expect("checked admitted row"),
                })
            }
        } else {
            // #5772: plain activation never inspects or adopts an external
            // CLI credential. Reuse starts only from the explicit `E` action,
            // which discloses the exact path and requires its own
            // confirmation.
            self.begin_setup();
            ViewAction::None
        }
    }
}
