use super::*;

impl App {
    pub(super) fn remote_label(&self) -> Option<(String, String)> {
        if let Some(session) = self.external_agent.as_ref() {
            return Some(crate::tui::external_agent::route_identity(session));
        }
        self.cloud_thread.as_ref().map(|thread| thread.header(self))
    }

    /// Exact non-secret route label for user-visible status surfaces.
    #[must_use]
    pub fn effective_route_identity_display(&self) -> (String, String) {
        if let Some(label) = self.remote_label() {
            return label;
        }
        let (provider, model) = self.effective_route_display();
        let identity = if provider == ProviderKind::Custom {
            if self.pending_turn_route.is_none() && self.auto_model {
                self.last_effective_provider_identity
                    .as_deref()
                    .unwrap_or_else(|| self.provider_identity_for_persistence())
            } else {
                self.provider_identity_for_persistence()
            }
        } else {
            provider.provider().display_name()
        };
        (identity.to_string(), model)
    }
}
