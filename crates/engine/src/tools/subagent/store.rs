use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow, bail};
use codewhale_config::ephemeral_sessions::{
    SessionWritePermit, SessionWriterLease, session_write_permit,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{
    AgentWorkerRecord, AgentWorkerStatus, CANCELLED_BY_PARENT_RESULT,
    COORDINATION_LOCK_TIMEOUT_MARKER, LEGACY_SUBAGENT_STATE_FILE, MAX_AGENT_WORKER_RECORDS,
    PersistedSubAgent, PersistedSubAgentState, SUBAGENT_STATE_FILE, SubAgentStatus, WorkerOrigin,
    checked_subagent_transcript_artifact_path, normalize_subagent_workspace,
    normalize_worker_record, truncate_preview,
};

pub(super) fn default_state_path(state_root: &Path) -> Result<PathBuf> {
    let state_root = normalize_subagent_workspace(state_root);
    // Canonical delegated state path. Store admission creates its parents and
    // imports legacy state before allowing durable writes.
    checked_subagent_state_path(
        &state_root,
        &Path::new(".codewhale")
            .join("state")
            .join(SUBAGENT_STATE_FILE),
    )
}

pub(super) fn checked_subagent_state_path(state_root: &Path, path: &Path) -> Result<PathBuf> {
    let state_root = normalize_subagent_workspace(state_root);
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        state_root.join(path)
    };
    let file_name = absolute
        .file_name()
        .ok_or_else(|| anyhow!("sub-agent state path must include a file name"))?;
    let parent = absolute
        .parent()
        .ok_or_else(|| anyhow!("sub-agent state path must include a parent directory"))?;
    // Resolve through the deepest existing ancestor so Windows short/long names
    // and verbatim (`\\?\`) spellings match the already-canonical state root.
    // A missing parent used to fall back to lexical normalization and could keep
    // an 8.3 component (for example `RUNNER~1`) that no longer prefixes the root.
    let parent = resolve_path_for_containment(parent)?;
    let state_path = parent.join(file_name);
    // The state root may itself sit behind a link the user created: see
    // `effective_state_root`. Both checks below must use the same root, or a
    // relocated state directory fails containment and then fails the walk.
    let state_root = effective_state_root(&state_root, &state_path);
    if !path_is_within_state_root(&state_path, &state_root) {
        return Err(anyhow!(
            "sub-agent state path must stay within state root: {}",
            state_path.display()
        ));
    }
    reject_root_relative_symlinks(&state_root, &state_path)?;
    Ok(state_path)
}

/// The state root in effect for an already-resolved child path.
///
/// `default_state_path` and the transcript artifact writer both build
/// `.codewhale/state/...` under the state root. A user who keeps application
/// state on another volume makes `<state_root>/.codewhale` a Windows junction,
/// which resolves the child outside the state root while landing
/// exactly where that user put the state. When the link exists and the child
/// resolves inside its target, the target is the root the containment check
/// and the link walk must use; otherwise the state root is returned unchanged.
///
/// A child that resolves anywhere else keeps the stricter state root, so this
/// re-roots one known, user-owned link and does not widen the boundary.
#[cfg(windows)]
fn effective_state_root(state_root: &Path, state_path: &Path) -> PathBuf {
    let linked = state_root.join(codewhale_config::CODEWHALE_APP_DIR);
    let Ok(metadata) = fs::symlink_metadata(&linked) else {
        return state_root.to_path_buf();
    };
    // Windows junctions are reparse points without the symlink tag, so the
    // shared predicate is required here; `FileType::is_symlink` alone would
    // miss exactly the case this exists for.
    if !codewhale_util::path_identity::metadata_is_link_or_reparse(&metadata) {
        return state_root.to_path_buf();
    }
    match resolve_path_for_containment(&linked) {
        Ok(resolved) if path_is_within_state_root(state_path, &resolved) => resolved,
        _ => state_root.to_path_buf(),
    }
}

#[cfg(not(windows))]
fn effective_state_root(state_root: &Path, _state_path: &Path) -> PathBuf {
    state_root.to_path_buf()
}

/// [`reject_root_relative_symlinks`] for a path that may sit under a state
/// root the user relocated behind a link. Every guard that runs after
/// `checked_subagent_state_path` must reach the same root decision it did, or
/// a relocated root passes that check and fails the write; roots outside this
/// module's state layout come back unchanged from [`effective_state_root`].
pub(super) fn reject_state_path_symlinks(state_root: &Path, path: &Path) -> Result<()> {
    let root = effective_state_root(state_root, path);
    reject_root_relative_symlinks(&root, path)
}

/// Canonicalize `path` when it exists; otherwise canonicalize the deepest
/// existing ancestor and re-append the missing tail. Keeps containment checks
/// on the same identity spelling as [`normalize_subagent_workspace`].
pub(super) fn resolve_path_for_containment(path: &Path) -> Result<PathBuf> {
    let mut missing = Vec::new();
    let mut current = path.to_path_buf();
    loop {
        match current.canonicalize() {
            Ok(canonical) => {
                let mut resolved = canonical;
                for component in missing.iter().rev() {
                    resolved.push(component);
                }
                return Ok(resolved);
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                let Some(name) = current.file_name() else {
                    return Ok(normalize_path_components(path));
                };
                missing.push(name.to_os_string());
                let Some(parent) = current.parent() else {
                    return Ok(normalize_path_components(path));
                };
                if parent.as_os_str().is_empty() || parent == current.as_path() {
                    return Ok(normalize_path_components(path));
                }
                current = parent.to_path_buf();
            }
            Err(err) => return Err(err.into()),
        }
    }
}

fn path_is_within_state_root(candidate: &Path, root: &Path) -> bool {
    if candidate.starts_with(root) {
        return true;
    }

    // Align both sides onto the same identity spelling before the containment
    // walk. Deepest-existing-ancestor resolve expands Windows 8.3 aliases
    // (`RUNNER~1` → `runneradmin`) and adds a `\\?\` prefix on both the state
    // root and the checked child. Compare after that; still a real containment
    // check (no loose string prefix / no skipped gate).
    let candidate = match resolve_path_for_containment(candidate) {
        Ok(path) => path,
        Err(_) => candidate.to_path_buf(),
    };
    let root = match resolve_path_for_containment(root) {
        Ok(path) => path,
        Err(_) => root.to_path_buf(),
    };
    if candidate.starts_with(&root) {
        return true;
    }

    // Residual alias pairs after resolve are mainly a Windows concern; skip the
    // extra canonicalize walk on Unix so containment stays cheap on hot paths.
    #[cfg(windows)]
    if let Ok(root_canon) = root.canonicalize() {
        let mut cursor = candidate.clone();
        loop {
            if let Ok(canon) = cursor.canonicalize()
                && (canon == root_canon || canon.starts_with(&root_canon))
            {
                return true;
            }
            if !cursor.pop() {
                break;
            }
        }
    }

    #[cfg(windows)]
    {
        windows_components_within(
            &strip_windows_verbatim_prefix(&candidate),
            &strip_windows_verbatim_prefix(&root),
        )
    }
    #[cfg(not(windows))]
    {
        let _ = (candidate, root);
        false
    }
}

#[cfg(windows)]
fn windows_components_within(candidate: &Path, root: &Path) -> bool {
    let mut root_components = root.components();
    let mut candidate_components = candidate.components();
    loop {
        match (root_components.next(), candidate_components.next()) {
            (None, _) => return true,
            (Some(_), None) => return false,
            (Some(r), Some(c)) => {
                use std::os::windows::ffi::OsStrExt as _;
                let fold = |value: &std::ffi::OsStr| {
                    value
                        .encode_wide()
                        .map(|unit| {
                            if (u32::from(b'A')..=u32::from(b'Z')).contains(&(unit as u32)) {
                                unit + (u32::from(b'a') - u32::from(b'A')) as u16
                            } else {
                                unit
                            }
                        })
                        .collect::<Vec<_>>()
                };
                if fold(r.as_os_str()) != fold(c.as_os_str()) {
                    return false;
                }
            }
        }
    }
}

#[cfg(windows)]
fn strip_windows_verbatim_prefix(path: &Path) -> PathBuf {
    let raw = path.as_os_str().to_string_lossy();
    let stripped = raw
        .strip_prefix(r"\\?\")
        .or_else(|| raw.strip_prefix("//?/"))
        .unwrap_or(raw.as_ref());
    PathBuf::from(stripped)
}

pub(super) fn normalize_path_components(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(_) | Component::RootDir => normalized.push(component.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            Component::Normal(part) => normalized.push(part),
        }
    }
    if normalized.as_os_str().is_empty() {
        PathBuf::from(".")
    } else {
        normalized
    }
}

fn reject_root_relative_symlinks(root: &Path, path: &Path) -> Result<()> {
    // Walk the caller-supplied spellings with symlink_metadata. Do not
    // canonicalize `path` first — canonicalize follows symlinks and would
    // erase the components this check exists to reject (including a symlink
    // leaf that still resolves inside the state root).
    //
    // Windows `\\?\` / 8.3 identity is aligned by callers
    // (`normalize_subagent_workspace`, `checked_subagent_state_path`, etc.)
    // before they invoke us. If strip_prefix still fails, fall back to
    // resolving the *root* and the path *parent* only, then rejoin the leaf
    // so a symlink leaf stays visible to the walk.
    let (walk_root, relative) = match path.strip_prefix(root) {
        Ok(relative) => (root.to_path_buf(), relative.to_path_buf()),
        Err(_) => {
            let resolved_root = match resolve_path_for_containment(root) {
                Ok(resolved) => resolved,
                Err(_) => root.to_path_buf(),
            };
            let aligned_path = match (path.parent(), path.file_name()) {
                (Some(parent), Some(name)) => {
                    let parent = match resolve_path_for_containment(parent) {
                        Ok(resolved) => resolved,
                        Err(_) => parent.to_path_buf(),
                    };
                    parent.join(name)
                }
                _ => path.to_path_buf(),
            };
            let relative = match aligned_path.strip_prefix(&resolved_root) {
                Ok(relative) => relative.to_path_buf(),
                Err(_) => {
                    #[cfg(windows)]
                    {
                        let path_cmp = strip_windows_verbatim_prefix(&aligned_path);
                        let root_cmp = strip_windows_verbatim_prefix(&resolved_root);
                        path_cmp
                            .strip_prefix(&root_cmp)
                            .map(|relative| relative.to_path_buf())
                            .map_err(|_| {
                                anyhow!(
                                    "sub-agent state path must stay within state root: {}",
                                    path.display()
                                )
                            })?
                    }
                    #[cfg(not(windows))]
                    {
                        return Err(anyhow!(
                            "sub-agent state path must stay within state root: {}",
                            path.display()
                        ));
                    }
                }
            };
            (resolved_root, relative)
        }
    };
    let mut current = walk_root;
    for component in relative.components() {
        current.push(component.as_os_str());
        let Ok(metadata) = fs::symlink_metadata(&current) else {
            continue;
        };
        if codewhale_util::path_identity::metadata_is_link_or_reparse(&metadata) {
            return Err(anyhow!(
                "sub-agent state path must not traverse symlinks: {}",
                current.display()
            ));
        }
    }
    Ok(())
}

/// Maximum bytes read from a sub-agent state or transcript artifact file.
/// Generous for long session histories; anything larger is corrupt.
pub(super) const MAX_SUBAGENT_STATE_BYTES: u64 = 16 * 1024 * 1024;
pub(super) const SUBAGENT_STORE_SIZE_LIMIT_MARKER: &str =
    "delegated store exceeds the 16 MiB limit";
const COMPACT_STORE_TEXT_PREVIEW_CHARS: usize = 1024;

pub(super) fn read_subagent_state_file(state_root: &Path, path: &Path) -> Result<String> {
    let state_root = normalize_subagent_workspace(state_root);
    reject_state_path_symlinks(&state_root, path)?;
    let metadata = fs::symlink_metadata(path)?;
    let file_type = metadata.file_type();
    if file_type.is_symlink() || !file_type.is_file() {
        return Err(anyhow!(
            "sub-agent state path must be a regular file: {}",
            path.display()
        ));
    }

    let file = open_subagent_state_file(path)?;
    let mut raw = String::new();
    file.take(MAX_SUBAGENT_STATE_BYTES + 1)
        .read_to_string(&mut raw)?;
    if raw.len() as u64 > MAX_SUBAGENT_STATE_BYTES {
        return Err(anyhow!(
            "sub-agent state file {} exceeds the 16 MiB limit",
            path.display()
        ));
    }
    Ok(raw)
}

#[cfg(unix)]
fn open_subagent_state_file(path: &Path) -> Result<fs::File> {
    use std::os::unix::fs::OpenOptionsExt;

    fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
        .map_err(Into::into)
}

#[cfg(not(unix))]
fn open_subagent_state_file(path: &Path) -> Result<fs::File> {
    fs::File::open(path).map_err(Into::into)
}

fn prepare_subagent_transcript_parent(state_root: &Path, path: &Path) -> Result<()> {
    reject_state_path_symlinks(state_root, path)?;
    let parent = path
        .parent()
        .ok_or_else(|| anyhow!("sub-agent transcript artifact must have a parent directory"))?;
    fs::create_dir_all(parent)?;
    // Re-check after creation so a pre-existing component cannot redirect the
    // private transcript outside the state root.
    reject_state_path_symlinks(state_root, path)?;
    #[cfg(unix)]
    {
        codewhale_config::private_directory::tighten_mode(parent, 0o700)?;
    }
    Ok(())
}

pub(super) fn create_private_subagent_transcript(
    state_root: &Path,
    path: &Path,
    bytes: &[u8],
) -> Result<()> {
    let _permit = session_write_permit(state_root)?;
    prepare_subagent_transcript_parent(state_root, path)?;
    let mut file = open_private_subagent_transcript(path, false)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    Ok(())
}

pub(super) fn append_private_subagent_transcript(
    state_root: &Path,
    path: &Path,
    bytes: &[u8],
    durable: bool,
) -> Result<()> {
    let _permit = session_write_permit(state_root)?;
    reject_state_path_symlinks(state_root, path)?;
    let mut file = open_private_subagent_transcript(path, true)?;
    if !bytes.is_empty() {
        file.write_all(bytes)?;
    }
    if durable {
        file.sync_all()?;
    }
    Ok(())
}

#[cfg(unix)]
fn open_private_subagent_transcript(path: &Path, append: bool) -> Result<fs::File> {
    use std::os::unix::fs::OpenOptionsExt;

    let mut options = fs::OpenOptions::new();
    options
        .write(true)
        .append(append)
        .create(!append)
        .truncate(!append)
        .custom_flags(libc::O_NOFOLLOW)
        .mode(0o600);
    let file = options.open(path)?;
    codewhale_config::private_directory::tighten_mode_of(&file, path, 0o600)?;
    Ok(file)
}

#[cfg(not(unix))]
fn open_private_subagent_transcript(path: &Path, append: bool) -> Result<fs::File> {
    fs::OpenOptions::new()
        .write(true)
        .append(append)
        .create(!append)
        .truncate(!append)
        .open(path)
        .map_err(Into::into)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct DurableSubAgentStore {
    store_schema: u32,
    pub(super) revision: u64,
    pub(super) state: PersistedSubAgentState,
    #[serde(default)]
    pub(super) record_writers: HashMap<String, String>,
    #[serde(default)]
    pub(super) writer_sequences: HashMap<String, u64>,
}

impl DurableSubAgentStore {
    pub(super) fn from_legacy(state: PersistedSubAgentState) -> Self {
        Self {
            store_schema: if state
                .workers
                .iter()
                .any(|worker| !worker.source_usage_records.is_empty())
            {
                4
            } else {
                3
            },
            revision: 0,
            state,
            record_writers: HashMap::new(),
            writer_sequences: HashMap::new(),
        }
    }

    fn validate(&mut self) -> Result<()> {
        anyhow::ensure!(
            (3..=4).contains(&self.store_schema),
            "unsupported delegated store format"
        );
        anyhow::ensure!(
            self.store_schema >= 4
                || self
                    .state
                    .workers
                    .iter()
                    .all(|worker| worker.source_usage_records.is_empty()),
            "native source accounting requires delegated format4"
        );
        self.state
            .validate_worker_origins()
            .map_err(anyhow::Error::msg)?;
        self.state
            .coordination
            .validate_replay()
            .map_err(anyhow::Error::msg)?;
        anyhow::ensure!(
            self.record_writers.len() <= MAX_AGENT_WORKER_RECORDS * 2
                && self.writer_sequences.len() <= MAX_AGENT_WORKER_RECORDS * 2,
            "delegated writer provenance exceeds its capacity"
        );
        for writer in self
            .record_writers
            .values()
            .chain(self.writer_sequences.keys())
        {
            anyhow::ensure!(
                valid_store_writer(writer),
                "invalid delegated writer identity"
            );
        }
        Ok(())
    }
}

pub(super) struct SubAgentStoreTransaction {
    _file: fs::File,
    _permit: Option<SessionWritePermit<'static>>,
    thread: std::thread::ThreadId,
    pub(super) image: DurableSubAgentStore,
    pub(super) publishes: u64,
}

pub(super) struct SubAgentStoreAuthority {
    pub(super) state_root: PathBuf,
    pub(super) path: PathBuf,
    pub(super) writer: String,
    _lease: Arc<SessionWriterLease>,
    pub(super) owned: parking_lot::Mutex<HashMap<String, u64>>,
    pub(super) evicted: parking_lot::Mutex<HashSet<String>>,
    pub(super) transaction: parking_lot::Mutex<Option<SubAgentStoreTransaction>>,
    pub(super) revision: std::sync::atomic::AtomicU64,
    pub(super) published_sequence: std::sync::atomic::AtomicU64,
}

pub(super) struct SubAgentStoreTransactionLease {
    authority: Arc<SubAgentStoreAuthority>,
}

impl Drop for SubAgentStoreTransactionLease {
    fn drop(&mut self) {
        self.authority.transaction.lock().take();
    }
}

pub(super) fn valid_store_writer(writer: &str) -> bool {
    writer.starts_with("boot_")
        && writer.len() <= 64
        && writer
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}

fn open_store_private_file(root: &Path, path: &Path) -> Result<fs::File> {
    let path = checked_subagent_state_path(root, path)?;
    let parent = path
        .parent()
        .ok_or_else(|| anyhow!("delegated store lock has no parent"))?;
    let name = path
        .file_name()
        .and_then(std::ffi::OsStr::to_str)
        .ok_or_else(|| anyhow!("delegated store lock has no UTF-8 name"))?;
    let directory =
        codewhale_config::private_directory::PrivateDirectory::open_trusting_mount(parent)?;
    let file = directory.open_internal_file(name)?;
    anyhow::ensure!(
        directory.is_at_selected_path()?,
        "delegated store directory changed"
    );
    Ok(file)
}

fn acquire_store_transaction(root: &Path, path: &Path) -> Result<fs::File> {
    anyhow::ensure!(
        cfg!(any(unix, windows)),
        "delegated cross-process transactions are unsupported on this platform"
    );
    let file = open_store_private_file(root, &path.with_extension("transaction.lock"))?;
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match codewhale_util::lock::try_lock_file_exclusive(&file) {
            Ok(true) => return Ok(file),
            Ok(false) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            Ok(false) => {
                return Err(anyhow!(
                    "{COORDINATION_LOCK_TIMEOUT_MARKER}; retry delegated operation"
                ));
            }
            Err(error) => return Err(error.into()),
        }
    }
}

pub(super) fn decode_subagent_store(raw: &str, allow_legacy: bool) -> Result<DurableSubAgentStore> {
    let mut value: Value = serde_json::from_str(raw)?;
    let state = if value.get("state").is_some() {
        value.get_mut("state").expect("state checked")
    } else {
        &mut value
    };
    if let Some(workers) = state.get_mut("workers").and_then(Value::as_array_mut) {
        for worker in workers {
            if !worker.get("prepared_generation").is_none_or(Value::is_null)
                && let Some(object) = worker.as_object_mut()
            {
                object
                    .entry("prepared_previous_attempt_unsettled")
                    .or_insert(Value::Bool(true));
            }
        }
    }
    let object = value
        .as_object()
        .ok_or_else(|| anyhow!("delegated store must be an object"))?;
    let envelope = [
        "store_schema",
        "revision",
        "state",
        "record_writers",
        "writer_sequences",
    ]
    .iter()
    .any(|key| object.contains_key(*key));
    let mut store = if envelope {
        serde_json::from_value::<DurableSubAgentStore>(value)?
    } else {
        anyhow::ensure!(allow_legacy, "delegated store has no format3 discriminator");
        DurableSubAgentStore::from_legacy(serde_json::from_value::<PersistedSubAgentState>(value)?)
    };
    store.validate()?;
    Ok(store)
}

pub(super) fn read_durable_subagent_store(
    root: &Path,
    path: &Path,
) -> Result<DurableSubAgentStore> {
    decode_subagent_store(&read_subagent_state_file(root, path)?, false)
}

fn sync_subagent_store_directory(path: &Path) -> Result<()> {
    #[cfg(unix)]
    fs::File::open(path)?.sync_all()?;
    let _ = path;
    Ok(())
}

fn ensure_subagent_store_cutover(root: &Path, path: &Path) -> Result<()> {
    if path.file_name() != Some(std::ffi::OsStr::new(SUBAGENT_STATE_FILE)) {
        if !path.exists() {
            write_json_atomic(
                root,
                path,
                &DurableSubAgentStore::from_legacy(PersistedSubAgentState::default()),
            )?;
        } else {
            let raw = read_subagent_state_file(root, path)?;
            let store = decode_subagent_store(&raw, true)?;
            if serde_json::from_str::<Value>(&raw)?
                .get("store_schema")
                .is_none()
            {
                write_json_atomic(root, path, &store)?;
            }
        }
        return Ok(());
    }
    let parent = path
        .parent()
        .ok_or_else(|| anyhow!("delegated store has no parent"))?;
    let _ = codewhale_config::migrate_project_legacy_entry(root, "state");
    let legacy = parent.join(LEGACY_SUBAGENT_STATE_FILE);
    reject_state_path_symlinks(root, &legacy)?;
    if path.exists() {
        read_durable_subagent_store(root, path)?;
        anyhow::ensure!(
            legacy.is_dir(),
            "delegated v3 store lost its legacy-write tombstone; inspect retained data before continuing"
        );
        let _ =
            codewhale_config::private_directory::PrivateDirectory::inspect_trusting_mount(&legacy)?;
        return Ok(());
    }
    let staging = parent.join("subagents.v1.cutover");
    let backup_name = "legacy.json";
    let original_name = "original.json";
    if !legacy.is_dir() {
        let staged =
            codewhale_config::private_directory::PrivateDirectory::open_trusting_mount(&staging)?;
        let original = staging.join(original_name);
        let backup = staging.join(backup_name);
        let source = if legacy.is_file() {
            Some(legacy.clone())
        } else if original.is_file() {
            Some(original.clone())
        } else if backup.is_file() {
            Some(backup.clone())
        } else {
            None
        };
        let raw = source
            .as_ref()
            .map(|source| read_subagent_state_file(root, source))
            .transpose()?
            .unwrap_or(serde_json::to_string(&PersistedSubAgentState::default())?);
        let state = decode_subagent_store(&raw, true)?.state;
        anyhow::ensure!(
            serde_json::from_str::<Value>(&raw)?
                .get("store_schema")
                .is_none(),
            "legacy migration input is already a versioned envelope; retain it for inspection"
        );
        state
            .validate_worker_origins()
            .map_err(anyhow::Error::msg)?;
        let mut ledger = state.coordination.clone();
        ledger.validate_replay().map_err(anyhow::Error::msg)?;
        codewhale_util::utils::write_atomic(&backup, raw.as_bytes())?;
        if legacy.is_file() {
            anyhow::ensure!(
                !original.exists(),
                "delegated migration retains a previous legacy file; inspect both before retrying"
            );
            fs::rename(&legacy, &original)?;
            sync_subagent_store_directory(parent)?;
            sync_subagent_store_directory(&staging)?;
        }
        anyhow::ensure!(
            staged.is_at_selected_path()?,
            "delegated migration directory changed"
        );
        drop(staged);
        fs::rename(&staging, &legacy)?;
        sync_subagent_store_directory(parent)?;
    }
    let tombstone =
        codewhale_config::private_directory::PrivateDirectory::inspect_trusting_mount(&legacy)?;
    let raw = read_subagent_state_file(root, &legacy.join(backup_name))?;
    let state = decode_subagent_store(&raw, true)?.state;
    anyhow::ensure!(
        serde_json::from_str::<Value>(&raw)?
            .get("store_schema")
            .is_none(),
        "legacy tombstone backup is a versioned envelope; retain it for inspection"
    );
    state
        .validate_worker_origins()
        .map_err(anyhow::Error::msg)?;
    anyhow::ensure!(
        tombstone.is_at_selected_path()?,
        "delegated migration tombstone changed"
    );
    write_json_atomic(root, path, &DurableSubAgentStore::from_legacy(state))
}

pub(super) fn write_state_gitignore(root: &Path, path: &Path) -> Result<()> {
    let ignore = checked_subagent_state_path(root, &path.with_file_name(".gitignore"))?;
    match fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&ignore)
    {
        Ok(mut file) => file.write_all(b"*\n")?,
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

pub(super) fn store_writer_is_live(path: &Path, writer: &str) -> bool {
    if !valid_store_writer(writer) {
        return true;
    }
    let path = path.with_file_name(format!("subagents.v3.writer.{writer}.lock"));
    let Some(directory) = path.parent() else {
        return true;
    };
    let Ok(parent) =
        codewhale_config::private_directory::PrivateDirectory::inspect_trusting_mount(directory)
    else {
        return true;
    };
    let Some(name) = path.file_name().and_then(std::ffi::OsStr::to_str) else {
        return true;
    };
    let file = match parent.open_owned_file_for_read(name) {
        Ok(Some(file)) => file,
        Ok(None) | Err(_) => return true,
    };
    !matches!(
        codewhale_util::lock::try_lock_file_exclusive(&file),
        Ok(true)
    )
}

pub(super) fn live_foreign_store_owners(
    image: &DurableSubAgentStore,
    path: &Path,
    writer: &str,
) -> HashSet<String> {
    image
        .record_writers
        .iter()
        .filter(|(id, owner)| {
            owner.as_str() != writer
                && store_writer_is_live(path, owner)
                && image
                    .state
                    .workers
                    .iter()
                    .find(|record| &record.spec.worker_id == *id)
                    .map_or_else(
                        || {
                            image.state.agents.iter().any(|agent| {
                                &agent.id == *id && agent.status == SubAgentStatus::Running
                            })
                        },
                        |record| {
                            !record.status.is_terminal()
                                && !record.parked_at_turn_end
                                && !(record.status == AgentWorkerStatus::WaitingForUser
                                    && !image
                                        .state
                                        .agents
                                        .iter()
                                        .any(|agent| agent.id == record.spec.worker_id))
                        },
                    )
        })
        .map(|(id, _)| id.clone())
        .collect()
}

impl SubAgentStoreAuthority {
    pub(super) fn open(root: &Path, path: &Path, writer: &str) -> Result<Arc<Self>> {
        anyhow::ensure!(
            valid_store_writer(writer),
            "invalid delegated writer identity"
        );
        let permit = session_write_permit(root)?;
        let _opening = acquire_store_transaction(root, path)?;
        ensure_subagent_store_cutover(root, path)?;
        let image = read_durable_subagent_store(root, path)?;
        if let Err(error) = write_state_gitignore(root, path) {
            tracing::warn!(target: "subagent", %error, "could not ignore the delegated state directory");
        }
        sync_subagent_store_directory(
            path.parent()
                .ok_or_else(|| anyhow!("delegated store has no parent"))?,
        )?;
        let lease_path = path.with_file_name(format!("subagents.v3.writer.{writer}.lock"));
        let lease = open_store_private_file(root, &lease_path)?;
        anyhow::ensure!(
            codewhale_util::lock::try_lock_file_exclusive(&lease)?,
            "delegated writer identity is already live"
        );
        Ok(Arc::new(Self {
            state_root: root.to_path_buf(),
            path: path.to_path_buf(),
            writer: writer.into(),
            _lease: SessionWriterLease::retain(lease, permit.as_ref())?,
            owned: parking_lot::Mutex::new(HashMap::new()),
            evicted: parking_lot::Mutex::new(HashSet::new()),
            transaction: parking_lot::Mutex::new(None),
            revision: std::sync::atomic::AtomicU64::new(image.revision),
            published_sequence: std::sync::atomic::AtomicU64::new(
                image.writer_sequences.get(writer).copied().unwrap_or(0),
            ),
        }))
    }

    pub(super) fn writer_is_live(&self, writer: &str) -> bool {
        writer == self.writer || store_writer_is_live(&self.path, writer)
    }

    pub(super) fn is_current_transaction(&self) -> bool {
        self.transaction
            .lock()
            .as_ref()
            .is_some_and(|tx| tx.thread == std::thread::current().id())
    }

    pub(super) fn begin(self: &Arc<Self>) -> Result<SubAgentStoreTransactionLease> {
        let permit = session_write_permit(&self.state_root)?;
        anyhow::ensure!(
            self.transaction.lock().is_none(),
            "delegated store transaction already belongs to another thread"
        );
        let file = acquire_store_transaction(&self.state_root, &self.path)?;
        let image = read_durable_subagent_store(&self.state_root, &self.path)?;
        let observed = self.revision.load(std::sync::atomic::Ordering::Acquire);
        anyhow::ensure!(
            image.revision >= observed,
            "delegated store revision regressed; inspect retained state"
        );
        if image.revision > observed {
            sync_subagent_store_directory(
                self.path
                    .parent()
                    .ok_or_else(|| anyhow!("delegated store has no parent"))?,
            )?;
            self.revision
                .store(image.revision, std::sync::atomic::Ordering::Release);
            self.published_sequence.fetch_max(
                image
                    .writer_sequences
                    .get(&self.writer)
                    .copied()
                    .unwrap_or(0),
                std::sync::atomic::Ordering::AcqRel,
            );
        }
        *self.transaction.lock() = Some(SubAgentStoreTransaction {
            _file: file,
            _permit: permit,
            thread: std::thread::current().id(),
            image,
            publishes: 0,
        });
        Ok(SubAgentStoreTransactionLease {
            authority: self.clone(),
        })
    }

    pub(super) fn current_image(&self) -> Result<DurableSubAgentStore> {
        if let Some(tx) = self.transaction.lock().as_ref()
            && tx.thread == std::thread::current().id()
        {
            return Ok(tx.image.clone());
        }
        read_durable_subagent_store(&self.state_root, &self.path)
    }

    pub(super) fn publish(
        &self,
        value: &PersistedSubAgentState,
        terminal: Option<&str>,
        generation_prepare: Option<&str>,
    ) -> Result<HashSet<String>> {
        let _permit = session_write_permit(&self.state_root)?;
        let mut current = self.transaction.lock();
        if let Some(tx) = current.as_mut()
            && tx.thread == std::thread::current().id()
        {
            let evicted =
                self.merge_publish(&mut tx.image, value, terminal, true, generation_prepare)?;
            tx.publishes = tx.publishes.saturating_add(1);
            return Ok(evicted);
        }
        drop(current);
        anyhow::ensure!(
            generation_prepare.is_none(),
            "generation preparation requires its owned store transaction"
        );
        let _file = acquire_store_transaction(&self.state_root, &self.path)?;
        let mut image = read_durable_subagent_store(&self.state_root, &self.path)?;
        self.merge_publish(&mut image, value, terminal, false, None)
    }

    fn merge_publish(
        &self,
        image: &mut DurableSubAgentStore,
        value: &PersistedSubAgentState,
        terminal: Option<&str>,
        coordination: bool,
        generation_prepare: Option<&str>,
    ) -> Result<HashSet<String>> {
        value
            .validate_worker_origins()
            .map_err(anyhow::Error::msg)?;
        if let Some(id) = terminal {
            let candidate = value
                .workers
                .iter()
                .find(|worker| worker.spec.worker_id == id)
                .ok_or_else(|| anyhow!("terminal candidate is missing its worker"))?;
            anyhow::ensure!(
                candidate.status.is_terminal(),
                "terminal candidate is not terminal"
            );
            let stable_agent = |agent: Option<&PersistedSubAgent>| -> Result<Option<Value>> {
                agent
                    .map(|agent| {
                        let mut value = serde_json::to_value(agent)?;
                        if let Some(value) = value.as_object_mut() {
                            value.remove("updated_at_ms");
                            value.remove("duration_ms");
                            value.remove("queued_mail");
                            value.remove("usage");
                        }
                        Ok(value)
                    })
                    .transpose()
            };
            let stable_worker = |worker: &AgentWorkerRecord| -> Result<Value> {
                let mut value = serde_json::to_value(worker)?;
                if let Some(value) = value.as_object_mut() {
                    for key in [
                        "usage",
                        "usage_source_fingerprints",
                        "source_usage_records",
                        "legacy_unreported_usage",
                        "has_unreported_usage",
                        "updated_at_ms",
                    ] {
                        value.remove(key);
                    }
                }
                Ok(value)
            };
            if let Some(existing) = image
                .state
                .workers
                .iter()
                .find(|worker| worker.spec.worker_id == id)
                && stable_worker(existing)? == stable_worker(candidate)?
                && stable_agent(image.state.agents.iter().find(|agent| agent.id == id))?
                    == stable_agent(value.agents.iter().find(|agent| agent.id == id))?
            {
                sync_subagent_store_directory(
                    self.path
                        .parent()
                        .ok_or_else(|| anyhow!("delegated store has no parent"))?,
                )?;
                return Ok(HashSet::new());
            }
        }
        if image
            .writer_sequences
            .get(&self.writer)
            .is_some_and(|sequence| *sequence >= value.snapshot_sequence)
        {
            anyhow::ensure!(
                terminal.is_none(),
                "terminal candidate was superseded before durable commit; retain and inspect its winning result"
            );
            return Ok(HashSet::new());
        }
        let mut selected: HashSet<String> = self
            .owned
            .lock()
            .iter()
            .filter(|(_, min_seq)| **min_seq <= value.snapshot_sequence)
            .map(|(id, _)| id.clone())
            .collect();
        if let Some(id) = terminal {
            selected.insert(id.to_string());
        }
        if let Some(id) = generation_prepare {
            anyhow::ensure!(
                coordination && terminal.is_none(),
                "invalid generation preparation publication"
            );
            selected.insert(id.to_string());
        }
        for agent in &value.agents {
            if agent.session_boot_id == self.writer
                || !image.state.agents.iter().any(|saved| saved.id == agent.id)
                    && !image
                        .state
                        .workers
                        .iter()
                        .any(|saved| saved.spec.worker_id == agent.id)
            {
                selected.insert(agent.id.clone());
            }
        }
        let mut next = image.clone();
        for id in selected {
            let preparing = generation_prepare == Some(id.as_str());
            let retained_writer = next
                .record_writers
                .get(&id)
                .cloned()
                .filter(|writer| preparing && self.writer_is_live(writer));
            if let Some(writer) = next.record_writers.get(&id)
                && writer != &self.writer
                && self.writer_is_live(writer)
                && !preparing
            {
                return Err(anyhow!(
                    "delegated worker {id} belongs to a live foreign writer"
                ));
            }
            let incoming = value
                .workers
                .iter()
                .find(|worker| worker.spec.worker_id == id);
            let existing = next
                .state
                .workers
                .iter()
                .find(|worker| worker.spec.worker_id == id);
            let generation = |worker: &AgentWorkerRecord| {
                worker
                    .spec
                    .launch_manifest
                    .as_ref()
                    .map_or(0, |manifest| manifest.generation)
            };
            if preparing {
                let existing = existing
                    .cloned()
                    .map(normalize_worker_record)
                    .ok_or_else(|| anyhow!("prepared worker {id} has no durable record"))?;
                anyhow::ensure!(
                    !existing.prepared_previous_attempt_unsettled,
                    "worker {id} still has an unsettled previous launch"
                );
                let incoming = incoming
                    .ok_or_else(|| anyhow!("prepared worker {id} is absent from publication"))?;
                anyhow::ensure!(
                    !next.state.agents.iter().any(|agent| agent.id == id)
                        && !value.agents.iter().any(|agent| agent.id == id),
                    "generation preparation requires a headless worker"
                );
                let mut expected_spec = existing.spec.clone();
                let manifest = expected_spec
                    .launch_manifest
                    .as_mut()
                    .ok_or_else(|| anyhow!("prepared worker {id} has no launch manifest"))?;
                manifest.generation = manifest
                    .generation
                    .checked_add(1)
                    .ok_or_else(|| anyhow!("worker {id} launch generation is exhausted"))?;
                anyhow::ensure!(
                    incoming.spec == expected_spec,
                    "generation preparation changed the worker's exact launch authority"
                );
                let event = incoming
                    .events
                    .back()
                    .ok_or_else(|| anyhow!("prepared worker {id} has no event receipt"))?;
                let latest_seq = next
                    .state
                    .workers
                    .iter()
                    .flat_map(|record| &record.events)
                    .map(|event| event.seq)
                    .max()
                    .unwrap_or(0);
                anyhow::ensure!(
                    event.seq > latest_seq,
                    "generation preparation has a stale event sequence"
                );
                let mut sequence = event
                    .seq
                    .checked_sub(1)
                    .ok_or_else(|| anyhow!("invalid generation event sequence"))?;
                let expected =
                    existing.prepared_attempt(expected_spec, &mut sequence, incoming.updated_at_ms);
                anyhow::ensure!(
                    serde_json::to_value(&expected)? == serde_json::to_value(incoming)?,
                    "generation preparation changed unrelated worker receipts"
                );
                anyhow::ensure!(
                    next.state
                        .worker_origins
                        .as_ref()
                        .and_then(|origins| origins.get(&id))
                        == value
                            .worker_origins
                            .as_ref()
                            .and_then(|origins| origins.get(&id)),
                    "generation preparation changed worker provenance"
                );
            }
            if let (Some(existing), Some(incoming)) = (existing, incoming) {
                let same_assignment = existing.spec.run_id == incoming.spec.run_id
                    && existing.spec.session_name == incoming.spec.session_name;
                let reassigning_terminal_worker = coordination
                    && terminal.is_none()
                    && existing.status.is_terminal()
                    && !incoming.status.is_terminal()
                    && !same_assignment;
                let resolving_recovery = existing.recovery_interrupted
                    && !incoming.recovery_interrupted
                    && incoming.status.is_terminal();
                if !reassigning_terminal_worker {
                    anyhow::ensure!(
                        generation(incoming) >= generation(existing),
                        "delegated worker {id} has a newer durable launch generation"
                    );
                }
                if existing.status.is_terminal()
                    && incoming.status.is_terminal()
                    && generation(incoming) == generation(existing)
                    && !resolving_recovery
                {
                    anyhow::ensure!(
                        existing.status == incoming.status
                            && existing.result_summary == incoming.result_summary
                            && existing.error == incoming.error
                            && existing.completed_at_ms == incoming.completed_at_ms,
                        "delegated worker {id} already has a different winning terminal outcome"
                    );
                }
                if terminal == Some(id.as_str())
                    && existing.status.is_terminal()
                    && generation(incoming) == generation(existing)
                    && !resolving_recovery
                {
                    return Err(anyhow!(
                        "delegated worker {id} already has its winning durable terminal receipt"
                    ));
                }
            }
            if let (Some(existing), Some(incoming)) = (existing, incoming)
                && existing.status.is_terminal()
                && !incoming.status.is_terminal()
                && generation(incoming) <= generation(existing)
                && !(coordination
                    && terminal.is_none()
                    && (existing.spec.run_id != incoming.spec.run_id
                        || existing.spec.session_name != incoming.spec.session_name))
            {
                continue;
            }
            if terminal != Some(id.as_str())
                && let (Some(existing), Some(incoming)) = (existing, incoming)
                && !existing.status.is_terminal()
                && incoming.status.is_terminal()
                && value
                    .agents
                    .iter()
                    .any(|agent| agent.id == id && agent.status == SubAgentStatus::Running)
            {
                continue;
            }
            next.state.agents.retain(|agent| agent.id != id);
            next.state
                .workers
                .retain(|worker| worker.spec.worker_id != id);
            if let Some(agent) = value.agents.iter().find(|agent| agent.id == id) {
                next.state.agents.push(agent.clone());
            }
            if let Some(worker) = incoming {
                next.state.workers.push(worker.clone());
                next.record_writers.insert(
                    id.clone(),
                    retained_writer.unwrap_or_else(|| self.writer.clone()),
                );
            } else if value.agents.iter().any(|agent| agent.id == id) {
                next.record_writers.insert(id.clone(), self.writer.clone());
            } else {
                next.record_writers.remove(&id);
            }
            let origins = next.state.worker_origins.get_or_insert_with(HashMap::new);
            if let Some(origin) = value
                .worker_origins
                .as_ref()
                .and_then(|origins| origins.get(&id))
            {
                origins.insert(id.clone(), origin.clone());
            } else if let Some(worker) = incoming {
                origins.insert(
                    id.clone(),
                    WorkerOrigin::legacy(worker.owner_session_id.clone()),
                );
            } else {
                origins.remove(&id);
            }
            let writers = &next.record_writers;
            next.state.resume_targets.retain(|source, target| {
                (source != &id && target != &id)
                    || (source == &id
                        && writers
                            .get(target)
                            .is_some_and(|writer| writer != &self.writer))
            });
            for (source, target) in &value.resume_targets {
                if source == &id || target == &id {
                    next.state
                        .resume_targets
                        .insert(source.clone(), target.clone());
                }
            }
        }
        for agent in &mut next.state.agents {
            if next.state.resume_targets.contains_key(&agent.id) {
                agent.queued_mail.clear();
            }
        }
        if coordination {
            next.state.coordination = value.coordination.clone();
        }
        let origin_schema = next.state.schema_version.max(value.schema_version);
        next.state.schema_version = origin_schema;
        let ids = next
            .state
            .workers
            .iter()
            .map(|worker| worker.spec.worker_id.clone())
            .collect::<HashSet<_>>();
        next.state
            .worker_origins
            .get_or_insert_with(HashMap::new)
            .retain(|id, _| ids.contains(id));
        for worker in &next.state.workers {
            next.state
                .worker_origins
                .as_mut()
                .unwrap()
                .entry(worker.spec.worker_id.clone())
                .or_insert_with(|| WorkerOrigin::legacy(worker.owner_session_id.clone()));
        }
        if origin_schema == 1 {
            next.state.worker_origins = None;
        }
        next.state.agents.sort_by(|a, b| a.id.cmp(&b.id));
        next.state
            .workers
            .sort_by(|a, b| a.spec.worker_id.cmp(&b.spec.worker_id));
        let retained_writers = next
            .record_writers
            .values()
            .cloned()
            .collect::<HashSet<_>>();
        next.writer_sequences
            .retain(|writer, _| retained_writers.contains(writer) || self.writer_is_live(writer));
        next.writer_sequences
            .insert(self.writer.clone(), value.snapshot_sequence);
        next.state.snapshot_sequence = next.state.snapshot_sequence.max(value.snapshot_sequence);
        next.revision = next
            .revision
            .checked_add(1)
            .ok_or_else(|| anyhow!("delegated store revision exhausted"))?;
        if next
            .state
            .workers
            .iter()
            .any(|worker| !worker.source_usage_records.is_empty())
        {
            next.store_schema = 4;
        }
        next.validate()?;
        let (payload, evicted) = compact_durable_store_to_fit(
            &mut next,
            &self.state_root,
            &self.path,
            &self.writer,
            terminal,
        )?;
        next.validate()?;
        write_serialized_store_atomic(&self.state_root, &self.path, &payload)?;
        self.revision
            .store(next.revision, std::sync::atomic::Ordering::Release);
        self.published_sequence.store(
            value.snapshot_sequence,
            std::sync::atomic::Ordering::Release,
        );
        {
            let mut owned = self.owned.lock();
            owned.retain(|_, min_seq| *min_seq > value.snapshot_sequence);
            for (id, writer) in &next.record_writers {
                if writer == &self.writer {
                    owned.entry(id.clone()).or_insert(0);
                }
            }
        }
        if !evicted.is_empty() {
            self.evicted.lock().extend(evicted.iter().cloned());
        }
        *image = next;
        Ok(evicted)
    }
}

pub(super) fn serialize_durable_store(value: &DurableSubAgentStore) -> Result<Vec<u8>> {
    if value.state.agents.is_empty()
        && value.state.workers.is_empty()
        && value.state.coordination.decisions.is_empty()
        && value.state.coordination.write_claims.is_empty()
        && value.state.coordination.reconciliations.is_empty()
        && value.state.coordination.projections.is_empty()
        && value.state.coordination.contentions.is_empty()
    {
        serde_json::to_vec_pretty(value).map_err(Into::into)
    } else {
        serde_json::to_vec(value).map_err(Into::into)
    }
}

fn approximate_json_bytes<T: Serialize>(value: &T) -> usize {
    let mut counter = codewhale_util::utils::CountingWriter::new();
    serde_json::to_writer(&mut counter, value).map_or(0, |()| counter.count())
}

fn store_worker_is_reclaimable_waiting(
    store: &DurableSubAgentStore,
    worker: &AgentWorkerRecord,
    writer: &str,
) -> bool {
    if worker.status != AgentWorkerStatus::WaitingForUser {
        return false;
    }
    if worker.parked_at_turn_end {
        return true;
    }
    match store
        .state
        .agents
        .iter()
        .find(|agent| agent.id == worker.spec.worker_id)
    {
        None => true,
        Some(agent) => agent.status != SubAgentStatus::Running || agent.session_boot_id != writer,
    }
}

fn store_protected_ids(
    store: &DurableSubAgentStore,
    writer: &str,
    protected_id: Option<&str>,
    foreign_live: &HashSet<String>,
) -> HashSet<String> {
    let mut protected = foreign_live.clone();
    if let Some(id) = protected_id {
        protected.insert(id.to_string());
    }
    for agent in &store.state.agents {
        if agent.status == SubAgentStatus::Running {
            protected.insert(agent.id.clone());
        }
    }
    for worker in &store.state.workers {
        let live_worker = !worker.status.is_terminal()
            && !store_worker_is_reclaimable_waiting(store, worker, writer);
        let fleet_recovery = worker.spec.launch_manifest.is_some() && worker.recovery_interrupted;
        if live_worker || worker.prepared_generation.is_some() || fleet_recovery {
            protected.insert(worker.spec.worker_id.clone());
        }
    }
    let worker_by_id: HashMap<&str, &AgentWorkerRecord> = store
        .state
        .workers
        .iter()
        .map(|worker| (worker.spec.worker_id.as_str(), worker))
        .collect();
    let mut pending: Vec<String> = protected.iter().cloned().collect();
    while let Some(id) = pending.pop() {
        if let Some(worker) = worker_by_id.get(id.as_str()) {
            for ancestor in worker
                .spec
                .parent_run_id
                .iter()
                .chain(worker.parent_run_id.iter())
                .chain(
                    worker
                        .spec
                        .launch_manifest
                        .as_ref()
                        .and_then(|manifest| manifest.resume_from_agent_id.as_ref()),
                )
            {
                if protected.insert(ancestor.clone()) {
                    pending.push(ancestor.clone());
                }
            }
        }
        for (source, target) in &store.state.resume_targets {
            if target.as_str() == id.as_str() && protected.insert(source.clone()) {
                pending.push(source.clone());
            }
        }
    }
    protected
}

fn evict_store_records(
    store: &mut DurableSubAgentStore,
    evicted: &HashSet<String>,
    path: &Path,
    writer: &str,
) {
    store
        .state
        .agents
        .retain(|agent| !evicted.contains(&agent.id));
    store
        .state
        .workers
        .retain(|worker| !evicted.contains(&worker.spec.worker_id));
    if let Some(origins) = store.state.worker_origins.as_mut() {
        origins.retain(|id, _| !evicted.contains(id));
    }
    store.record_writers.retain(|id, _| !evicted.contains(id));
    let remaining_ids: HashSet<String> = store
        .state
        .agents
        .iter()
        .map(|agent| agent.id.clone())
        .chain(
            store
                .state
                .workers
                .iter()
                .map(|worker| worker.spec.worker_id.clone()),
        )
        .collect();
    store.state.resume_targets.retain(|source, target| {
        !evicted.contains(source)
            && !evicted.contains(target)
            && (remaining_ids.contains(source) || remaining_ids.contains(target))
    });
    let retained_writers: HashSet<String> = store.record_writers.values().cloned().collect();
    store.writer_sequences.retain(|w, _| {
        w == writer || retained_writers.contains(w) || store_writer_is_live(path, w)
    });
}

fn truncate_oversized_text(slot: &mut Option<String>) -> bool {
    let Some(text) = slot.as_deref() else {
        return false;
    };
    if text.len() <= COMPACT_STORE_TEXT_PREVIEW_CHARS {
        return false;
    }
    let truncated = truncate_preview(text, COMPACT_STORE_TEXT_PREVIEW_CHARS);
    if truncated.len() < text.len() {
        *slot = Some(truncated);
        true
    } else {
        false
    }
}

fn compact_durable_store_to_fit(
    store: &mut DurableSubAgentStore,
    state_root: &Path,
    path: &Path,
    writer: &str,
    protected_id: Option<&str>,
) -> Result<(Vec<u8>, HashSet<String>)> {
    let mut payload = serialize_durable_store(store)?;
    if payload.len() as u64 <= MAX_SUBAGENT_STATE_BYTES {
        return Ok((payload, HashSet::new()));
    }
    let initial_bytes = payload.len();
    let max_bytes = usize::try_from(MAX_SUBAGENT_STATE_BYTES).unwrap_or(usize::MAX);
    let foreign_live = live_foreign_store_owners(store, path, writer);
    let mut protected = store_protected_ids(store, writer, protected_id, &foreign_live);
    let awaiting_cancel: HashSet<String> = store
        .state
        .agents
        .iter()
        .filter(|agent| {
            agent.status == SubAgentStatus::Cancelled
                && agent.result.as_deref() == Some(CANCELLED_BY_PARENT_RESULT)
        })
        .map(|agent| agent.id.clone())
        .collect();

    let mut tier1_changed = false;
    for agent in &mut store.state.agents {
        if let Some(cp) = agent.checkpoint.as_mut()
            && !cp.messages.is_empty()
            && (!cp.continuable
                || checked_subagent_transcript_artifact_path(state_root, &agent.id)
                    .is_ok_and(|transcript| transcript.is_file()))
        {
            cp.omitted_messages = cp.message_count.max(cp.messages.len());
            cp.messages.clear();
            tier1_changed = true;
        }
    }
    for worker in &mut store.state.workers {
        if worker.delivery_evidence.checked
            && worker.delivery_evidence.has_baseline()
            && !awaiting_cancel.contains(&worker.spec.worker_id)
        {
            worker.delivery_evidence.clear_baseline();
            tier1_changed = true;
        }
    }
    if tier1_changed {
        payload = serialize_durable_store(store)?;
        if payload.len() as u64 <= MAX_SUBAGENT_STATE_BYTES {
            return Ok((payload, HashSet::new()));
        }
    }

    let mut tier2_changed = false;
    for agent in &mut store.state.agents {
        if agent.status != SubAgentStatus::Running
            && let Some(cp) = agent.checkpoint.as_mut()
            && !cp.messages.is_empty()
            && !(protected_id == Some(agent.id.as_str()) && cp.continuable)
        {
            cp.omitted_messages = cp.message_count.max(cp.messages.len());
            cp.messages.clear();
            tier2_changed = true;
        }
    }
    for worker in &mut store.state.workers {
        if worker.status.is_terminal() {
            if worker.delivery_evidence.has_baseline()
                && !(protected_id == Some(worker.spec.worker_id.as_str())
                    && awaiting_cancel.contains(&worker.spec.worker_id))
            {
                worker.delivery_evidence.clear_baseline();
                tier2_changed = true;
            }
            if !protected.contains(&worker.spec.worker_id)
                && worker.events.len() > 2
                && let (Some(first), Some(last)) =
                    (worker.events.pop_front(), worker.events.pop_back())
            {
                worker.events.clear();
                worker.events.push_back(first);
                worker.events.push_back(last);
                tier2_changed = true;
            }
        }
    }
    if tier2_changed {
        payload = serialize_durable_store(store)?;
        if payload.len() as u64 <= MAX_SUBAGENT_STATE_BYTES {
            tracing::warn!(
                target: "subagent",
                initial_bytes,
                final_bytes = payload.len(),
                tier = 2,
                "compacted delegated sub-agent store to fit within the 16 MiB limit"
            );
            return Ok((payload, HashSet::new()));
        }
    }

    protected.extend(
        store
            .state
            .workers
            .iter()
            .filter(|worker| worker.parent_outcome_due())
            .map(|worker| worker.spec.worker_id.clone()),
    );
    let mut candidate_ids = HashSet::new();
    for agent in &store.state.agents {
        if !protected.contains(&agent.id) && agent.status != SubAgentStatus::Running {
            candidate_ids.insert(agent.id.clone());
        }
    }
    for worker in &store.state.workers {
        let id = &worker.spec.worker_id;
        if !protected.contains(id)
            && (worker.status.is_terminal()
                || store_worker_is_reclaimable_waiting(store, worker, writer))
        {
            candidate_ids.insert(id.clone());
        }
    }
    let mut candidates: Vec<(u8, u64, String, usize)> = candidate_ids
        .into_iter()
        .map(|id| {
            let agent = store.state.agents.iter().find(|agent| agent.id == id);
            let worker = store
                .state
                .workers
                .iter()
                .find(|worker| worker.spec.worker_id == id);
            let priority = u8::from(worker.is_some_and(|w| !w.status.is_terminal()));
            let anchor_ms = worker
                .map(|w| w.completed_at_ms.unwrap_or(w.updated_at_ms))
                .or_else(|| agent.map(|a| a.updated_at_ms))
                .unwrap_or(0);
            let bytes =
                agent.map_or(0, approximate_json_bytes) + worker.map_or(0, approximate_json_bytes);
            (priority, anchor_ms, id, bytes)
        })
        .collect();
    candidates.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| a.1.cmp(&b.1))
            .then_with(|| a.2.cmp(&b.2))
    });

    let mut evicted_ids = HashSet::new();
    let mut cursor = 0usize;
    while payload.len() as u64 > MAX_SUBAGENT_STATE_BYTES && cursor < candidates.len() {
        let excess = payload.len().saturating_sub(max_bytes);
        let mut batch = HashSet::new();
        let mut freed = 0usize;
        while cursor < candidates.len() && (batch.is_empty() || freed < excess) {
            let (_, _, id, bytes) = &candidates[cursor];
            batch.insert(id.clone());
            freed = freed.saturating_add(*bytes);
            cursor += 1;
        }
        evict_store_records(store, &batch, path, writer);
        evicted_ids.extend(batch);
        payload = serialize_durable_store(store)?;
    }
    if payload.len() as u64 <= MAX_SUBAGENT_STATE_BYTES {
        tracing::warn!(
            target: "subagent",
            initial_bytes,
            final_bytes = payload.len(),
            evicted = evicted_ids.len(),
            tier = 3,
            "compacted delegated sub-agent store to fit within the 16 MiB limit"
        );
        return Ok((payload, evicted_ids));
    }

    let mut tier4_changed = false;
    if let Some(terminal_id) = protected_id {
        for agent in &mut store.state.agents {
            if agent.id != terminal_id
                && !foreign_live.contains(&agent.id)
                && let Some(cp) = agent.checkpoint.as_mut()
                && !cp.messages.is_empty()
            {
                cp.omitted_messages = cp.message_count.max(cp.messages.len());
                cp.messages.clear();
                tier4_changed = true;
            }
        }
        if tier4_changed {
            payload = serialize_durable_store(store)?;
        }
        if payload.len() as u64 > MAX_SUBAGENT_STATE_BYTES {
            let mut settled_agent_indices: Vec<(u64, usize)> = store
                .state
                .agents
                .iter()
                .enumerate()
                .filter(|(_, agent)| {
                    agent.id != terminal_id
                        && !foreign_live.contains(&agent.id)
                        && agent.status != SubAgentStatus::Running
                })
                .map(|(index, agent)| (agent.updated_at_ms, index))
                .collect();
            settled_agent_indices.sort_unstable();
            let mut truncated_any = false;
            for (_, index) in settled_agent_indices {
                if truncate_oversized_text(&mut store.state.agents[index].result) {
                    truncated_any = true;
                }
            }
            let mut settled_worker_indices: Vec<(u64, usize)> = store
                .state
                .workers
                .iter()
                .enumerate()
                .filter(|(_, worker)| {
                    worker.spec.worker_id != terminal_id
                        && !foreign_live.contains(&worker.spec.worker_id)
                        && (worker.status.is_terminal()
                            || store_worker_is_reclaimable_waiting(store, worker, writer))
                })
                .map(|(index, worker)| {
                    (
                        worker.completed_at_ms.unwrap_or(worker.updated_at_ms),
                        index,
                    )
                })
                .collect();
            settled_worker_indices.sort_unstable();
            for (_, index) in settled_worker_indices {
                let worker = &mut store.state.workers[index];
                if truncate_oversized_text(&mut worker.latest_message) {
                    truncated_any = true;
                }
                for event in &mut worker.events {
                    if truncate_oversized_text(&mut event.message) {
                        truncated_any = true;
                    }
                }
            }
            if truncated_any {
                tier4_changed = true;
                payload = serialize_durable_store(store)?;
            }
        }
        if tier4_changed && payload.len() as u64 <= MAX_SUBAGENT_STATE_BYTES {
            tracing::warn!(
                target: "subagent",
                initial_bytes,
                final_bytes = payload.len(),
                evicted = evicted_ids.len(),
                tier = 4,
                "compacted delegated sub-agent store to fit within the 16 MiB limit"
            );
            return Ok((payload, evicted_ids));
        }
    }

    if tier2_changed || !evicted_ids.is_empty() || tier4_changed {
        tracing::warn!(
            target: "subagent",
            initial_bytes,
            final_bytes = payload.len(),
            evicted = evicted_ids.len(),
            "delegated sub-agent store still exceeds the 16 MiB limit after compaction"
        );
    }
    bail!(
        "{SUBAGENT_STORE_SIZE_LIMIT_MARKER} ({} bytes after compaction)",
        payload.len()
    );
}

fn write_serialized_store_atomic(state_root: &Path, path: &Path, payload: &[u8]) -> Result<()> {
    let state_root = normalize_subagent_workspace(state_root);
    reject_state_path_symlinks(&state_root, path)?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    anyhow::ensure!(
        payload.len() as u64 <= MAX_SUBAGENT_STATE_BYTES,
        "{SUBAGENT_STORE_SIZE_LIMIT_MARKER}"
    );
    codewhale_util::utils::write_atomic(path, payload)?;
    if let Some(parent) = path.parent() {
        sync_subagent_store_directory(parent)?;
    }
    Ok(())
}

pub(super) fn write_json_atomic(
    state_root: &Path,
    path: &Path,
    value: &DurableSubAgentStore,
) -> Result<()> {
    let payload = serialize_durable_store(value)?;
    write_serialized_store_atomic(state_root, path, &payload)
}

#[cfg(test)]
mod tests {
    use super::*;
    use codewhale_config::ephemeral_sessions::{
        begin_ephemeral_sessions, discard_ephemeral_sessions, discard_ephemeral_sessions_on_exit,
        ephemeral_sessions_root, redirected,
    };

    #[test]
    fn ephemeral_publish_cannot_recreate_a_store_after_teardown() -> Result<()> {
        const CHILD: &str = "CODEWHALE_TEST_EPHEMERAL_PUBLISHER";
        if std::env::var_os(CHILD).is_none() {
            let temp = tempfile::tempdir()?;
            let output = std::process::Command::new(std::env::current_exe()?)
                .args(["--exact", "tools::subagent::store::tests::ephemeral_publish_cannot_recreate_a_store_after_teardown"])
                .env(CHILD, "1")
                .env("TMPDIR", temp.path())
                .env("TEMP", temp.path())
                .env("TMP", temp.path())
                .output()?;
            assert!(
                output.status.success()
                    && String::from_utf8_lossy(&output.stdout).contains("1 passed"),
                "{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            return Ok(());
        }

        begin_ephemeral_sessions()?;
        let root = ephemeral_sessions_root().expect("temporary root");
        let path = default_state_path(&root)?;
        let authority = SubAgentStoreAuthority::open(&root, &path, "boot_temporary")?;
        let lease = authority.begin()?;
        let payload = PersistedSubAgentState {
            snapshot_sequence: 1,
            ..Default::default()
        };
        let publisher = authority.clone();
        let writer = std::thread::spawn(move || publisher.publish(&payload, None, None));
        let started = Instant::now();
        discard_ephemeral_sessions_on_exit();
        assert!(started.elapsed() < Duration::from_secs(3));
        assert!(redirected("sessions").is_err());
        assert!(root.join(".owner.lock").is_file());
        assert!(
            authority
                .publish(&PersistedSubAgentState::default(), None, None)
                .is_err()
        );
        drop(lease);
        if let Err(error) = writer.join().expect("publisher thread") {
            assert!(
                error.to_string().contains("temporary store is closed"),
                "{error}"
            );
        }
        discard_ephemeral_sessions();
        assert!(!root.exists());
        assert!(authority.begin().is_err());
        assert!(
            authority
                .publish(&PersistedSubAgentState::default(), None, None)
                .is_err()
        );
        assert!(SubAgentStoreAuthority::open(&root, &path, "boot_late").is_err());
        assert!(
            create_private_subagent_transcript(&root, &root.join("transcripts/late"), b"late")
                .is_err()
        );
        assert!(!root.exists());
        Ok(())
    }
}
