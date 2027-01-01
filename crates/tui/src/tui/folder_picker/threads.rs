use std::fs::File;
use std::io::{self, BufRead, BufReader, ErrorKind, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::SystemTime;

use codewhale_util::files::{WorkspaceFile, read_confined_dir_bounded};
use codewhale_util::workspace_dir::open_pinned_workspace_directory;
use serde_json::Value;

use super::projects::{
    CLAUDE_DEPTH, CODEX_DEPTH, HistorySources, MAX_HEAD_BYTES, MAX_HEAD_LINES, MAX_TRANSCRIPTS,
    Tool,
};

const MAX_THREADS: usize = 200;
const MAX_HISTORY_ENTRIES: usize = MAX_TRANSCRIPTS * 2;
const MAX_THREAD_BYTES: u64 = 4 * 1024 * 1024;
const MAX_MESSAGES: usize = 200;
const MAX_MESSAGE_CHARS: usize = 8_000;
const MAX_TITLE_CHARS: usize = 160;
const INJECTED: [&str; 15] = [
    "# AGENTS.md instructions",
    "<INSTRUCTIONS>",
    "<bash-input>",
    "<bash-stderr>",
    "<bash-stdout>",
    "<collaboration_mode>",
    "<command-",
    "<environment_context>",
    "<local-command-",
    "<permissions instructions>",
    "<skill>",
    "<system-reminder>",
    "<task-notification>",
    "<turn_aborted>",
    "<user_instructions>",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Thread {
    pub(super) tool: Tool,
    pub(super) title: String,
    pub(super) modified: SystemTime,
    base: PathBuf,
    relative: PathBuf,
    folder: Arc<FolderMatch>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct FoundThreads {
    pub(super) threads: Vec<Thread>,
    pub(super) partial: bool,
    pub(super) unreadable: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Speaker {
    User,
    Assistant,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Message {
    pub(super) speaker: Speaker,
    pub(super) text: String,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct ThreadText {
    pub(super) messages: Vec<Message>,
    pub(super) shortened: bool,
    pub(super) unreadable: bool,
}

struct Recorded {
    speaker: Speaker,
    event: bool,
    text: String,
}

struct Scan<'a> {
    cancel: &'a AtomicBool,
    entries_left: usize,
    files_left: usize,
}

#[derive(Debug, PartialEq, Eq)]
struct FolderMatch {
    folder: PathBuf,
    canonical: Option<PathBuf>,
}

impl FolderMatch {
    fn new(folder: &Path) -> Self {
        Self {
            folder: folder.to_path_buf(),
            canonical: open_pinned_workspace_directory(folder)
                .ok()
                .map(|(path, _)| path),
        }
    }

    fn accepts(&self, recorded: &Path) -> bool {
        recorded.is_absolute()
            && (recorded == self.folder || self.canonical.as_deref() == Some(recorded))
    }
}

impl HistorySources {
    pub(super) fn threads_in(&self, folder: &Path, cancel: &AtomicBool) -> FoundThreads {
        let mut found = FoundThreads {
            unreadable: self.invalid,
            ..FoundThreads::default()
        };
        if cancel.load(Ordering::Relaxed) {
            return found;
        }
        let folder = Arc::new(FolderMatch::new(folder));
        let mut scan = Scan {
            cancel,
            entries_left: MAX_HISTORY_ENTRIES,
            files_left: MAX_TRANSCRIPTS,
        };
        let roots = [
            (Tool::Codex, &self.codex, "sessions", CODEX_DEPTH),
            (Tool::Codex, &self.codex, "archived_sessions", CODEX_DEPTH),
            (Tool::Claude, &self.claude, "projects", CLAUDE_DEPTH),
        ];
        for (tool, root, name, depth) in roots {
            if cancel.load(Ordering::Relaxed) {
                return found;
            }
            let Some(root) = root else {
                continue;
            };
            let (Some(parent), Some(root)) = (root.parent(), root.file_name()) else {
                found.unreadable = true;
                continue;
            };
            let (base, _directory) = match open_pinned_workspace_directory(parent) {
                Ok(opened) => opened,
                Err(error) => {
                    found.unreadable |= error
                        .downcast_ref::<io::Error>()
                        .is_none_or(|e| e.kind() != ErrorKind::NotFound);
                    continue;
                }
            };
            let mut files = Vec::new();
            list(
                &base,
                &Path::new(root).join(name),
                depth,
                &mut scan,
                &mut files,
                &mut found,
            );
            for relative in files {
                if cancel.load(Ordering::Relaxed) {
                    return found;
                }
                let listed = open(&base, &relative)
                    .and_then(|file| summary(tool, &file, &relative, &folder, cancel));
                match listed {
                    Ok(Some((title, modified))) => found.threads.push(Thread {
                        tool,
                        title,
                        modified,
                        base: base.clone(),
                        relative,
                        folder: Arc::clone(&folder),
                    }),
                    Ok(None) => {}
                    Err(error) => found.unreadable |= error.kind() != ErrorKind::NotFound,
                }
            }
        }
        found.threads.sort_by(|a, b| {
            b.modified
                .cmp(&a.modified)
                .then_with(|| a.relative.cmp(&b.relative))
        });
        found.partial |= found.threads.len() > MAX_THREADS;
        found.threads.truncate(MAX_THREADS);
        found
    }
}

impl Thread {
    pub(super) fn read(&self, cancel: &AtomicBool) -> ThreadText {
        self.load(cancel).unwrap_or_else(|error| {
            tracing::debug!(kind = ?error.kind(), "conversation preview could not be read");
            ThreadText {
                unreadable: true,
                ..ThreadText::default()
            }
        })
    }

    fn load(&self, cancel: &AtomicBool) -> io::Result<ThreadText> {
        if cancel.load(Ordering::Relaxed) {
            return Ok(ThreadText::default());
        }
        let mut file = open(&self.base, &self.relative)?;
        let selected = summary(self.tool, &file, &self.relative, &self.folder, cancel)?;
        if cancel.load(Ordering::Relaxed) {
            return Ok(ThreadText::default());
        }
        if selected.is_none_or(|(title, _)| title != self.title) {
            return Err(ErrorKind::InvalidData.into());
        }
        let start = file.metadata()?.len().saturating_sub(MAX_THREAD_BYTES);
        file.seek(SeekFrom::Start(start))?;
        let mut bytes = Vec::new();
        let mut input = file.take(MAX_THREAD_BYTES);
        let mut chunk = [0; 16 * 1024];
        while !cancel.load(Ordering::Relaxed) {
            let length = input.read(&mut chunk)?;
            if length == 0 {
                break;
            }
            bytes.extend_from_slice(&chunk[..length]);
        }
        if cancel.load(Ordering::Relaxed) {
            return Ok(ThreadText::default());
        }
        let mut text = ThreadText {
            shortened: start > 0,
            ..ThreadText::default()
        };
        let mut recorded: Vec<Recorded> = Vec::new();
        for (index, line) in bytes.split_inclusive(|byte| *byte == b'\n').enumerate() {
            if cancel.load(Ordering::Relaxed) {
                return Ok(ThreadText::default());
            }
            if index == 0 && start > 0 || line.trim_ascii().is_empty() {
                continue;
            }
            match serde_json::from_slice::<Value>(line) {
                Ok(line) => recorded.extend(message(self.tool, &line)),
                Err(_) => text.unreadable |= line.ends_with(b"\n"),
            }
        }
        for speaker in [Speaker::User, Speaker::Assistant] {
            if recorded
                .iter()
                .any(|message| message.speaker == speaker && message.event)
            {
                recorded.retain(|message| message.speaker != speaker || message.event);
            }
        }
        let skipped = recorded.len().saturating_sub(MAX_MESSAGES);
        text.shortened |= skipped > 0;
        for message in recorded.into_iter().skip(skipped) {
            if cancel.load(Ordering::Relaxed) {
                return Ok(ThreadText::default());
            }
            let (shown, cut) = clean(&message.text, MAX_MESSAGE_CHARS);
            text.shortened |= cut;
            if !shown.is_empty() {
                text.messages.push(Message {
                    speaker: message.speaker,
                    text: shown,
                });
            }
        }
        Ok(text)
    }
}

fn open(base: &Path, relative: &Path) -> io::Result<File> {
    WorkspaceFile::open_resolved_root(base, relative, false)?.open_file_shared()
}

fn list(
    base: &Path,
    relative: &Path,
    depth: usize,
    scan: &mut Scan<'_>,
    files: &mut Vec<PathBuf>,
    found: &mut FoundThreads,
) {
    if scan.files_left == 0 || scan.entries_left == 0 {
        found.partial = true;
        return;
    }
    let cancelled = || scan.cancel.load(Ordering::Relaxed);
    let (mut entries, partial) = match read_confined_dir_bounded(
        base,
        Some(relative),
        scan.entries_left.min(MAX_TRANSCRIPTS),
        cancelled,
    ) {
        Ok(listing) => listing,
        Err(error) => {
            found.unreadable |= !cancelled() && error.kind() != ErrorKind::NotFound;
            return;
        }
    };
    scan.entries_left -= entries.len();
    found.partial |= partial;
    entries.sort_by(|a, b| b.name.cmp(&a.name));
    for entry in entries {
        if scan.cancel.load(Ordering::Relaxed) {
            return;
        }
        if scan.files_left == 0 {
            found.partial = true;
            return;
        }
        let path = relative.join(&entry.name);
        if entry.is_dir {
            if depth > 0 {
                list(base, &path, depth - 1, scan, files, found);
            }
        } else if path.extension().is_some_and(|ext| ext == "jsonl") {
            scan.files_left -= 1;
            files.push(path);
        }
    }
}

fn summary(
    tool: Tool,
    file: &File,
    relative: &Path,
    folder: &FolderMatch,
    cancel: &AtomicBool,
) -> io::Result<Option<(String, SystemTime)>> {
    let modified = file.metadata()?.modified()?;
    let mut reader = BufReader::new(file.take(MAX_HEAD_BYTES));
    let mut line = Vec::new();
    let mut matched = false;
    let mut title = None;
    for _ in 0..MAX_HEAD_LINES {
        if cancel.load(Ordering::Relaxed) {
            return Ok(None);
        }
        line.clear();
        if reader.read_until(b'\n', &mut line)? == 0 {
            break;
        }
        if !matched {
            let Some(recorded) = tool.recorded_folder(&line) else {
                continue;
            };
            if !folder.accepts(&recorded) {
                return Ok(None);
            }
            matched = true;
        }
        let Ok(value) = serde_json::from_slice::<Value>(&line) else {
            continue;
        };
        if matches!(tool, Tool::Claude) && flagged(&value, "isSidechain") {
            return Ok(None);
        }
        let Some(message) =
            message(tool, &value).filter(|message| message.speaker == Speaker::User)
        else {
            continue;
        };
        if message.event {
            title = Some(message.text);
            break;
        }
        title.get_or_insert(message.text);
    }
    if !matched {
        return Ok(None);
    }
    let title = title
        .map(|title| one_line(&title))
        .filter(|title| !title.is_empty())
        .unwrap_or_else(|| one_line(&relative.file_stem().unwrap_or_default().to_string_lossy()));
    Ok(Some((title, modified)))
}

fn flagged(line: &Value, name: &str) -> bool {
    line.get(name).and_then(Value::as_bool).unwrap_or_default()
}

fn speaker(role: Option<&Value>) -> Option<Speaker> {
    match role?.as_str()? {
        "user" => Some(Speaker::User),
        "assistant" => Some(Speaker::Assistant),
        _ => None,
    }
}

fn message(tool: Tool, line: &Value) -> Option<Recorded> {
    let kind = line.get("type")?.as_str()?;
    let (speaker, event, content) = match tool {
        Tool::Claude => {
            if ["isMeta", "isSidechain", "isCompactSummary"]
                .iter()
                .any(|name| flagged(line, name))
            {
                return None;
            }
            (
                speaker(line.get("type"))?,
                true,
                line.get("message")?.get("content")?,
            )
        }
        Tool::Codex => {
            let payload = line.get("payload")?;
            match (kind, payload.get("type")?.as_str()?) {
                ("event_msg", "user_message") => (Speaker::User, true, payload.get("message")?),
                ("event_msg", "agent_message") => {
                    (Speaker::Assistant, true, payload.get("message")?)
                }
                ("response_item", "message") => (
                    speaker(payload.get("role"))?,
                    false,
                    payload.get("content")?,
                ),
                _ => return None,
            }
        }
    };
    let parts: Vec<&str> = match content {
        Value::String(text) => vec![text],
        Value::Array(parts) => parts
            .iter()
            .filter(|part| {
                part.get("type")
                    .and_then(Value::as_str)
                    .is_some_and(|kind| matches!(kind, "text" | "input_text" | "output_text"))
            })
            .filter_map(|part| part.get("text")?.as_str())
            .collect(),
        _ => return None,
    };
    let text = parts
        .into_iter()
        .filter(|text| !text.trim().is_empty())
        .filter(|text| speaker != Speaker::User || !injected(text))
        .collect::<Vec<_>>()
        .join("\n");
    (!text.is_empty()).then_some(Recorded {
        speaker,
        event,
        text,
    })
}

fn injected(text: &str) -> bool {
    let text = text.trim_start();
    INJECTED.iter().any(|prefix| text.starts_with(prefix))
}

fn clean(raw: &str, limit: usize) -> (String, bool) {
    let end = raw
        .char_indices()
        .nth(limit * 2)
        .map_or(raw.len(), |(at, _)| at);
    let mut text = String::new();
    codewhale_sanitize::sanitize::strip_ansi_into(&raw[..end], &mut text);
    let text = text
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace('\t', "    ");
    let text = codewhale_sanitize::redact::redact_secrets(&text);
    let text = codewhale_sanitize::sanitize::escape_hidden_chars(&text);
    let text = text.trim();
    match text.char_indices().nth(limit) {
        Some((at, _)) => (format!("{}…", &text[..at]), true),
        None => (text.to_string(), end < raw.len()),
    }
}

fn one_line(raw: &str) -> String {
    clean(raw, MAX_TITLE_CHARS)
        .0
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
#[path = "threads_tests.rs"]
mod tests;
