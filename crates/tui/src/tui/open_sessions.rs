pub(crate) mod idle_archive;

use std::path::{Path, PathBuf};

use codewhale_engine::session_manager::SessionManager;
use serde::{Deserialize, Serialize};

use crate::tui::agent_view::model::AgentViewMarks;
use crate::tui::app::App;

const MAX_OPEN: usize = 64;
const MAX_CLOSED: usize = 32;

pub(crate) fn board_id(session_id: &str) -> String {
    format!("session:{session_id}")
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct ClosedSession {
    id: String,
    #[serde(default)]
    position: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct StoredSessions {
    #[serde(default)]
    open: Vec<String>,
    #[serde(default)]
    closed: Vec<ClosedSession>,
    #[serde(default)]
    previous: Option<String>,
}

impl StoredSessions {
    fn is_closed(&self, id: &str) -> bool {
        self.closed.iter().any(|closed| closed.id == id)
    }

    fn open(&mut self, id: &str) {
        self.closed.retain(|closed| closed.id != id);
        if !self.open.iter().any(|open| open == id) {
            self.open.push(id.to_string());
            if self.open.len() > MAX_OPEN {
                self.open.remove(0);
            }
        }
    }

    fn close(&mut self, id: &str) {
        let position = self.open.iter().position(|open| open == id);
        self.open.retain(|open| open != id);
        self.closed.retain(|closed| closed.id != id);
        self.closed.push(ClosedSession {
            id: id.to_string(),
            position: position.unwrap_or(self.open.len()),
        });
        if self.closed.len() > MAX_CLOSED {
            self.closed.remove(0);
        }
    }

    fn reopen_last(&mut self, known: impl Fn(&str) -> bool) -> Option<String> {
        let index = self.closed.iter().rposition(|closed| known(&closed.id))?;
        let closed = self.closed.remove(index);
        self.open.retain(|open| *open != closed.id);
        let position = closed.position.min(self.open.len());
        self.open.insert(position, closed.id.clone());
        Some(closed.id)
    }

    fn swap(&mut self, first: &str, second: &str) -> bool {
        let position = |id: &str| self.open.iter().position(|open| open == id);
        let (Some(first), Some(second)) = (position(first), position(second)) else {
            return false;
        };
        self.open.swap(first, second);
        true
    }

    fn load(path: &Path) -> Self {
        let path = path.to_path_buf();
        std::thread::spawn(move || {
            let raw = match std::fs::read_to_string(&path) {
                Ok(raw) => raw,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    return Self::default();
                }
                Err(error) => {
                    tracing::warn!(path = %path.display(), %error, "open sessions unreadable");
                    return Self::default();
                }
            };
            serde_json::from_str(&raw).unwrap_or_else(|error| {
                tracing::warn!(path = %path.display(), %error, "open sessions invalid");
                Self::default()
            })
        })
        .join()
        .unwrap_or_default()
    }

    fn save(&self, path: &Path) {
        let json = match serde_json::to_vec_pretty(self) {
            Ok(json) => json,
            Err(error) => {
                tracing::warn!(%error, "could not encode open sessions");
                return;
            }
        };
        let destination = path.to_path_buf();
        let worker = std::thread::Builder::new()
            .name("save-open-sessions".into())
            .spawn(move || {
                if let Some(parent) = destination.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                codewhale_util::utils::write_atomic(&destination, &json)
            });
        let saved = worker.and_then(|handle| {
            handle
                .join()
                .unwrap_or_else(|_| Err(std::io::Error::other("open sessions writer panicked")))
        });
        if let Err(error) = saved {
            tracing::warn!(path = %path.display(), %error, "open sessions not saved");
        }
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct OpenSessions {
    stored: StoredSessions,
    path: Option<PathBuf>,
    marks: AgentViewMarks,
    current: Option<String>,
}

impl OpenSessions {
    pub(crate) fn default_path() -> Option<PathBuf> {
        codewhale_paths::codewhale_home()
            .ok()
            .flatten()
            .map(|home| home.join("open_sessions.json"))
    }

    pub(crate) fn load() -> Self {
        Self::at(
            Self::default_path(),
            AgentViewMarks::default_path()
                .as_deref()
                .map(AgentViewMarks::load)
                .unwrap_or_default(),
        )
    }

    pub(crate) fn at(path: Option<PathBuf>, marks: AgentViewMarks) -> Self {
        Self {
            stored: path
                .as_deref()
                .map(StoredSessions::load)
                .unwrap_or_default(),
            path,
            marks,
            current: None,
        }
    }

    pub(crate) fn is_active(&self) -> bool {
        self.path.is_some()
    }

    pub(crate) fn set_current(&mut self, id: Option<&str>) {
        self.current = id.map(str::to_string);
        self.include_current();
    }

    fn include_current(&mut self) {
        if let Some(current) = self.current.as_deref()
            && self.is_active()
            && !self.stored.is_closed(current)
        {
            self.stored.open(current);
        }
    }

    pub(crate) fn rank(&self, id: &str) -> Option<usize> {
        self.stored.open.iter().position(|open| open == id)
    }

    pub(crate) fn is_open(&self, id: &str) -> bool {
        self.rank(id).is_some()
    }

    pub(crate) fn previous(&self) -> Option<&str> {
        self.stored
            .previous
            .as_deref()
            .filter(|id| self.is_open(id) && self.current.as_deref() != Some(*id))
    }

    pub(crate) fn is_unread(&self, id: &str, updated_ts: i64) -> bool {
        self.current.as_deref() != Some(id)
            && self.marks.is_session_unread(&board_id(id), updated_ts)
    }

    fn update<T>(&mut self, change: impl FnOnce(&mut StoredSessions) -> T) -> T {
        if let Some(path) = self.path.as_deref() {
            self.stored = StoredSessions::load(path);
        }
        self.include_current();
        let result = change(&mut self.stored);
        if let Some(path) = self.path.as_deref() {
            self.stored.save(path);
        }
        result
    }

    pub(crate) fn open(&mut self, id: &str) {
        self.update(|stored| stored.open(id));
    }

    pub(crate) fn close(&mut self, id: &str) {
        self.update(|stored| stored.close(id));
    }

    pub(crate) fn reopen_last(&mut self, known: impl Fn(&str) -> bool) -> Option<String> {
        self.update(|stored| stored.reopen_last(known))
    }

    pub(crate) fn swap(&mut self, first: &str, second: &str) -> bool {
        self.update(|stored| stored.swap(first, second))
    }

    fn switched(&mut self, left: Option<&str>, entered: Option<&str>) {
        self.update(|stored| {
            if let Some(left) = left {
                if !stored.is_closed(left) {
                    stored.open(left);
                }
                stored.previous = Some(left.to_string());
            }
            if let Some(entered) = entered {
                stored.open(entered);
            }
        });
    }
}

pub(crate) fn is_saved(id: &str) -> bool {
    SessionManager::default_location()
        .is_ok_and(|manager| manager.sessions_dir().join(format!("{id}.json")).is_file())
}

pub(crate) fn note_switch(left: Option<&str>, entered: &str) {
    let left = left.filter(|id| *id != entered && is_saved(id));
    let entered = Some(entered).filter(|id| is_saved(id));
    if left.is_none() && entered.is_none() {
        return;
    }
    let mut sessions = OpenSessions::load();
    sessions.switched(left, entered);
    if let Some(path) = AgentViewMarks::default_path() {
        let now = chrono::Utc::now().timestamp();
        for id in left.into_iter().chain(entered) {
            sessions.marks.mark_id_seen(&board_id(id), now);
        }
        sessions.marks.save(&path);
    }
}

pub(crate) fn note_exit(app: &App) {
    if let Some(id) = app.current_session_id.as_deref()
        && is_saved(id)
    {
        let mut sessions = OpenSessions::load();
        sessions.switched(Some(id), None);
        if let Some(path) = AgentViewMarks::default_path() {
            sessions
                .marks
                .mark_id_seen(&board_id(id), chrono::Utc::now().timestamp());
            sessions.marks.save(&path);
        }
    }
}

#[cfg(test)]
mod tests;
