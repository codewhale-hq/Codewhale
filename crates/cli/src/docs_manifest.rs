use std::collections::BTreeMap;
use std::io::{self, Write};

use anyhow::Result;
use codewhale_config::hooks::ALL_HOOK_EVENTS;
use codewhale_config::route::ProvidersExport;
use codewhale_config::settings_schema::{SETTINGS_SCHEMA, SettingKind, SettingRowKind};
use codewhale_execpolicy::canonical_action::CANONICAL_ACTION_ALIASES;
use codewhale_runtime::config_keys::{ConfigKeyHome, config_key_home};
use codewhale_runtime::features::FEATURES;
use codewhale_telemetry::{
    Batch, Counters, Errors, Event, ModelCounters, NOTICE_VERSION, ProductCounters,
    SCHEMA_VERSION as TELEMETRY_SCHEMA_VERSION, TurnWall, event::TOOL_NAMES,
};
use serde_json::{Map, Value, json};

const SCHEMA_VERSION: u32 = 1;

pub(crate) fn print() -> Result<()> {
    let mut rendered = serde_json::to_string_pretty(&render())?;
    rendered.push('\n');
    let mut stdout = io::stdout();
    match stdout
        .write_all(rendered.as_bytes())
        .and_then(|()| stdout.flush())
    {
        Err(err) if err.kind() == io::ErrorKind::BrokenPipe => Ok(()),
        other => other.map_err(Into::into),
    }
}

fn render() -> Value {
    sorted(json!({
        "schema_version": SCHEMA_VERSION,
        "version": env!("CODEWHALE_BUILD_VERSION"),
        "msrv": env!("CARGO_PKG_RUST_VERSION"),
        "cli": command_tree(&crate::command_surface::documented_command()),
        "config": config(),
        "slash_commands": codewhale_tui::docs_manifest::slash_commands(),
        "keybindings": codewhale_tui::docs_manifest::keybindings(),
        "hooks": hooks(),
        "permissions": permissions(),
        "providers": providers(),
        "features": features(),
        "telemetry": telemetry(),
    }))
}

fn sorted(value: Value) -> Value {
    match value {
        Value::Object(map) => {
            let entries: BTreeMap<String, Value> = map.into_iter().collect();
            Value::Object(
                entries
                    .into_iter()
                    .map(|(key, value)| (key, sorted(value)))
                    .collect::<Map<_, _>>(),
            )
        }
        Value::Array(items) => Value::Array(items.into_iter().map(sorted).collect()),
        other => other,
    }
}

fn command_tree(command: &clap::Command) -> Value {
    let mut args: Vec<&clap::Arg> = command
        .get_arguments()
        .filter(|arg| !arg.is_hide_set())
        .collect();
    args.sort_by_key(|arg| arg.get_id().as_str());
    let mut subcommands: Vec<&clap::Command> = command
        .get_subcommands()
        .filter(|subcommand| !subcommand.is_hide_set())
        .collect();
    subcommands.sort_by_key(|subcommand| subcommand.get_name());
    json!({
        "name": command.get_name(),
        "aliases": command.get_visible_aliases().collect::<Vec<_>>(),
        "about": command.get_about().map(ToString::to_string),
        "args": args.into_iter().map(arg_entry).collect::<Vec<_>>(),
        "subcommands": subcommands.into_iter().map(command_tree).collect::<Vec<_>>(),
    })
}

fn arg_entry(arg: &clap::Arg) -> Value {
    json!({
        "id": arg.get_id().as_str(),
        "long": arg.get_long(),
        "short": arg.get_short().map(String::from),
        "aliases": arg.get_visible_aliases().unwrap_or_default(),
        "value_names": arg
            .get_value_names()
            .map(|names| names.iter().map(ToString::to_string).collect::<Vec<_>>())
            .unwrap_or_default(),
        "defaults": arg
            .get_default_values()
            .iter()
            .map(|value| value.to_string_lossy().into_owned())
            .collect::<Vec<_>>(),
        "possible_values": arg
            .get_possible_values()
            .iter()
            .filter(|value| !value.is_hide_set())
            .map(|value| value.get_name().to_string())
            .collect::<Vec<_>>(),
        "help": arg.get_help().map(ToString::to_string),
        "required": arg.is_required_set(),
        "positional": arg.is_positional(),
    })
}

fn config() -> Value {
    let mut settings: Vec<Value> = SETTINGS_SCHEMA
        .iter()
        .map(|def| {
            let file = match config_key_home(def.key) {
                ConfigKeyHome::ConfigToml => Some("config.toml"),
                ConfigKeyHome::SettingsToml => Some("settings.toml"),
                ConfigKeyHome::Unknown => None,
            };
            let kind = match def.kind {
                SettingKind::Bool(_) => "bool",
                SettingKind::Int => "int",
                SettingKind::Float => "float",
                SettingKind::Enum(_) => "enum",
                SettingKind::String => "string",
            };
            let tab = def.ui.map(|u| u.tab);
            let group = def.ui.map(|u| u.group);
            let row_kind = def.ui.map(|u| match u.row {
                SettingRowKind::Setting => "setting",
                SettingRowKind::Action => "action",
                SettingRowKind::Diagnostic => "diagnostic",
                SettingRowKind::Session => "session",
            });
            json!({
                "key": def.key,
                "type": kind,
                "default": def.default,
                "values": def.values().unwrap_or_default(),
                "file": file,
                "tab": tab,
                "group": group,
                "row_kind": row_kind,
            })
        })
        .collect();
    settings.sort_by(|a, b| a["key"].as_str().cmp(&b["key"].as_str()));
    Value::Array(settings)
}

fn hooks() -> Value {
    ALL_HOOK_EVENTS
        .iter()
        .map(|event| {
            json!({
                "name": event.as_str(),
                "steering": format!("{:?}", event.steering()),
            })
        })
        .collect()
}

fn permissions() -> Value {
    let mut tools: BTreeMap<&str, Vec<Value>> = BTreeMap::new();
    for &(tool, action, legacy_name) in CANONICAL_ACTION_ALIASES {
        tools
            .entry(tool)
            .or_default()
            .push(json!({ "action": action, "legacy_name": legacy_name }));
    }
    tools
        .into_iter()
        .map(|(tool, actions)| json!({ "tool": tool, "actions": actions }))
        .collect()
}

fn providers() -> Value {
    ProvidersExport::from_registry(env!("CODEWHALE_BUILD_VERSION"))
        .routes
        .into_iter()
        .map(|route| {
            json!({
                "id": route.id,
                "label": route.label,
                "family": route.family,
                "endpoint": route.endpoint,
                "wire": route.wire,
                "default_model": route.default_model,
                "env_vars": route.env_vars,
            })
        })
        .collect()
}

fn features() -> Value {
    let mut features: Vec<_> = FEATURES.iter().collect();
    features.sort_by_key(|feature| feature.key);
    features
        .into_iter()
        .map(|feature| {
            json!({
                "key": feature.key,
                "stage": feature.stage.as_str(),
                "default_enabled": feature.default_enabled,
            })
        })
        .collect()
}

fn telemetry() -> Value {
    let mut events: Vec<Value> = Event::sample_all()
        .into_iter()
        .map(|event| {
            let name = event.name();
            let value = serde_json::to_value(&event).expect("telemetry event serializes");
            let mut fields: Vec<String> = value
                .as_object()
                .map(|map| map.keys().cloned().collect())
                .unwrap_or_default();
            fields.sort();
            json!({
                "name": name,
                "fields": fields,
            })
        })
        .collect();
    events.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    json!({
        "schema_version": TELEMETRY_SCHEMA_VERSION,
        "notice_version": NOTICE_VERSION,
        "envelope_fields": Batch::FIELDS,
        "counters_fields": Counters::FIELDS,
        "product_counters_fields": ProductCounters::FIELDS,
        "model_counters_fields": ModelCounters::FIELDS,
        "errors_fields": Errors::FIELDS,
        "turn_wall_fields": TurnWall::FIELDS,
        "tool_names": TOOL_NAMES,
        "events": events,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys_sorted(value: &Value) -> bool {
        match value {
            Value::Object(map) => {
                map.keys().zip(map.keys().skip(1)).all(|(a, b)| a < b)
                    && map.values().all(keys_sorted)
            }
            Value::Array(items) => items.iter().all(keys_sorted),
            _ => true,
        }
    }

    fn names<'a>(entries: &'a Value, field: &str) -> Vec<&'a str> {
        entries
            .as_array()
            .unwrap_or_else(|| panic!("{field} section is an array"))
            .iter()
            .map(|entry| entry[field].as_str().expect("string name"))
            .collect()
    }

    fn assert_sorted(entries: &Value, field: &str) {
        let names = names(entries, field);
        assert!(!names.is_empty(), "no `{field}` entries");
        assert!(
            names.windows(2).all(|pair| pair[0] <= pair[1]),
            "entries not sorted by `{field}`: {names:?}"
        );
    }

    #[test]
    fn docs_manifest_is_deterministic_sorted_and_populated() {
        let manifest = render();
        assert_eq!(
            serde_json::to_string_pretty(&manifest).unwrap(),
            serde_json::to_string_pretty(&render()).unwrap()
        );
        assert!(keys_sorted(&manifest));
        assert_eq!(manifest["schema_version"], SCHEMA_VERSION);
        assert_eq!(manifest["version"], env!("CODEWHALE_BUILD_VERSION"));
        assert_eq!(manifest["msrv"], env!("CARGO_PKG_RUST_VERSION"));

        let cli = &manifest["cli"];
        assert_eq!(cli["name"], "codewhale");
        assert_sorted(&cli["subcommands"], "name");
        assert_sorted(&cli["args"], "id");
        let commands = names(&cli["subcommands"], "name");
        for expected in ["docs-manifest", "exec", "config", "providers"] {
            assert!(commands.contains(&expected), "cli lacks {expected}");
        }
        assert!(!commands.contains(&"workflow-tool"), "hidden commands leak");
        if !codewhale_account_cli::ACCOUNT_SIGN_IN_OPEN {
            assert!(!commands.contains(&"login"), "closed login leaks");
            let account = cli["subcommands"]
                .as_array()
                .unwrap()
                .iter()
                .find(|entry| entry["name"] == "account")
                .expect("account command");
            assert!(
                !names(&account["subcommands"], "name").contains(&"login"),
                "closed account login leaks"
            );
        }

        let config = &manifest["config"];
        assert_sorted(config, "key");
        let theme = config
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["key"] == "theme")
            .expect("theme setting");
        assert_eq!(
            theme["default"],
            codewhale_config::settings_schema::DEFAULT_TUI_THEME
        );
        assert_eq!(theme["tab"], "appearance");
        assert_eq!(theme["group"], "display");
        assert_eq!(theme["row_kind"], "setting");
        let hidden = config
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["key"] == "focus_texture")
            .expect("focus_texture setting");
        assert!(hidden["tab"].is_null());
        assert!(hidden["group"].is_null());
        assert!(hidden["row_kind"].is_null());
        for entry in config.as_array().unwrap() {
            assert!(
                entry["row_kind"].is_null()
                    || matches!(
                        entry["row_kind"].as_str(),
                        Some("setting" | "action" | "diagnostic" | "session")
                    ),
                "unexpected row_kind: {entry}"
            );
            assert_eq!(entry["tab"].is_null(), entry["group"].is_null());
            assert_eq!(entry["tab"].is_null(), entry["row_kind"].is_null());
        }

        let slash = &manifest["slash_commands"];
        assert_sorted(slash, "name");
        let commands = slash.as_array().unwrap();
        let command = |name: &str| commands.iter().find(|entry| entry["name"] == name).unwrap();
        assert!(names(slash, "name").contains(&"help"));
        assert_eq!(command("view-plan")["aliases"], json!(["view_plan"]));
        assert_eq!(command("worktree")["usage"], "/worktree");
        for (name, verb) in [
            ("fleet", "context"),
            ("fleet", "board"),
            ("context", "limit"),
            ("workspace", "worktrees"),
            ("view-plan", "edit"),
        ] {
            assert!(
                command(name)["subcommands"]
                    .as_array()
                    .unwrap()
                    .contains(&json!(verb)),
                "/{name} {verb}"
            );
        }
        assert!(!names(slash, "name").contains(&"lane"), "unlisted leaks");

        assert!(names(&manifest["keybindings"], "id").contains(&"Help"));

        assert_eq!(
            names(&manifest["hooks"], "name"),
            ALL_HOOK_EVENTS.map(|event| event.as_str())
        );

        let permissions = &manifest["permissions"];
        assert_sorted(permissions, "tool");
        let file = permissions
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["tool"] == "File")
            .expect("File family");
        assert!(
            file["actions"]
                .as_array()
                .unwrap()
                .iter()
                .any(|action| action["action"] == "read" && action["legacy_name"] == "read_file")
        );

        let providers = &manifest["providers"];
        assert_sorted(providers, "id");
        assert_eq!(
            names(providers, "id"),
            ProvidersExport::from_registry("test").route_ids()
        );

        let features = &manifest["features"];
        assert_sorted(features, "key");
        assert!(names(features, "key").contains(&"shell_tool"));

        let telemetry = &manifest["telemetry"];
        assert_eq!(telemetry["schema_version"], TELEMETRY_SCHEMA_VERSION);
        assert_eq!(telemetry["envelope_fields"], json!(Batch::FIELDS));
        assert_eq!(telemetry["counters_fields"], json!(Counters::FIELDS));
        assert_eq!(telemetry["errors_fields"], json!(Errors::FIELDS));
        assert_sorted(&telemetry["events"], "name");
        assert_eq!(
            telemetry["events"].as_array().unwrap().len(),
            Event::sample_all().len()
        );
    }
}
