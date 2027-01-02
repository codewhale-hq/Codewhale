use super::*;
use crate::session_import::{
    ImportResult, SessionImportError, SessionImportReport, SessionImportStatus, VerifiedArchive,
    create_private_file, digest_reader, rejected,
};
use codewhale_util::files::WorkspaceFile;
use std::collections::HashMap;

const STAGING_PREFIX: &str = ".session-import-";
const STALE_STAGING: std::time::Duration = std::time::Duration::from_secs(24 * 60 * 60);

struct ImportedSession {
    session: SavedSession,
    archived_entries: Vec<SessionEntry>,
    goal: Option<SessionGoalState>,
}

enum Commit {
    Written,
    AlreadyExists,
}

impl SessionManager {
    pub fn import_session_archive(
        &self,
        path: &Path,
        copy: bool,
    ) -> Result<SessionImportReport, SessionImportError> {
        let archive = VerifiedArchive::open(path)?;
        let mut imported = Self::decode_archive(&archive)?;
        let source_session_id = archive.session_id.clone();
        if copy {
            imported.retarget(Uuid::new_v4().to_string());
        }
        let commit = match self.existing_copy(&imported, &archive)? {
            Some(commit) => commit,
            None => self.stage_and_commit(&imported, &archive)?,
        };
        let metadata = &imported.session.metadata;
        Ok(SessionImportReport {
            status: match commit {
                Commit::AlreadyExists => SessionImportStatus::AlreadyExists,
                Commit::Written if copy => SessionImportStatus::Copied,
                Commit::Written => SessionImportStatus::Restored,
            },
            session_id: metadata.id.clone(),
            source_session_id,
            title: metadata.title.clone(),
            messages: imported.session.messages.len(),
            files: archive.files.len(),
            file_bytes: archive.file_bytes(),
            workspace_exists: metadata.workspace.is_dir(),
            workspace: metadata.workspace.clone(),
            parent_exists: metadata
                .parent_session_id
                .as_deref()
                .is_some_and(|id| self.session_document_exists(id)),
            parent_session_id: metadata.parent_session_id.clone(),
            archive_format_version: crate::session_export::SESSION_ARCHIVE_FORMAT_VERSION,
            generator_version: archive.generator_version.clone(),
            checksums_verified: archive.checksums_verified,
        })
    }

    fn decode_archive(archive: &VerifiedArchive) -> ImportResult<ImportedSession> {
        let unreadable = |name: &str, error: &dyn std::fmt::Display| {
            SessionImportError::Rejected(format!("its {name} is not readable: {error}"))
        };
        let mut session = Self::decode_inspected_session(
            &archive.session_id,
            Path::new("session.json"),
            &archive.session_json,
        )
        .map_err(|error| unreadable("session.json", &error))?;
        ApprovalReplay::from_receipts(&session.approval_receipts)
            .map_err(|error| unreadable("approval history", &error))?;
        strip_host_state(&mut session);

        let container: SessionImportContainer = serde_json::from_slice(&archive.container_json)
            .map_err(|error| unreadable("container.json", &error))?;
        if container.format_version
            > codewhale_runtime::session_tree::CURRENT_JOURNAL_SCHEMA_VERSION
        {
            return rejected("its history format is newer than this Codewhale reads");
        }
        let carried: HashMap<&str, &SessionEntry> = session
            .journal
            .iter()
            .flat_map(|journal| &journal.entries)
            .map(|entry| (entry.id.as_str(), entry))
            .collect();
        let mut seen = std::collections::HashSet::new();
        let mut shared = 0;
        let mut archived_entries = Vec::new();
        for entry in container.entries {
            if entry.id.is_empty() || !seen.insert(entry.id.clone()) {
                return rejected("its history has an empty or repeated entry id");
            }
            match carried.get(entry.id.as_str()) {
                Some(known) if **known == entry => shared += 1,
                Some(_) => return rejected("session.json and container.json do not agree"),
                None => archived_entries.push(entry),
            }
        }
        if shared != carried.len() {
            return rejected("session.json and container.json do not agree");
        }

        let goal = archive
            .goal_json
            .as_deref()
            .map(|bytes| {
                let goal: SessionGoalState = serde_json::from_slice(bytes)
                    .map_err(|error| unreadable("goal.json", &error))?;
                goal.validate()
                    .map_err(|error| unreadable("goal.json", &error))?;
                Ok::<_, SessionImportError>(goal)
            })
            .transpose()?;
        Ok(ImportedSession {
            session,
            archived_entries,
            goal,
        })
    }

    fn existing_copy(
        &self,
        imported: &ImportedSession,
        archive: &VerifiedArchive,
    ) -> ImportResult<Option<Commit>> {
        let id = &imported.session.metadata.id;
        let conflict = || {
            Err(SessionImportError::Conflict {
                session_id: id.clone(),
            })
        };
        let (late_path, _) = self.late_usage_paths(id)?;
        if Self::late_usage_is_deleted(&late_path)? {
            return Ok(None);
        }
        if !self.holds_document(id)? {
            return if self.validated_checkpoint_path(id)?.try_exists()? {
                conflict()
            } else {
                Ok(None)
            };
        }
        let Ok(existing) = self.load_session_snapshot(id) else {
            return conflict();
        };
        let existing = ImportedSession {
            archived_entries: self.load_journal_archive(id)?,
            goal: self.load_session_goal(id)?,
            session: existing,
        };
        if existing.goal == imported.goal
            && existing.content()? == imported.content()?
            && self.files_match(id, archive)?
        {
            Ok(Some(Commit::AlreadyExists))
        } else {
            conflict()
        }
    }

    fn holds_document(&self, id: &str) -> io::Result<bool> {
        let path = self.validated_session_path(id)?;
        match fs::symlink_metadata(&path) {
            Ok(_) => Ok(true),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                Ok(cold_store::cold_path_for(&path)?.is_some())
            }
            Err(error) => Err(error),
        }
    }

    fn files_match(&self, id: &str, archive: &VerifiedArchive) -> io::Result<bool> {
        for (name, expected) in &archive.files {
            let opened = WorkspaceFile::open_resolved_root(
                &self.sessions_dir,
                &Path::new(id).join(name),
                false,
            )
            .and_then(|file| file.open_file());
            let mut file = match opened {
                Ok(file) => file,
                Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
                Err(error) => return Err(error),
            };
            if digest_reader(&mut file)? != *expected {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn stage_and_commit(
        &self,
        imported: &ImportedSession,
        archive: &VerifiedArchive,
    ) -> ImportResult<Commit> {
        self.remove_stale_staging();
        let id = imported.session.metadata.id.clone();
        let staging = tempfile::Builder::new()
            .prefix(STAGING_PREFIX)
            .tempdir_in(&self.sessions_dir)?;
        let staged = staging.path().join(&id);
        archive.extract_files(&staged)?;
        if id != archive.session_id {
            retarget_evidence(&staged, archive, &id)?;
        }
        if !imported.session.approval_receipts.is_empty() {
            fs::create_dir_all(&staged)?;
            let mut log =
                create_private_file(&staged.join(crate::approval_log::APPROVAL_LOG_FILE))?;
            for receipt in &imported.session.approval_receipts {
                let mut line = serde_json::to_vec(receipt).map_err(io::Error::from)?;
                line.push(b'\n');
                io::Write::write_all(&mut log, &line)?;
            }
            log.sync_all()?;
        }
        let mut session = imported.session.clone();
        session.metadata.revision = Some(revision::next_revision(session.metadata.revision));
        let document = serialize_saved_session(session)?;

        let (late_path, lock_path) = self.ensure_late_usage_paths(&id)?;
        let mut lock = fd_lock::RwLock::new(open_private_lock_file(&lock_path)?);
        let _guard = lock.write()?;
        let _lease = self
            .reserve_session_for_external_write(&id)
            .map_err(|error| match error.kind() {
                io::ErrorKind::ResourceBusy => SessionImportError::Busy {
                    session_id: id.clone(),
                },
                _ => error.into(),
            })?;
        let deleted = Self::late_usage_is_deleted(&late_path)?;
        if !deleted
            && (self.holds_document(&id)? || self.validated_checkpoint_path(&id)?.try_exists()?)
        {
            return Err(SessionImportError::Conflict { session_id: id });
        }
        let mut undo = Undo {
            manager: self,
            id: &id,
            placed: Vec::new(),
            journal: false,
            goal: false,
            tombstone: None,
            armed: true,
        };
        undo.place_files(&staged)?;
        undo.place_journal(&imported.archived_entries)?;
        undo.place_goal(imported.goal.as_ref())?;
        if deleted {
            let marker = late_path.with_extension("deleted");
            fs::remove_file(&marker)?;
            undo.tombstone = Some(marker);
        }
        write_atomic(&self.validated_session_path(&id)?, document.as_bytes())?;
        undo.armed = false;
        self.clear_session_boot_owner(&id);
        sync_directory(&self.sessions_dir);
        Ok(Commit::Written)
    }

    fn remove_stale_staging(&self) {
        let Ok(entries) = fs::read_dir(&self.sessions_dir) else {
            return;
        };
        for entry in entries.flatten() {
            let stale = entry
                .file_name()
                .to_str()
                .is_some_and(|name| name.starts_with(STAGING_PREFIX))
                && entry.metadata().is_ok_and(|metadata| {
                    metadata.is_dir()
                        && metadata
                            .modified()
                            .ok()
                            .and_then(|at| at.elapsed().ok())
                            .is_some_and(|age| age > STALE_STAGING)
                });
            if stale && let Err(error) = fs::remove_dir_all(entry.path()) {
                tracing::warn!(path = %entry.path().display(), %error, "stale import folder was not removed");
            }
        }
    }
}

struct Undo<'a> {
    manager: &'a SessionManager,
    id: &'a str,
    placed: Vec<PathBuf>,
    journal: bool,
    goal: bool,
    tombstone: Option<PathBuf>,
    armed: bool,
}

impl Undo<'_> {
    fn leftover<T>(&self) -> ImportResult<T> {
        rejected(format!(
            "files from an earlier copy of session {} are still in {}; move them aside, or add --copy",
            self.id,
            self.manager.sessions_dir.display()
        ))
    }

    fn place_files(&mut self, staged: &Path) -> ImportResult<()> {
        if !staged.is_dir() {
            return Ok(());
        }
        let target = self.manager.sessions_dir.join(self.id);
        match fs::symlink_metadata(&target) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return self.place(staged, target);
            }
            Err(error) => return Err(error.into()),
            Ok(metadata) if !metadata.is_dir() => return self.leftover(),
            Ok(_) => {}
        }
        for entry in fs::read_dir(staged)? {
            let entry = entry?;
            let child = target.join(entry.file_name());
            match fs::symlink_metadata(&child) {
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    self.place(&entry.path(), child)?;
                }
                Err(error) => return Err(error.into()),
                Ok(_) if same_tree(&entry.path(), &child)? => {}
                Ok(_) => return self.leftover(),
            }
        }
        sync_directory(&target);
        Ok(())
    }

    fn place(&mut self, from: &Path, to: PathBuf) -> ImportResult<()> {
        fs::rename(from, &to)?;
        self.placed.push(to);
        Ok(())
    }

    fn place_journal(&mut self, entries: &[SessionEntry]) -> ImportResult<()> {
        let existing = self.manager.load_journal_archive(self.id)?;
        if !existing.is_empty() {
            return if existing == entries {
                Ok(())
            } else {
                self.leftover()
            };
        }
        if entries.is_empty() {
            return Ok(());
        }
        self.journal = true;
        self.manager
            .append_journal_archive(self.id, &entries.iter().collect::<Vec<_>>())?;
        Ok(())
    }

    fn place_goal(&mut self, goal: Option<&SessionGoalState>) -> ImportResult<()> {
        match (self.manager.load_session_goal(self.id)?, goal) {
            (Some(existing), Some(goal)) if existing == *goal => Ok(()),
            (Some(_), _) => self.leftover(),
            (None, None) => Ok(()),
            (None, Some(goal)) => {
                self.goal = true;
                self.manager.save_session_goal(self.id, Some(goal))?;
                Ok(())
            }
        }
    }
}

impl Drop for Undo<'_> {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        let mut failures = Vec::new();
        let mut note = |result: io::Result<()>| {
            if let Err(error) = result
                && error.kind() != io::ErrorKind::NotFound
            {
                failures.push(error.to_string());
            }
        };
        if let Some(marker) = &self.tombstone {
            note(write_atomic(marker, LATE_USAGE_DELETED));
        }
        for path in self.placed.iter().rev() {
            note(if path.is_dir() {
                fs::remove_dir_all(path)
            } else {
                fs::remove_file(path)
            });
        }
        if self.journal {
            note(self.manager.remove_journal_archive(self.id));
        }
        if self.goal {
            note(self.manager.save_session_goal(self.id, None));
        }
        if !failures.is_empty() {
            tracing::warn!(session_id = %self.id, ?failures, "import rollback was incomplete");
        }
    }
}

impl ImportedSession {
    fn retarget(&mut self, id: String) {
        let source = std::mem::replace(&mut self.session.metadata.id, id);
        for artifact in &mut self.session.artifacts {
            if artifact.session_id == source {
                artifact.session_id.clone_from(&self.session.metadata.id);
            }
        }
    }

    fn content(&self) -> ImportResult<(serde_json::Value, BTreeMap<String, serde_json::Value>)> {
        let mut session = self.session.clone();
        strip_host_state(&mut session);
        session.metadata.archived = false;
        session.metadata.revision = None;
        let entries = session
            .journal
            .take()
            .into_iter()
            .flat_map(|journal| journal.entries)
            .chain(self.archived_entries.iter().cloned())
            .map(|entry| Ok((entry.id.clone(), serde_json::to_value(entry)?)))
            .collect::<serde_json::Result<_>>()
            .map_err(io::Error::from)?;
        let document = serde_json::to_value(session).map_err(io::Error::from)?;
        Ok((document, entries))
    }
}

fn strip_host_state(session: &mut SavedSession) {
    session.write_receipt = None;
    session.metadata.runtime_store = None;
    session.metadata.publication_id = None;
    session.metadata.exec_route_binding = None;
}

fn retarget_evidence(staged: &Path, archive: &VerifiedArchive, id: &str) -> ImportResult<()> {
    for name in archive.files.keys() {
        if !name.ends_with(".evidence.json") {
            continue;
        }
        let path = staged.join(name);
        let Ok(mut record) = serde_json::from_slice::<serde_json::Value>(&fs::read(&path)?) else {
            continue;
        };
        if record
            .get("origin_session")
            .and_then(|value| value.as_str())
            == Some(archive.session_id.as_str())
        {
            record["origin_session"] = id.into();
            let bytes = serde_json::to_vec_pretty(&record).map_err(io::Error::from)?;
            write_atomic(&path, &bytes)?;
        }
    }
    Ok(())
}

fn same_tree(left: &Path, right: &Path) -> io::Result<bool> {
    let (a, b) = (fs::symlink_metadata(left)?, fs::symlink_metadata(right)?);
    if a.is_dir() != b.is_dir() || a.is_file() != b.is_file() || a.len() != b.len() && a.is_file() {
        return Ok(false);
    }
    if a.is_file() {
        return Ok(digest_reader(&mut open_private_read_file(left)?)?
            == digest_reader(&mut open_private_read_file(right)?)?);
    }
    if !a.is_dir() {
        return Ok(false);
    }
    for entry in fs::read_dir(left)? {
        let entry = entry?;
        let other = right.join(entry.file_name());
        if fs::symlink_metadata(&other).is_err() || !same_tree(&entry.path(), &other)? {
            return Ok(false);
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests;
