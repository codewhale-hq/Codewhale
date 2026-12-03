use anyhow::{Context, Result, anyhow};
use codewhale_protocol::agent_mail::{AgentMailAddress, AgentMailEnvelope, AgentMailMessageId};
use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior, params};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::{checked_existing_runtime_store_dir, reject_symlinked_store_file};

#[derive(Debug, Clone)]
pub(super) struct AgentMailStore {
    directory: PathBuf,
}

impl AgentMailStore {
    pub(super) fn new(directory: PathBuf) -> Self {
        Self { directory }
    }

    fn database_path(&self) -> PathBuf {
        self.directory.join("mail.sqlite3")
    }

    fn connect(&self, create: bool) -> Result<Option<Connection>> {
        let directory = checked_existing_runtime_store_dir(&self.directory)?;
        let database = self.database_path();
        reject_symlinked_store_file(&database)?;
        reject_symlinked_store_file(&database.with_file_name("mail.sqlite3-journal"))?;
        if !create && !database.try_exists()? && !has_legacy_records(&directory)? {
            return Ok(None);
        }
        let source = codewhale_util::files::WorkspaceFile::open(
            &directory,
            Path::new("mail.sqlite3"),
            true,
        )?;
        match source.open_file_shared() {
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                source.open_update(true, false)?;
            }
            Err(error) => return Err(error.into()),
        }
        match source.sibling("mail.sqlite3-journal")?.open_file_shared() {
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
        let mut connection = Connection::open_with_flags(
            directory.join("mail.sqlite3"),
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )?;
        connection.busy_timeout(Duration::from_secs(5))?;
        connection.pragma_update(None, "synchronous", "FULL")?;
        let schema: u32 = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
        if schema == 0 {
            Self::migrate(&mut connection, &directory)?;
        } else {
            anyhow::ensure!(
                schema == 1,
                "Unsupported Runtime Agent Mail schema {schema}"
            );
        }
        Ok(Some(connection))
    }

    fn migrate(connection: &mut Connection, directory: &Path) -> Result<()> {
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let schema: u32 = transaction.pragma_query_value(None, "user_version", |row| row.get(0))?;
        if schema == 1 {
            transaction.commit()?;
            return Ok(());
        }
        anyhow::ensure!(
            schema == 0,
            "Unsupported Runtime Agent Mail schema {schema}"
        );
        transaction.execute_batch(
            "CREATE TABLE mail (
                id TEXT PRIMARY KEY,
                owner TEXT NOT NULL,
                workspace TEXT NOT NULL,
                destination TEXT NOT NULL,
                created_at TEXT NOT NULL,
                envelope TEXT NOT NULL
            );
            CREATE INDEX mail_inbox ON mail(owner, workspace, destination, created_at, id);",
        )?;
        for entry in fs::read_dir(directory)? {
            let path = entry?.path();
            if path.extension().is_none_or(|extension| extension != "json") {
                continue;
            }
            use std::io::Read as _;
            const MAX_LEGACY_MAIL_BYTES: u64 = 1024 * 1024;
            let file = codewhale_util::fs_confined::open_read(directory, &path)?;
            let mut raw = String::new();
            file.take(MAX_LEGACY_MAIL_BYTES + 1)
                .read_to_string(&mut raw)?;
            anyhow::ensure!(
                raw.len() as u64 <= MAX_LEGACY_MAIL_BYTES,
                "Legacy Agent Mail envelope is too large"
            );
            let record = decode(&raw)
                .with_context(|| format!("Import Agent Mail record {}", path.display()))?;
            anyhow::ensure!(
                path.file_stem().and_then(|name| name.to_str()) == Some(record.message_id.as_str()),
                "Agent Mail legacy record ID differs from its file name"
            );
            Self::write(&transaction, &record)?;
        }
        transaction.pragma_update(None, "user_version", 1)?;
        transaction.commit()?;
        Ok(())
    }

    pub(super) fn save(&self, mail: &AgentMailEnvelope) -> Result<()> {
        let connection = self
            .connect(true)?
            .context("Agent Mail database unavailable")?;
        Self::write(&connection, mail)
    }

    fn write(connection: &Connection, mail: &AgentMailEnvelope) -> Result<()> {
        mail.validate().map_err(|error| anyhow!(error))?;
        let rows = connection.execute(
            "INSERT INTO mail(id, owner, workspace, destination, created_at, envelope)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(id) DO UPDATE SET envelope = excluded.envelope
             WHERE mail.owner = excluded.owner AND mail.workspace = excluded.workspace
             AND mail.destination = excluded.destination AND mail.created_at = excluded.created_at",
            params![
                mail.message_id.as_str(),
                mail.destination.owner_id,
                mail.destination.workspace_id,
                mail.destination.thread_id,
                mail.created_at
                    .to_rfc3339_opts(chrono::SecondsFormat::Nanos, true),
                serde_json::to_string(mail)?,
            ],
        )?;
        anyhow::ensure!(rows == 1, "Agent Mail envelope identity changed");
        Ok(())
    }

    pub(super) fn load(&self, id: &AgentMailMessageId) -> Result<Option<AgentMailEnvelope>> {
        let Some(connection) = self.connect(false)? else {
            return Ok(None);
        };
        let raw: Option<String> = connection
            .query_row(
                "SELECT envelope FROM mail WHERE id = ?1",
                [id.as_str()],
                |row| row.get(0),
            )
            .optional()?;
        raw.as_deref().map(decode).transpose()
    }

    pub(super) fn list(
        &self,
        address: Option<&AgentMailAddress>,
    ) -> Result<Vec<AgentMailEnvelope>> {
        let Some(connection) = self.connect(false)? else {
            return Ok(Vec::new());
        };
        let mut mail = Vec::new();
        if let Some(address) = address {
            let mut query = connection.prepare(
                "SELECT envelope FROM mail WHERE owner = ?1 AND workspace = ?2 AND destination = ?3
                 ORDER BY created_at, id",
            )?;
            let rows = query.query_map(
                params![address.owner_id, address.workspace_id, address.thread_id],
                |row| row.get::<_, String>(0),
            )?;
            for row in rows {
                let envelope = decode(&row?)?;
                if &envelope.destination == address {
                    mail.push(envelope);
                }
            }
        } else {
            let mut query =
                connection.prepare("SELECT envelope FROM mail ORDER BY created_at, id")?;
            for row in query.query_map([], |row| row.get::<_, String>(0))? {
                mail.push(decode(&row?)?);
            }
        }
        Ok(mail)
    }
}

fn has_legacy_records(directory: &Path) -> Result<bool> {
    for entry in fs::read_dir(directory)? {
        if entry?
            .path()
            .extension()
            .is_some_and(|extension| extension == "json")
        {
            return Ok(true);
        }
    }
    Ok(false)
}

fn decode(raw: &str) -> Result<AgentMailEnvelope> {
    let mail: AgentMailEnvelope = serde_json::from_str(raw)?;
    mail.validate().map_err(|error| anyhow!(error))?;
    Ok(mail)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;
    use codewhale_protocol::agent_mail::{
        AGENT_MAIL_SCHEMA_VERSION, AgentMailDeliveryMode, AgentMailSender, AgentMailStatus,
    };

    #[cfg(unix)]
    #[test]
    fn refuses_a_database_linked_to_another_file() {
        let directory = tempfile::tempdir().unwrap();
        let store = AgentMailStore::new(directory.path().to_owned());
        let outside = directory.path().join("keep");
        fs::write(&outside, b"owned file").unwrap();
        fs::hard_link(&outside, store.database_path()).unwrap();
        assert!(store.list(None).is_err());
        assert_eq!(fs::read(outside).unwrap(), b"owned file");
    }

    #[test]
    fn imported_envelope_is_durable_and_scoped_after_restart() {
        let directory = tempfile::tempdir().unwrap();
        let address = |thread: &str| AgentMailAddress {
            owner_id: "owner".into(),
            workspace_id: "project".into(),
            thread_id: thread.into(),
            task_id: Some(thread.into()),
            session_id: None,
        };
        let mut envelope = AgentMailEnvelope {
            schema_version: AGENT_MAIL_SCHEMA_VERSION,
            message_id: AgentMailMessageId::new(),
            source: address("first"),
            destination: address("second"),
            sender: AgentMailSender {
                identity: "first".into(),
                display_label: "First".into(),
            },
            summary: "Results available".into(),
            evidence: Vec::new(),
            delivery_mode: AgentMailDeliveryMode::QueueOnly,
            trigger_turn: false,
            hop_count: 0,
            status: AgentMailStatus::Queued,
            created_at: Utc::now(),
            delivered_at: None,
            read_at: None,
            attempt_count: 0,
            failure: None,
            delivery_turn_id: None,
        };
        let legacy = directory
            .path()
            .join(format!("{}.json", envelope.message_id));
        fs::write(&legacy, serde_json::to_vec(&envelope).unwrap()).unwrap();
        let store = AgentMailStore::new(directory.path().to_owned());
        let receipt = store.load(&envelope.message_id).unwrap().unwrap();
        assert_eq!(receipt, envelope);
        envelope.status = AgentMailStatus::Canceled;
        store.save(&envelope).unwrap();
        let reopened = AgentMailStore::new(directory.path().to_owned());
        assert_eq!(
            reopened.list(Some(&address("second"))).unwrap(),
            [envelope.clone()]
        );
        let mut other = address("second");
        other.task_id = Some("later-execution".into());
        assert!(reopened.list(Some(&other)).unwrap().is_empty());
        assert_eq!(
            decode(&fs::read_to_string(legacy).unwrap()).unwrap().status,
            AgentMailStatus::Queued
        );
        assert_eq!(reopened.list(None).unwrap(), [envelope]);
    }
}
