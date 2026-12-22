use super::*;
use crate::runtime_handoff::{session_role_display, session_role_runtime_message};
use crate::session_roles::SessionRole;

impl Engine {
    pub(super) fn planned_session_role_message(
        role: Option<&SessionRole>,
        messages: &[Message],
    ) -> Option<Message> {
        let message = session_role_runtime_message(role?);
        let previous = messages
            .iter()
            .rev()
            .find(|message| session_role_display(message).is_some());
        (previous != Some(&message)).then_some(message)
    }

    pub(super) async fn record_current_session_role(&mut self) {
        if let Some(message) = Self::planned_session_role_message(
            self.session.session_role.as_ref(),
            &self.session.messages,
        ) {
            self.add_session_message(message).await;
        }
    }

    pub(super) fn install_session_role(&mut self, role: Option<SessionRole>) {
        self.config.session_role.clone_from(&role);
        self.session.session_role = role;
    }

    pub(super) async fn set_session_role(&mut self, role: Option<SessionRole>) {
        if self.session.messages.is_empty() {
            self.install_session_role(role);
            return;
        }
        let _ = self
            .send_event(Event::error(ErrorEnvelope::transient(
                "The session role is fixed once the conversation has its first turn; start a new conversation to choose a different role.".to_string(),
            )))
            .await;
    }

    pub(super) fn planned_project_instructions_message(
        assembly: Option<&crate::project_context::InstructionAssembly>,
        messages: &[Message],
    ) -> Option<Message> {
        let previous = messages.iter().rev().find(|message| {
            crate::runtime_handoff::project_instructions_display(message).is_some()
        });
        let block = assembly
            .and_then(|assembly| assembly.block.as_deref())
            .filter(|block| !block.trim().is_empty());
        if block.is_none() && previous.is_none() {
            return None;
        }
        let label = assembly
            .and_then(|assembly| {
                assembly
                    .source_path
                    .as_deref()
                    .or(assembly.constitution_source_path.as_deref())
            })
            .and_then(|path| path.file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "AGENTS.md".to_string());
        let message = crate::runtime_handoff::project_instructions_runtime_message(block, &label);
        (previous != Some(&message)).then_some(message)
    }

    pub(super) async fn record_current_project_instructions(&mut self) {
        self.record_current_session_role().await;
        let assembly = self.session.instruction_assembly.clone();
        if let Some(message) =
            Self::planned_project_instructions_message(assembly.as_deref(), &self.session.messages)
        {
            self.add_session_message(message).await;
        }
    }
}
