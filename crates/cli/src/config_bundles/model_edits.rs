use super::*;

#[derive(Default)]
pub(super) struct ModelEdits {
    pub(super) values: Vec<(String, String, String)>,
    pub(super) legacy: Vec<String>,
}

impl ModelEdits {
    pub(super) fn collect(&mut self, dotted: &str, key: &str, value: &toml::Value) -> Result<()> {
        if key != "provider" && codewhale_engine::route_preferences::is_route_key(key) {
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
