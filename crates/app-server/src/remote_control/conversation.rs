use super::*;

pub const LEFT_CONVERSATION: &str =
    "Remote Control was turned off because this computer opened another conversation.";

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(super) enum Conversation {
    #[default]
    Unbound,
    Accepted(String),
    Left {
        told: bool,
    },
}

impl RemoteControlController {
    pub fn follow_conversation(&mut self, current: Option<&str>) {
        if let Conversation::Accepted(accepted) = &self.conversation
            && Some(accepted.as_str()) != current
        {
            self.conversation = Conversation::Left {
                told: self.status == Status::Off,
            };
        }
    }

    pub fn has_left_conversation(&self) -> bool {
        matches!(self.conversation, Conversation::Left { .. })
    }

    pub fn take_left_notice(&mut self) -> bool {
        if self.conversation != (Conversation::Left { told: false }) {
            return false;
        }
        self.conversation = Conversation::Left { told: true };
        true
    }

    pub async fn settle_left_conversation(&mut self, turn_running: bool) {
        if !self.has_left_conversation() {
            return;
        }
        if !turn_running
            && self.deferred_classic_terminal.is_none()
            && (self.active_run.is_some() || self.pending_local_turn_run.is_some())
        {
            let _ = self.run_on_owner(Self::close_left_turn).await;
        }
        if matches!(self.status, Status::Connecting | Status::Connected)
            && self.stop_refusal().is_none()
        {
            self.stop_async().await;
        }
    }

    fn close_left_turn(&mut self) {
        if let Some(active) = self.active_run.clone() {
            self.complete_active_run(&active, "interrupted", json!({}));
        } else {
            self.release_unstarted_local_turn();
        }
    }

    pub(super) fn observe_left_conversation_event(&mut self, event: &EngineEvent) {
        if self.deferred_classic_terminal.is_some() {
            return;
        }
        let active = self.active_run.clone();
        match (event, active) {
            (EngineEvent::TurnStarted { turn_id, .. }, active)
                if active
                    .as_ref()
                    .is_none_or(|active| active.turn_id != *turn_id) =>
            {
                self.close_left_turn();
            }
            (
                EngineEvent::TurnComplete {
                    turn_id,
                    usage,
                    status,
                    ..
                },
                Some(active),
            ) if turn_id.as_deref() == Some(active.turn_id.as_str()) => {
                self.complete_active_run(&active, turn_status(status), json!(usage));
            }
            (
                EngineEvent::Error {
                    recoverable: false, ..
                },
                Some(active),
            ) => self.complete_active_run(&active, "failed", json!({})),
            _ => {}
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn accept_conversation_for_tests(&mut self, session_id: &str) {
        self.conversation = Conversation::Accepted(session_id.to_string());
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn pending_envelopes_for_tests(&self) -> Vec<Value> {
        self.pending_runtime_events
            .values()
            .flat_map(BTreeMap::values)
            .map(|entry| entry.envelope.clone())
            .collect()
    }
}

pub(super) fn turn_status(status: &TurnOutcomeStatus) -> &'static str {
    match status {
        TurnOutcomeStatus::Completed => "completed",
        TurnOutcomeStatus::Interrupted => "interrupted",
        TurnOutcomeStatus::Failed => "failed",
    }
}
