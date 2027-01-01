use super::{faults, *};
use crate::session_reconcile::SET_ASIDE_DIR;
use liblzma::read::XzDecoder;
use std::io::{BufReader, Read, Write};
use std::time::{Duration, SystemTime};

pub const COLD_SESSIONS_DIR: &str = ".archived";
pub(super) const COLD_GUARD_ID: &str = "codewhale-xz-cold-guard-v1";
const GUARD_FORMAT: &str = "codewhale-compacted-sessions-v1";
const NEVER_SUPPORTED_SCHEMA: u32 = 1_000_000;
pub(super) const COLD_SUFFIX: &str = ".json.xz";
pub(super) const COLD_STAGING_DIR: &str = ".staging";
const STAGING_STALE_AFTER: Duration = Duration::from_secs(60 * 60);
const OPEN_ATTEMPTS: usize = 3;

pub enum DocumentReader {
    Flat(fs::File),
    Cold(Box<XzDecoder<BufReader<fs::File>>>),
}

impl DocumentReader {
    pub(super) fn cold(file: fs::File) -> Self {
        Self::Cold(Box::new(XzDecoder::new(BufReader::new(file))))
    }

    pub(super) fn document_len(path: &Path) -> io::Result<u64> {
        match open_document(path)? {
            Self::Flat(file) => Ok(file.metadata()?.len()),
            mut cold => io::copy(&mut cold, &mut io::sink()),
        }
    }
}

impl Read for DocumentReader {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Flat(file) => file.read(buffer),
            Self::Cold(decoder) => decoder.read(buffer),
        }
    }
}

#[derive(Debug, Clone)]
pub struct StoredDocument {
    pub id: String,
    pub path: PathBuf,
    pub logical_path: PathBuf,
    pub cold: bool,
    pub(super) metadata: fs::Metadata,
}

pub fn cold_document_id(path: &Path) -> Option<&str> {
    let id = path.file_name()?.to_str()?.strip_suffix(COLD_SUFFIX)?;
    codewhale_runtime::artifacts::is_valid_session_id(id).then_some(id)
}

pub fn open_document(path: &Path) -> io::Result<DocumentReader> {
    if cold_document_id(path).is_some() {
        return open_private_read_file(path).map(DocumentReader::cold);
    }
    let mut missing = None;
    for _ in 0..OPEN_ATTEMPTS {
        match open_private_read_file(path) {
            Ok(file) => return Ok(DocumentReader::Flat(file)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                missing.get_or_insert(error);
            }
            Err(error) => return Err(error),
        }
        let Some(cold) = cold_path_for(path)? else {
            break;
        };
        match open_private_read_file(&cold) {
            Ok(file) => return Ok(DocumentReader::cold(file)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    match open_private_read_file(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Err(missing.unwrap_or(error)),
        result => result.map(DocumentReader::Flat),
    }
}

pub fn document_exists(path: &Path) -> bool {
    path.is_file() || matches!(cold_path_for(path), Ok(Some(_)))
}

pub(super) fn cold_path_for(path: &Path) -> io::Result<Option<PathBuf>> {
    let (Some(dir), Some(id)) = (
        path.parent(),
        path.extension()
            .filter(|extension| *extension == "json")
            .and_then(|_| path.file_stem())
            .and_then(|stem| stem.to_str()),
    ) else {
        return Ok(None);
    };
    if !codewhale_runtime::artifacts::is_valid_session_id(id) {
        return Ok(None);
    }
    let mut newest: Option<(SystemTime, PathBuf)> = None;
    for path in cold_paths(dir, id)? {
        let modified = fs::symlink_metadata(&path)
            .and_then(|metadata| metadata.modified())
            .unwrap_or(SystemTime::UNIX_EPOCH);
        if newest.as_ref().is_none_or(|(known, _)| modified > *known) {
            newest = Some((modified, path));
        }
    }
    Ok(newest.map(|(_, path)| path))
}

pub(super) fn cold_paths(sessions_dir: &Path, id: &str) -> io::Result<Vec<PathBuf>> {
    let name = format!("{id}{COLD_SUFFIX}");
    let mut found = Vec::new();
    for day in day_dirs(sessions_dir)? {
        let path = day.join(&name);
        match fs::symlink_metadata(&path) {
            Ok(_) => found.push(path),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    Ok(found)
}

pub(super) fn checked_cold_root(sessions_dir: &Path) -> io::Result<Option<PathBuf>> {
    checked_store_dir(sessions_dir.join(COLD_SESSIONS_DIR))
}

fn checked_store_dir(root: PathBuf) -> io::Result<Option<PathBuf>> {
    let metadata = match fs::symlink_metadata(&root) {
        Ok(metadata) => metadata,
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            ) =>
        {
            return Ok(None);
        }
        Err(error) => return Err(error),
    };
    if codewhale_util::path_identity::metadata_is_link_or_reparse(&metadata) || !metadata.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "compacted session store {} must be a real directory",
                root.display()
            ),
        ));
    }
    Ok(Some(root))
}

pub(super) fn day_dirs(sessions_dir: &Path) -> io::Result<Vec<PathBuf>> {
    let Some(root) = checked_cold_root(sessions_dir)? else {
        return Ok(Vec::new());
    };
    let mut level = vec![root];
    for digits in [4, 2, 2] {
        let mut next = Vec::new();
        for dir in level {
            let entries = match fs::read_dir(&dir) {
                Ok(entries) => entries,
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(error) => return Err(error),
            };
            for entry in entries {
                let entry = entry?;
                if entry.file_name().to_str().is_some_and(|name| {
                    name.len() == digits && name.bytes().all(|byte| byte.is_ascii_digit())
                }) && entry.file_type()?.is_dir()
                {
                    next.push(entry.path());
                }
            }
        }
        level = next;
    }
    level.sort();
    Ok(level)
}

pub fn cold_documents(sessions_dir: &Path) -> io::Result<Vec<StoredDocument>> {
    let mut documents: BTreeMap<String, StoredDocument> = BTreeMap::new();
    for day in day_dirs(sessions_dir)? {
        let entries = match fs::read_dir(&day) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        for entry in entries {
            let entry = entry?;
            let path = entry.path();
            let Some(id) = cold_document_id(&path).map(str::to_owned) else {
                continue;
            };
            let metadata = match entry.metadata() {
                Ok(metadata) if metadata.is_file() => metadata,
                Ok(_) => continue,
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(error) => return Err(error),
            };
            let newer = documents
                .get(&id)
                .is_none_or(|known| metadata.modified().ok() > known.metadata.modified().ok());
            if newer {
                documents.insert(
                    id.clone(),
                    StoredDocument {
                        logical_path: sessions_dir.join(format!("{id}.json")),
                        id,
                        path,
                        cold: true,
                        metadata,
                    },
                );
            }
        }
    }
    Ok(documents.into_values().collect())
}

pub fn unshadowed_cold_documents(sessions_dir: &Path) -> io::Result<Vec<StoredDocument>> {
    let mut documents = cold_documents(sessions_dir)?;
    documents.retain(|document| {
        matches!(fs::symlink_metadata(&document.logical_path), Err(error) if error.kind() == io::ErrorKind::NotFound)
    });
    Ok(documents)
}

pub(super) fn private_dir(path: &Path) -> io::Result<()> {
    match fs::create_dir(path) {
        Ok(()) => {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt as _;
                fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
            }
            if let Some(parent) = path.parent() {
                sync_directory(parent);
            }
            Ok(())
        }
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            let metadata = fs::symlink_metadata(path)?;
            if codewhale_util::path_identity::metadata_is_link_or_reparse(&metadata)
                || !metadata.is_dir()
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("{} must be a real directory", path.display()),
                ));
            }
            Ok(())
        }
        Err(error) => Err(error),
    }
}

pub(super) fn ensure_cold_root(sessions_dir: &Path) -> io::Result<PathBuf> {
    private_dir(&sessions_dir.join(COLD_SESSIONS_DIR))?;
    checked_cold_root(sessions_dir)?.ok_or_else(|| io::ErrorKind::NotFound.into())
}

pub(super) fn staging_file(sessions_dir: &Path) -> io::Result<tempfile::NamedTempFile> {
    let dir = ensure_cold_root(sessions_dir)?.join(COLD_STAGING_DIR);
    private_dir(&dir)?;
    tempfile::NamedTempFile::new_in(dir)
}

pub(super) fn sweep_staging(sessions_dir: &Path) {
    let Ok(Some(root)) = checked_cold_root(sessions_dir) else {
        return;
    };
    let Ok(entries) = fs::read_dir(root.join(COLD_STAGING_DIR)) else {
        return;
    };
    for entry in entries.flatten() {
        let stale = entry
            .metadata()
            .and_then(|metadata| metadata.modified())
            .is_ok_and(|modified| {
                modified
                    .elapsed()
                    .is_ok_and(|elapsed| elapsed > STAGING_STALE_AFTER)
            });
        if stale && entry.file_type().is_ok_and(|kind| kind.is_file()) {
            let _ = fs::remove_file(entry.path());
        }
    }
}

pub(super) fn carry_attributes(from: &fs::Metadata, to: &fs::File) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        to.set_permissions(fs::Permissions::from_mode(
            from.permissions().mode() & 0o777,
        ))?;
    }
    to.set_modified(from.modified()?)
}

pub(super) fn same_content(mut left: impl Read, mut right: impl Read) -> io::Result<bool> {
    let mut left_buffer = vec![0_u8; 256 * 1024];
    let mut right_buffer = vec![0_u8; 256 * 1024];
    loop {
        let count = read_full(&mut left, &mut left_buffer)?;
        if read_full(&mut right, &mut right_buffer)? != count
            || left_buffer[..count] != right_buffer[..count]
        {
            return Ok(false);
        }
        if count == 0 {
            return Ok(true);
        }
    }
}

fn read_full(reader: &mut impl Read, buffer: &mut [u8]) -> io::Result<usize> {
    let mut filled = 0;
    while filled < buffer.len() {
        match reader.read(&mut buffer[filled..]) {
            Ok(0) => break,
            Ok(count) => filled += count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(filled)
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ColdGuard {
    format: String,
    schema_version: u32,
    notice: String,
    clipboard_images: BTreeSet<String>,
}

fn guard_path(sessions_dir: &Path) -> PathBuf {
    sessions_dir
        .join("checkpoints")
        .join(format!("{COLD_GUARD_ID}.json"))
}

pub(crate) fn is_cold_guard(path: &Path) -> bool {
    path.file_stem()
        .is_some_and(|stem| stem.eq_ignore_ascii_case(COLD_GUARD_ID))
        && path
            .parent()
            .and_then(Path::file_name)
            .is_some_and(|dir| dir == "checkpoints")
        && read_guard(path).is_ok_and(|guard| guard.is_some())
}

fn read_guard(path: &Path) -> io::Result<Option<ColdGuard>> {
    let Some(parent) = path.parent() else {
        return Err(io::ErrorKind::InvalidInput.into());
    };
    if checked_store_dir(parent.to_owned())?.is_none() {
        return Ok(None);
    }
    let file = match open_private_read_file(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let guard: ColdGuard = serde_json::from_reader(BufReader::new(file))
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    if guard.format != GUARD_FORMAT || guard.schema_version != NEVER_SUPPORTED_SCHEMA {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "{} is not a recognized compaction record and was left untouched",
                path.display()
            ),
        ));
    }
    Ok(Some(guard))
}

pub(super) fn publish_guard(sessions_dir: &Path, images: BTreeSet<String>) -> io::Result<()> {
    let path = guard_path(sessions_dir);
    let known = read_guard(&path)?.map(|guard| guard.clipboard_images);
    if known.is_none() {
        let document = sessions_dir.join(format!("{COLD_GUARD_ID}.json"));
        if document.try_exists()? || cold_path_for(&document)?.is_some() {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "a session already uses the compaction record's name; no files were changed",
            ));
        }
    }
    if known.as_ref().is_some_and(|known| images.is_subset(known)) {
        return Ok(());
    }
    let mut clipboard_images = known.unwrap_or_default();
    clipboard_images.extend(images);
    let guard = ColdGuard {
        format: GUARD_FORMAT.to_owned(),
        schema_version: NEVER_SUPPORTED_SCHEMA,
        notice: "Some archived sessions are compacted under sessions/.archived. Older Codewhale versions cannot see them. Run `codewhale sessions compact --restore --apply` with a current version first.".to_string(),
        clipboard_images,
    };
    private_dir(&sessions_dir.join("checkpoints"))?;
    write_atomic(
        &path,
        &serde_json::to_vec(&guard).map_err(io::Error::other)?,
    )
}

pub(super) fn retire_guard_if_empty(sessions_dir: &Path) -> io::Result<()> {
    if !cold_documents(sessions_dir)?.is_empty() {
        return Ok(());
    }
    let path = guard_path(sessions_dir);
    if read_guard(&path)?.is_some() {
        fs::remove_file(path)?;
        sync_directory(&sessions_dir.join("checkpoints"));
    }
    if let Some(root) = checked_cold_root(sessions_dir)? {
        let _ = fs::remove_dir(root.join(COLD_STAGING_DIR));
        let _ = fs::remove_dir(root);
    }
    Ok(())
}

pub(super) struct MaintenanceLock {
    _file: fs::File,
}

impl MaintenanceLock {
    pub(super) fn acquire(sessions_dir: &Path) -> io::Result<Self> {
        let dir = sessions_dir.join(super::metadata_index::INDEX_DIR);
        private_dir(&dir)?;
        let file = open_private_lock_file(&dir.join("maintenance.lock"))?;
        match file.try_lock() {
            Ok(()) => Ok(Self { _file: file }),
            Err(fs::TryLockError::WouldBlock) => Err(io::Error::new(
                io::ErrorKind::ResourceBusy,
                "another Codewhale process is compacting or restoring sessions",
            )),
            Err(fs::TryLockError::Error(error)) => Err(error),
        }
    }
}

pub(super) fn remove_empty_days(sessions_dir: &Path, cold: &Path) {
    let root = sessions_dir.join(COLD_SESSIONS_DIR);
    let mut dir = cold.parent();
    while let Some(current) = dir.filter(|current| *current != root && current.starts_with(&root)) {
        if fs::remove_dir(current).is_err() {
            return;
        }
        dir = current.parent();
    }
}

pub(super) fn remove_cold(sessions_dir: &Path, cold: &Path) -> io::Result<()> {
    match fs::remove_file(cold) {
        Ok(()) => {
            if let Some(parent) = cold.parent() {
                sync_directory(parent);
            }
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    remove_empty_days(sessions_dir, cold);
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Settled {
    Flat,
    Cold,
}

pub(super) fn settle_superseded(
    sessions_dir: &Path,
    flat: &Path,
    cold: &Path,
) -> io::Result<Settled> {
    if same_content(
        open_private_read_file(flat)?,
        DocumentReader::cold(open_private_read_file(cold)?),
    )
    .unwrap_or(false)
    {
        remove_cold(sessions_dir, cold)?;
        return Ok(Settled::Flat);
    }
    let flat_updated = SessionManager::load_session_metadata(flat)?.updated_at;
    let cold_is_newer = SessionManager::load_session_metadata(cold)
        .is_ok_and(|metadata| metadata.updated_at > flat_updated);
    let (kept, older) = if cold_is_newer {
        (Settled::Cold, flat)
    } else {
        (Settled::Flat, cold)
    };
    let name = older
        .file_name()
        .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
    let aside = sessions_dir.join(SET_ASIDE_DIR);
    private_dir(&aside)?;
    let aside = aside.join(format!("superseded-{}", Uuid::new_v4().simple()));
    private_dir(&aside)?;
    fs::rename(older, aside.join(name))?;
    sync_directory(&aside);
    if let Some(parent) = older.parent() {
        sync_directory(parent);
    }
    if kept == Settled::Flat {
        remove_empty_days(sessions_dir, cold);
    }
    Ok(kept)
}

pub(super) fn thaw(sessions_dir: &Path, flat: &Path, cold: &Path) -> io::Result<()> {
    let source = open_private_read_file(cold)?;
    let attributes = source.metadata()?;
    let mut staged = staging_file(sessions_dir)?;
    io::copy(&mut DocumentReader::cold(source), staged.as_file_mut())?;
    staged.as_file_mut().flush()?;
    carry_attributes(&attributes, staged.as_file())?;
    staged.as_file().sync_all()?;
    faults::reached("thawed")?;
    match staged.persist_noclobber(flat) {
        Ok(_) => {
            sync_directory(sessions_dir);
            faults::reached("thaw-published")?;
        }
        Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => {
            return match settle_superseded(sessions_dir, flat, cold)? {
                Settled::Flat => Ok(()),
                Settled::Cold => Err(io::Error::new(
                    io::ErrorKind::ResourceBusy,
                    "session changed while it was restored; try again",
                )),
            };
        }
        Err(error) => return Err(error.error),
    }
    remove_cold(sessions_dir, cold)
}

impl SessionManager {
    pub(super) fn thaw_admitted(&self, flat: &Path) -> io::Result<()> {
        if !matches!(fs::symlink_metadata(flat), Err(error) if error.kind() == io::ErrorKind::NotFound)
        {
            return Ok(());
        }
        match cold_path_for(flat)? {
            Some(cold) => thaw(&self.sessions_dir, flat, &cold),
            None => Ok(()),
        }
    }

    pub(super) fn remove_documents(&self, id: &str, flat: &Path) -> io::Result<()> {
        match fs::remove_file(flat) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        super::metadata_index::forget_session(&self.sessions_dir, id.trim());
        let cold = cold_paths(&self.sessions_dir, id.trim())?;
        for cold in &cold {
            remove_cold(&self.sessions_dir, cold)?;
        }
        if !cold.is_empty()
            && let Ok(_maintenance) = MaintenanceLock::acquire(&self.sessions_dir)
        {
            retire_guard_if_empty(&self.sessions_dir)?;
        }
        Ok(())
    }

    pub(super) fn settle_shadowed_sessions(&self, stop: &impl Fn() -> bool) -> io::Result<()> {
        for document in cold_documents(&self.sessions_dir)? {
            if stop() {
                return Ok(());
            }
            if !document.logical_path.is_file() {
                continue;
            }
            let settled = self.with_session_file_lock(&document.id, || {
                if document.logical_path.is_file() && document.path.is_file() {
                    settle_superseded(&self.sessions_dir, &document.logical_path, &document.path)?;
                }
                Ok(())
            });
            if let Err(error) = settled {
                tracing::debug!(session_id = %document.id, %error, "two copies of a session were not settled");
            }
        }
        Ok(())
    }

    pub fn restore_session_document(&self, id: &str) -> io::Result<Option<PathBuf>> {
        let flat = self.validated_session_path(id)?;
        self.with_session_file_lock(id, || {
            self.thaw_admitted(&flat)?;
            Ok(flat.clone())
        })
    }
}
