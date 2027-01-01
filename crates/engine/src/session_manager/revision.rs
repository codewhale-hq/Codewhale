use super::*;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SessionVersion {
    pub revision: Option<u64>,
    pub content_sha256: String,
}

pub(super) fn next_revision(known: Option<u64>) -> u64 {
    next_revision_at(
        known,
        u64::try_from(Utc::now().timestamp_millis()).unwrap_or(0),
    )
}

fn next_revision_at(known: Option<u64>, now_ms: u64) -> u64 {
    known.map_or(now_ms, |known| now_ms.max(known.saturating_add(1)))
}

pub(crate) fn advance_document_revision(document: &mut serde_json::Value) {
    let Some(metadata) = document
        .get_mut("metadata")
        .and_then(serde_json::Value::as_object_mut)
    else {
        return;
    };
    if !metadata.contains_key("publication_id") && !metadata.contains_key("revision") {
        return;
    }
    let known = metadata.get("revision").and_then(serde_json::Value::as_u64);
    metadata.insert("revision".to_string(), next_revision(known).into());
}

#[derive(Clone, Copy, Debug)]
pub(super) enum HistoryRevision {
    Reserved(u64),
    Prepared(u64),
}

impl SessionWriteReceipt {
    fn history_revision(&self) -> Option<HistoryRevision> {
        match &*self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
        {
            SessionWriteState::Pending {
                history_revision, ..
            } => *history_revision,
            SessionWriteState::Observed(_) => None,
        }
    }

    pub(super) fn history_revision_floor(&self, created_at: DateTime<Utc>) -> io::Result<u64> {
        let base = self.observation()?;
        let checkpoint = if base.checkpoint_sha256.is_some() {
            let manager = SessionManager::open_read_only(base.sessions_dir)?
                .ok_or_else(SessionManager::retired_session_write_error)?;
            let path = manager.validated_checkpoint_path(&base.session_id)?;
            let metadata = SessionManager::load_checkpoint_metadata(&path)?;
            manager
                .validate_metadata_id(&base.session_id, metadata)?
                .revision
        } else {
            None
        };
        Ok(next_revision_at(
            checkpoint,
            u64::try_from(created_at.timestamp_millis()).unwrap_or(0),
        ))
    }
}

impl SavedSession {
    pub fn prepare_history_publication(&mut self) -> io::Result<()> {
        let invalid = || {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "history publication requires an admitted reservation",
            )
        };
        let receipt = self.write_receipt.as_ref().ok_or_else(invalid)?;
        let mut state = receipt
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let SessionWriteState::Pending {
            publication_id,
            history_revision: Some(reservation),
            result: None,
            closed: false,
            ..
        } = &mut *state
        else {
            return Err(invalid());
        };
        let HistoryRevision::Reserved(floor) = *reservation else {
            return Err(invalid());
        };
        let revision = next_revision_at(self.metadata.revision, floor);
        *reservation = HistoryRevision::Prepared(revision);
        self.metadata.revision = Some(revision);
        self.metadata.publication_id = Some(publication_id.clone());
        self.schema_version = self.schema_version.max(CURRENT_SESSION_SCHEMA_VERSION);
        Ok(())
    }

    pub(super) fn assign_write_revision(
        &mut self,
        persisted: &SessionWriteMetadata,
    ) -> io::Result<()> {
        let prior = persisted
            .saved
            .iter()
            .chain(persisted.checkpoint.iter())
            .filter_map(|metadata| metadata.revision)
            .max();
        match self
            .write_receipt
            .as_ref()
            .and_then(SessionWriteReceipt::history_revision)
        {
            None => self.metadata.revision = Some(next_revision(prior.max(self.metadata.revision))),
            Some(HistoryRevision::Prepared(prepared))
                if self.metadata.revision == Some(prepared)
                    && prior.is_none_or(|known| prepared >= known.saturating_add(1)) => {}
            Some(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::ResourceBusy,
                    "history revision changed after its reservation; source retained",
                ));
            }
        }
        Ok(())
    }
}

impl SessionManager {
    pub fn session_version(&self, id: &str) -> io::Result<Option<SessionVersion>> {
        let path = self.validated_session_path(id)?;
        self.with_session_observation(id, || {
            let Some(content_sha256) = Self::hash_session_record(&path)? else {
                return Ok(None);
            };
            Ok(Some(SessionVersion {
                revision: Self::load_session_metadata(&path)?.revision,
                content_sha256,
            }))
        })
        .map(Option::flatten)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn revisions_rise_even_when_the_clock_goes_back_or_an_older_build_drops_them() {
        assert_eq!(next_revision_at(None, 1_000), 1_000);
        assert_eq!(next_revision_at(Some(1_000), 1_000), 1_001);
        assert_eq!(next_revision_at(Some(1_001), 400), 1_002);
        assert_eq!(next_revision_at(None, 2_000), 2_000);
    }
}
