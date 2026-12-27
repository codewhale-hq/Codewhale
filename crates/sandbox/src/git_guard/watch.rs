use super::access::Access;
use super::{
    Path, PathBuf, common_dir_of, exists, folders, fs, git_dir_at, linked_work_tree, lock,
    says_gone, settings, shown, survey,
};
use crate::policy::WritableRoot;
use std::collections::{BTreeMap, BTreeSet};
use std::io::ErrorKind;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError, Weak};
use std::time::Duration;

const SWEEP_INTERVAL: Duration = Duration::from_millis(100);
const LINKED_LIMIT: usize = 256;

/// Git metadata the sandbox cannot hold in place by itself, checked while a
/// command runs and once more when it ends.
#[derive(Debug)]
pub(crate) struct GitWatch {
    held: Arc<Held>,
    sweeper: Option<std::thread::JoinHandle<()>>,
    surveys: Vec<survey::Shared>,
    repositories: Vec<Repository>,
    told: BTreeSet<String>,
}

#[derive(Debug)]
struct Held {
    entries: Vec<Entry>,
    access: Access,
    undone: Mutex<BTreeMap<PathBuf, Undone>>,
    stopped: Mutex<bool>,
    stop: Condvar,
    is_over: AtomicBool,
}

#[derive(Debug)]
struct Entry {
    path: PathBuf,
    original: Original,
}

#[derive(Debug, PartialEq, Eq)]
enum Original {
    Absent,
    Link(PathBuf),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Undone {
    Moved(PathBuf),
    LinkRestored,
    Failed(String),
    Unseen(String),
}

#[derive(Debug)]
struct Repository {
    work_tree: PathBuf,
    git_dir: Option<PathBuf>,
    had_head: bool,
    linked: Vec<(PathBuf, PathBuf)>,
}

/// The checks of commands that still run. An entry one of them must keep away
/// is not taken for an original by the next command.
static RUNNING: Mutex<Vec<Weak<Held>>> = Mutex::new(Vec::new());

/// Two commands can watch the same entry; only one may undo it at a time.
static UNDOING: Mutex<()> = Mutex::new(());

fn running() -> Vec<Arc<Held>> {
    let mut running = lock(&RUNNING);
    running.retain(|held| held.strong_count() > 0);
    running
        .iter()
        .filter_map(Weak::upgrade)
        .filter(|held| !held.is_over.load(Ordering::SeqCst))
        .collect()
}

/// Undo what running commands planted before the next command starts.
#[cfg(target_os = "linux")]
pub(super) fn settle_running() {
    for held in running() {
        held.sweep();
    }
}

impl GitWatch {
    pub(crate) fn start(roots: &[WritableRoot], workspaces: &[PathBuf]) -> Option<Self> {
        let entries = if cfg!(target_os = "linux") {
            unmountable(roots)
        } else {
            Vec::new()
        };
        let workspaces: BTreeSet<PathBuf> = workspaces
            .iter()
            .map(|root| crate::policy::canonical_or_self(root))
            .collect();
        let access = Access::of(
            roots
                .iter()
                .flat_map(|root| std::iter::once(&root.root).chain(&root.git.pinned))
                .chain(&workspaces)
                .map(PathBuf::as_path),
        );
        let surveys = workspaces.iter().map(|root| survey::of(root)).collect();
        let repositories: Vec<Repository> = workspaces.into_iter().map(Repository::new).collect();
        if entries.is_empty() && repositories.is_empty() {
            return None;
        }
        let held = Arc::new(Held {
            entries,
            access,
            undone: Mutex::new(BTreeMap::new()),
            stopped: Mutex::new(false),
            stop: Condvar::new(),
            is_over: AtomicBool::new(false),
        });
        if !held.entries.is_empty() {
            lock(&RUNNING).push(Arc::downgrade(&held));
        }
        let sweeper = (!held.entries.is_empty())
            .then(|| {
                let held = Arc::clone(&held);
                std::thread::Builder::new()
                    .name("git-watch".to_string())
                    .spawn(move || held.sweep_until_stopped())
                    .ok()
            })
            .flatten();
        Some(Self {
            held,
            sweeper,
            surveys,
            repositories,
            told: BTreeSet::new(),
        })
    }

    pub(crate) fn finish(mut self) -> Vec<String> {
        self.stop();
        let notices = self.check();
        self.held.retire();
        notices
    }

    /// For a command whose own output nobody reads any more. The next command
    /// in the same workspace says what happened.
    pub(crate) fn abandon(mut self) -> Vec<String> {
        self.stop();
        let notices = self.check();
        self.held.retire();
        if let Some(survey) = self.surveys.first() {
            lock(survey).pass_on(&notices);
        }
        notices
    }

    /// What happened since the last check. The command may still be running.
    pub(crate) fn check(&mut self) -> Vec<String> {
        self.held.sweep();
        let mut notices: Vec<String> = self
            .held
            .access
            .look_again()
            .into_iter()
            .map(|(folder, is_open)| access_notice(&folder, is_open))
            .collect();
        notices.extend(
            lock(&self.held.undone)
                .iter()
                .map(|(path, undone)| undone.notice(path)),
        );
        for repository in &self.repositories {
            notices.extend(repository.notices());
        }
        notices.retain(|notice| self.told.insert(notice.clone()));
        let surveyed: BTreeSet<String> = self
            .surveys
            .iter()
            .flat_map(|survey| lock(survey).check())
            .collect();
        notices.extend(surveyed);
        notices
    }

    fn stop(&mut self) {
        *lock(&self.held.stopped) = true;
        self.held.stop.notify_all();
        if let Some(sweeper) = self.sweeper.take() {
            let _ = sweeper.join();
        }
    }
}

impl Drop for GitWatch {
    fn drop(&mut self) {
        self.stop();
        self.held.sweep();
        self.held.retire();
    }
}

impl Held {
    fn sweep_until_stopped(&self) {
        let mut stopped = lock(&self.stopped);
        while !*stopped {
            self.sweep();
            stopped = self
                .stop
                .wait_timeout(stopped, SWEEP_INTERVAL)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    fn retire(&self) {
        let _undoing = lock(&UNDOING);
        self.is_over.store(true, Ordering::SeqCst);
    }

    fn sweep(&self) {
        let _undoing = lock(&UNDOING);
        if self.is_over.load(Ordering::SeqCst) {
            return;
        }
        for entry in &self.entries {
            match entry.restore(&self.access) {
                Some(undone) => {
                    lock(&self.undone).insert(entry.path.clone(), undone);
                }
                None => lock(&self.undone).retain(|path, undone| {
                    *path != entry.path || !matches!(undone, Undone::Failed(_) | Undone::Unseen(_))
                }),
            }
        }
    }
}

impl Undone {
    fn notice(&self, path: &Path) -> String {
        let path = shown(path);
        let subject = format!("{path}, which decides what Git loads outside the sandbox");
        match self {
            Self::Moved(saved) => format!(
                "{subject}, appeared while a command was running. Codewhale moved it to {}. If you made it yourself, move it back when no sandboxed command is running.",
                shown(saved)
            ),
            Self::LinkRestored => {
                format!("{subject}, changed while a command was running. Codewhale put it back.")
            }
            Self::Failed(error) => format!(
                "{subject}, changed while a command was running, and Codewhale could not undo that ({error}). Do not run Git here until you have checked that file."
            ),
            Self::Unseen(error) => format!(
                "{subject}, could not be checked while a command was running ({error}). Do not run Git here until you have checked that file."
            ),
        }
    }
}

fn unmountable(roots: &[WritableRoot]) -> Vec<Entry> {
    let mut entries: Vec<Entry> = Vec::new();
    let mut known = BTreeSet::new();
    let running = running();
    let kept_away: BTreeSet<&PathBuf> = running
        .iter()
        .flat_map(|held| &held.entries)
        .filter(|entry| entry.original == Original::Absent)
        .map(|entry| &entry.path)
        .collect();
    for root in roots {
        let settled = root
            .git
            .absent
            .iter()
            .map(|path| (path, Original::Absent))
            .chain(
                root.git
                    .links
                    .iter()
                    .map(|(path, target)| (path, Original::Link(target.clone()))),
            );
        for (path, original) in settled {
            if known.insert(path) {
                entries.push(Entry {
                    path: path.clone(),
                    original,
                });
            }
        }
        for path in &root.git.read_only {
            let original = match fs::symlink_metadata(path) {
                Ok(metadata) if metadata.file_type().is_symlink() => match fs::read_link(path) {
                    Ok(target) => Original::Link(target),
                    Err(_) => continue,
                },
                Ok(_) if kept_away.contains(path) => Original::Absent,
                Err(error) if says_gone(&error) => Original::Absent,
                Ok(_) | Err(_) => continue,
            };
            if known.insert(path) {
                entries.push(Entry {
                    path: path.clone(),
                    original,
                });
            }
        }
    }
    entries
}

impl Entry {
    fn restore(&self, access: &Access) -> Option<Undone> {
        match self.attempt(false) {
            Err(error) if error.kind() == ErrorKind::PermissionDenied => {
                access.reopen(&self.path);
                self.attempt(true)
            }
            other => other,
        }
        .unwrap_or_else(|error| Some(Undone::Failed(error.to_string())))
    }

    fn attempt(&self, is_last_try: bool) -> std::io::Result<Option<Undone>> {
        let mut undone = None;
        match fs::symlink_metadata(&self.path) {
            Ok(metadata) => {
                if let Original::Link(target) = &self.original
                    && metadata.file_type().is_symlink()
                    && fs::read_link(&self.path)? == *target
                {
                    return Ok(None);
                }
                if self.original == Original::Absent && settings::is_harmless(&self.path) {
                    return Ok(None);
                }
                let mut saved = self.path.as_os_str().to_os_string();
                saved.push(format!(".blocked-{}", uuid::Uuid::new_v4().simple()));
                let saved = PathBuf::from(saved);
                fs::rename(&self.path, &saved)?;
                undone = Some(Undone::Moved(saved));
            }
            Err(error) if says_gone(&error) => {}
            Err(error) if error.kind() == ErrorKind::PermissionDenied && !is_last_try => {
                return Err(error);
            }
            Err(error) => return Ok(Some(Undone::Unseen(error.to_string()))),
        }
        if let Original::Link(target) = &self.original {
            std::os::unix::fs::symlink(target, &self.path)?;
            undone = Some(undone.unwrap_or(Undone::LinkRestored));
        }
        Ok(undone)
    }
}

impl Repository {
    fn new(work_tree: PathBuf) -> Self {
        let git_dir = git_dir_at(&work_tree);
        let linked = git_dir
            .as_deref()
            .map(|git_dir| common_dir_of(git_dir).unwrap_or_else(|| git_dir.to_path_buf()))
            .map(|common| folders(&common.join("worktrees")))
            .unwrap_or_default()
            .into_iter()
            .take(LINKED_LIMIT)
            .filter_map(|linked| {
                let folder = linked_work_tree(&linked)?;
                (!is_empty(&folder)).then_some((linked, folder))
            })
            .collect();
        Self {
            work_tree,
            had_head: git_dir
                .as_deref()
                .is_some_and(|git_dir| exists(&git_dir.join("HEAD"))),
            git_dir,
            linked,
        }
    }

    fn notices(&self) -> Vec<String> {
        let mut notices = Vec::new();
        let Some(git_dir) = &self.git_dir else {
            return notices;
        };
        if self.had_head && !exists(&git_dir.join("HEAD")) {
            notices.push(format!(
                "The command left the Git repository at {} without its HEAD file, so Git cannot use it.",
                shown(&self.work_tree)
            ));
        }
        notices.extend(
            self.linked
                .iter()
                .filter(|(linked, folder)| exists(linked) && is_empty(folder))
                .map(|(_, folder)| {
                    format!(
                        "The files of the Git worktree at {} are gone, but Git still lists it. Finish with `git worktree remove --force` or `git worktree prune`, which need approval to run outside the sandbox.",
                        shown(folder)
                    )
                }),
        );
        notices
    }
}

fn is_empty(work_tree: &Path) -> bool {
    match fs::read_dir(work_tree) {
        Ok(entries) => entries.flatten().all(|entry| entry.file_name() == ".git"),
        Err(error) => says_gone(&error),
    }
}

fn access_notice(folder: &Path, is_open: bool) -> String {
    let folder = shown(folder);
    if is_open {
        format!(
            "The permissions of {folder} changed while a command was running. Codewhale gave you access again."
        )
    } else {
        format!(
            "The permissions of {folder} changed while a command was running, and Codewhale could not give you access again. Run `chmod u+rwx` on it."
        )
    }
}
