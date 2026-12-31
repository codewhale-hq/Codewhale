use super::*;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

#[derive(Debug, Default)]
pub(super) struct EventSequence {
    last_logged_seq: AtomicU64,
    confirmed_next_seq: AtomicU64,
}

impl RuntimeThreadStore {
    pub(super) fn recover_sequence(&self) -> Result<()> {
        let saved = match load_runtime_store_state(&self.state_path) {
            Ok(state) => Some(state),
            Err(err)
                if err
                    .downcast_ref::<io::Error>()
                    .is_some_and(|e| e.kind() == io::ErrorKind::NotFound) =>
            {
                None
            }
            Err(err)
                if err
                    .downcast_ref::<serde_json::Error>()
                    .is_some_and(|e| e.is_syntax() || e.is_eof()) =>
            {
                let high = repair_torn_event_log_tails(&self.events_dir, false)?;
                if high == 0 {
                    return Err(err);
                }
                return self.restore_state(RuntimeStoreState::default(), high);
            }
            Err(err) => return Err(err),
        };
        let high = repair_torn_event_log_tails(&self.events_dir, saved.is_some())?;
        self.restore_state(saved.unwrap_or_default(), high)
    }

    fn restore_state(&self, mut state: RuntimeStoreState, high: u64) -> Result<()> {
        state.next_seq = state.next_seq.max(
            high.checked_add(1)
                .context("Runtime event sequence exhausted")?,
        );
        self.confirm_state(&state)
    }

    pub(super) fn confirm_state(&self, state: &RuntimeStoreState) -> Result<()> {
        write_in_synced_dir(&self.state_path, state)?;
        self.sequence
            .confirmed_next_seq
            .store(state.next_seq, Relaxed);
        Ok(())
    }

    pub(super) fn persist_reservation(&self, state: &RuntimeStoreState, first: u64) -> Result<()> {
        #[cfg(unix)]
        if self.logged_previous(first) {
            let path = &self.state_path;
            reject_symlinked_store_file(path)?;
            let root = path.parent().context("Runtime state has no parent")?;
            let name = path.file_name().context("Runtime state has no basename")?;
            codewhale_util::files::WorkspaceFile::open_resolved_root(root, Path::new(name), false)?
                .replace_without_sync(&serde_json::to_vec_pretty(state)?)
                .with_context(|| format!("Failed to write {}", path.display()))?;
            return Ok(());
        }
        #[cfg(not(unix))]
        let _ = first;
        self.confirm_state(state)
    }

    pub(super) fn mark_logged(&self, seq: u64) {
        self.sequence.last_logged_seq.store(seq, Relaxed);
    }

    fn logged_previous(&self, next: u64) -> bool {
        next > 1 && self.sequence.last_logged_seq.load(Relaxed) == next - 1
    }

    pub(super) fn event_cursor(&self) -> Result<u64> {
        let state = load_runtime_store_state(&self.state_path)?;
        if self.persist_caches
            && !self.logged_previous(state.next_seq)
            && self.sequence.confirmed_next_seq.load(Relaxed) != state.next_seq
        {
            self.confirm_state(&state)?;
        }
        Ok(state.next_seq.saturating_sub(1))
    }

    pub(super) fn remove_event_log(&self, thread_id: &str) -> Result<()> {
        let path = self.events_path(thread_id)?;
        self.with_event_transaction(EVENT_TRANSACTION_LOCK_TIMEOUT, || {
            reject_symlinked_store_dir(&self.events_dir)?;
            reject_symlinked_store_file(&path)?;
            if !path.try_exists()? {
                return Ok(());
            }
            let mut state = load_runtime_store_state(&self.state_path)?;
            state.next_seq = state
                .next_seq
                .checked_add(1)
                .context("Runtime event sequence exhausted")?;
            self.confirm_state(&state)?;
            remove_file_if_exists(&path)
        })
    }
}

pub(super) fn load_runtime_store_state(path: &Path) -> Result<RuntimeStoreState> {
    let mut file = open_runtime_store_file(path, "Runtime store state", |options| {
        options.read(true);
    })?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    let state: RuntimeStoreState = match serde_json::from_slice(&bytes) {
        Ok(state) if bytes.trim_ascii_start().starts_with(b"{") => state,
        _ => {
            serde_json::from_slice::<Value>(&bytes)
                .with_context(|| format!("Failed to parse {}", path.display()))?;
            bail!("Invalid Runtime store state in {}", path.display());
        }
    };
    anyhow::ensure!(
        state.schema_version <= CURRENT_RUNTIME_SCHEMA_VERSION,
        "Runtime state schema v{} is newer than supported v{}",
        state.schema_version,
        CURRENT_RUNTIME_SCHEMA_VERSION
    );
    anyhow::ensure!(state.next_seq > 0, "Invalid Runtime next sequence");
    Ok(state)
}

fn repair_torn_event_log_tails(events_dir: &Path, valid_state: bool) -> Result<u64> {
    let mut high = 0;
    let events_dir = checked_existing_runtime_store_dir(events_dir)?;
    for entry in fs::read_dir(&events_dir)
        .with_context(|| format!("Failed to read {}", events_dir.display()))?
    {
        let entry = entry?;
        let path = entry.path();
        if path
            .extension()
            .is_none_or(|extension| extension != "jsonl")
        {
            continue;
        }
        if !entry.file_type()?.is_file() {
            anyhow::ensure!(valid_state, "Invalid Runtime event log {}", path.display());
            continue;
        }
        match recover_tail(&path) {
            Ok(seq) => high = high.max(seq),
            Err(err) if valid_state && err.is::<serde_json::Error>() => {
                tracing::warn!(%err, path = %path.display(), "Malformed Runtime event tail retained");
            }
            Err(err) => return Err(err),
        }
    }
    Ok(high)
}

fn recover_tail(path: &Path) -> Result<u64> {
    let mut file = open_runtime_store_file(path, "Runtime event tail recovery", |options| {
        options.read(true).write(true);
    })?;
    let mut len = file.metadata()?.len();
    let mut window = 1024_u64;
    let mut bytes = Vec::new();
    while len > 0 {
        let start = len.saturating_sub(window);
        bytes.resize(usize::try_from(len - start)?, 0);
        file.seek(SeekFrom::Start(start))?;
        file.read_exact(&mut bytes)?;
        if !bytes.ends_with(b"\n") {
            len = truncate_torn_tail(&mut file, path, len)?;
            continue;
        }
        let mut lines = bytes.split(|&byte| byte == b'\n');
        if start != 0 {
            lines.next();
        }
        if let Some(line) = lines.rfind(|line| !line.trim_ascii().is_empty()) {
            let event: RuntimeEventRecord = serde_json::from_slice(line)
                .with_context(|| format!("Failed to parse event line in {}", path.display()))?;
            return Ok(event.seq);
        }
        if start == 0 {
            break;
        }
        window = window.saturating_mul(4);
    }
    Ok(0)
}
