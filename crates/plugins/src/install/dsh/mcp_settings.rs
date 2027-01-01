use anyhow::Result;
use serde_json::{Value as Json, json};

use super::{Value, mapping, refuse, require};

pub(super) const REMOTE_FIELDS: &[&str] = &[
    "serverName",
    "transport",
    "url",
    "headers",
    "toolCallTimeoutMs",
    "failOnStartupError",
    "startupTimeoutMs",
    "closeTimeoutMs",
    "expandTemplates",
    "maxInstructionBytes",
    "reconnect",
    "toolLoading",
    "catalogDescriptionMaxLength",
    "oauth",
];

pub(super) const STDIO_FIELDS: &[&str] = &[
    "serverName",
    "transport",
    "command",
    "args",
    "env",
    "cwd",
    "toolCallTimeoutMs",
    "failOnStartupError",
    "startupTimeoutMs",
    "closeTimeoutMs",
    "expandTemplates",
    "maxInstructionBytes",
    "reconnect",
    "toolLoading",
    "catalogDescriptionMaxLength",
];

const ENGINE_INSTRUCTION_BYTES: i64 = 4096;

pub(super) fn server_options(config: &Value) -> Result<serde_json::Map<String, Json>> {
    let mut extension = serde_json::Map::new();
    match config.get("failOnStartupError") {
        None | Some(Value::Bool(false)) => {}
        Some(Value::Bool(true)) => {
            extension.insert("required".to_string(), json!(true));
        }
        Some(_) => {
            return refuse("DSH startup-failure policy must be a boolean.");
        }
    }
    for (field, option) in [
        ("toolCallTimeoutMs", "execute_timeout"),
        ("startupTimeoutMs", "connect_timeout"),
    ] {
        if let Some(value) = config.get(field) {
            extension.insert(option.to_string(), json!(timeout_seconds(value)?));
        }
    }
    accept_engine_owned(config)?;
    Ok(extension)
}

fn timeout_seconds(value: &Value) -> Result<i64> {
    match value {
        Value::Int(ms) if (1000..=3_600_000).contains(ms) && ms % 1000 == 0 => Ok(ms / 1000),
        _ => refuse(
            "Timeouts must be whole seconds expressed in milliseconds (1000–3600000); port other values manually.",
        ),
    }
}

fn accept_engine_owned(config: &Value) -> Result<()> {
    require(
        matches!(config.get("closeTimeoutMs"), None | Some(Value::Int(5000))),
        "`closeTimeoutMs` accepts only the default 5000; the Engine owns the close deadline.",
    )?;
    require(
        matches!(
            config.get("expandTemplates"),
            None | Some(Value::Bool(false))
        ),
        "`expandTemplates` is unsupported; give the server literal values and sign in through Codewhale.",
    )?;
    require(
        match config.get("maxInstructionBytes") {
            None => true,
            Some(Value::Int(bytes)) => *bytes >= ENGINE_INSTRUCTION_BYTES,
            Some(_) => false,
        },
        "`maxInstructionBytes` must be an integer of at least 4096; the Engine cannot lower its own limit for one server.",
    )?;
    require(
        match config.get("toolLoading") {
            None => true,
            Some(value) => value.str() == Some("eager"),
        },
        "`toolLoading` accepts only `eager`; the Engine controls tool loading.",
    )?;
    require(
        match config.get("catalogDescriptionMaxLength") {
            None => true,
            Some(Value::Int(length)) => *length >= 4,
            Some(_) => false,
        },
        "`catalogDescriptionMaxLength` must be an integer of at least 4.",
    )?;
    require(
        config.get("oauth").is_none(),
        "`oauth` is unsupported; sign in to the server through Codewhale.",
    )?;
    if let Some(reconnect) = config.get("reconnect") {
        require(
            mapping(reconnect, None)?
                .iter()
                .all(|(key, value)| match key.as_str() {
                    "enabled" => *value == Value::Bool(true),
                    "initialDelayMs" => *value == Value::Int(500),
                    "maxDelayMs" => *value == Value::Int(30_000),
                    "maxAttempts" => *value == Value::Int(10),
                    _ => false,
                }),
            "`reconnect` accepts only the default policy; the Engine owns reconnection.",
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::install::dsh::parse_yaml;

    fn options(fields: &str) -> Result<serde_json::Map<String, Json>> {
        server_options(&parse_yaml(fields, false).expect("test settings parse"))
    }

    #[test]
    fn startup_timeout_maps_and_engine_defaults_are_accepted() {
        let extension = options(
            "toolCallTimeoutMs: 60000\nstartupTimeoutMs: 15000\ncloseTimeoutMs: 5000\nexpandTemplates: false\nmaxInstructionBytes: 32768\ntoolLoading: eager\ncatalogDescriptionMaxLength: 160\nreconnect: {enabled: true, initialDelayMs: 500, maxDelayMs: 30000, maxAttempts: 10}\n",
        )
        .expect("default settings");
        assert_eq!(
            Json::Object(extension),
            json!({"execute_timeout": 60, "connect_timeout": 15})
        );
    }

    #[test]
    fn settings_the_engine_cannot_honor_are_refused() {
        for (fields, named) in [
            ("startupTimeoutMs: 1500", "Timeouts"),
            ("closeTimeoutMs: 1000", "closeTimeoutMs"),
            ("expandTemplates: true", "expandTemplates"),
            ("maxInstructionBytes: 100", "maxInstructionBytes"),
            ("maxInstructionBytes: many", "maxInstructionBytes"),
            ("reconnect: {enabled: false}", "reconnect"),
            ("reconnect: {jitter: true}", "reconnect"),
            ("toolLoading: on-demand", "toolLoading"),
            (
                "catalogDescriptionMaxLength: 1",
                "catalogDescriptionMaxLength",
            ),
            ("oauth: {credentialKey: mcp-client/x}", "oauth"),
        ] {
            let error = options(fields).expect_err(fields).to_string();
            assert!(error.contains(named), "{fields}: {error}");
        }
    }
}
