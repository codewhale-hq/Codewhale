use super::*;
use codewhale_runtime::hashing::sha256_hex;

impl SessionManager {
    pub(super) fn decode_inspected_session(
        id: &str,
        path: &Path,
        content: &[u8],
    ) -> io::Result<SavedSession> {
        let mut session: SavedSession = serde_json::from_slice(content)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        if session.schema_version > CURRENT_SESSION_SCHEMA_VERSION {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!(
                    "Session schema v{} is newer than supported v{}",
                    session.schema_version, CURRENT_SESSION_SCHEMA_VERSION
                ),
            ));
        }

        if session.metadata.id != id.trim() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!(
                    "Session file {} records a different session id",
                    path.display()
                ),
            ));
        }

        session.system_prompt = strip_legacy_truncation_note(session.system_prompt);
        if let Some(journal) = session.journal.as_ref() {
            validate_saved_journal(journal)?;
            session.ensure_journal();
        } else {
            project_legacy_messages(&mut session)?;
        }
        Ok(session)
    }
}

fn project_legacy_messages(session: &mut SavedSession) -> io::Result<()> {
    let depth = session.metadata.spawn_depth;
    let mut journal = SessionJournal::with_spawn_depth(depth);
    journal.entries.reserve(session.messages.len());
    for (index, message) in session.messages.iter().enumerate() {
        let parent_id = journal.leaf_id.take();
        let id = sha256_hex(serde_json::to_vec(&(
            "codewhale:legacy-message:v1",
            &session.metadata.id,
            &parent_id,
            index,
            message,
        ))?);
        journal.leaf_id = Some(id.clone());
        journal.entries.push(SessionEntry {
            id,
            parent_id,
            kind: Arc::new(SessionEntryKind::Message {
                message: message.clone(),
            }),
            created_at: session.metadata.updated_at,
            spawn_depth: depth,
        });
    }
    if !session.messages.is_empty() {
        session.metadata.message_count = session.messages.len();
    }
    session.leaf_id = journal.leaf_id.clone();
    session.journal = Some(journal);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime_threads::manager::history::saved_document_digest;
    use codewhale_models::Role;
    use codewhale_protocol::MAX_CANONICAL_HISTORY_BYTES as LIMIT;

    fn legacy(workspace: &Path) -> SavedSession {
        let same = Message {
            role: Role::User,
            content: vec![ContentBlock::Text {
                text: "same text".into(),
                cache_control: None,
            }],
        };
        let mut saved = create_saved_session_with_id_and_mode(
            "pre-journal".into(),
            &[same.clone(), same],
            "test-model",
            workspace,
            12,
            None,
            None,
        );
        saved.schema_version = 1;
        saved.metadata.message_count = 77;
        saved.metadata.spawn_depth = 2;
        saved.journal = None;
        saved.leaf_id = None;
        saved
    }

    #[test]
    fn unchanged_legacy_history_survives_admission_and_transport() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        let manager = SessionManager::new(tmp.path().join("sessions"))?;
        let saved = legacy(tmp.path());
        let id = &saved.metadata.id;
        let path = manager.validated_session_path(id)?;
        let original = serde_json::to_vec(&saved)?;
        fs::write(&path, &original)?;

        let first = manager.load_session_snapshot_bounded(id, LIMIT)?;
        let graph = first.journal.as_ref().unwrap();
        assert_eq!(graph.to_messages(), saved.messages);
        assert_eq!(first.metadata.message_count, 2);
        assert_eq!(graph.spawn_depth, 2);
        assert!(graph.entries.iter().all(|entry| {
            entry.created_at == saved.metadata.updated_at && entry.spawn_depth == 2
        }));
        let [a, b] = graph.entries.as_slice() else {
            panic!("expected both entries")
        };
        assert_ne!(a.id, b.id);
        assert_eq!(a.parent_id, None);
        assert_eq!(b.parent_id.as_ref(), Some(&a.id));
        assert_eq!(first.leaf_id.as_ref(), Some(&b.id));
        assert_eq!(first.leaf_id, graph.leaf_id);

        let digest = saved_document_digest(&first)?;
        let mut proposed: SavedSession =
            serde_json::from_slice(&serde_json::to_vec(&first.transport_form())?)?;
        proposed.ensure_journal();
        for observed in [
            proposed,
            manager.load_session_snapshot(id)?,
            manager.load_session_snapshot_bounded(id, LIMIT)?,
            manager.inspect_session_snapshot_bounded(id, LIMIT)?,
        ] {
            assert_eq!(observed.journal, first.journal);
            assert_eq!(saved_document_digest(&observed)?, digest);
        }
        assert_eq!(fs::read(path)?, original);
        Ok(())
    }

    #[test]
    fn legacy_history_witness_detects_actual_edits() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        let manager = SessionManager::new(tmp.path().join("sessions"))?;
        let mut saved = legacy(tmp.path());
        let path = manager.validated_session_path(&saved.metadata.id)?;
        let observe = |doc: &SavedSession| -> anyhow::Result<SavedSession> {
            fs::write(&path, serde_json::to_vec(doc)?)?;
            Ok(manager.load_session_snapshot_bounded(&doc.metadata.id, LIMIT)?)
        };
        let first = observe(&saved)?;
        saved.metadata.title.push_str(" renamed");
        let renamed = observe(&saved)?;
        assert_eq!(first.journal, renamed.journal);
        assert_ne!(
            saved_document_digest(&renamed)?,
            saved_document_digest(&first)?
        );
        saved.messages[1].role = Role::Assistant;
        let edited = observe(&saved)?;
        assert_ne!(
            saved_document_digest(&edited)?,
            saved_document_digest(&renamed)?
        );
        assert_eq!(
            edited.journal.as_ref().unwrap().entries[0],
            first.journal.as_ref().unwrap().entries[0]
        );
        assert_ne!(first.leaf_id, edited.leaf_id);
        Ok(())
    }

    #[test]
    fn same_window_save_skips_archival_but_mode_change_enforces_the_cap() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        let manager = SessionManager::new(tmp.path().join("sessions"))?;
        let mut saved = legacy(tmp.path());
        saved.metadata.message_count = saved.messages.len();
        for index in 0..MAX_SESSIONS + 2 {
            saved.metadata.id = format!("fixture-{index}");
            saved.metadata.updated_at = Utc::now() - chrono::Duration::minutes(index as i64);
            saved.metadata.mode = (index == 0).then(|| "exec".to_owned());
            fs::write(
                manager.validated_session_path(&saved.metadata.id)?,
                serde_json::to_vec(&saved)?,
            )?;
        }
        let mut existing = manager.load_session_snapshot("fixture-1")?;
        existing.capture_publication(SessionWriteOwner::control())?;
        manager.publish_session_bounded(existing)?;
        let records = manager.list_sessions()?;
        assert_eq!(records.len(), MAX_SESSIONS + 2);
        assert!(records.iter().all(|record| !record.archived));

        let mut moved = manager.load_session_snapshot("fixture-0")?;
        moved.metadata.mode = Some("agent".into());
        moved.capture_publication(SessionWriteOwner::control())?;
        manager.publish_session_bounded(moved)?;
        let after = manager.list_sessions()?;
        assert_eq!(after.iter().filter(|record| record.archived).count(), 2);
        assert!(
            !manager
                .load_session_snapshot("fixture-0")?
                .metadata
                .archived
        );
        Ok(())
    }
}
