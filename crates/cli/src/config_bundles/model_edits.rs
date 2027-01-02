use super::*;

#[derive(Default)]
pub(super) struct ModelEdits {
    pub(super) values: Vec<(String, String, String)>,
    pub(super) legacy: Vec<String>,
    automatic: std::collections::BTreeSet<String>,
}

impl ModelEdits {
    pub(super) fn conflicting_aliases(&self, body: &str) -> Result<Vec<String>> {
        use codewhale_engine::route_preferences::model_slot_for_document;
        let mut conflicts = Vec::new();
        if !self.automatic.is_empty() && !self.values.is_empty() {
            let automatic = self
                .automatic
                .iter()
                .map(|provider| {
                    model_slot_for_document(body, &format!("providers.{provider}.model"))
                })
                .collect::<Result<std::collections::BTreeSet<_>>>()?;
            for (dotted, key, _) in &self.values {
                if automatic.contains(&model_slot_for_document(body, key)?) {
                    conflicts.push(dotted.clone());
                }
            }
        }
        Ok(conflicts)
    }

    pub(super) fn collect(&mut self, dotted: &str, key: &str, value: &toml::Value) -> Result<()> {
        if let Some(provider) = key
            .strip_prefix("providers.")
            .and_then(|rest| rest.strip_suffix(".model_policy"))
            && matches!(value.as_str(), Some("recommended" | "latest_family"))
        {
            self.automatic.insert(provider.to_string());
        } else if key != "provider" && codewhale_engine::route_preferences::is_route_key(key) {
            let value = value
                .as_str()
                .ok_or_else(|| anyhow!("config entry {dotted:?} must be a string"))?;
            self.values
                .push((dotted.to_string(), key.to_string(), value.to_string()));
        } else if (key == "providers" || key.starts_with("providers."))
            && let Some(table) = value.as_table()
        {
            for (child, value) in table {
                let path = format!("{key}.{child}");
                if child == "model" && key.starts_with("providers.") {
                    match table.get("model_policy").and_then(toml::Value::as_str) {
                        Some("recommended" | "latest_family") => {
                            anyhow::ensure!(
                                value.as_str().is_some_and(|model| !model.trim().is_empty()
                                    && !model.chars().any(char::is_control)),
                                "invalid model in {dotted}"
                            );
                            continue;
                        }
                        None => self.legacy.push(path.clone()),
                        _ => {}
                    }
                }
                self.collect(&format!("{dotted}.{child}"), &path, value)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn automatic_model_policy_shadows_root_aliases_and_rejects_conflicting_imports() -> Result<()> {
        for policy in [
            "model_policy = 'recommended'",
            "model_policy = 'latest_family'\nmodel_family = 'glm'",
        ] {
            let config: ConfigToml = toml::from_str(&format!(
                "provider = 'zai'\ndefault_text_model = 'GLM-5.2'\n[providers.zai]\n{policy}\n"
            ))?;
            let mut bundle =
                export_bundle(&config, BundleScope::Global, BundleMetadata::default())?;
            assert!(!bundle.global.entries.contains_key("default_text_model"));
            let expected: toml::Value = toml::from_str(policy)?;
            assert_eq!(bundle.global.entries["providers"]["zai"], expected);
            let dir = tempfile::tempdir()?;
            let mut store =
                codewhale_config::ConfigStore::load(Some(dir.path().join("config.toml")))?;
            apply_bundle(&bundle, &mut store, BundleScope::Global, dir.path())?;
            let again = export_bundle(
                &store.config,
                BundleScope::Global,
                BundleMetadata::default(),
            )?;
            assert_eq!(serialize_bundle(&again)?, serialize_bundle(&bundle)?);
            let before = std::fs::read(store.path())?;
            for key in ["model", "default_text_model", "providers.zai.model"] {
                bundle
                    .global
                    .entries
                    .insert(key.to_owned(), toml::Value::String("GLM-5.2".into()));
                let prepared = prepare_import(&bundle, &store, BundleScope::Global)?;
                assert!(prepared.plan.conflicting.contains(&format!("global.{key}")));
                assert!(apply_prepared_bundle(prepared, &mut store, save_candidate).is_err());
                assert_eq!(std::fs::read(store.path())?, before);
                bundle.global.entries.remove(key);
            }
        }
        Ok(())
    }

    #[test]
    fn automatic_model_policy_preserves_only_unclaimed_deepseek_fallbacks() -> Result<()> {
        for (extra, expected) in [
            ("", Some("deepseek-v4-flash")),
            ("[providers.deepseek]\nmodel_policy = 'recommended'\n", None),
        ] {
            let config: ConfigToml = toml::from_str(&format!(
                "provider = 'zai'\ndefault_text_model = 'deepseek-v4-flash'\n[providers.zai]\nmodel_policy = 'recommended'\n{extra}"
            ))?;
            let bundle = export_bundle(&config, BundleScope::Global, BundleMetadata::default())?;
            assert!(!bundle.global.entries.contains_key("default_text_model"));
            let providers = &bundle.global.entries["providers"];
            assert_eq!(
                providers["deepseek"]
                    .get("model")
                    .and_then(toml::Value::as_str),
                expected
            );
            let dir = tempfile::tempdir()?;
            let mut store =
                codewhale_config::ConfigStore::load(Some(dir.path().join("config.toml")))?;
            apply_bundle(&bundle, &mut store, BundleScope::Global, dir.path())?;
            let again = export_bundle(
                &store.config,
                BundleScope::Global,
                BundleMetadata::default(),
            )?;
            assert_eq!(serialize_bundle(&again)?, serialize_bundle(&bundle)?);
        }
        Ok(())
    }

    #[test]
    fn portable_model_policies_preserve_legacy_and_explicit_choices() -> Result<()> {
        let config: ConfigToml = toml::from_str(
            r#"
provider = "deepseek"
[providers.deepseek]
model = "deepseek-v4-flash"
[providers.openai]
model_policy = "pinned"
model = "gpt-4.1"
[providers.anthropic]
model_policy = "latest_family"
model_family = "sonnet"
model = "claude-sonnet-4"
[providers.zai]
model_policy = "recommended"
model = "GLM-5.3"
"#,
        )?;
        let dir = tempfile::tempdir()?;
        let mut store = codewhale_config::ConfigStore::load(Some(dir.path().join("config.toml")))?;
        let export = |config| export_bundle(config, BundleScope::Global, BundleMetadata::default());
        let bundle = export(&config)?;
        apply_bundle(&bundle, &mut store, BundleScope::Global, dir.path())?;
        assert_eq!(
            serialize_bundle(&export(&store.config)?)?,
            serialize_bundle(&bundle)?
        );
        Ok(())
    }
}
