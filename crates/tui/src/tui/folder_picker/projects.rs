use std::collections::{BTreeMap, HashSet};
use std::fs::File;
use std::io::{BufRead, BufReader, ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::SystemTime;

use serde::Deserialize;
use serde::de::IgnoredAny;

pub(super) const MAX_TRANSCRIPTS: usize = 10_000;
pub(super) const MAX_HEAD_BYTES: u64 = 1024 * 1024;
const MAX_STATE_BYTES: u64 = 64 * 1024 * 1024;
pub(super) const MAX_HEAD_LINES: usize = 64;
pub(super) const CODEX_DEPTH: usize = 3;
pub(super) const CLAUDE_DEPTH: usize = 1;

#[derive(Debug, Clone, Default)]
pub(super) struct HistorySources {
    home: Option<PathBuf>,
    pub(super) codex: Option<PathBuf>,
    pub(super) claude: Option<PathBuf>,
    claude_state: Option<PathBuf>,
    pub(super) invalid: bool,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct FoundProjects {
    pub(super) paths: Vec<PathBuf>,
    pub(super) unreadable: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Tool {
    Codex,
    Claude,
}

impl Tool {
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Codex => "Codex",
            Self::Claude => "Claude Code",
        }
    }

    pub(super) fn recorded_folder(self, line: &[u8]) -> Option<PathBuf> {
        match self {
            Self::Codex => serde_json::from_slice::<CodexLine>(line)
                .ok()
                .filter(|line| matches!(line.kind.as_str(), "session_meta" | "turn_context"))
                .map(|line| line.payload.cwd),
            Self::Claude => serde_json::from_slice::<ClaudeLine>(line)
                .ok()
                .and_then(|line| line.cwd),
        }
    }
}

struct Transcript {
    tool: Tool,
    path: PathBuf,
    modified: SystemTime,
}

#[derive(Deserialize)]
struct ClaudeState {
    #[serde(default)]
    projects: BTreeMap<PathBuf, IgnoredAny>,
}

#[derive(Deserialize)]
struct ClaudeLine {
    cwd: Option<PathBuf>,
}

#[derive(Deserialize)]
struct CodexLine {
    #[serde(rename = "type")]
    kind: String,
    payload: CodexMeta,
}

#[derive(Deserialize)]
struct CodexMeta {
    cwd: PathBuf,
}

impl HistorySources {
    pub(super) fn in_home(home: Option<&Path>) -> Self {
        Self {
            home: home.map(Path::to_path_buf),
            codex: home.map(|home| home.join(".codex")),
            claude: home.map(|home| home.join(".claude")),
            claude_state: home.map(|home| home.join(".claude.json")),
            invalid: false,
        }
    }

    pub(super) fn from_env(home: Option<&Path>) -> Self {
        let mut sources = Self::in_home(home);
        match codewhale_paths::absolute_path_env("CODEX_HOME") {
            Ok(Some(dir)) => sources.codex = Some(dir),
            Ok(None) => {}
            Err(_) => {
                sources.codex = None;
                sources.invalid = true;
            }
        }
        match codewhale_paths::absolute_path_env("CLAUDE_CONFIG_DIR") {
            Ok(Some(dir)) => {
                sources.claude_state = Some(dir.join(".claude.json"));
                sources.claude = Some(dir);
            }
            Ok(None) => {}
            Err(_) => {
                sources.claude = None;
                sources.claude_state = None;
                sources.invalid = true;
            }
        }
        sources
    }

    pub(super) fn spawn<T: Send + 'static>(
        self,
        current: PathBuf,
        cancel: Arc<AtomicBool>,
        finish: impl FnOnce(FoundProjects) -> T + Send + 'static,
    ) -> std::io::Result<std::thread::JoinHandle<T>> {
        std::thread::Builder::new()
            .name("folder-projects".into())
            .spawn(move || {
                let mut found = FoundProjects {
                    unreadable: self.invalid,
                    ..FoundProjects::default()
                };
                let mut transcripts = Vec::new();
                let roots = [
                    (Tool::Codex, &self.codex, "sessions", CODEX_DEPTH),
                    (Tool::Codex, &self.codex, "archived_sessions", CODEX_DEPTH),
                    (Tool::Claude, &self.claude, "projects", CLAUDE_DEPTH),
                ];
                for (tool, root, name, depth) in roots {
                    let Some(root) = root else { continue };
                    let mut folders = vec![(root.join(name), depth)];
                    while let Some((dir, depth)) = folders.pop() {
                        if cancel.load(Ordering::Relaxed) {
                            return finish(found);
                        }
                        match std::fs::read_dir(&dir) {
                            Ok(entries) => {
                                found.unreadable |= !collect(
                                    tool,
                                    entries,
                                    depth,
                                    &cancel,
                                    &mut folders,
                                    &mut transcripts,
                                )
                            }
                            Err(error) => found.unreadable |= error.kind() != ErrorKind::NotFound,
                        }
                    }
                }
                transcripts.sort_by(|a, b| {
                    b.modified
                        .cmp(&a.modified)
                        .then_with(|| a.path.cmp(&b.path))
                });
                transcripts.truncate(MAX_TRANSCRIPTS);

                let home = self
                    .home
                    .as_ref()
                    .and_then(|home| Some((home.canonicalize().ok()?, home.clone())));
                let mut seen: HashSet<PathBuf> = current.canonicalize().into_iter().collect();
                let mut tried = HashSet::new();
                let add = |recorded: PathBuf, paths: &mut Vec<PathBuf>| {
                    if !recorded.is_absolute() || !tried.insert(recorded.clone()) {
                        return;
                    }
                    if let Ok(folder) = recorded.canonicalize()
                        && folder.is_dir()
                        && seen.insert(folder.clone())
                    {
                        let shown = plain_path(folder, home.as_ref());
                        if openable(&shown) {
                            paths.push(shown);
                        }
                    }
                };
                found.read_folders(transcripts, self.claude_state.as_deref(), &cancel, add);
                finish(found)
            })
    }
}

impl FoundProjects {
    fn read_folders(
        &mut self,
        transcripts: Vec<Transcript>,
        state: Option<&Path>,
        cancel: &AtomicBool,
        mut add: impl FnMut(PathBuf, &mut Vec<PathBuf>),
    ) {
        for transcript in transcripts {
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            match recorded_folder(&transcript) {
                Ok(Some(path)) => add(path, &mut self.paths),
                Ok(None) => {}
                Err(error) => self.unreadable |= error.kind() != ErrorKind::NotFound,
            }
        }
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        if let Some(path) = state {
            match claude_state_folders(path) {
                Ok(folders) => {
                    for folder in folders {
                        if cancel.load(Ordering::Relaxed) {
                            return;
                        }
                        add(folder, &mut self.paths);
                    }
                }
                Err(error) => self.unreadable |= error.kind() != ErrorKind::NotFound,
            }
        }
    }
}

fn collect(
    tool: Tool,
    entries: std::fs::ReadDir,
    depth: usize,
    cancel: &AtomicBool,
    folders: &mut Vec<(PathBuf, usize)>,
    out: &mut Vec<Transcript>,
) -> bool {
    let mut readable = true;
    for entry in entries {
        if cancel.load(Ordering::Relaxed) {
            return readable;
        }
        let Ok(entry) = entry else {
            readable = false;
            continue;
        };
        let Ok(kind) = entry.file_type() else {
            readable = false;
            continue;
        };
        let path = entry.path();
        if kind.is_dir() && depth > 0 {
            folders.push((path, depth - 1));
        } else if kind.is_file() && path.extension().is_some_and(|ext| ext == "jsonl") {
            out.push(Transcript {
                tool,
                path,
                modified: entry
                    .metadata()
                    .and_then(|metadata| metadata.modified())
                    .unwrap_or(SystemTime::UNIX_EPOCH),
            });
        }
    }
    readable
}

fn recorded_folder(transcript: &Transcript) -> std::io::Result<Option<PathBuf>> {
    let mut reader = BufReader::new(File::open(&transcript.path)?.take(MAX_HEAD_BYTES));
    let mut line = Vec::new();
    for _ in 0..MAX_HEAD_LINES {
        line.clear();
        if reader.read_until(b'\n', &mut line)? == 0 {
            break;
        }
        let folder = transcript.tool.recorded_folder(&line);
        if folder.is_some() {
            return Ok(folder);
        }
    }
    Ok(None)
}

fn claude_state_folders(path: &Path) -> std::io::Result<Vec<PathBuf>> {
    if !path.metadata()?.is_file() {
        return Err(ErrorKind::InvalidData.into());
    }
    let reader = BufReader::new(File::open(path)?.take(MAX_STATE_BYTES));
    let state: ClaudeState = serde_json::from_reader(reader)?;
    Ok(state.projects.into_keys().collect())
}

fn openable(path: &Path) -> bool {
    path.to_str()
        .is_some_and(|text| text.trim() == text && !text.chars().any(char::is_control))
}

fn plain_path(path: PathBuf, home: Option<&(PathBuf, PathBuf)>) -> PathBuf {
    if let Some((canonical, home)) = home
        && let Ok(rest) = path.strip_prefix(canonical)
    {
        return if rest.as_os_str().is_empty() {
            home.clone()
        } else {
            home.join(rest)
        };
    }
    if cfg!(windows)
        && let Some(rest) = path.to_str().and_then(|text| text.strip_prefix(r"\\?\"))
        && rest.as_bytes().get(1) == Some(&b':')
    {
        return PathBuf::from(rest);
    }
    path
}

#[cfg(test)]
#[path = "projects_tests.rs"]
mod tests;
