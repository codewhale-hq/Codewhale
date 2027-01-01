use anyhow::{Context as _, Result};
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

const PREFIX: &str = "codewhale-ephemeral-";
const OWNER_LOCK: &str = ".owner.lock";
const UNOWNED_LIFETIME: Duration = Duration::from_secs(10 * 60);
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

pub struct EphemeralSessions(());

impl Drop for EphemeralSessions {
    fn drop(&mut self) {
        discard_ephemeral_sessions();
    }
}

pub fn begin_ephemeral_sessions() -> Result<EphemeralSessions> {
    STORE.begin_in(&std::env::temp_dir())?;
    Ok(EphemeralSessions(()))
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
        let path = tempfile::Builder::new()
            .prefix(PREFIX)
            .tempdir_in(temp)
            .context("could not create the temporary session store")?
            .keep();
        let prepared = (|| -> Result<State> {
            let claim = path.join(".owner.claim");
            let owner = File::create_new(&claim)?;
            owner
                .try_lock()
                .map_err(|error| anyhow::anyhow!("{error}"))?;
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
            State::Persistent => return,
            State::Active { path, .. } | State::Discarded { path } => path.clone(),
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

fn sweep_abandoned(temp: &Path) {
    let Ok(entries) = fs::read_dir(temp) else {
        return;
    };
    for entry in entries.flatten() {
        if !entry
            .file_name()
            .to_str()
            .is_some_and(|name| name.starts_with(PREFIX))
            || !entry.file_type().is_ok_and(|kind| kind.is_dir())
        {
            continue;
        }
        let abandoned = match File::options()
            .read(true)
            .write(true)
            .open(entry.path().join(OWNER_LOCK))
        {
            Ok(owner) => owner.try_lock().is_ok(),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => entry
                .metadata()
                .and_then(|metadata| metadata.modified())
                .is_ok_and(|modified| {
                    modified
                        .elapsed()
                        .is_ok_and(|unowned| unowned > UNOWNED_LIFETIME)
                }),
            Err(_) => false,
        };
        if abandoned {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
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
        let abandoned = temp.path().join(format!("{PREFIX}abandoned"));
        fs::create_dir_all(abandoned.join("sessions"))?;
        fs::write(abandoned.join(OWNER_LOCK), b"")?;
        let starting = temp.path().join(format!("{PREFIX}starting"));
        fs::create_dir_all(&starting)?;
        let running = temp.path().join(format!("{PREFIX}running"));
        fs::create_dir_all(&running)?;
        let owner = File::create(running.join(OWNER_LOCK))?;
        owner
            .try_lock()
            .map_err(|error| anyhow::anyhow!("{error}"))?;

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
        assert!(!root.exists());
        assert!(store.begin_in(temp.path()).is_err());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_rebuilt_by_a_late_writer_is_swept_once_it_is_old() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let rebuilt = temp.path().join(format!("{PREFIX}rebuilt"));
        fs::create_dir_all(rebuilt.join("sessions"))?;
        sweep_abandoned(temp.path());
        assert!(rebuilt.exists());
        File::open(&rebuilt)?.set_modified(std::time::SystemTime::now() - UNOWNED_LIFETIME * 2)?;
        sweep_abandoned(temp.path());
        assert!(!rebuilt.exists());
        Ok(())
    }
}
