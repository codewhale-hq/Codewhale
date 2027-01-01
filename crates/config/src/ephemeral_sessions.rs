use anyhow::{Context as _, Result};
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

const PREFIX: &str = "codewhale-ephemeral-";
const OWNER_LOCK: &str = ".owner.lock";

struct EphemeralRoot {
    path: PathBuf,
    sessions: PathBuf,
    _owner: File,
}

static ROOT: Mutex<Option<EphemeralRoot>> = Mutex::new(None);

pub struct EphemeralSessions(());

impl Drop for EphemeralSessions {
    fn drop(&mut self) {
        discard_ephemeral_sessions();
    }
}

pub fn begin_ephemeral_sessions() -> Result<EphemeralSessions> {
    begin_in(&std::env::temp_dir())
}

fn begin_in(temp: &Path) -> Result<EphemeralSessions> {
    let mut root = ROOT
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    anyhow::ensure!(
        root.is_none(),
        "a temporary session store is already in use by this process"
    );
    sweep_abandoned(temp);
    let path = tempfile::Builder::new()
        .prefix(PREFIX)
        .tempdir_in(temp)
        .context("could not create the temporary session store")?
        .keep();
    let prepared = (|| -> Result<EphemeralRoot> {
        let owner = File::create_new(path.join(OWNER_LOCK))?;
        owner
            .try_lock()
            .map_err(|error| anyhow::anyhow!("{error}"))?;
        let path = path.canonicalize()?;
        let sessions = path.join("sessions");
        fs::create_dir(&sessions)?;
        Ok(EphemeralRoot {
            path,
            sessions,
            _owner: owner,
        })
    })();
    match prepared {
        Ok(prepared) => {
            *root = Some(prepared);
            Ok(EphemeralSessions(()))
        }
        Err(error) => {
            let _ = fs::remove_dir_all(&path);
            Err(error.context("could not prepare the temporary session store"))
        }
    }
}

pub fn ephemeral_sessions_root() -> Option<PathBuf> {
    ROOT.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .as_ref()
        .map(|root| root.path.clone())
}

pub(crate) fn redirected(subdir: &str) -> Option<PathBuf> {
    if subdir != "sessions" {
        return None;
    }
    ROOT.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .as_ref()
        .map(|root| root.sessions.clone())
}

pub fn discard_ephemeral_sessions() {
    let root = ROOT
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take();
    if let Some(root) = root
        && let Err(error) = fs::remove_dir_all(&root.path)
    {
        tracing::warn!(path = %root.path.display(), %error, "temporary session store could not be removed");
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
        let Ok(owner) = File::options()
            .read(true)
            .write(true)
            .open(entry.path().join(OWNER_LOCK))
        else {
            continue;
        };
        if owner.try_lock().is_ok() {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn temporary_sessions_leave_nothing_and_sweep_only_abandoned_runs() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let abandoned = temp.path().join(format!("{PREFIX}abandoned"));
        fs::create_dir_all(abandoned.join("sessions"))?;
        fs::write(abandoned.join(OWNER_LOCK), b"")?;
        let running = temp.path().join(format!("{PREFIX}running"));
        fs::create_dir_all(&running)?;
        let owner = File::create(running.join(OWNER_LOCK))?;
        owner
            .try_lock()
            .map_err(|error| anyhow::anyhow!("{error}"))?;

        let guard = begin_in(temp.path())?;
        assert!(!abandoned.exists());
        assert!(running.exists());
        let root = ephemeral_sessions_root().context("root")?;
        assert_eq!(redirected("sessions"), Some(root.join("sessions")));
        assert_eq!(redirected("tasks"), None);
        assert!(begin_in(temp.path()).is_err());
        fs::write(root.join("sessions/a.json"), b"{}")?;
        drop(guard);
        assert!(!root.exists());
        assert_eq!(redirected("sessions"), None);
        Ok(())
    }
}
