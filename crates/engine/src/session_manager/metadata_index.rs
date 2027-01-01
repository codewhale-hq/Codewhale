use super::cold_store::{StoredDocument, private_dir};
use super::{faults, *};
use rusqlite::{Connection, OpenFlags, OptionalExtension as _, Transaction, params};
use std::collections::HashMap;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub(super) const INDEX_DIR: &str = ".index";
const INDEX_FILE: &str = "metadata-v1.sqlite3";
const INDEX_LEASE: &str = "metadata.lock";
const INDEX_BUSY_TIMEOUT: Duration = Duration::from_millis(250);
const COARSE_CLOCK_NANOS: i64 = 2_000_000_000;
pub(super) const INDEX_MIN_DOCUMENTS: usize = 64;
pub(super) const INDEX_BATCH: usize = 64;
const BUILDER: &str = concat!(env!("CARGO_PKG_VERSION"), ":full-v2");
const HEADER_BUILDER: &str = concat!(env!("CARGO_PKG_VERSION"), ":header-v2");
const MAX_INDEXED_CONTRIBUTIONS: usize = 64;
const MAX_INDEXED_FINGERPRINTS: usize = 1024;
const WATERMARK: &str = "backfill_watermark";
const COMPLETED_AT: &str = "backfill_completed_at";

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS sessions (
    path TEXT PRIMARY KEY NOT NULL,
    id TEXT NOT NULL,
    title TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    workspace TEXT NOT NULL,
    mode TEXT,
    provider TEXT NOT NULL,
    model TEXT NOT NULL,
    message_count INTEGER NOT NULL,
    archived INTEGER NOT NULL,
    parent_session_id TEXT,
    spawn_depth INTEGER NOT NULL,
    revision INTEGER,
    size INTEGER NOT NULL,
    modified_ns INTEGER NOT NULL,
    changed_ns INTEGER NOT NULL,
    inode INTEGER NOT NULL,
    indexed_ns INTEGER NOT NULL,
    builder TEXT NOT NULL,
    metadata TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS sessions_by_id ON sessions(id);
CREATE INDEX IF NOT EXISTS sessions_by_activity ON sessions(archived, updated_at);
CREATE TABLE IF NOT EXISTS state (key TEXT PRIMARY KEY NOT NULL, value TEXT NOT NULL);
";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Fingerprint {
    size: i64,
    modified_ns: i64,
    changed_ns: i64,
    inode: i64,
}

impl Fingerprint {
    pub(super) fn of(metadata: &fs::Metadata) -> Self {
        let modified_ns = metadata.modified().map_or(0, nanos);
        #[cfg(unix)]
        let (changed_ns, inode) = {
            use std::os::unix::fs::MetadataExt as _;
            (
                metadata
                    .ctime()
                    .saturating_mul(1_000_000_000)
                    .saturating_add(metadata.ctime_nsec()),
                metadata.ino().cast_signed(),
            )
        };
        #[cfg(not(unix))]
        let (changed_ns, inode) = (metadata.created().map_or(0, nanos), 0);
        Self {
            size: i64::try_from(metadata.len()).unwrap_or(i64::MAX),
            modified_ns,
            changed_ns,
            inode,
        }
    }

    fn settled(&self, indexed_ns: i64) -> bool {
        self.modified_ns % 1_000_000_000 != 0
            || indexed_ns.saturating_sub(self.modified_ns.max(self.changed_ns)) > COARSE_CLOCK_NANOS
    }
}

fn nanos(time: SystemTime) -> i64 {
    match time.duration_since(UNIX_EPOCH) {
        Ok(elapsed) => i64::try_from(elapsed.as_nanos()).unwrap_or(i64::MAX),
        Err(before) => i64::try_from(before.duration().as_nanos()).map_or(i64::MIN, |value| -value),
    }
}

pub(super) struct IndexedRow {
    pub(super) fingerprint: Fingerprint,
    trusted: bool,
    pub(super) header_only: bool,
    metadata: String,
}

impl IndexedRow {
    pub(super) fn matches(&self, fingerprint: &Fingerprint) -> bool {
        self.trusted && self.fingerprint == *fingerprint
    }

    pub(super) fn decode(&self, id: &str) -> Option<SessionMetadata> {
        serde_json::from_str::<SessionMetadata>(&self.metadata)
            .ok()
            .filter(|metadata| metadata.id == id || id.starts_with("session_"))
    }
}

pub(super) struct NewRow<'a> {
    key: String,
    fingerprint: Fingerprint,
    metadata: &'a SessionMetadata,
    header: Option<String>,
}

pub(super) fn needs_hydration(cost: &SessionCostSnapshot) -> bool {
    cost.accounted_usage_sources.len() > MAX_INDEXED_CONTRIBUTIONS
        || cost.usage_source_fingerprints.len() > MAX_INDEXED_FINGERPRINTS
}

impl<'a> NewRow<'a> {
    pub(super) fn capture(
        key: String,
        fingerprint: Fingerprint,
        metadata: &'a mut SessionMetadata,
    ) -> Option<Self> {
        let header = if needs_hydration(&metadata.cost) {
            let contributions = std::mem::take(&mut metadata.cost.accounted_usage_sources);
            let fingerprints = std::mem::take(&mut metadata.cost.usage_source_fingerprints);
            let document = serde_json::to_string(metadata);
            metadata.cost.accounted_usage_sources = contributions;
            metadata.cost.usage_source_fingerprints = fingerprints;
            Some(document.ok()?)
        } else {
            None
        };
        Some(Self {
            key,
            fingerprint,
            metadata,
            header,
        })
    }
}

pub(super) struct MetadataIndex {
    connection: Connection,
    _lease: fs::File,
}

fn damaged(error: &rusqlite::Error) -> bool {
    matches!(
        error.sqlite_error_code(),
        Some(
            rusqlite::ErrorCode::DatabaseCorrupt
                | rusqlite::ErrorCode::NotADatabase
                | rusqlite::ErrorCode::SchemaChanged
        )
    ) || matches!(error, rusqlite::Error::SqliteFailure(_, Some(message)) if message.contains("no such column"))
}

pub(super) fn document_key(sessions_dir: &Path, document: &StoredDocument) -> Option<String> {
    document
        .path
        .strip_prefix(sessions_dir)
        .ok()?
        .to_str()
        .map(|key| key.replace('\\', "/"))
}

fn index_path(sessions_dir: &Path) -> PathBuf {
    sessions_dir.join(INDEX_DIR).join(INDEX_FILE)
}

impl MetadataIndex {
    pub(super) fn open(sessions_dir: &Path) -> Option<Self> {
        for _ in 0..2 {
            match Self::try_open(sessions_dir) {
                Ok(index) => return Some(index),
                Err(OpenError::Damaged(reason)) => {
                    tracing::warn!(%reason, "session index is damaged; rebuilding it from the session files");
                    if !discard(sessions_dir) {
                        return None;
                    }
                }
                Err(OpenError::Unavailable(reason)) => {
                    tracing::debug!(%reason, "session index is unavailable; reading session files directly");
                    return None;
                }
            }
        }
        None
    }

    fn try_open(sessions_dir: &Path) -> Result<Self, OpenError> {
        #[cfg(unix)]
        let sessions_dir = fs::canonicalize(sessions_dir)?;
        #[cfg(unix)]
        let sessions_dir = sessions_dir.as_path();
        let dir = sessions_dir.join(INDEX_DIR);
        private_dir(&dir)?;
        let metadata = fs::symlink_metadata(&dir)?;
        if codewhale_util::path_identity::metadata_is_link_or_reparse(&metadata)
            || !metadata.is_dir()
        {
            return Err(OpenError::Unavailable(
                "index directory is not a real directory".to_string(),
            ));
        }
        let lease = open_private_lock_file(&dir.join(INDEX_LEASE))?;
        lease
            .try_lock_shared()
            .map_err(|error| OpenError::Unavailable(error.to_string()))?;
        let path = index_path(sessions_dir);
        drop(open_private_lock_file(&path)?);
        let connection = Connection::open_with_flags(
            &path,
            OpenFlags::SQLITE_OPEN_READ_WRITE
                | OpenFlags::SQLITE_OPEN_NO_MUTEX
                | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )?;
        connection.busy_timeout(INDEX_BUSY_TIMEOUT)?;
        connection.query_row("PRAGMA journal_mode=WAL", [], |_| Ok(()))?;
        connection.execute_batch(
            "PRAGMA synchronous=NORMAL; PRAGMA secure_delete=ON; PRAGMA trusted_schema=OFF;",
        )?;
        let ready = connection
            .query_row(
                "SELECT 1 FROM sqlite_master WHERE type='table' AND name='state'",
                [],
                |_| Ok(()),
            )
            .optional()?
            .is_some();
        if !ready {
            connection.execute_batch(&format!("BEGIN IMMEDIATE;{SCHEMA}COMMIT;"))?;
        }
        Ok(Self {
            connection,
            _lease: lease,
        })
    }

    pub(super) fn intact(&self) -> bool {
        self.connection
            .query_row("PRAGMA quick_check(1)", [], |row| row.get::<_, String>(0))
            .is_ok_and(|verdict| verdict == "ok")
    }

    pub(super) fn rows(&self) -> rusqlite::Result<HashMap<String, IndexedRow>> {
        let mut statement = self.connection.prepare(
            "SELECT path, size, modified_ns, changed_ns, inode, indexed_ns, builder, metadata FROM sessions",
        )?;
        let rows = statement.query_map([], |row| {
            let fingerprint = Fingerprint {
                size: row.get(1)?,
                modified_ns: row.get(2)?,
                changed_ns: row.get(3)?,
                inode: row.get(4)?,
            };
            let builder = row.get_ref(6)?.as_str().ok();
            let trusted = fingerprint.settled(row.get(5)?)
                && matches!(builder, Some(BUILDER | HEADER_BUILDER));
            Ok((
                row.get::<_, String>(0)?,
                IndexedRow {
                    fingerprint,
                    trusted,
                    header_only: builder == Some(HEADER_BUILDER),
                    metadata: row.get(7)?,
                },
            ))
        })?;
        rows.collect()
    }

    pub(super) fn store(
        &mut self,
        rows: &[NewRow<'_>],
        watermark: Option<&str>,
    ) -> rusqlite::Result<()> {
        let transaction = self
            .connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        for row in rows {
            put(&transaction, row)?;
        }
        if let Some(watermark) = watermark {
            set_state(&transaction, WATERMARK, watermark)?;
        }
        let _ = faults::reached("index-batch");
        transaction.commit()?;
        let _ = faults::reached("index-committed");
        Ok(())
    }

    pub(super) fn forget(&mut self, keys: &[String]) -> rusqlite::Result<()> {
        if keys.is_empty() {
            return Ok(());
        }
        let transaction = self
            .connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        {
            let mut statement = transaction.prepare("DELETE FROM sessions WHERE path = ?1")?;
            for key in keys {
                statement.execute([key])?;
            }
        }
        transaction.commit()?;
        self.truncate_log()
    }

    fn truncate_log(&self) -> rusqlite::Result<()> {
        let busy: bool =
            self.connection
                .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| row.get(0))?;
        if busy {
            tracing::debug!("session index log is in use; the last reader to close it removes it");
        }
        Ok(())
    }

    pub(super) fn watermark(&self) -> Option<String> {
        self.connection
            .query_row(
                "SELECT value FROM state WHERE key = ?1",
                [WATERMARK],
                |row| row.get(0),
            )
            .optional()
            .ok()
            .flatten()
    }

    pub(super) fn finish_backfill(&mut self) -> rusqlite::Result<()> {
        let transaction = self
            .connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        transaction.execute("DELETE FROM state WHERE key = ?1", [WATERMARK])?;
        let _ = faults::reached("index-finish");
        set_state(&transaction, COMPLETED_AT, &Utc::now().to_rfc3339())?;
        transaction.commit()
    }
}

fn put(transaction: &Transaction<'_>, row: &NewRow<'_>) -> rusqlite::Result<()> {
    let metadata = row.metadata;
    let document;
    let (builder, contents) = if let Some(header) = &row.header {
        (HEADER_BUILDER, header)
    } else {
        let Ok(full) = serde_json::to_string(metadata) else {
            return Ok(());
        };
        document = full;
        (BUILDER, &document)
    };
    transaction
        .prepare_cached(
            "INSERT OR REPLACE INTO sessions (path, id, title, created_at, updated_at, workspace, mode, provider, model, message_count, archived, parent_session_id, spawn_depth, revision, size, modified_ns, changed_ns, inode, indexed_ns, builder, metadata) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21)",
        )?
        .execute(params![
            row.key,
            metadata.id,
            metadata.title,
            metadata.created_at.timestamp_millis(),
            metadata.updated_at.timestamp_millis(),
            metadata.workspace.to_string_lossy(),
            metadata.mode,
            metadata
                .model_provider_id
                .as_deref()
                .unwrap_or(&metadata.model_provider),
            metadata.model,
            i64::try_from(metadata.message_count).unwrap_or(i64::MAX),
            metadata.archived,
            metadata.parent_session_id,
            metadata.spawn_depth,
            metadata
                .revision
                .and_then(|revision| i64::try_from(revision).ok()),
            row.fingerprint.size,
            row.fingerprint.modified_ns,
            row.fingerprint.changed_ns,
            row.fingerprint.inode,
            nanos(SystemTime::now()),
            builder,
            contents,
        ])?;
    Ok(())
}

fn set_state(transaction: &Transaction<'_>, key: &str, value: &str) -> rusqlite::Result<()> {
    transaction.execute(
        "INSERT OR REPLACE INTO state (key, value) VALUES (?1, ?2)",
        [key, value],
    )?;
    Ok(())
}

pub(super) fn index_exists(sessions_dir: &Path) -> bool {
    index_path(sessions_dir).is_file()
}

pub(super) fn discard_unneeded(sessions_dir: &Path) {
    if index_exists(sessions_dir) && !discard(sessions_dir) {
        tracing::debug!("session index is no longer needed but is in use; it was kept for now");
    }
}

pub(super) fn forget_session(sessions_dir: &Path, id: &str) {
    if !index_exists(sessions_dir) {
        return;
    }
    let Some(index) = MetadataIndex::open(sessions_dir) else {
        return;
    };
    let forgotten = index
        .connection
        .execute("DELETE FROM sessions WHERE id = ?1", [id])
        .and_then(|_| index.truncate_log());
    if let Err(error) = forgotten {
        drop(index);
        recover(sessions_dir, &error);
    }
}

pub(super) fn discard(sessions_dir: &Path) -> bool {
    let dir = sessions_dir.join(INDEX_DIR);
    if !fs::symlink_metadata(&dir).is_ok_and(|metadata| {
        metadata.is_dir() && !codewhale_util::path_identity::metadata_is_link_or_reparse(&metadata)
    }) {
        return false;
    }
    let Ok(lease) = open_private_lock_file(&dir.join(INDEX_LEASE)) else {
        return false;
    };
    if lease.try_lock().is_err() {
        return false;
    }
    ["", "-wal", "-shm", "-journal"].iter().all(|suffix| {
        match fs::remove_file(dir.join(format!("{INDEX_FILE}{suffix}"))) {
            Ok(()) => true,
            Err(error) => error.kind() == io::ErrorKind::NotFound,
        }
    })
}

pub(super) fn recover(sessions_dir: &Path, error: &rusqlite::Error) {
    if damaged(error) {
        tracing::warn!(%error, "session index is damaged; the session files are intact and it will be rebuilt");
        discard(sessions_dir);
    } else {
        tracing::debug!(%error, "session index was not used");
    }
}

enum OpenError {
    Damaged(String),
    Unavailable(String),
}

impl From<io::Error> for OpenError {
    fn from(error: io::Error) -> Self {
        Self::Unavailable(error.to_string())
    }
}

impl From<rusqlite::Error> for OpenError {
    fn from(error: rusqlite::Error) -> Self {
        if damaged(&error) {
            Self::Damaged(error.to_string())
        } else {
            Self::Unavailable(error.to_string())
        }
    }
}
