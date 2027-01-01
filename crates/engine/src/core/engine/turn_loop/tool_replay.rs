use super::ToolUseState;
use crate::tools::ToolRegistry;
use std::collections::HashSet;
use std::hash::{BuildHasher, RandomState};

#[derive(Default)]
pub(super) struct CompletedActions {
    key: RandomState,
    writes: HashSet<u64>,
    provider_ids: HashSet<u64>,
}

impl CompletedActions {
    fn provider_id(&self, id: &str) -> Option<u64> {
        if id.is_empty()
            || ["call_missing_", "xml_tool_", "text_tool_"]
                .iter()
                .any(|prefix| id.starts_with(prefix))
        {
            return None;
        }
        Some(self.key.hash_one(id))
    }

    fn write_key(&self, call: &ToolUseState, registry: &ToolRegistry) -> Option<u64> {
        if registry
            .get(&call.name)
            .is_some_and(|spec| spec.is_read_only_for(&call.input))
        {
            return None;
        }
        Some(self.key.hash_one((&call.name, &call.input)))
    }

    pub(super) fn record(&mut self, call: &ToolUseState, registry: &ToolRegistry) {
        if let Some(key) = self.write_key(call, registry) {
            self.writes.insert(key);
            if let Some(id) = self.provider_id(&call.id) {
                self.provider_ids.insert(id);
            }
        }
    }

    pub(super) fn overlaps(&self, calls: &[ToolUseState], registry: &ToolRegistry) -> bool {
        !self.writes.is_empty()
            && calls.iter().any(|call| {
                self.write_key(call, registry).is_some_and(|key| {
                    self.writes.contains(&key)
                        || self
                            .provider_id(&call.id)
                            .is_some_and(|id| self.provider_ids.contains(&id))
                })
            })
    }
}
