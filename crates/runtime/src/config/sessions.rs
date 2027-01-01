use serde::Deserialize;

use super::Config;

#[derive(Debug, Clone, Default, Deserialize)]
pub struct SessionsConfig {
    #[serde(default)]
    pub compact_in_background: bool,
}

impl Config {
    #[must_use]
    pub fn compact_sessions_in_background(&self) -> bool {
        self.sessions
            .as_ref()
            .is_some_and(|sessions| sessions.compact_in_background)
    }
}
