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
