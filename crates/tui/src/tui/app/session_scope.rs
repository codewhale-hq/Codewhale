use super::App;
use codewhale_engine::file_scope::FileScope;

impl App {
    #[must_use]
    pub(crate) fn agent_trust_baseline(&self) -> bool {
        self.mode_prefs.agent_trust_mode
    }

    pub(crate) fn reset_session_file_scope(&mut self) {
        self.view_stack.remove_file_scope_confirmation();
        self.set_file_scope(FileScope::Project);
    }

    pub(crate) fn set_file_scope(&mut self, scope: FileScope) {
        self.mode_prefs.agent_trust_mode = scope.trust_mode();
        self.trust_mode = scope.trust_mode() && self.mode.uses_agent_baseline();
    }
}
