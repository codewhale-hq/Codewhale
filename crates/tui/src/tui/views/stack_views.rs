use super::ViewStack;

impl ViewStack {
    pub(crate) fn top_comparison(
        &mut self,
    ) -> Option<&mut crate::tui::ui::ask_several::ComparisonView> {
        self.views.last_mut()?.as_any_mut().downcast_mut()
    }

    pub(crate) fn top_model_picker(
        &mut self,
    ) -> Option<&mut crate::tui::model_picker::ModelPickerView> {
        self.views.last_mut()?.as_any_mut().downcast_mut()
    }

    pub(crate) fn top_pager_mut(&mut self) -> Option<&mut crate::tui::pager::PagerView> {
        self.views.last_mut()?.as_any_mut().downcast_mut()
    }

    pub(crate) fn top_fleet_missions_mut(
        &mut self,
    ) -> Option<&mut crate::tui::views::fleet_missions::FleetMissionsView> {
        self.views.last_mut()?.as_any_mut().downcast_mut()
    }

    pub(crate) fn top_session_picker(
        &mut self,
    ) -> Option<&mut crate::tui::session_picker::SessionPickerView> {
        self.views.last_mut()?.as_any_mut().downcast_mut()
    }
}
