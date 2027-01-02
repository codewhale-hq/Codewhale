use super::cold_store::{StoredDocument, cold_documents_until};
use super::compact::{Moved, proceed, was_stopped};
use super::metadata_index::{
    Fingerprint, INDEX_BATCH, INDEX_MIN_DOCUMENTS, IndexedRow, MetadataIndex, NewRow, discard,
    discard_unneeded, document_key, index_exists, recover,
};
use super::*;
use std::collections::{HashMap, HashSet};

const MAX_READERS: usize = 4;
const DOCUMENTS_PER_READER: usize = 32;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct IndexBackfillReport {
    pub documents: usize,
    pub indexed: usize,
    pub unreadable: usize,
    pub complete: bool,
}

struct Enumeration {
    documents: Vec<StoredDocument>,
    failures: Vec<(PathBuf, io::Error)>,
    whole_store: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum CatalogRead {
    Headers,
    Complete,
}

struct Resolved {
    document: StoredDocument,
    metadata: io::Result<SessionMetadata>,
    fresh: bool,
}

pub fn stored_documents(sessions_dir: &Path) -> io::Result<Vec<StoredDocument>> {
    Ok(stored_documents_until(sessions_dir, &|| false)?.unwrap_or_default())
}

pub(crate) fn stored_documents_until(
    sessions_dir: &Path,
    stop: &impl Fn() -> bool,
) -> io::Result<Option<Vec<StoredDocument>>> {
    let mut enumeration = match enumerate(sessions_dir, &|_| true, stop) {
        Err(error) if was_stopped(&error) => return Ok(None),
        enumeration => enumeration?,
    };
    match enumeration.failures.pop() {
        Some((_, error)) => Err(error),
        None => Ok(Some(enumeration.documents)),
    }
}

fn enumerate(
    sessions_dir: &Path,
    wanted: &impl Fn(&str) -> bool,
    stop: &impl Fn() -> bool,
) -> io::Result<Enumeration> {
    proceed(stop)?;
    let mut found = Enumeration {
        documents: Vec::new(),
        failures: Vec::new(),
        whole_store: true,
    };
    let mut seen = HashSet::new();
    enumerate_flat(sessions_dir, wanted, stop, &mut seen, &mut found)?;
    let cold = match cold_documents_until(sessions_dir, stop) {
        Err(error) if was_stopped(&error) => return Err(error),
        Ok(cold) => cold,
        Err(error) => {
            found.failures.push((
                sessions_dir.join(super::cold_store::COLD_SESSIONS_DIR),
                error,
            ));
            Vec::new()
        }
    };
    if !cold.is_empty() {
        enumerate_flat(sessions_dir, wanted, stop, &mut seen, &mut found)?;
    }
    for document in cold {
        proceed(stop)?;
        if seen.contains(&document.id) {
            continue;
        }
        if wanted(&document.id) {
            found.documents.push(document);
        } else {
            found.whole_store = false;
        }
    }
    Ok(found)
}

fn enumerate_flat(
    sessions_dir: &Path,
    wanted: &impl Fn(&str) -> bool,
    stop: &impl Fn() -> bool,
    seen: &mut HashSet<String>,
    found: &mut Enumeration,
) -> io::Result<()> {
    proceed(stop)?;
    for entry in fs::read_dir(sessions_dir)? {
        proceed(stop)?;
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                found.failures.push((sessions_dir.to_path_buf(), error));
                continue;
            }
        };
        let path = entry.path();
        if !SessionManager::is_session_document(&path) {
            continue;
        }
        let Some(id) = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .map(str::to_owned)
        else {
            continue;
        };
        if seen.contains(&id) {
            continue;
        }
        if !wanted(&id) {
            found.whole_store = false;
            continue;
        }
        match entry.metadata() {
            Ok(metadata) => {
                seen.insert(id.clone());
                found.documents.push(StoredDocument {
                    id,
                    logical_path: path.clone(),
                    path,
                    cold: false,
                    metadata,
                });
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => found.failures.push((path, error)),
        }
    }
    Ok(())
}

fn resolve(
    sessions_dir: &Path,
    rows: &HashMap<String, IndexedRow>,
    document: StoredDocument,
    read: CatalogRead,
) -> Resolved {
    let indexed = document_key(sessions_dir, &document)
        .and_then(|key| rows.get(&key))
        .filter(|row| row.matches(&Fingerprint::of(&document.metadata)))
        .and_then(|row| Some((row.header_only, row.decode(&document.id)?)));
    let fresh = indexed.is_none();
    let cached = indexed
        .filter(|(header_only, _)| !header_only || read == CatalogRead::Headers)
        .map(|(_, metadata)| metadata);
    let metadata = cached.map_or_else(
        || {
            SessionManager::load_session_metadata(&document.path).or_else(|error| {
                if error.kind() == io::ErrorKind::NotFound {
                    SessionManager::load_session_metadata(&document.logical_path)
                } else {
                    Err(error)
                }
            })
        },
        Ok,
    );
    Resolved {
        document,
        metadata,
        fresh,
    }
}

fn resolve_all(
    sessions_dir: &Path,
    rows: &HashMap<String, IndexedRow>,
    documents: Vec<StoredDocument>,
    read: CatalogRead,
    stop: &(impl Fn() -> bool + Sync),
) -> Vec<Resolved> {
    let readers = std::thread::available_parallelism()
        .map_or(1, usize::from)
        .min(MAX_READERS)
        .min(documents.len() / DOCUMENTS_PER_READER);
    if readers < 2 {
        return documents
            .into_iter()
            .take_while(|_| !stop())
            .map(|document| resolve(sessions_dir, rows, document, read))
            .collect();
    }
    let share = documents.len().div_ceil(readers);
    let mut shares: Vec<Vec<StoredDocument>> = Vec::with_capacity(readers);
    let mut documents = documents.into_iter();
    loop {
        let part: Vec<_> = documents.by_ref().take(share).collect();
        if part.is_empty() {
            break;
        }
        shares.push(part);
    }
    std::thread::scope(|scope| {
        let workers: Vec<_> = shares
            .into_iter()
            .map(|part| {
                scope.spawn(move || {
                    part.into_iter()
                        .take_while(|_| !stop())
                        .map(|document| resolve(sessions_dir, rows, document, read))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        workers
            .into_iter()
            .flat_map(|worker| {
                worker
                    .join()
                    .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
            })
            .collect()
    })
}

fn new_rows<'a>(sessions_dir: &Path, resolved: &'a mut [Resolved]) -> Vec<NewRow<'a>> {
    resolved
        .iter_mut()
        .filter(|entry| entry.fresh)
        .filter_map(|entry| {
            NewRow::capture(
                document_key(sessions_dir, &entry.document)?,
                Fingerprint::of(&entry.document.metadata),
                entry.metadata.as_mut().ok()?,
            )
        })
        .collect()
}

impl SessionManager {
    pub(super) fn scan_session_records_named(
        &self,
        wanted: impl Fn(&str) -> bool,
    ) -> io::Result<SessionCatalog> {
        self.scan_session_records_until(wanted, CatalogRead::Complete, &|| false)
    }

    pub(super) fn scan_session_records_until(
        &self,
        wanted: impl Fn(&str) -> bool,
        read: CatalogRead,
        stop: &(impl Fn() -> bool + Sync),
    ) -> io::Result<SessionCatalog> {
        let Enumeration {
            documents,
            failures,
            whole_store,
        } = match enumerate(&self.sessions_dir, &wanted, stop) {
            Err(error) if was_stopped(&error) => return Ok(SessionCatalog::default()),
            result => result?,
        };
        if stop() {
            return Ok(SessionCatalog::default());
        }
        let mut catalog = SessionCatalog {
            records: Vec::with_capacity(documents.len()),
            failures,
        };
        if whole_store
            && catalog.failures.is_empty()
            && !self.read_only
            && documents.len() < INDEX_MIN_DOCUMENTS
        {
            discard_unneeded(&self.sessions_dir);
        }
        let mut index = (documents.len() >= INDEX_MIN_DOCUMENTS && !self.read_only)
            .then(|| MetadataIndex::open(&self.sessions_dir))
            .flatten();
        let rows = match index.as_ref().map(MetadataIndex::rows) {
            Some(Ok(rows)) => rows,
            Some(Err(error)) => {
                index = None;
                recover(&self.sessions_dir, &error);
                HashMap::new()
            }
            None => HashMap::new(),
        };
        let known: HashSet<String> = documents
            .iter()
            .filter_map(|document| document_key(&self.sessions_dir, document))
            .collect();
        let mut resolved = resolve_all(&self.sessions_dir, &rows, documents, read, stop);
        if stop() {
            return Ok(SessionCatalog::default());
        }
        if let Some(mut index) = index {
            let gone: Vec<String> = if whole_store && catalog.failures.is_empty() {
                rows.keys()
                    .filter(|key| !known.contains(*key))
                    .cloned()
                    .collect()
            } else {
                Vec::new()
            };
            let written = (|| {
                for batch in new_rows(&self.sessions_dir, &mut resolved).chunks(INDEX_BATCH) {
                    if stop() {
                        return Ok(());
                    }
                    index.store(batch, None)?;
                }
                if stop() {
                    return Ok(());
                }
                index.forget(&gone)
            })();
            if let Err(error) = written {
                drop(index);
                recover(&self.sessions_dir, &error);
            }
        }
        if stop() {
            return Ok(SessionCatalog::default());
        }
        let deleted = self.deleted_session_ids();
        for entry in resolved {
            if stop() {
                return Ok(SessionCatalog::default());
            }
            let path = entry.document.logical_path;
            match entry.metadata {
                Ok(metadata) => {
                    if self.is_deleted_session(&deleted, &metadata.id) {
                        continue;
                    }
                    catalog.records.push((path, metadata.with_display_title()));
                }
                Err(error) => catalog.failures.push((path, error)),
            }
        }
        catalog
            .records
            .sort_by_key(|(_, metadata)| std::cmp::Reverse(metadata.updated_at));
        Ok(catalog)
    }

    fn late_usage_names(&self, extensions: &[&str]) -> Option<HashSet<String>> {
        let mut names = HashSet::new();
        let dir = self.sessions_dir.join(LATE_USAGE_DIR);
        match fs::symlink_metadata(&dir) {
            Ok(metadata)
                if metadata.is_dir()
                    && !codewhale_util::path_identity::metadata_is_link_or_reparse(&metadata) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Some(names),
            _ => return None,
        }
        let entries = match fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Some(names),
            Err(_) => return None,
        };
        for entry in entries {
            let path = entry.ok()?.path();
            if path
                .extension()
                .and_then(|suffix| suffix.to_str())
                .is_some_and(|found| extensions.contains(&found))
                && let Some(stem) = path.file_stem().and_then(|stem| stem.to_str())
            {
                names.insert(stem.to_owned());
            }
        }
        Some(names)
    }

    fn deleted_session_ids(&self) -> Option<HashSet<String>> {
        self.late_usage_names(&["deleted"])
    }

    fn is_deleted_session(&self, deleted: &Option<HashSet<String>>, id: &str) -> bool {
        if deleted
            .as_ref()
            .is_some_and(|deleted| !deleted.contains(id))
        {
            return false;
        }
        match self.with_session_read_lock(id, Self::late_usage_is_deleted) {
            Ok(deleted) => deleted,
            Err(error) => {
                tracing::warn!(session_id = %id, %error, "late usage deletion check failed during catalog scan");
                false
            }
        }
    }

    pub(super) fn apply_late_usage_to_all<'a>(
        &self,
        sessions: impl IntoIterator<Item = &'a mut SessionMetadata>,
    ) {
        let ledgers = self.late_usage_names(&["json", "deleted"]);
        for metadata in sessions {
            if ledgers
                .as_ref()
                .is_some_and(|ledgers| !ledgers.contains(&metadata.id))
            {
                Self::apply_late_usage_result(metadata, Ok(LateUsageLedger::default()));
            } else {
                self.apply_late_usage_to_metadata(metadata);
            }
        }
    }

    pub fn saved_session_count(&self) -> io::Result<usize> {
        let Enumeration {
            documents,
            mut failures,
            ..
        } = enumerate(&self.sessions_dir, &|_| true, &|| false)?;
        if let Some((_, error)) = failures.pop() {
            return Err(error);
        }
        let deleted = self.deleted_session_ids();
        Ok(documents
            .iter()
            .filter(|document| !self.is_deleted_session(&deleted, &document.id))
            .count())
    }

    pub fn backfill_metadata_index(
        &self,
        stop: impl Fn() -> bool + Sync,
    ) -> io::Result<IndexBackfillReport> {
        if stop() {
            return Ok(IndexBackfillReport::default());
        }
        if !self.read_only
            && let Err(error) = self.settle_shadowed_sessions(&stop)
        {
            if was_stopped(&error) {
                return Ok(IndexBackfillReport::default());
            }
            return Err(error);
        }
        let Enumeration {
            mut documents,
            failures,
            ..
        } = match enumerate(&self.sessions_dir, &|_| true, &stop) {
            Err(error) if was_stopped(&error) => return Ok(IndexBackfillReport::default()),
            result => result?,
        };
        if stop() {
            return Ok(IndexBackfillReport::default());
        }
        let mut report = IndexBackfillReport {
            documents: documents.len(),
            unreadable: failures.len(),
            ..IndexBackfillReport::default()
        };
        if self.read_only || documents.len() < INDEX_MIN_DOCUMENTS {
            if !self.read_only && failures.is_empty() {
                discard_unneeded(&self.sessions_dir);
            }
            report.complete = true;
            return Ok(report);
        }
        let Some(mut index) = MetadataIndex::open(&self.sessions_dir) else {
            return Ok(report);
        };
        if !index.intact() {
            drop(index);
            tracing::warn!("session index failed its check; rebuilding it from the session files");
            if !discard(&self.sessions_dir) {
                return Ok(report);
            }
            let Some(rebuilt) = MetadataIndex::open(&self.sessions_dir) else {
                return Ok(report);
            };
            index = rebuilt;
        }
        let rows = match index.rows() {
            Ok(rows) => rows,
            Err(error) => {
                drop(index);
                recover(&self.sessions_dir, &error);
                return Ok(report);
            }
        };
        documents.sort_by(|left, right| left.path.cmp(&right.path));
        let resume = index.watermark();
        let known: HashSet<String> = documents
            .iter()
            .filter_map(|document| document_key(&self.sessions_dir, document))
            .collect();
        let remaining: Vec<StoredDocument> = documents
            .into_iter()
            .filter(|document| {
                document_key(&self.sessions_dir, document).is_none_or(|key| {
                    resume.as_deref().is_none_or(|resume| key.as_str() > resume)
                        || !rows
                            .get(&key)
                            .is_some_and(|row| row.matches(&Fingerprint::of(&document.metadata)))
                })
            })
            .collect();
        let mut remaining = remaining.into_iter();
        loop {
            if stop() {
                return Ok(report);
            }
            let batch: Vec<_> = remaining.by_ref().take(INDEX_BATCH).collect();
            let Some(last) = batch.last() else {
                break;
            };
            let watermark = document_key(&self.sessions_dir, last);
            let wanted = batch.len();
            let mut resolved = resolve_all(
                &self.sessions_dir,
                &rows,
                batch,
                CatalogRead::Headers,
                &stop,
            );
            if resolved.len() < wanted {
                return Ok(report);
            }
            report.unreadable += resolved
                .iter()
                .filter(|entry| entry.metadata.is_err())
                .count();
            let fresh = new_rows(&self.sessions_dir, &mut resolved);
            if let Err(error) = index.store(&fresh, watermark.as_deref()) {
                drop(index);
                recover(&self.sessions_dir, &error);
                return Ok(report);
            }
            report.indexed += fresh.len();
        }
        let gone: Vec<String> = if failures.is_empty() {
            rows.into_keys()
                .filter(|key| !known.contains(key))
                .collect()
        } else {
            Vec::new()
        };
        if let Err(error) = index.forget(&gone).and_then(|()| index.finish_backfill()) {
            drop(index);
            recover(&self.sessions_dir, &error);
            return Ok(report);
        }
        report.complete = true;
        Ok(report)
    }

    pub(super) fn index_compacted(&self, moved: &mut [Moved]) {
        if moved.is_empty() || !index_exists(&self.sessions_dir) {
            return;
        }
        let Some(mut index) = MetadataIndex::open(&self.sessions_dir) else {
            return;
        };
        let gone: Vec<String> = moved
            .iter()
            .map(|session| format!("{}.json", session.document.id))
            .collect();
        let rows: Vec<NewRow<'_>> = moved
            .iter_mut()
            .filter_map(|session| {
                NewRow::capture(
                    document_key(&self.sessions_dir, &session.document)?,
                    Fingerprint::of(&session.document.metadata),
                    &mut session.metadata,
                )
            })
            .collect();
        if let Err(error) = index.store(&rows, None).and_then(|()| index.forget(&gone)) {
            drop(index);
            recover(&self.sessions_dir, &error);
        }
    }
}
