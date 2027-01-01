use anyhow::{Context as _, Result};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::time::Duration;

use crate::private_directory::PrivateDirectory;

const PREFIX: &str = "codewhale-ephemeral-";
const OWNER_LOCK: &str = ".owner.lock";
const RANDOM_CHARS: usize = 16;
const REMOVE_ATTEMPTS: usize = 5;
const PRIVATE_STATE: &[&str] = &[
    "sessions",
    "media-originals",
    "tool_outputs",
    "terminal-sessions",
    "review-receipts",
];

enum State {
    Persistent,
    Active {
        path: PathBuf,
        owner: File,
        closed: bool,
        writers: usize,
        leases: Vec<Weak<SessionWriterLease>>,
    },
    Discarded {
        path: PathBuf,
    },
}

struct EphemeralStore {
    state: Mutex<State>,
    drained: Condvar,
}

#[must_use]
pub struct SessionWritePermit<'a> {
    store: &'a EphemeralStore,
}

pub struct SessionWriterLease {
    file: Mutex<Option<File>>,
}

impl SessionWriterLease {
    pub fn retain(file: File, permit: Option<&SessionWritePermit<'_>>) -> Result<Arc<Self>> {
        let lease = Arc::new(Self {
            file: Mutex::new(Some(file)),
        });
        if let Some(permit) = permit {
            let mut state = permit.store.state();
            let State::Active { leases, .. } = &mut *state else {
                anyhow::bail!("temporary store is closed");
            };
            leases.retain(|previous| previous.strong_count() != 0);
            leases.push(Arc::downgrade(&lease));
        }
        Ok(lease)
    }
}

impl Drop for SessionWritePermit<'_> {
    fn drop(&mut self) {
        let mut state = self.store.state();
        if let State::Active {
            writers, closed, ..
        } = &mut *state
        {
            *writers -= 1;
            if *writers == 0 && *closed {
                finish_discard(&mut state);
                self.store.drained.notify_all();
            }
        }
    }
}

static STORE: EphemeralStore = EphemeralStore::new();

pub struct EphemeralSessionCleanup;

impl Drop for EphemeralSessionCleanup {
    fn drop(&mut self) {
        discard_ephemeral_sessions();
    }
}

pub fn begin_ephemeral_sessions() -> Result<()> {
    STORE.begin_in(&std::env::temp_dir())
}

#[must_use]
pub fn ephemeral_sessions_root() -> Option<PathBuf> {
    STORE.root()
}

pub fn redirected(subdir: &str) -> Result<Option<PathBuf>> {
    STORE.redirected(subdir)
}

pub fn session_write_permit(root: &Path) -> Result<Option<SessionWritePermit<'static>>> {
    STORE.write_permit(root)
}

pub fn discard_ephemeral_sessions_on_exit() {
    if STORE
        .state
        .try_lock()
        .is_ok_and(|state| !matches!(*state, State::Active { .. }))
    {
        return;
    }
    let (sent, done) = std::sync::mpsc::sync_channel::<()>(1);
    if let Err(error) = std::thread::Builder::new()
        .name("temporary-session-cleanup".into())
        .spawn(move || {
            discard_ephemeral_sessions();
            drop(sent);
        })
    {
        tracing::warn!(%error, "could not start temporary session cleanup");
        return;
    }
    if matches!(
        done.recv_timeout(Duration::from_millis(250)),
        Err(std::sync::mpsc::RecvTimeoutError::Timeout)
    ) {
        tracing::warn!("temporary session cleanup deferred until the next ephemeral run");
    }
}

pub fn discard_ephemeral_sessions() {
    STORE.discard();
}

#[must_use]
pub fn panic_text_for_disk(message: &str) -> &str {
    let persistent = STORE
        .state
        .try_lock()
        .is_ok_and(|state| matches!(*state, State::Persistent));
    if persistent {
        message
    } else {
        "text withheld because this run keeps no record"
    }
}

impl EphemeralStore {
    const fn new() -> Self {
        Self {
            state: Mutex::new(State::Persistent),
            drained: Condvar::new(),
        }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn begin_in(&self, temp: &Path) -> Result<()> {
        let mut state = self.state();
        anyhow::ensure!(
            matches!(*state, State::Persistent),
            "a temporary session store was already used by this process"
        );
        sweep_abandoned(temp);
        let mut builder = tempfile::Builder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            builder.permissions(fs::Permissions::from_mode(0o700));
        }
        let path = builder
            .prefix(PREFIX)
            .rand_bytes(RANDOM_CHARS)
            .tempdir_in(temp)
            .context("could not create the temporary session store")?
            .keep();
        let prepared = (|| -> Result<State> {
            let claim = path.join(".owner.claim");
            let mut owner = File::create_new(&claim)?;
            owner
                .try_lock()
                .map_err(|error| anyhow::anyhow!("{error}"))?;
            owner.write_all(
                owner_record(&path)
                    .context("invalid temporary store name")?
                    .as_bytes(),
            )?;
            fs::rename(&claim, path.join(OWNER_LOCK))?;
            let path = path.canonicalize()?;
            fs::create_dir(path.join("sessions"))?;
            Ok(State::Active {
                path,
                owner,
                closed: false,
                writers: 0,
                leases: Vec::new(),
            })
        })();
        match prepared {
            Ok(active) => {
                *state = active;
                Ok(())
            }
            Err(error) => {
                let _ = fs::remove_dir_all(&path);
                Err(error.context("could not prepare the temporary session store"))
            }
        }
    }

    fn root(&self) -> Option<PathBuf> {
        match &*self.state() {
            State::Persistent => None,
            State::Active { path, .. } | State::Discarded { path } => Some(path.clone()),
        }
    }

    fn redirected(&self, subdir: &str) -> Result<Option<PathBuf>> {
        let first = Path::new(subdir).components().next();
        if !first.is_some_and(|first| {
            PRIVATE_STATE
                .iter()
                .any(|private| first.as_os_str() == *private)
        }) {
            return Ok(None);
        }
        match &*self.state() {
            State::Persistent => Ok(None),
            State::Active {
                path,
                closed: false,
                ..
            } => Ok(Some(path.join(subdir))),
            State::Active { closed: true, .. } | State::Discarded { .. } => {
                anyhow::bail!("this run keeps no record and its temporary store is closed")
            }
        }
    }

    fn write_permit(&self, root: &Path) -> Result<Option<SessionWritePermit<'_>>> {
        let mut state = self.state();
        match &mut *state {
            State::Persistent => Ok(None),
            State::Active { path, .. } | State::Discarded { path }
                if !root.starts_with(path.as_path()) =>
            {
                Ok(None)
            }
            State::Active {
                closed: false,
                writers,
                ..
            } => {
                *writers += 1;
                Ok(Some(SessionWritePermit { store: self }))
            }
            _ => anyhow::bail!("this run keeps no record and its temporary store is closed"),
        }
    }

    fn discard(&self) {
        let mut state = self.state();
        let State::Active { closed, .. } = &mut *state else {
            return;
        };
        *closed = true;
        let (mut state, _) = self
            .drained
            .wait_timeout_while(
                state,
                Duration::from_secs(6),
                |state| matches!(state, State::Active { writers, .. } if *writers != 0),
            )
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        finish_discard(&mut state);
    }
}

fn finish_discard(state: &mut State) {
    let State::Active {
        path,
        owner,
        closed: true,
        writers: 0,
        leases,
    } = state
    else {
        return;
    };
    for lease in leases.drain(..).filter_map(|weak| weak.upgrade()) {
        drop(
            lease
                .file
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take(),
        );
    }
    if !remove_contents(path, owner) {
        return;
    }
    let path = path.clone();
    *state = State::Discarded { path: path.clone() };
    remove_empty_root(&path);
}

fn remove_empty_root(path: &Path) {
    if let Err(error) = fs::remove_dir(path)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        tracing::warn!(path = %path.display(), %error, "temporary session directory could not be removed");
    }
}

fn remove_contents(path: &Path, owner: &File) -> bool {
    for attempt in 1..=REMOVE_ATTEMPTS {
        match remove_children_then_marker(path, owner) {
            Ok(()) => return true,
            Err(error) if attempt == REMOVE_ATTEMPTS => {
                tracing::warn!(path = %path.display(), %error, "temporary session store could not be removed");
            }
            Err(_) => std::thread::yield_now(),
        }
    }
    false
}

fn validate_owner(path: &Path, owner: &File) -> Result<()> {
    let current = open_owner(path).context("missing temporary store owner")?;
    anyhow::ensure!(
        PrivateDirectory::same_file_identity(owner, &current)?,
        "temporary store owner changed"
    );
    Ok(())
}

fn remove_children_then_marker(path: &Path, owner: &File) -> Result<()> {
    let marker = path.join(OWNER_LOCK);
    validate_owner(path, owner)?;
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        if entry.file_name() == OWNER_LOCK {
            continue;
        }
        let child = entry.path();
        let metadata = fs::symlink_metadata(&child)?;
        if metadata.is_dir() && regular_entry(&metadata) {
            fs::remove_dir_all(&child)?;
        } else {
            remove_leaf(&child, &metadata)?;
        }
    }
    validate_owner(path, owner)?;
    for entry in fs::read_dir(path)? {
        anyhow::ensure!(
            entry?.file_name() == OWNER_LOCK,
            "temporary session store is not empty"
        );
    }
    fs::remove_file(marker)?;
    Ok(())
}

fn remove_leaf(path: &Path, _metadata: &fs::Metadata) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt as _;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_DIRECTORY;
        if _metadata.file_attributes() & FILE_ATTRIBUTE_DIRECTORY != 0 {
            return fs::remove_dir(path);
        }
    }
    fs::remove_file(path)
}

fn owner_record(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_str()?;
    let suffix = name.strip_prefix(PREFIX)?;
    (suffix.len() == RANDOM_CHARS && suffix.bytes().all(|byte| byte.is_ascii_alphanumeric()))
        .then(|| format!("codewhale ephemeral v1 {name}\n"))
}

fn regular_entry(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt as _;
        if metadata.file_attributes() & 0x400 != 0 {
            return false;
        }
    }
    !metadata.file_type().is_symlink()
}

fn open_owner(path: &Path) -> Option<File> {
    let expected = owner_record(path)?;
    let dir = fs::symlink_metadata(path).ok()?;
    if !dir.is_dir() || !regular_entry(&dir) {
        return None;
    }
    let lock = path.join(OWNER_LOCK);
    let metadata = fs::symlink_metadata(&lock).ok()?;
    if !metadata.is_file() || !regular_entry(&metadata) || metadata.len() != expected.len() as u64 {
        return None;
    }
    let mut options = File::options();
    options.read(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _};
        if dir.mode() & 0o077 != 0
            || dir.uid() != crate::private_directory::PrivateDirectory::current_user_id()
            || dir.uid() != metadata.uid()
            || metadata.nlink() != 1
        {
            return None;
        }
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt as _;
        options.custom_flags(windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let owner = options.open(&lock).ok()?;
    #[cfg(windows)]
    crate::private_directory::validate_windows_file_shape(&owner, &lock).ok()?;
    Some(owner)
}

fn claim_abandoned(path: &Path) -> Option<File> {
    let expected = owner_record(path)?;
    let mut owner = open_owner(path)?;
    owner.try_lock().ok()?;
    let mut record = Vec::new();
    (&mut owner)
        .take(expected.len() as u64 + 1)
        .read_to_end(&mut record)
        .ok()?;
    (record == expected.as_bytes()).then_some(owner)
}

fn sweep_abandoned(temp: &Path) {
    let Ok(entries) = fs::read_dir(temp) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if let Some(owner) = claim_abandoned(&path)
            && remove_contents(&path, &owner)
        {
            drop(owner);
            remove_empty_root(&path);
        }
    }
}

pub fn exec_is_ephemeral(args: &[String]) -> bool {
    args.iter()
        .take_while(|arg| arg.as_str() != "--")
        .any(|arg| arg == "--ephemeral")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> EphemeralStore {
        EphemeralStore::new()
    }

    #[test]
    fn temporary_sessions_leave_nothing_and_sweep_only_abandoned_runs() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let stale = store();
        stale.begin_in(temp.path())?;
        let abandoned = stale.root().context("abandoned store")?;
        let live = store();
        live.begin_in(temp.path())?;
        let running = live.root().context("running store")?;
        drop(stale);
        let starting = temp.path().join(format!("{PREFIX}starting"));
        fs::create_dir_all(&starting)?;

        let store = store();
        assert_eq!(store.redirected("sessions")?, None);
        store.begin_in(temp.path())?;
        assert!(!abandoned.exists());
        assert!(starting.exists());
        assert!(running.exists());
        let root = store.root().context("root")?;
        for private in PRIVATE_STATE {
            assert_eq!(store.redirected(private)?, Some(root.join(private)));
        }
        assert_eq!(store.redirected("tasks")?, None);
        assert!(store.begin_in(temp.path()).is_err());
        fs::write(root.join("sessions/a.json"), b"{}")?;
        store.discard();
        assert!(!root.exists());
        Ok(())
    }

    #[test]
    fn a_closed_temporary_store_never_falls_back_to_the_real_one() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let store = store();
        store.begin_in(temp.path())?;
        let root = store.root().context("root")?;
        let late = store.redirected("sessions")?.context("sessions")?;
        store.discard();
        for private in PRIVATE_STATE {
            assert!(store.redirected(private).is_err(), "{private}");
        }
        assert_eq!(store.redirected("catalog")?, None);
        assert_eq!(store.root(), Some(root.clone()));
        fs::create_dir_all(&late)?;
        fs::write(late.join("late.json"), b"{}")?;
        store.discard();
        assert_eq!(fs::read(late.join("late.json"))?, b"{}");
        assert!(store.begin_in(temp.path()).is_err());
        Ok(())
    }

    #[test]
    fn cleanup_preserves_old_unmarked_and_misidentified_directories() -> Result<()> {
        let temp = tempfile::tempdir()?;
        for n in 0..3 {
            let path = temp.path().join(format!("{PREFIX}{n:016}"));
            fs::create_dir(&path)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt as _;
                fs::set_permissions(&path, fs::Permissions::from_mode(0o700))?;
            }
            fs::write(path.join("keep"), b"unrelated")?;
            if n == 1 {
                fs::write(path.join(OWNER_LOCK), b"")?;
            } else if n == 2 {
                let other = temp.path().join(format!("{PREFIX}{:016}", 1));
                fs::write(path.join(OWNER_LOCK), owner_record(&other).unwrap())?;
            }
            #[cfg(unix)]
            File::open(&path)?.set_modified(
                std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(86_400),
            )?;
            sweep_abandoned(temp.path());
            assert_eq!(fs::read(path.join("keep"))?, b"unrelated");
        }
        Ok(())
    }

    #[test]
    fn cleanup_closes_temporary_writer_leases_while_the_authority_is_still_alive() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let store = store();
        let persistent = SessionWriterLease::retain(
            File::create_new(temp.path().join("persistent.lock"))?,
            None,
        )?;
        store.begin_in(temp.path())?;
        let root = store.root().context("root")?;
        let permit = store.write_permit(&root)?.context("permit")?;
        let file = PrivateDirectory::open_trusting_mount(&root.join("sessions"))?
            .open_internal_file("subagents.v3.writer.boot_temporary.lock")?;
        file.try_lock().expect("exclusive writer lease");
        let lease = SessionWriterLease::retain(file, Some(&permit))?;
        drop(permit);
        assert!(lease.file.lock().unwrap().is_some());
        store.discard();
        assert!(lease.file.lock().unwrap().is_none());
        assert!(persistent.file.lock().unwrap().is_some());
        assert!(!root.exists());
        assert!(store.write_permit(&root).is_err());
        Ok(())
    }

    #[test]
    fn temporary_store_closes_before_a_detached_writer_finishes() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let store = store();
        assert!(store.write_permit(temp.path())?.is_none());
        store.begin_in(temp.path())?;
        let root = store.root().context("root")?;
        let permit = store.write_permit(&root)?.context("permit")?;
        std::thread::scope(|threads| -> Result<()> {
            let cleanup = threads.spawn(|| store.discard());
            let limit = std::time::Instant::now() + Duration::from_secs(3);
            while store.redirected("sessions").is_ok() {
                assert!(std::time::Instant::now() < limit);
                std::thread::yield_now();
            }
            assert!(store.write_permit(&root.join("child")).is_err());
            assert!(store.write_permit(temp.path())?.is_none());
            assert!(root.join(OWNER_LOCK).is_file());
            sweep_abandoned(temp.path());
            assert!(root.join("sessions").is_dir());
            fs::write(root.join("sessions/last.json"), b"{}")?;
            drop(permit);
            cleanup.join().expect("cleanup thread");
            Ok(())
        })?;
        assert!(store.write_permit(&root).is_err());
        assert!(!root.exists());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn partial_deletion_keeps_the_owner_for_retry_or_the_next_sweep() -> Result<()> {
        use std::os::unix::fs::PermissionsExt as _;
        if PrivateDirectory::current_user_id() == 0 {
            return Ok(());
        }
        let temp = tempfile::tempdir()?;
        for abandon in [false, true] {
            let store = store();
            store.begin_in(temp.path())?;
            let root = store.root().context("root")?;
            let blocked = root.join("sessions");
            fs::write(blocked.join("keep.json"), b"{}")?;
            fs::set_permissions(&blocked, fs::Permissions::from_mode(0o500))?;
            store.discard();
            fs::set_permissions(&blocked, fs::Permissions::from_mode(0o700))?;
            assert!(root.join(OWNER_LOCK).is_file());
            assert!(blocked.join("keep.json").is_file());
            assert!(store.write_permit(&root).is_err());
            if abandon {
                drop(store);
                sweep_abandoned(temp.path());
            } else {
                store.discard();
            }
            assert!(!root.exists());
        }
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn cleanup_refuses_replaced_roots_and_markers_and_unlinks_only_child_links() -> Result<()> {
        use std::os::unix::fs::symlink;
        let temp = tempfile::tempdir()?;
        let store = store();
        store.begin_in(temp.path())?;
        let root = store.root().context("root")?;
        let saved = temp.path().join("saved");
        let outside = temp.path().join("outside");
        fs::create_dir(&outside)?;
        let keep = outside.join("keep");
        fs::write(&keep, b"unrelated")?;
        let marker = root.join(OWNER_LOCK);
        fs::rename(&root, &saved)?;
        symlink(&outside, &root)?;
        store.discard();
        assert!(fs::symlink_metadata(&root)?.is_symlink());
        fs::remove_file(&root)?;
        fs::rename(&saved, &root)?;
        let held = outside.join("original");
        fs::rename(&marker, &held)?;
        fs::copy(&held, &marker)?;
        store.discard();
        assert!(marker.is_file());
        assert!(root.join("sessions").is_dir());
        fs::remove_file(&marker)?;
        fs::rename(&held, &marker)?;
        symlink(&outside, root.join("directory-link"))?;
        symlink(&keep, root.join("file-link"))?;
        symlink(&outside, root.join("sessions/nested-link"))?;
        store.discard();
        assert!(!root.exists());
        assert_eq!(fs::read(keep)?, b"unrelated");
        Ok(())
    }

    #[test]
    fn only_an_exec_option_suppresses_legacy_home_migration() {
        assert!(exec_is_ephemeral(&[
            "--json".into(),
            "--ephemeral".into(),
            "go".into()
        ]));
        assert!(!exec_is_ephemeral(&["--".into(), "--ephemeral".into()]));
        assert!(!exec_is_ephemeral(&["go".into()]));
    }
}
