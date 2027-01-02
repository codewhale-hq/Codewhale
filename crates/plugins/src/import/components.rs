use std::collections::BTreeSet;
use std::fs;
use std::path::{Component, Path};

use serde_json::{Map, Value};

use super::language_servers::report_language_servers;
use super::{Bundle, is_empty_value, quoted};
use crate::manifest::{
    MAX_COMPONENT_PATHS, PluginPathSpec, looks_windows_absolute, resolve_contained_path,
};

const MAX_FOLDER_DEPTH: usize = codewhale_skill_install::skill_parse::MAX_DISCOVERY_DEPTH;
const MAX_VISITED_FOLDERS: usize = 1_024;
const AGENT_SETTINGS: &[&str] = &[
    "color",
    "description",
    "disallowedTools",
    "effort",
    "model",
    "name",
    "provider",
    "reasoning_effort",
    "tools",
];

pub(super) fn path_spec(mut paths: Vec<String>) -> Option<PluginPathSpec> {
    match paths.len() {
        0 => None,
        1 => Some(PluginPathSpec {
            path: paths.pop(),
            paths: Vec::new(),
        }),
        _ => Some(PluginPathSpec { path: None, paths }),
    }
}

pub(super) fn skills(
    bundle: &mut Bundle<'_>,
    declared: Option<Value>,
    scans_default_folder: bool,
) -> Option<PluginPathSpec> {
    let mut paths = PathList::new("skill folder");
    let has_folder = bundle.root.join("skills").is_dir();
    if scans_default_folder && has_folder {
        if holds_skill(bundle.root, "skills") {
            paths.add(bundle, "skills".to_string());
        } else if is_present(&bundle.root.join("skills")) {
            bundle.leave_out("skill folder `skills`", "it holds no SKILL.md");
        }
    }
    match declared.filter(|value| !is_empty_value(value)) {
        Some(declared) => {
            for raw in declared_paths(bundle, "skills", "skill folder", declared) {
                let Some(path) = contained_path(bundle, "skill folder", &raw) else {
                    continue;
                };
                if !bundle.root.join(&path).is_dir() {
                    bundle.leave_out(
                        format!("skill folder `{raw}`"),
                        "it is a file, and skills are folders that hold a SKILL.md",
                    );
                } else if !holds_skill(bundle.root, &path) {
                    bundle.leave_out(format!("skill folder `{raw}`"), "it holds no SKILL.md");
                } else {
                    paths.add(bundle, path);
                }
            }
        }
        None if bundle.root.join("SKILL.md").is_file() && !(scans_default_folder && has_folder) => {
            paths.add(bundle, ".".to_string());
        }
        None => {}
    }
    path_spec(paths.paths)
}

pub(super) fn commands(bundle: &mut Bundle<'_>, declared: Option<Value>) -> Option<PluginPathSpec> {
    match declared {
        Some(Value::Object(entries)) if !entries.is_empty() => {
            let mut paths = PathList::new("command");
            for (name, entry) in entries {
                if let Some(path) = named_command(bundle, &name, entry) {
                    paths.add(bundle, path);
                }
            }
            path_spec(paths.paths)
        }
        declared => markdown_files(bundle, "commands", "command", declared),
    }
}

pub(super) fn agents(bundle: &mut Bundle<'_>, declared: Option<Value>) -> Option<PluginPathSpec> {
    let agents = markdown_files(bundle, "agents", "agent", declared)?;
    report_agent_settings(bundle, &agents);
    Some(agents)
}

fn report_agent_settings(bundle: &mut Bundle<'_>, agents: &PluginPathSpec) {
    let mut ignored = BTreeSet::new();
    for path in agents.path.iter().chain(&agents.paths) {
        for file in markdown_files_in(bundle.root, path) {
            let Ok(Some(bytes)) = bundle.read_file(&file) else {
                continue;
            };
            let text = String::from_utf8_lossy(&bytes);
            let settings = header_keys(&text).filter(|key| {
                !AGENT_SETTINGS
                    .iter()
                    .any(|known| known.eq_ignore_ascii_case(key))
            });
            ignored.extend(settings.map(str::to_string));
        }
    }
    if !ignored.is_empty() {
        let ignored = ignored.into_iter().collect::<Vec<_>>();
        bundle.notice(
            "agents",
            format!("these settings have no effect: {}", quoted(&ignored)),
        );
    }
}

fn markdown_files_in(root: &Path, path: &str) -> Vec<String> {
    if root.join(path).is_file() {
        return vec![path.to_string()];
    }
    let mut files = fs::read_dir(root.join(path))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| is_markdown_file(&entry.path()))
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| !name.eq_ignore_ascii_case("readme.md"))
        .map(|name| format!("{path}/{name}"))
        .collect::<Vec<_>>();
    files.sort();
    files.truncate(MAX_COMPONENT_PATHS);
    files
}

fn header_keys(text: &str) -> impl Iterator<Item = &str> {
    let header = text
        .strip_prefix("---")
        .and_then(|text| text.split_once("\n---"))
        .map_or("", |(header, _)| header);
    header
        .lines()
        .filter_map(|line| line.split_once(':'))
        .map(|(key, _)| key)
        .filter(|key| {
            !key.is_empty()
                && key
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || "_-".contains(ch))
        })
}

fn named_command(bundle: &mut Bundle<'_>, name: &str, entry: Value) -> Option<String> {
    let part = format!("command `{name}`");
    let source = match entry {
        Value::String(source) => source,
        Value::Object(mut entry) => match entry.remove("source") {
            Some(Value::String(source)) => source,
            _ => {
                bundle.leave_out(
                    part,
                    "its text is written inside the manifest, and Codewhale reads commands from Markdown files only",
                );
                return None;
            }
        },
        _ => {
            bundle.leave_out(part, "it names no Markdown file");
            return None;
        }
    };
    let path = contained_path(bundle, "command", &source)?;
    if !is_markdown_file(&bundle.root.join(&path)) {
        bundle.leave_out(part, format!("`{source}` is not a Markdown file"));
        return None;
    }
    let runs_as = Path::new(&path)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or_default();
    if !runs_as.eq_ignore_ascii_case(name) {
        bundle.notice(
            part,
            format!("it runs as `/{}`, after its file", runs_as.to_lowercase()),
        );
    }
    Some(path)
}

fn markdown_files(
    bundle: &mut Bundle<'_>,
    folder: &str,
    kind: &'static str,
    declared: Option<Value>,
) -> Option<PluginPathSpec> {
    let mut paths = PathList::new(kind);
    let Some(declared) = declared.filter(|value| !is_empty_value(value)) else {
        if bundle.root.join(folder).is_dir() {
            for path in markdown_folders(bundle.root, folder) {
                paths.add(bundle, path);
            }
        }
        return path_spec(paths.paths);
    };
    for raw in declared_paths(bundle, folder, kind, declared) {
        let Some(path) = contained_path(bundle, kind, &raw) else {
            continue;
        };
        let target = bundle.root.join(&path);
        if target.is_dir() {
            let folders = markdown_folders(bundle.root, &path);
            if folders.is_empty() {
                bundle.leave_out(
                    format!("{kind} folder `{raw}`"),
                    "it holds no Markdown file",
                );
            }
            for path in folders {
                paths.add(bundle, path);
            }
        } else if is_markdown_file(&target) {
            paths.add(bundle, path);
        } else {
            bundle.leave_out(format!("{kind} `{raw}`"), "it is not a Markdown file");
        }
    }
    let unlisted = markdown_folders(bundle.root, folder)
        .into_iter()
        .filter(|path| !paths.covers_part_of(path))
        .collect::<Vec<_>>();
    if !unlisted.is_empty() {
        bundle.notice(
            format!("`{folder}/`"),
            format!("only what the manifest lists under `{folder}` is used"),
        );
    }
    path_spec(paths.paths)
}

struct PathList {
    kind: &'static str,
    paths: Vec<String>,
}

impl PathList {
    fn new(kind: &'static str) -> Self {
        Self {
            kind,
            paths: Vec::new(),
        }
    }

    fn add(&mut self, bundle: &mut Bundle<'_>, path: String) {
        if self.paths.contains(&path) {
            return;
        }
        if self.paths.len() == MAX_COMPONENT_PATHS {
            bundle.leave_out(
                format!("{} `{path}`", self.kind),
                format!("one plugin can list {MAX_COMPONENT_PATHS} of these"),
            );
            return;
        }
        self.paths.push(path);
    }

    fn covers_part_of(&self, folder: &str) -> bool {
        self.paths
            .iter()
            .any(|path| Path::new(path).starts_with(folder) || Path::new(folder).starts_with(path))
    }
}

fn declared_paths(
    bundle: &mut Bundle<'_>,
    field: &str,
    kind: &str,
    declared: Value,
) -> Vec<String> {
    let entries = match declared {
        Value::Array(entries) => entries,
        entry => vec![entry],
    };
    let mut paths = Vec::new();
    for (index, entry) in entries.into_iter().enumerate() {
        match entry {
            Value::String(path) if !path.trim().is_empty() => paths.push(path.trim().to_string()),
            _ => bundle.leave_out(
                format!("{kind} #{} in `{field}`", index + 1),
                "it is not a path",
            ),
        }
    }
    paths
}

pub(super) fn contained_path(bundle: &mut Bundle<'_>, kind: &str, raw: &str) -> Option<String> {
    let relative = relative_path(raw);
    match resolve_contained_path(bundle.root, &relative, kind) {
        Ok(_) => Some(relative),
        Err(_) => {
            let reason = if points_outside(raw) {
                "its path points outside the plugin"
            } else {
                "nothing usable is at that path in this package"
            };
            bundle.leave_out(format!("{kind} `{raw}`"), reason);
            None
        }
    }
}

fn relative_path(raw: &str) -> String {
    let mut relative = raw.trim();
    while let Some(rest) = relative.strip_prefix("./") {
        relative = rest.trim_start_matches('/');
    }
    let relative = relative.trim_end_matches('/');
    if relative.is_empty() && !raw.trim().starts_with('/') {
        ".".to_string()
    } else if relative.is_empty() {
        raw.trim().to_string()
    } else {
        relative.to_string()
    }
}

fn points_outside(raw: &str) -> bool {
    Path::new(raw).is_absolute()
        || looks_windows_absolute(raw)
        || raw.starts_with('~')
        || Path::new(raw)
            .components()
            .any(|component| matches!(component, Component::ParentDir))
}

fn is_markdown_file(path: &Path) -> bool {
    path.is_file() && path.extension().is_some_and(|extension| extension == "md")
}

fn is_hidden(name: &str) -> bool {
    name.starts_with('.')
}

fn child_folders(folder: &Path) -> Vec<String> {
    let mut names = fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| !is_hidden(name) && name != "node_modules")
        .collect::<Vec<_>>();
    names.sort();
    names
}

fn walk_folders(root: &Path, start: &str, mut visit: impl FnMut(&str, &Path) -> bool) {
    let mut pending = vec![(start.to_string(), 0)];
    let mut visited = 0;
    while let Some((relative, depth)) = pending.pop() {
        visited += 1;
        let folder = root.join(&relative);
        if visited > MAX_VISITED_FOLDERS || visit(&relative, &folder) {
            return;
        }
        if depth < MAX_FOLDER_DEPTH {
            for name in child_folders(&folder).into_iter().rev() {
                let child = if relative == "." {
                    name
                } else {
                    format!("{relative}/{name}")
                };
                pending.push((child, depth + 1));
            }
        }
    }
}

fn holds_skill(root: &Path, start: &str) -> bool {
    let mut found = false;
    walk_folders(root, start, |_, folder| {
        found = folder.join("SKILL.md").is_file();
        found
    });
    found
}

fn markdown_folders(root: &Path, start: &str) -> Vec<String> {
    let mut folders = Vec::new();
    if !root.join(start).is_dir() {
        return folders;
    }
    walk_folders(root, start, |relative, folder| {
        let holds_markdown = fs::read_dir(folder)
            .into_iter()
            .flatten()
            .flatten()
            .any(|entry| is_markdown_file(&entry.path()));
        if holds_markdown {
            folders.push(relative.to_string());
        }
        false
    });
    folders
}

pub(super) fn report_undeclared_folders(bundle: &mut Bundle<'_>) {
    for (folder, kind) in [("commands", "commands"), ("agents", "agents")] {
        if !markdown_folders(bundle.root, folder).is_empty() {
            bundle.leave_out(
                format!("{kind} in `{folder}/`"),
                format!("a `plugin.json` cannot list {kind}. They load when the package also has a `.claude-plugin/plugin.json`"),
            );
        }
    }
    if bundle.root.join("hooks/hooks.json").is_file() {
        bundle.leave_out(
            "hooks in `hooks/hooks.json`",
            "a `plugin.json` cannot list hooks. They load when the package also has a `.claude-plugin/plugin.json`",
        );
    }
    report_portable_hooks(bundle);
}

pub(super) fn report_portable_hooks(bundle: &mut Bundle<'_>) {
    if bundle.root.join("hooks.json").is_file() {
        bundle.leave_out(
            "hooks in `hooks.json`",
            "Codewhale runs hooks written for Claude in `hooks/hooks.json`, and this file uses another format",
        );
    }
}

struct UnsupportedPart {
    keys: &'static [&'static str],
    location: &'static str,
    name: &'static str,
    reason: &'static str,
}

const UNSUPPORTED_PARTS: &[UnsupportedPart] = &[
    UnsupportedPart {
        keys: &[],
        location: "bin",
        name: "command-line programs in `bin/`",
        reason: "Codewhale does not put a plugin's programs on the command path. A skill that calls one by name will not find it",
    },
    UnsupportedPart {
        keys: &["outputStyles"],
        location: "output-styles",
        name: "output styles",
        reason: "Codewhale has no output styles. Put the wording you want in AGENTS.md",
    },
    UnsupportedPart {
        keys: &["workflows"],
        location: "workflows",
        name: "workflows",
        reason: "Codewhale cannot run Claude workflow scripts",
    },
    UnsupportedPart {
        keys: &["themes"],
        location: "themes",
        name: "themes",
        reason: "Claude themes do not apply to Codewhale. Pick a theme with /theme",
    },
    UnsupportedPart {
        keys: &["monitors"],
        location: "monitors/monitors.json",
        name: "background monitors",
        reason: "Codewhale does not start background commands for a plugin. Run the command yourself if you need it",
    },
    UnsupportedPart {
        keys: &["settings"],
        location: "settings.json",
        name: "default settings",
        reason: "Codewhale does not let a plugin change its settings",
    },
];

pub(super) fn report_unsupported_parts(
    bundle: &mut Bundle<'_>,
    fields: &mut Map<String, Value>,
    is_claude: bool,
) {
    if let Some(Value::Object(experimental)) = fields.remove("experimental") {
        for (key, value) in experimental {
            if key != "evals" {
                fields.entry(key).or_insert(value);
            }
        }
    }
    for part in UNSUPPORTED_PARTS {
        let mut present = is_present(&bundle.root.join(part.location));
        for key in part.keys {
            present |= fields
                .remove(*key)
                .is_some_and(|value| !is_empty_value(&value));
        }
        if present {
            bundle.leave_out(part.name, part.reason);
        }
    }
    if is_present(&bundle.root.join("evals")) {
        bundle.notice(
            "`evals/`",
            "these are the author's own tests, and Codewhale does not run them",
        );
    }
    report_language_servers(bundle, fields.remove("lspServers"), is_claude);
    report_channels(bundle, fields);
    report_dependencies(bundle, fields);
}

fn is_present(path: &Path) -> bool {
    path.is_file()
        || fs::read_dir(path).is_ok_and(|entries| {
            entries
                .flatten()
                .any(|entry| !is_hidden(&entry.file_name().to_string_lossy()))
        })
}

fn report_channels(bundle: &mut Bundle<'_>, fields: &mut Map<String, Value>) {
    let Some(Value::Array(channels)) = fields.remove("channels") else {
        return;
    };
    let servers = channels
        .iter()
        .filter_map(|channel| channel.get("server").and_then(Value::as_str))
        .map(str::to_string)
        .collect::<Vec<_>>();
    if !channels.is_empty() {
        bundle.leave_out(
            if servers.is_empty() {
                "message channels".to_string()
            } else {
                format!("message channels ({})", quoted(&servers))
            },
            "messages that arrive there do not start a turn in Codewhale. The connector still answers when it is called",
        );
    }
}

fn report_dependencies(bundle: &mut Bundle<'_>, fields: &mut Map<String, Value>) {
    let Some(Value::Array(dependencies)) = fields.remove("dependencies") else {
        return;
    };
    let names = dependencies
        .iter()
        .filter_map(|dependency| {
            dependency
                .as_str()
                .or_else(|| dependency.get("name").and_then(Value::as_str))
        })
        .map(str::to_string)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>();
    if !names.is_empty() {
        bundle.notice(
            "other plugins",
            format!(
                "this one expects {}. Install what is missing yourself",
                quoted(&names)
            ),
        );
    }
}
