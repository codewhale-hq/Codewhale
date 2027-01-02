use std::collections::BTreeMap;
use std::path::Path;

use codewhale_config::hooks::ImportedHook;
use codewhale_execpolicy::matcher::compiled_glob;
use codewhale_plugins::import::matcher_accepts;
use serde_json::{Value, json};

use super::absolute;

const SETTINGS_WITHOUT_EFFECT: &[&str] = &["replace_all", "run_in_background", "timeout"];

type KeyPairs = &'static [(&'static str, &'static str)];

#[derive(Debug, Clone, Copy, PartialEq)]
enum Shape {
    Same,
    Renamed(KeyPairs),
    Edit,
    Patch,
}

const BASH: KeyPairs = &[("command", "command"), ("description", "description")];
const READ: KeyPairs = &[
    ("file_path", "path"),
    ("offset", "offset"),
    ("limit", "limit"),
    ("pages", "pages"),
];
const WRITE: KeyPairs = &[("file_path", "path"), ("content", "content")];
const GREP: KeyPairs = &[("pattern", "pattern"), ("path", "path")];
const GLOB: KeyPairs = &[("pattern", "query"), ("path", "path")];
const LS: KeyPairs = &[("path", "path")];

#[derive(Debug, Clone, PartialEq)]
pub(super) struct ForeignCall {
    pub(super) names: Vec<String>,
    pub(super) input: Option<Value>,
    original: Option<Value>,
    shape: Shape,
}

impl ForeignCall {
    fn new(names: &[&str], original: Option<&Value>, input: Option<Value>, shape: Shape) -> Self {
        Self {
            names: names.iter().map(ToString::to_string).collect(),
            input,
            original: original.cloned(),
            shape,
        }
    }

    fn same(names: &[&str], input: Option<&Value>) -> Self {
        Self::new(names, input, input.cloned(), Shape::Same)
    }

    fn renamed(name: &str, original: Option<&Value>, project: &Path, keys: KeyPairs) -> Self {
        let input = original.map(|original| {
            let entries = keys.iter().filter_map(|(foreign, native)| {
                let value = original.get(*native)?;
                let value = match value.as_str() {
                    Some(path) if *native == "path" => json!(shown(project, path)),
                    _ => value.clone(),
                };
                Some(((*foreign).to_string(), value))
            });
            Value::Object(entries.collect())
        });
        Self::new(&[name], original, input, Shape::Renamed(keys))
    }

    pub(super) fn accepted_by(mut self, hook: &ImportedHook, project: &Path) -> Option<Self> {
        self.names
            .retain(|name| matcher_accepts(hook.matcher.as_deref(), name));
        if let Some(rule) = hook.only_if.as_deref() {
            let (tool, pattern) = match rule.split_once('(') {
                Some((tool, pattern)) => (tool.trim(), pattern.trim_end().strip_suffix(')')),
                None => (rule.trim(), None),
            };
            self.names.retain(|name| name == tool);
            if pattern.is_some_and(|pattern| !self.fits(pattern.trim(), project)) {
                return None;
            }
        }
        (!self.names.is_empty()).then_some(self)
    }

    fn fits(&self, pattern: &str, project: &Path) -> bool {
        let Some(input) = &self.input else {
            return true;
        };
        if let Some(command) = input["command"].as_str() {
            return command_fits(command, pattern);
        }
        match input["file_path"].as_str().or(input["path"].as_str()) {
            Some(path) => path_fits(path, pattern, project),
            None => true,
        }
    }

    pub(super) fn response(&self, text: Option<&str>) -> Value {
        if self.names.iter().any(|name| name == "Bash") {
            return json!({"stdout": text, "stderr": "", "interrupted": false});
        }
        match self.input.as_ref().and_then(|input| input.get("file_path")) {
            Some(path) => json!({"filePath": path, "content": text}),
            None => json!({"content": text}),
        }
    }

    pub(super) fn native_input(&self, updated: &Value) -> Option<Value> {
        let keys = match self.shape {
            Shape::Same => return Some(updated.clone()),
            Shape::Patch => return None,
            Shape::Edit => &WRITE[..1],
            Shape::Renamed(keys) => keys,
        };
        let mut native = self.original.as_ref()?.as_object()?.clone();
        let before = self.input.as_ref()?.as_object()?;
        for (key, value) in updated.as_object()? {
            if before.get(key) == Some(value) || SETTINGS_WITHOUT_EFFECT.contains(&key.as_str()) {
                continue;
            }
            if let Some((_, native_key)) = keys.iter().find(|(foreign, _)| foreign == key) {
                native.insert((*native_key).to_string(), value.clone());
                continue;
            }
            let field = match (self.shape, key.as_str()) {
                (Shape::Edit, "old_string") => "oldText",
                (Shape::Edit, "new_string") => "newText",
                _ => return None,
            };
            let [edit] = native.get_mut("edits")?.as_array_mut()?.as_mut_slice() else {
                return None;
            };
            edit.as_object_mut()?
                .insert(field.to_string(), value.clone());
        }
        Some(Value::Object(native))
    }
}

fn shown(project: &Path, path: &str) -> String {
    absolute(project, path).to_string_lossy().into_owned()
}

fn path_fits(path: &str, pattern: &str, project: &Path) -> bool {
    let inside = Path::new(path)
        .strip_prefix(project)
        .map(|path| path.to_string_lossy().replace('\\', "/"))
        .unwrap_or_else(|_| path.to_string());
    let pattern = pattern
        .trim_start_matches("./")
        .trim_start_matches('/')
        .replace("**", "*");
    compiled_glob(&pattern).is_none_or(|glob| {
        [inside.as_str(), &format!("/{inside}"), path]
            .iter()
            .any(|path| glob.is_match(path))
    })
}

fn command_fits(command: &str, pattern: &str) -> bool {
    let pattern = pattern
        .strip_suffix(":*")
        .map_or_else(|| pattern.to_string(), |prefix| format!("{prefix}*"));
    let names_only_a_program = pattern
        .strip_suffix(" *")
        .is_some_and(|program| !program.contains([' ', '*']));
    if !names_only_a_program && command.contains(['$', '`']) {
        return true;
    }
    let Some(whole) = compiled_glob(&pattern) else {
        return true;
    };
    let bare = pattern.strip_suffix(" *").and_then(compiled_glob);
    command
        .split(['\n', ';', '|', '&', '(', ')', '`'])
        .map(without_assignments)
        .filter(|part| !part.is_empty())
        .any(|part| whole.is_match(part) || bare.as_ref().is_some_and(|bare| bare.is_match(part)))
}

fn without_assignments(command: &str) -> &str {
    let mut command = command.trim();
    while let Some((word, rest)) = command.split_once(char::is_whitespace) {
        let is_assignment = word.split_once('=').is_some_and(|(name, _)| {
            !name.is_empty()
                && name
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
        });
        if !is_assignment {
            break;
        }
        command = rest.trim_start();
    }
    command
}

pub(super) fn foreign_calls(tool: &str, input: Option<&Value>, project: &Path) -> Vec<ForeignCall> {
    let action = input
        .and_then(|input| input["action"].as_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let renamed = |name, keys| ForeignCall::renamed(name, input, project, keys);
    let call = match (tool, action.as_str()) {
        ("bash" | "Bash" | "exec_shell", _) => {
            let mut call = ForeignCall::same(&["Bash"], input);
            call.shape = Shape::Renamed(BASH);
            call
        }
        ("read" | "read_file", _) | ("File" | "file", "read") => renamed("Read", READ),
        ("write" | "write_file", _) | ("File" | "file", "write") => renamed("Write", WRITE),
        ("edit" | "edit_file" | "fim_edit", _) | ("File" | "file", "edit") => {
            edit_call(input, project)
        }
        ("apply_patch", _) | ("File" | "file", "patch") => return patch_calls(input, project),
        ("grep_files", _) | ("File" | "file", "search_content") => renamed("Grep", GREP),
        ("file_search", _) | ("File" | "file", "search_name") => renamed("Glob", GLOB),
        ("list_dir", _) | ("File" | "file", "list") => renamed("LS", LS),
        ("fetch_url", _) | ("Web" | "web", "fetch") => ForeignCall::same(&["WebFetch"], input),
        ("web_search", _) | ("Web" | "web", "search") => ForeignCall::same(&["WebSearch"], input),
        ("agent", _) => ForeignCall::same(&["Agent", "Task"], input),
        ("todo_write", _) => ForeignCall::same(&["TodoWrite"], input),
        _ => {
            let names = connector_names(tool);
            let names = names.iter().map(String::as_str).collect::<Vec<_>>();
            ForeignCall::same(&names, input)
        }
    };
    vec![call]
}

fn edit_call(input: Option<&Value>, project: &Path) -> ForeignCall {
    let translated = input.map(|input| {
        let text = |value: &Value| value.as_str().unwrap_or_default().to_string();
        let edits = match input["edits"].as_array() {
            Some(edits) => edits
                .iter()
                .map(|edit| (text(&edit["oldText"]), text(&edit["newText"])))
                .collect(),
            None => vec![(text(&input["search"]), text(&input["replace"]))],
        };
        edited(
            input["path"].as_str().map(|path| shown(project, path)),
            &edits,
        )
    });
    ForeignCall::new(&["Edit", "MultiEdit"], input, translated, Shape::Edit)
}

fn edited(path: Option<String>, edits: &[(String, String)]) -> Value {
    let joined =
        |pick: fn(&(String, String)) -> &str| edits.iter().map(pick).collect::<Vec<_>>().join("\n");
    json!({
        "file_path": path,
        "old_string": joined(|edit| &edit.0),
        "new_string": joined(|edit| &edit.1),
        "replace_all": false,
        "edits": edits
            .iter()
            .map(|(old, new)| json!({"old_string": old, "new_string": new}))
            .collect::<Vec<_>>(),
    })
}

fn patch_calls(input: Option<&Value>, project: &Path) -> Vec<ForeignCall> {
    let edit =
        |translated| ForeignCall::new(&["Edit", "MultiEdit"], input, translated, Shape::Patch);
    let Some(input) = input else {
        return vec![edit(None)];
    };
    let written = input["replace"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|file| {
            let translated = json!({
                "file_path": file["path"].as_str().map(|path| shown(project, path)),
                "content": file["content"],
            });
            ForeignCall::new(&["Write"], Some(input), Some(translated), Shape::Patch)
        });
    let named = input["path"].as_str();
    let changed = changed_files(input["patch"].as_str().unwrap_or_default(), named);
    let changed = changed.into_iter().map(|(path, (old, new))| {
        let lines = [(old.join("\n"), new.join("\n"))];
        edit(Some(edited(Some(shown(project, &path)), &lines)))
    });
    let mut calls = written.chain(changed).collect::<Vec<_>>();
    if calls.is_empty() {
        let path = named.map(|path| shown(project, path));
        calls.push(edit(Some(edited(path, &[]))));
    }
    calls
}

type ChangedLines<'a> = (Vec<&'a str>, Vec<&'a str>);

fn changed_files<'a>(patch: &'a str, named: Option<&str>) -> BTreeMap<String, ChangedLines<'a>> {
    let mut files = BTreeMap::<String, ChangedLines<'a>>::new();
    let mut current = named.map(str::to_string);
    let mut lines = patch.lines().peekable();
    while let Some(line) = lines.next() {
        let target = line
            .strip_prefix("--- ")
            .and_then(|source| Some((source, lines.peek()?.strip_prefix("+++ ")?)));
        if let Some((source, target)) = target {
            lines.next();
            let paths = [header_path(source), header_path(target)];
            let touched = match named {
                Some(named) => vec![named.to_string()],
                None => paths.into_iter().flatten().collect(),
            };
            current = touched.last().cloned();
            for path in touched {
                files.entry(path).or_default();
            }
            continue;
        }
        let Some(path) = &current else {
            continue;
        };
        if let Some(text) = line.strip_prefix('+') {
            files.entry(path.clone()).or_default().1.push(text);
        } else if let Some(text) = line.strip_prefix('-') {
            files.entry(path.clone()).or_default().0.push(text);
        }
    }
    files
}

fn header_path(header: &str) -> Option<String> {
    let path = header.split('\t').next().unwrap_or_default().trim();
    let path = path
        .strip_prefix("a/")
        .or_else(|| path.strip_prefix("b/"))
        .unwrap_or(path);
    (!path.is_empty() && path != "/dev/null").then(|| path.to_string())
}

fn connector_names(tool: &str) -> Vec<String> {
    let Some(rest) = tool.strip_prefix("mcp_") else {
        return vec![tool.to_string()];
    };
    let (prefix, rest) = match plugin_part(rest) {
        Some((plugin, rest)) => (format!("plugin_{plugin}_"), rest),
        None => (String::new(), rest),
    };
    rest.match_indices('_')
        .map(|(at, _)| (&rest[..at], &rest[at + 1..]))
        .filter(|(server, tool)| !server.is_empty() && !tool.is_empty())
        .map(|(server, tool)| format!("mcp__{prefix}{server}__{tool}"))
        .chain([tool.to_string()])
        .collect()
}

fn plugin_part(name: &str) -> Option<(&str, &str)> {
    let (length, rest) = name.strip_prefix("plugin-")?.split_once('-')?;
    let length = length.parse::<usize>().ok()?;
    let plugin = rest.get(..length)?;
    Some((plugin, rest.get(length..)?.strip_prefix('-')?))
}
