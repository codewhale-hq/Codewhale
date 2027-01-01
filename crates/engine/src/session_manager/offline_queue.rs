use super::{CURRENT_QUEUE_SCHEMA_VERSION, is_false};
use serde::{Deserialize, Serialize};

const fn default_queue_schema_version() -> u32 {
    CURRENT_QUEUE_SCHEMA_VERSION
}

/// Persisted queued message for offline/degraded mode.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct QueuedSessionMessage {
    pub display: String,
    #[serde(default)]
    pub skill_instruction: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub fleet_coordination: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fleet_mission: Option<u64>,
    #[serde(default)]
    pub skill_provenance: Option<codewhale_skills::SkillProvenance>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ComposerDraft {
    pub message: QueuedSessionMessage,
    #[serde(default)]
    pub cursor: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selection_anchor: Option<usize>,
}

/// Persisted queue state for recovery after restart/crash.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OfflineQueueState {
    #[serde(default = "default_queue_schema_version")]
    pub schema_version: u32,
    /// Session ID this queue belongs to. Redundant with the per-session file
    /// name it is stored under; the UI's restore path still compares it
    /// against the live session before adopting the messages.
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub messages: Vec<QueuedSessionMessage>,
    #[serde(default)]
    pub draft: Option<QueuedSessionMessage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub composer: Option<ComposerDraft>,
}

impl Default for OfflineQueueState {
    fn default() -> Self {
        Self {
            schema_version: CURRENT_QUEUE_SCHEMA_VERSION,
            session_id: None,
            messages: Vec::new(),
            draft: None,
            composer: None,
        }
    }
}
