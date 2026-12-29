use super::ViewStack;
use super::setup_window::SetupNotice;
use crate::tui::account_login::{AccountLoginView, ConnectionSetupView};
use crate::tui::model_picker::ModelPickerView;
use crate::tui::provider_picker::ProviderPickerView;
use codewhale_runtime::config::ProviderIdentity;

impl ViewStack {
    fn provider_pickers(&mut self) -> impl Iterator<Item = &mut ProviderPickerView> {
        self.views
            .iter_mut()
            .rev()
            .filter_map(|view| view.as_any_mut().downcast_mut::<ProviderPickerView>())
    }

    pub(crate) fn top_provider_picker(&mut self) -> Option<&mut ProviderPickerView> {
        self.views.last_mut()?.as_any_mut().downcast_mut()
    }

    fn top_view_as<T: 'static>(&self) -> Option<&T> {
        (self.views.last()?.as_ref() as &dyn std::any::Any).downcast_ref()
    }

    pub(crate) fn shows_setup_window(&self) -> bool {
        self.top_view_as::<ConnectionSetupView>().is_some()
            || self.top_view_as::<AccountLoginView>().is_some()
            || self
                .top_view_as::<ProviderPickerView>()
                .is_some_and(ProviderPickerView::uses_setup_window)
    }

    pub(crate) fn key_page_has_more_help(&self) -> bool {
        self.top_view_as::<ProviderPickerView>()
            .is_some_and(ProviderPickerView::offers_more_help)
    }

    pub(crate) fn hand_setup_notice(&mut self, notice: Option<SetupNotice>, message_held: bool) {
        let Some(top) = self.views.last_mut().map(|view| view.as_any_mut()) else {
            return;
        };
        if let Some(question) = top.downcast_mut::<ConnectionSetupView>() {
            question.show_setup_notice(notice, message_held);
        } else if let Some(login) = top.downcast_mut::<AccountLoginView>() {
            login.show_setup_notice(notice);
        } else if let Some(picker) = top.downcast_mut::<ProviderPickerView>() {
            picker.show_setup_notice(notice);
        }
    }

    pub(crate) fn running_key_check(&mut self) -> Option<u64> {
        self.provider_pickers()
            .find_map(|picker| picker.key_check_id())
    }

    pub(crate) fn key_check_picker(&mut self, id: u64) -> Option<&mut ProviderPickerView> {
        self.provider_pickers()
            .find(|picker| picker.key_check_id() == Some(id))
    }

    pub(crate) fn running_connection_check(&mut self) -> Option<u64> {
        self.provider_pickers()
            .find_map(|picker| picker.connection_check_id())
    }

    pub(crate) fn connection_check_picker(&mut self, id: u64) -> Option<&mut ProviderPickerView> {
        self.provider_pickers()
            .find(|picker| picker.connection_check_id() == Some(id))
    }

    pub(crate) fn finish_key_check(&mut self, id: Option<u64>, mut next: ProviderPickerView) {
        if let Some(id) = id
            && let Some(picker) = self.key_check_picker(id)
        {
            next.continue_from(picker);
            *picker = next;
        } else {
            self.push(next);
        }
    }

    pub(crate) fn intended_model(&mut self, identity: &ProviderIdentity) -> Option<String> {
        self.views
            .iter_mut()
            .rev()
            .filter_map(|view| view.as_any_mut().downcast_mut::<ModelPickerView>())
            .find_map(|picker| picker.intended_model(identity))
    }
}
