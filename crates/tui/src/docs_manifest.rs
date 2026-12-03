use codewhale_localization::Locale;
use serde_json::{Value, json};

use crate::tui::shell_key_routing::SHELL_BINDINGS;

#[must_use]
pub fn slash_commands() -> Value {
    let mut infos: Vec<_> = crate::commands::command_infos()
        .into_iter()
        .filter(|info| !info.is_unlisted())
        .collect();
    infos.sort_by_key(|info| info.name);
    Value::Array(
        infos
            .into_iter()
            .map(|info| {
                json!({
                    "name": info.name,
                    "aliases": info.aliases,
                    "usage": info.usage,
                    "subcommands": info.subcommands(),
                    "description": info.description_for(Locale::En),
                    "discovery": format!("{:?}", info.discovery()).to_ascii_lowercase(),
                })
            })
            .collect(),
    )
}

#[must_use]
pub fn keybindings() -> Value {
    Value::Array(
        SHELL_BINDINGS
            .iter()
            .map(|binding| {
                json!({
                    "id": format!("{:?}", binding.id),
                    "chord": binding.catalog_chord,
                    "focus": format!("{:?}", binding.focus),
                })
            })
            .collect(),
    )
}
