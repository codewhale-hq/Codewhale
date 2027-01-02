mod components;
mod connectors;
mod hooks;
mod language_servers;
mod metadata;
mod programs;
mod readers;
mod settings;
mod variables;

#[cfg(test)]
mod catalog_tests;
#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::io::Read as _;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use crate::manifest::{PluginManifest, bundle_file_digest, resolve_contained_path};

use codewhale_config::hooks::ImportedHook;

pub use connectors::check_endpoint_query;
pub(crate) use connectors::check_fixed_header;
pub use hooks::matcher_accepts;
pub(crate) use readers::{read_agent_plugin, read_claude_plugin, read_kimi_plugin};
pub use settings::PluginSetting;
pub use variables::{
    Folder, environment_names, fill_folders, fill_staged_text, folder_path, mentions_folder,
};
pub(crate) use variables::{check_environment_value, leaves_plugin_folders};

pub const RUNS_IN_A_SANDBOX: bool = cfg!(any(
    target_os = "macos",
    all(target_os = "linux", not(target_env = "ohos"))
));
const MAX_NOTES: usize = 64;
const MAX_LISTED_REASONS: usize = 6;
const MAX_PART_CHARS: usize = 160;
const MAX_REASON_CHARS: usize = 640;
const MAX_SIDE_FILE_BYTES: u64 = 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportNoteKind {
    LeftOut,
    SignIn,
    Notice,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportNote {
    pub kind: ImportNoteKind,
    pub part: String,
    pub reason: String,
}

impl ImportNote {
    pub(crate) fn new(kind: ImportNoteKind, part: &str, reason: &str) -> Self {
        Self {
            kind,
            part: shown(part, MAX_PART_CHARS),
            reason: sentence(&shown(reason, MAX_REASON_CHARS)),
        }
    }

    #[must_use]
    pub fn is_left_out(&self) -> bool {
        self.kind == ImportNoteKind::LeftOut
    }

    #[must_use]
    pub fn code(&self) -> &'static str {
        match self.kind {
            ImportNoteKind::LeftOut => PART_LEFT_OUT,
            ImportNoteKind::SignIn => CONNECTOR_SIGN_IN,
            ImportNoteKind::Notice => IMPORT_NOTICE,
        }
    }

    #[must_use]
    pub fn message(&self) -> String {
        match self.kind {
            ImportNoteKind::LeftOut => format!("Not used: {}. {}", self.part, self.reason),
            ImportNoteKind::SignIn | ImportNoteKind::Notice => {
                format!("{}: {}", self.part, self.reason)
            }
        }
    }
}

pub const PART_LEFT_OUT: &str = "part-left-out";
pub const CONNECTOR_SIGN_IN: &str = "connector-sign-in";
pub const IMPORT_NOTICE: &str = "import-notice";

#[must_use]
pub fn is_notice_code(code: &str) -> bool {
    matches!(code, PART_LEFT_OUT | CONNECTOR_SIGN_IN | IMPORT_NOTICE)
}

#[derive(Debug)]
pub(crate) struct ImportedPlugin {
    pub(crate) manifest: PluginManifest,
    pub(crate) hooks: Vec<ImportedHook>,
    pub(crate) settings: Vec<PluginSetting>,
    pub(crate) notes: Vec<ImportNote>,
    pub(crate) files: BTreeMap<PathBuf, String>,
    pub(crate) is_foreign: bool,
}

impl ImportedPlugin {
    pub(crate) fn native(manifest: PluginManifest) -> Self {
        Self {
            manifest,
            hooks: Vec::new(),
            settings: Vec::new(),
            notes: Vec::new(),
            files: BTreeMap::new(),
            is_foreign: false,
        }
    }
}

pub(crate) fn nothing_usable(notes: &[ImportNote]) -> Option<String> {
    let mut left_out = notes.iter().filter(|note| note.is_left_out());
    let listed = left_out
        .by_ref()
        .take(MAX_LISTED_REASONS)
        .map(|note| format!("{}: {}", note.part, note.reason))
        .collect::<Vec<_>>();
    if listed.is_empty() {
        return None;
    }
    let rest = left_out.count();
    let more = if rest > 0 {
        format!(" And {rest} more.")
    } else {
        String::new()
    };
    Some(format!(
        "nothing in this plugin can run in Codewhale. {}{more}",
        listed.join(" ")
    ))
}

struct Bundle<'a> {
    root: &'a Path,
    hooks: Vec<ImportedHook>,
    settings: Vec<PluginSetting>,
    notes: Vec<ImportNote>,
    unlisted: usize,
    files: BTreeMap<PathBuf, String>,
    is_foreign: bool,
}

impl<'a> Bundle<'a> {
    fn new(root: &'a Path) -> Self {
        Self {
            root,
            hooks: Vec::new(),
            settings: Vec::new(),
            notes: Vec::new(),
            unlisted: 0,
            files: BTreeMap::new(),
            is_foreign: true,
        }
    }

    fn note(&mut self, kind: ImportNoteKind, part: &str, reason: &str) {
        let note = ImportNote::new(kind, part, reason);
        if self.notes.contains(&note) {
            return;
        }
        if self.notes.len() >= MAX_NOTES {
            self.unlisted += 1;
            return;
        }
        self.notes.push(note);
    }

    fn leave_out(&mut self, part: impl AsRef<str>, reason: impl AsRef<str>) {
        self.note(ImportNoteKind::LeftOut, part.as_ref(), reason.as_ref());
    }

    fn notice(&mut self, part: impl AsRef<str>, reason: impl AsRef<str>) {
        self.note(ImportNoteKind::Notice, part.as_ref(), reason.as_ref());
    }

    fn read_file(&mut self, relative: &str) -> Result<Option<Vec<u8>>, String> {
        if !crate::registry::path_entry_exists(&self.root.join(relative))
            .map_err(|_| "it could not be inspected".to_owned())?
        {
            return Ok(None);
        }
        let path = resolve_contained_path(self.root, relative, "file")?;
        let file = codewhale_util::bundle_file::open_bundle_file(&path)
            .map_err(|error| format!("it could not be opened ({})", error.kind()))?;
        let mut bytes = Vec::new();
        file.take(MAX_SIDE_FILE_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|error| format!("it could not be read ({})", error.kind()))?;
        if bytes.len() as u64 > MAX_SIDE_FILE_BYTES {
            return Err("it is larger than one megabyte".to_string());
        }
        let relative = path
            .strip_prefix(self.root)
            .map_err(|_| "it is outside the plugin".to_string())?;
        self.files
            .insert(relative.to_path_buf(), bundle_file_digest(&bytes));
        Ok(Some(bytes))
    }

    fn read_json(&mut self, relative: &str) -> Result<Option<Value>, String> {
        let Some(bytes) = self.read_file(relative)? else {
            return Ok(None);
        };
        let text = std::str::from_utf8(&bytes).map_err(|_| "it is not UTF-8 text".to_string())?;
        parse_json(text).map(Some)
    }

    fn finish(mut self, manifest: PluginManifest) -> ImportedPlugin {
        if self.is_foreign {
            connectors::report_containment(&mut self, manifest.mcp_servers.as_ref());
        }
        if self.unlisted > 0 {
            self.notes.push(ImportNote {
                kind: ImportNoteKind::LeftOut,
                part: format!("{} more parts", self.unlisted),
                reason: "This plugin has more notes than Codewhale lists.".to_string(),
            });
        }
        ImportedPlugin {
            manifest,
            hooks: self.hooks,
            settings: self.settings,
            notes: self.notes,
            files: self.files,
            is_foreign: self.is_foreign,
        }
    }
}

fn parse_json(text: &str) -> Result<Value, String> {
    serde_json::from_str(text.strip_prefix('\u{feff}').unwrap_or(text)).map_err(|error| {
        format!(
            "it is not valid JSON (line {}, column {})",
            error.line(),
            error.column()
        )
    })
}

fn parse_manifest_object(text: &str, label: &str) -> Result<Map<String, Value>, String> {
    match parse_json(text).map_err(|error| format!("{label} cannot be read: {error}"))? {
        Value::Object(object) => Ok(object),
        _ => Err(format!("{label} must be a JSON object")),
    }
}

fn shown(value: &str, max_chars: usize) -> String {
    let mut shown = String::new();
    for (index, ch) in value.chars().enumerate() {
        if index == max_chars {
            shown.push('…');
            break;
        }
        shown.push(
            if ch.is_control() || codewhale_sanitize::sanitize::is_bidi_control(ch) {
                ' '
            } else {
                ch
            },
        );
    }
    shown
}

fn sentence(reason: &str) -> String {
    let mut chars = reason.trim().chars();
    let mut sentence = match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect::<String>(),
        None => return String::new(),
    };
    if !sentence.ends_with(['.', '!', '?']) {
        sentence.push('.');
    }
    sentence
}

fn quoted(values: &[String]) -> String {
    values
        .iter()
        .map(|value| format!("`{value}`"))
        .collect::<Vec<_>>()
        .join(", ")
}

fn is_empty_value(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::Array(items) => items.is_empty(),
        Value::Object(items) => items.is_empty(),
        Value::String(text) => text.trim().is_empty(),
        Value::Bool(_) | Value::Number(_) => false,
    }
}
