use super::{Tool, ToolUseState, resolve_tool_definition};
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

    fn write_key(&self, name: &str, call: &ToolUseState, registry: &ToolRegistry) -> Option<u64> {
        if registry
            .get(name)
            .is_some_and(|spec| spec.is_read_only_for(&call.input))
        {
            return None;
        }
        Some(self.key.hash_one((name, &call.input)))
    }

    pub(super) fn record(&mut self, call: &ToolUseState, registry: &ToolRegistry) {
        if let Some(key) = self.write_key(&call.name, call, registry) {
            self.writes.insert(key);
            if let Some(id) = self.provider_id(&call.id) {
                self.provider_ids.insert(id);
            }
        }
    }

    pub(super) fn overlaps(
        &self,
        calls: &[ToolUseState],
        registry: &ToolRegistry,
        catalog: &[Tool],
        moonshot_wire: bool,
    ) -> bool {
        !self.writes.is_empty()
            && calls.iter().any(|call| {
                let mut name = call.name.clone();
                let _ = resolve_tool_definition(&mut name, catalog, Some(registry), moonshot_wire);
                self.write_key(&name, call, registry).is_some_and(|key| {
                    self.writes.contains(&key)
                        || self
                            .provider_id(&call.id)
                            .is_some_and(|id| self.provider_ids.contains(&id))
                })
            })
    }
}
