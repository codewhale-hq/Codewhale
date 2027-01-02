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
        let ordinal = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
        if id.is_empty()
            || ["xml_tool_", "text_tool_"]
                .iter()
                .any(|&p| id.strip_prefix(p).is_some_and(ordinal))
            || id.strip_prefix("call_missing_").is_some_and(|suffix| {
                ordinal(suffix)
                    || suffix
                        .split_once('_')
                        .is_some_and(|(base, n)| ordinal(base) && ordinal(n))
            })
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
        let input = match name {
            "bash" | "Bash" | "exec_shell" => {
                crate::tools::approval_cache::shell_execution_input(&call.input)
            }
            _ => std::borrow::Cow::Borrowed(&call.input),
        };
        Some(self.key.hash_one((name, input.as_ref())))
    }

    pub(super) fn record(&mut self, call: &ToolUseState, registry: &ToolRegistry) {
        if let Some(key) = self.write_key(&call.name, call, registry) {
            self.writes.insert(key);
            if let Some(id) = self.provider_id(&call.id) {
                self.provider_ids.insert(id);
            }
        }
    }

    pub(super) fn is_mutating(&self, call: &ToolUseState, registry: &ToolRegistry) -> bool {
        self.write_key(&call.name, call, registry).is_some()
    }

    pub(super) fn clear_writes(&mut self) {
        self.writes.clear();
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

#[cfg(test)]
mod tests {
    use super::*;

    fn action(id: &str, name: &str, value: u32) -> ToolUseState {
        ToolUseState {
            id: id.to_owned(),
            execution_id: uuid::Uuid::new_v4().to_string(),
            name: name.into(),
            input: serde_json::json!({"value": value}),
            caller: None,
            thought_signature: None,
            input_buffer: String::new(),
            input_parse_error: None,
        }
    }

    #[test]
    fn tool_replay_matches_completed_effects_across_new_ids_and_provider_spellings() {
        let registry = ToolRegistry::new(crate::tools::spec::ToolContext::new("."));
        let catalog = [Tool {
            tool_type: None,
            name: "3d_render".into(),
            description: "Render".into(),
            input_schema: serde_json::json!({"type":"object"}),
            allowed_callers: None,
            defer_loading: None,
            input_examples: None,
            strict: None,
            cache_control: None,
        }];
        let mut ledger = CompletedActions::default();
        ledger.record(&action("first", "3d_render", 3), &registry);
        let batch = [action("fresh", "other", 4), action("next", "_3d_render", 3)];
        assert!(ledger.overlaps(&batch, &registry, &catalog, true));
        assert_eq!(batch[1].name, "_3d_render");
        assert!(!ledger.overlaps(&batch[..1], &registry, &catalog, true));
        assert!(ledger.overlaps(&[action("first", "other", 5)], &registry, &catalog, true));
        assert!(!CompletedActions::default().overlaps(&batch, &registry, &catalog, true));
    }

    #[test]
    fn tool_replay_keeps_execution_settings_and_real_provider_ids() {
        let registry = ToolRegistry::new(crate::tools::spec::ToolContext::new("."));
        let mut original = action("call_missing_provider", "bash", 1);
        original.input = serde_json::json!({"command":"echo ok >> result", "cwd":"one"});
        let mut ledger = CompletedActions::default();
        ledger.record(&original, &registry);
        let mut changed = action("next", "bash", 1);
        changed.input = original.input.clone();
        changed.input["description"] = "Updated wording".into();
        assert!(ledger.overlaps(std::slice::from_ref(&changed), &registry, &[], false));
        changed.input["cwd"] = "two".into();
        assert!(!ledger.overlaps(std::slice::from_ref(&changed), &registry, &[], false));
        changed.id = original.id;
        assert!(ledger.overlaps(&[changed], &registry, &[], false));
    }

    #[test]
    fn tool_replay_preserves_description_for_other_tools() {
        let registry = ToolRegistry::new(crate::tools::spec::ToolContext::new("."));
        let mut ledger = CompletedActions::default();
        ledger.record(&action("first", "update_ticket", 1), &registry);
        let mut changed = action("second", "update_ticket", 1);
        changed.input["description"] = "New issue body".into();
        assert!(!ledger.overlaps(&[changed], &registry, &[], false));
    }

    #[test]
    fn new_mutating_batch_allows_earlier_mutation_reruns_but_keeps_provider_ids() {
        let registry = ToolRegistry::new(crate::tools::spec::ToolContext::new("."));
        let mut ledger = CompletedActions::default();
        let first = action("provider_call_1", "write", 1);
        ledger.record(&first, &registry);
        assert!(ledger.is_mutating(&first, &registry));
        assert!(ledger.overlaps(std::slice::from_ref(&first), &registry, &[], false));

        // A new mutating batch replaces the tracked write keys while call IDs stay
        // guarded for the whole turn.
        ledger.clear_writes();
        let edit = action("provider_call_2", "write", 2);
        assert!(ledger.is_mutating(&edit, &registry));
        ledger.record(&edit, &registry);
        let rerun = action("different_call", "write", 1);
        assert!(!ledger.overlaps(std::slice::from_ref(&rerun), &registry, &[], false));
        assert!(ledger.overlaps(&[first], &registry, &[], false));
    }

    #[test]
    fn tool_replay_ignores_reused_synthetic_ordinals_for_distinct_actions() {
        let registry = ToolRegistry::new(crate::tools::spec::ToolContext::new("."));
        for id in [
            "xml_tool_1",
            "text_tool_1",
            "call_missing_0",
            "call_missing_0_2",
            "",
        ] {
            let mut ledger = CompletedActions::default();
            ledger.record(&action(id, "write", 1), &registry);
            assert!(!ledger.overlaps(&[action(id, "write", 2)], &registry, &[], false));
            assert!(ledger.overlaps(&[action(id, "write", 1)], &registry, &[], false));
        }
    }
}
