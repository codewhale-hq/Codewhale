use super::*;

impl PluginRegistry {
    pub fn revoke_trust(&mut self, selector: &str) -> Result<(), String> {
        self.change_entry(selector, None, |entry| entry.trust = None)
            .map(drop)
    }

    pub fn revoke_trust_expecting(
        &mut self,
        selector: &str,
        generation: u64,
    ) -> Result<bool, String> {
        self.change_entry(selector, Some(generation), |entry| entry.trust = None)
    }

    pub fn disable(&mut self, selector: &str) -> Result<(), String> {
        self.change_entry(selector, None, turn_off).map(drop)
    }

    pub fn disable_expecting(&mut self, selector: &str, generation: u64) -> Result<bool, String> {
        self.change_entry(selector, Some(generation), turn_off)
    }

    fn change_entry(
        &mut self,
        selector: &str,
        expected_generation: Option<u64>,
        change: impl FnOnce(&mut PersistedPluginState),
    ) -> Result<bool, String> {
        let id = self
            .resolve_id(selector)
            .cloned()
            .ok_or_else(|| format!("Plugin bundle `{selector}` was not found"))?;
        let mut current = true;
        let committed = self.commit_state_change(|state| {
            let entry = state.plugins.entry(id).or_default();
            if expected_generation.is_some_and(|expected| entry.generation != expected) {
                current = false;
                return Err(format!(
                    "Plugin bundle `{selector}` state changed; refresh plugin state before changing it again"
                ));
            }
            entry.generation = entry
                .generation
                .checked_add(1)
                .ok_or_else(|| "Plugin authority generation is exhausted".to_string())?;
            change(entry);
            Ok(())
        });
        if !current {
            return Ok(false);
        }
        committed.map(|()| true)
    }
}

fn turn_off(entry: &mut PersistedPluginState) {
    entry.enabled = false;
    entry.enabled_by = None;
}
