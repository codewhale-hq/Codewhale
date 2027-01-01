use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::runtime_threads) struct SessionFeatures {
    pub(in crate::runtime_threads) plugin_creator: bool,
    pub(in crate::runtime_threads) memory: bool,
}

impl SessionFeatures {
    pub(in crate::runtime_threads) fn of(config: &Config) -> Self {
        Self {
            plugin_creator: config
                .features()
                .enabled(codewhale_runtime::features::Feature::PluginCreator),
            memory: config.memory_enabled(),
        }
    }

    pub(super) fn outdated(self, thread_id: &str, state: &ActiveThreadState) -> bool {
        if state.active_turn.is_some() || state.features == self {
            return false;
        }
        state.features.plugin_creator != self.plugin_creator || !has_live_children(thread_id, state)
    }
}

pub(super) fn has_live_children(thread_id: &str, state: &ActiveThreadState) -> bool {
    let manager = state.engine.subagent_manager();
    manager.try_read().map_or(true, |manager| {
        manager.live_count_for_session(thread_id) > 0
    })
}
