use super::ViewStack;
use crate::tui::agent_view::AgentView;
use crate::tui::approval::ApprovalRequest;

impl ViewStack {
    pub fn pending_approval_requests(&self) -> Vec<ApprovalRequest> {
        self.views
            .iter()
            .filter_map(|view| view.pending_approval_request().cloned())
            .collect()
    }

    pub(crate) fn top_agent_view(&mut self) -> Option<&mut AgentView> {
        self.views.last_mut()?.as_any_mut().downcast_mut()
    }
}
