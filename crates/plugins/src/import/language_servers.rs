use std::collections::BTreeSet;

use serde_json::{Map, Value};

use super::components::contained_path;
use super::{Bundle, quoted};

const DEFAULT_FILE: &str = ".lsp.json";
const OTHER_FILES: &[&str] = &["lsp.json", ".github/lsp.json", "lsp-config/servers.json"];
const NOT_STARTED: &str = "Codewhale does not start a plugin's language servers";

pub(super) fn report_language_servers(
    bundle: &mut Bundle<'_>,
    declared: Option<Value>,
    is_claude: bool,
) {
    let mut servers = Map::new();
    let others = OTHER_FILES.iter().filter(|_| !is_claude);
    for file in [&DEFAULT_FILE].into_iter().chain(others) {
        if bundle.root.join(file).is_file() {
            collect(bundle, Value::from(*file), &mut servers);
        }
    }
    collect(bundle, declared.unwrap_or_default(), &mut servers);
    for (name, definition) in servers {
        bundle.leave_out(format!("language server `{name}`"), advice(&definition));
    }
}

fn collect(bundle: &mut Bundle<'_>, declared: Value, servers: &mut Map<String, Value>) {
    match declared {
        Value::Null => {}
        Value::String(location) => {
            let Some(relative) = contained_path(bundle, "language server file", &location) else {
                return;
            };
            match bundle.read_json(&relative) {
                Ok(Some(document @ Value::Object(_))) => collect(bundle, document, servers),
                Ok(_) => bundle.leave_out(
                    format!("language servers in `{relative}`"),
                    "the file is not a JSON object",
                ),
                Err(reason) => {
                    bundle.leave_out(format!("language servers in `{relative}`"), reason);
                }
            }
        }
        Value::Array(entries) => {
            for entry in entries {
                collect(bundle, entry, servers);
            }
        }
        Value::Object(mut entries) => {
            if let Some(Value::Object(wrapped)) = entries.remove("lspServers") {
                entries = wrapped;
            }
            let named = entries
                .into_iter()
                .filter(|(name, definition)| !name.starts_with('$') && definition.is_object());
            servers.extend(named);
        }
        _ => bundle.leave_out(
            "language servers",
            "`lspServers` in the manifest is not a list of servers",
        ),
    }
}

fn own_language(extension: &str) -> Option<&'static str> {
    Some(match extension {
        "rs" => "rust",
        "go" => "go",
        "py" | "pyi" => "python",
        "ts" | "tsx" => "typescript",
        "js" | "jsx" | "mjs" | "cjs" => "javascript",
        "java" => "java",
        "php" => "php",
        "vue" => "vue",
        "c" | "h" => "c",
        "cpp" | "cc" | "cxx" | "hpp" | "hxx" | "hh" => "cpp",
        _ => return None,
    })
}

fn advice(definition: &Value) -> String {
    let files = definition["extensionToLanguage"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(extension, language)| {
            (
                extension.trim_start_matches('.').to_ascii_lowercase(),
                language.as_str().unwrap_or_default(),
            )
        })
        .collect::<Vec<_>>();
    let own = files
        .iter()
        .filter_map(|(extension, _)| own_language(extension))
        .collect::<BTreeSet<_>>();
    if !own.is_empty() {
        let approvals = own
            .iter()
            .map(|language| format!("`/lsp approve {language}`"))
            .collect::<Vec<_>>()
            .join(" and ");
        return format!(
            "{NOT_STARTED}. It has its own support for these files. Add an `[lsp]` table to config.toml, then run {approvals}"
        );
    }
    let entry = files
        .split_first()
        .and_then(|((extension, language), others)| {
            let entry = custom_entry(extension, language, definition)?;
            let others = others
                .iter()
                .map(|(extension, _)| extension.clone())
                .collect::<Vec<_>>();
            let same = if others.is_empty() {
                String::new()
            } else {
                format!(" (the same for {})", quoted(&others))
            };
            Some(format!(
                "To use this one, add {entry} to config.toml{same}, then run `/lsp approve {extension}`"
            ))
        });
    let entry = entry.unwrap_or_else(|| {
        "To use one, add it to config.toml under `[lsp.custom.<extension>]`".to_string()
    });
    format!("{NOT_STARTED}. {entry}")
}

fn custom_entry(extension: &str, language: &str, definition: &Value) -> Option<String> {
    let is_plain = |word: &str| {
        !word.is_empty()
            && word
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || "._+-=/".contains(ch))
    };
    let command = definition["command"].as_str()?;
    let args = definition["args"]
        .as_array()
        .into_iter()
        .flatten()
        .map(Value::as_str)
        .collect::<Option<Vec<_>>>()?;
    let all_plain = [extension, language, command]
        .iter()
        .chain(&args)
        .all(|word| is_plain(word));
    if !all_plain {
        return None;
    }
    let args = if args.is_empty() {
        String::new()
    } else {
        let args = args
            .iter()
            .map(|arg| format!("\"{arg}\""))
            .collect::<Vec<_>>();
        format!(", `args = [{}]`", args.join(", "))
    };
    Some(format!(
        "`[lsp.custom.{extension}]` with `command = \"{command}\"`{args} and `language_id = \"{language}\"`"
    ))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn each_language_server_says_how_to_use_it_in_codewhale() {
        for (definition, expected) in [
            (
                json!({"command": "gopls", "extensionToLanguage": {".go": "go"}}),
                "own support for these files. Add an `[lsp]` table to config.toml, then run `/lsp approve go`",
            ),
            (
                json!({"command": "clangd", "extensionToLanguage": {".c": "c", ".H": "cpp", ".cpp": "cpp"}}),
                "run `/lsp approve c` and `/lsp approve cpp`",
            ),
            (
                json!({"command": "kotlin-lsp", "args": ["--stdio"], "extensionToLanguage": {".kt": "kotlin", ".kts": "kotlin"}}),
                "add `[lsp.custom.kt]` with `command = \"kotlin-lsp\"`, `args = [\"--stdio\"]` and `language_id = \"kotlin\"` to config.toml (the same for `kts`), then run `/lsp approve kt`",
            ),
            (
                json!({"command": "${CLAUDE_PLUGIN_ROOT}/bin/server", "extensionToLanguage": {".zig": "zig"}}),
                "under `[lsp.custom.<extension>]`",
            ),
            (json!({"command": "x"}), "under `[lsp.custom.<extension>]`"),
        ] {
            let advice = advice(&definition);
            assert!(advice.starts_with(NOT_STARTED), "{advice}");
            assert!(advice.contains(expected), "{advice}");
        }
    }
}
