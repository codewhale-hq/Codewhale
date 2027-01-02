use std::collections::HashMap;

use codewhale_mcp::config::McpServerConfig;
use serde_json::{Map, Value};

use super::connectors::scalar_text;
use super::variables::environment_names;
use super::{Bundle, quoted};
use crate::manifest::validate_environment_name;

const REFERENCE: &str = "${user_config.";
const CHILD_PREFIX: &str = "CLAUDE_PLUGIN_OPTION_";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginSetting {
    pub key: String,
    pub variable: String,
    pub child_variable: String,
    pub is_secret: bool,
    pub default: Option<String>,
}

impl PluginSetting {
    fn read(plugin: &str, key: &str, definition: &Value) -> Option<Self> {
        let name = key.to_ascii_uppercase();
        let variable = format!("{}{name}", variable_prefix(plugin));
        validate_environment_name("plugin setting", &variable).ok()?;
        let is_secret = definition["sensitive"] == true;
        Some(Self {
            key: key.to_string(),
            variable,
            child_variable: format!("{CHILD_PREFIX}{name}"),
            is_secret,
            default: scalar_text(&definition["default"])
                .filter(|text| !is_secret && !text.is_empty() && !text.contains(['$', '}'])),
        })
    }

    fn placeholder(&self) -> String {
        match &self.default {
            Some(default) => format!("${{{}:-{default}}}", self.variable),
            None => format!("${{{}}}", self.variable),
        }
    }

    fn is_used_by(&self, server: &McpServerConfig) -> bool {
        server
            .env
            .values()
            .flat_map(|value| environment_names(value))
            .chain(server.env_headers.values().cloned())
            .chain(server.bearer_token_env_var.clone())
            .any(|name| name == self.variable)
    }
}

fn variable_prefix(plugin: &str) -> String {
    let plugin = plugin
        .chars()
        .map(|ch| match ch {
            ch if ch.is_ascii_alphanumeric() => ch.to_ascii_uppercase(),
            _ => '_',
        })
        .collect::<String>();
    format!("CODEWHALE_PLUGIN_{plugin}__")
}

pub(super) fn read_settings(
    bundle: &mut Bundle<'_>,
    plugin: &str,
    fields: &mut Map<String, Value>,
) {
    let own = fields.remove("userConfig");
    let channels = fields
        .get("channels")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|channel| channel.get("userConfig"));
    for (key, definition) in own
        .iter()
        .chain(channels)
        .filter_map(Value::as_object)
        .flatten()
    {
        if bundle.settings.iter().any(|known| known.key == *key) {
            continue;
        }
        match PluginSetting::read(plugin, key, definition) {
            Some(setting)
                if bundle
                    .settings
                    .iter()
                    .any(|known| known.variable == setting.variable) =>
            {
                bundle.leave_out(
                    format!("setting `{key}`"),
                    "another setting has the same name in capitals",
                );
            }
            Some(setting) => bundle.settings.push(setting),
            None => bundle.leave_out(
                format!("setting `{key}`"),
                "its name uses characters that an environment variable cannot have",
            ),
        }
    }
}

pub(super) fn fill_settings(
    settings: &[PluginSetting],
    definition: &mut Value,
) -> Result<(), String> {
    match definition {
        Value::String(text) => {
            while let Some(start) = text.find(REFERENCE) {
                let after = &text[start + REFERENCE.len()..];
                let end = after
                    .find('}')
                    .ok_or_else(|| "it has a `${` without a closing `}`".to_string())?;
                let key = &after[..end];
                let setting = settings
                    .iter()
                    .find(|setting| setting.key == key)
                    .ok_or_else(|| {
                        format!(
                            "it needs the plugin setting `{key}`, which the plugin does not describe"
                        )
                    })?;
                *text = format!(
                    "{}{}{}",
                    &text[..start],
                    setting.placeholder(),
                    &after[end + 1..]
                );
            }
            Ok(())
        }
        Value::Array(items) => items
            .iter_mut()
            .try_for_each(|item| fill_settings(settings, item)),
        Value::Object(fields) => fields
            .values_mut()
            .try_for_each(|field| fill_settings(settings, field)),
        _ => Ok(()),
    }
}

pub(super) fn report_settings(
    bundle: &mut Bundle<'_>,
    plugin: &str,
    servers: Option<&HashMap<String, McpServerConfig>>,
) {
    let has_hooks = !bundle.hooks.is_empty();
    let mut for_hooks = Vec::new();
    let mut unused = Vec::new();
    for setting in bundle.settings.clone() {
        let is_used = servers
            .into_iter()
            .flatten()
            .any(|(_, server)| setting.is_used_by(server));
        if is_used {
            bundle.notice(
                format!("setting `{}`", setting.key),
                format!(
                    "Codewhale has no form for it. Set the environment variable `{}` before you start Codewhale",
                    setting.variable
                ),
            );
        } else if !has_hooks {
            unused.push(setting.key);
        } else if setting.is_secret {
            bundle.leave_out(
                format!("secret setting `{}`", setting.key),
                "Codewhale does not give a secret to a plugin's hooks",
            );
        } else {
            for_hooks.push(setting.key);
        }
    }
    if !for_hooks.is_empty() {
        bundle.notice(
            format!("settings ({})", quoted(&for_hooks)),
            format!(
                "the plugin's hooks get them. To change one, set the environment variable `{}<NAME>`, with the setting's name in capitals, before you start Codewhale",
                variable_prefix(plugin)
            ),
        );
    }
    if !unused.is_empty() {
        bundle.leave_out(
            format!("settings ({})", quoted(&unused)),
            "nothing that Codewhale runs from this plugin uses them",
        );
    }
}
