use anyhow::{Context as _, Result};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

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
    Active { path: PathBuf, _owner: File },
    Discarded { path: PathBuf },
}

struct EphemeralStore(Mutex<State>);

static STORE: EphemeralStore = EphemeralStore(Mutex::new(State::Persistent));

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

pub fn discard_ephemeral_sessions() {
    STORE.discard();
}

#[must_use]
pub fn panic_text_for_disk(message: &str) -> &str {
    let persistent = STORE
        .0
        .try_lock()
        .is_ok_and(|state| matches!(*state, State::Persistent));
    if persistent {
        message
    } else {
        "text withheld because this run keeps no record"
    }
}

impl EphemeralStore {
    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0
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
                _owner: owner,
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
            State::Active { path, .. } => Ok(Some(path.join(subdir))),
            State::Discarded { .. } => {
                anyhow::bail!("this run keeps no record and its temporary store is closed")
            }
        }
    }

    fn discard(&self) {
        let mut state = self.state();
        let path = match &*state {
            State::Persistent | State::Discarded { .. } => return,
            State::Active { path, .. } => path.clone(),
        };
        *state = State::Discarded { path: path.clone() };
        drop(state);
        for attempt in 1..=REMOVE_ATTEMPTS {
            match fs::remove_dir_all(&path) {
                Ok(()) => return,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
                Err(error) if attempt == REMOVE_ATTEMPTS => {
                    tracing::warn!(path = %path.display(), %error, "temporary session store could not be removed");
                }
                Err(_) => std::thread::yield_now(),
            }
        }
    }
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

fn claim_abandoned(path: &Path) -> Option<File> {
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
    let mut owner = options.open(&lock).ok()?;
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
        if let Some(_owner) = claim_abandoned(&path) {
            let _ = fs::remove_dir_all(&path);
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
        EphemeralStore(Mutex::new(State::Persistent))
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
