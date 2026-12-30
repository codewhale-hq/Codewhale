use anyhow::{Context, Result, anyhow};
use codewhale_protocol::agent_mail::{
    AgentMailAddress, AgentMailEnvelope, AgentMailMessageId, AgentMailStatus, MissionMailEvent,
};
use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior, params};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::{
    AGENT_MAIL_OWNER_FILE, RuntimeThreadStore, checked_existing_runtime_store_dir, manager,
    read_runtime_store_owner, reject_symlinked_store_file,
};

impl RuntimeThreadStore {
    pub fn mission_mail_before(
        &self,
        workspace: &Path,
        run_id: &str,
        before: Option<u64>,
        limit: usize,
    ) -> Result<Vec<MissionMailEvent>> {
        anyhow::ensure!((1..=100).contains(&limit), "Invalid mission mail limit");
        let root = self
            .threads_dir
            .parent()
            .context("Runtime store has no root")?;
        let owner_path = root.join(AGENT_MAIL_OWNER_FILE);
        let Some(owner_id) = read_runtime_store_owner(&owner_path)? else {
            return Ok(Vec::new());
        };
        let scope = format!("{}:{run_id}", manager::agent_mail_workspace_id(workspace)?);
        self.mail_store
            .recent_mission_events(&scope, &owner_id, before, limit)
    }
}

#[derive(Debug, Clone)]
pub(super) struct AgentMailStore {
    directory: PathBuf,
    mission_updates: std::sync::Arc<tokio::sync::Notify>,
}

impl AgentMailStore {
    pub(super) fn new(directory: PathBuf) -> Self {
        Self {
            directory,
            mission_updates: Default::default(),
        }
    }

    fn database_path(&self) -> PathBuf {
        self.directory.join("mail.sqlite3")
    }

    fn connect(&self, create: bool) -> Result<Option<Connection>> {
        self.connect_for(create, true)
    }

    fn connect_for(&self, create: bool, allow_migration: bool) -> Result<Option<Connection>> {
        let directory = checked_existing_runtime_store_dir(&self.directory)?;
        let database = self.database_path();
        reject_symlinked_store_file(&database)?;
        reject_symlinked_store_file(&database.with_file_name("mail.sqlite3-journal"))?;
        if !create
            && !database.try_exists()?
            && (!allow_migration || !has_legacy_records(&directory)?)
        {
            return Ok(None);
        }
        let source = codewhale_util::files::WorkspaceFile::open(
            &directory,
            Path::new("mail.sqlite3"),
            allow_migration,
        )?;
        match source.open_file_shared() {
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                if !allow_migration {
                    return Ok(None);
                }
                source.open_update(true, false)?;
            }
            Err(error) => return Err(error.into()),
        }
        match source.sibling("mail.sqlite3-journal")?.open_file_shared() {
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
        let access = if allow_migration {
            OpenFlags::SQLITE_OPEN_READ_WRITE
        } else {
            OpenFlags::SQLITE_OPEN_READ_ONLY
        };
        let mut connection = Connection::open_with_flags(
            directory.join("mail.sqlite3"),
            access | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )?;
        connection.busy_timeout(Duration::from_secs(5))?;
        if allow_migration {
            connection.pragma_update(None, "synchronous", "FULL")?;
        }
        let schema: u32 = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
        match schema {
            0 | 1 if allow_migration => Self::migrate(&mut connection, &directory)?,
            0 | 1 => return Ok(None),
            2 => {}
            _ => anyhow::bail!("Unsupported Runtime Agent Mail schema {schema}"),
        }
        Ok(Some(connection))
    }

    fn migrate(connection: &mut Connection, directory: &Path) -> Result<()> {
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let schema: u32 = transaction.pragma_query_value(None, "user_version", |row| row.get(0))?;
        if schema == 2 {
            transaction.commit()?;
            return Ok(());
        }
        anyhow::ensure!(
            schema <= 1,
            "Unsupported Runtime Agent Mail schema {schema}"
        );
        if schema == 0 {
            transaction.execute_batch(
                "CREATE TABLE mail (
                id TEXT PRIMARY KEY,
                owner TEXT NOT NULL,
                workspace TEXT NOT NULL,
                destination TEXT NOT NULL,
                created_at TEXT NOT NULL,
                envelope TEXT NOT NULL,
                mission_scope TEXT
            );
            CREATE INDEX mail_inbox ON mail(owner, workspace, destination, created_at, id);",
            )?;
        } else {
            transaction.execute_batch("ALTER TABLE mail ADD COLUMN mission_scope TEXT;")?;
        }
        transaction.execute_batch(
            "CREATE TABLE mission_mail_events (
                sequence INTEGER PRIMARY KEY AUTOINCREMENT,
                mission_scope TEXT NOT NULL,
                envelope TEXT NOT NULL
            );
            CREATE INDEX mission_mail_replay ON mission_mail_events(mission_scope, sequence);
            CREATE TRIGGER mission_mail_insert AFTER INSERT ON mail
            WHEN NEW.mission_scope IS NOT NULL
            BEGIN
                INSERT INTO mission_mail_events(mission_scope, envelope)
                VALUES (NEW.mission_scope, NEW.envelope);
            END;
            CREATE TRIGGER mission_mail_update AFTER UPDATE OF envelope ON mail
            WHEN NEW.mission_scope IS NOT NULL AND NEW.envelope != OLD.envelope
            BEGIN
                INSERT INTO mission_mail_events(mission_scope, envelope)
                VALUES (NEW.mission_scope, NEW.envelope);
            END;",
        )?;
        if schema == 0 {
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
                    path.file_stem().and_then(|name| name.to_str())
                        == Some(record.message_id.as_str()),
                    "Agent Mail legacy record ID differs from its file name"
                );
                Self::write(&transaction, &record, None)?;
            }
        }
        transaction.pragma_update(None, "user_version", 2)?;
        transaction.commit()?;
        Ok(())
    }

    pub(super) fn save(&self, mail: &AgentMailEnvelope) -> Result<()> {
        self.save_in_scope(mail, None)
    }

    pub(super) fn save_in_scope(
        &self,
        mail: &AgentMailEnvelope,
        mission_scope: Option<&str>,
    ) -> Result<()> {
        let mut connection = self
            .connect(true)?
            .context("Agent Mail database unavailable")?;
        if let Some(scope) = mission_scope
            && (mail.reply_expires_at.is_some() || mail.in_reply_to.is_some())
        {
            let transaction =
                connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
            Self::validate_review_reply(&transaction, mail, scope)?;
            Self::write(&transaction, mail, mission_scope)?;
            transaction.commit()?;
        } else {
            Self::write(&connection, mail, mission_scope)?;
        }
        self.mission_updates.notify_waiters();
        Ok(())
    }

    fn validate_review_reply(
        connection: &Connection,
        mail: &AgentMailEnvelope,
        scope: &str,
    ) -> Result<()> {
        let now = chrono::Utc::now();
        if let Some(expires_at) = mail.reply_expires_at {
            anyhow::ensure!(expires_at > now, "Agent Mail reply deadline has passed");
        }
        let Some(request_id) = &mail.in_reply_to else {
            return Ok(());
        };
        let raw: Option<String> = connection
            .query_row(
                "SELECT envelope FROM mail WHERE id = ?1 AND mission_scope = ?2",
                params![request_id.as_str(), scope],
                |row| row.get(0),
            )
            .optional()?;
        let request = raw
            .map(|raw| decode(&raw))
            .transpose()?
            .context("Agent Mail ownership denied: review request is outside this mission")?;
        anyhow::ensure!(
            request.source == mail.destination && request.destination == mail.source,
            "Agent Mail ownership denied: review reply must reverse the request participants"
        );
        anyhow::ensure!(
            request
                .reply_expires_at
                .is_some_and(|deadline| deadline > now)
                && request.status != AgentMailStatus::Canceled
                && !(request.status == AgentMailStatus::Failed
                    && request
                        .failure
                        .as_ref()
                        .is_some_and(|failure| !failure.retryable)),
            "Agent Mail review request is closed or expired"
        );
        let answered: bool = connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM mail WHERE mission_scope = ?1
             AND json_extract(envelope, '$.in_reply_to') = ?2)",
            params![scope, request_id.as_str()],
            |row| row.get(0),
        )?;
        anyhow::ensure!(!answered, "Agent Mail review request already has a reply");
        Ok(())
    }

    fn write(
        connection: &Connection,
        mail: &AgentMailEnvelope,
        mission_scope: Option<&str>,
    ) -> Result<()> {
        mail.validate().map_err(|error| anyhow!(error))?;
        let rows = connection.execute(
            "INSERT INTO mail(id, owner, workspace, destination, created_at, envelope, mission_scope)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(id) DO UPDATE SET envelope = excluded.envelope
             WHERE mail.owner = excluded.owner AND mail.workspace = excluded.workspace
             AND mail.destination = excluded.destination AND mail.created_at = excluded.created_at
             AND (excluded.mission_scope IS NULL OR mail.mission_scope = excluded.mission_scope)",
            params![
                mail.message_id.as_str(),
                mail.destination.owner_id,
                mail.destination.workspace_id,
                mail.destination.thread_id,
                mail.created_at
                    .to_rfc3339_opts(chrono::SecondsFormat::Nanos, true),
                serde_json::to_string(mail)?,
                mission_scope,
            ],
        )?;
        anyhow::ensure!(rows == 1, "Agent Mail envelope identity changed");
        Ok(())
    }

    pub(super) fn load(&self, id: &AgentMailMessageId) -> Result<Option<AgentMailEnvelope>> {
        Ok(self.load_with_scope(id)?.map(|(envelope, _)| envelope))
    }

    pub(super) fn load_with_scope(
        &self,
        id: &AgentMailMessageId,
    ) -> Result<Option<(AgentMailEnvelope, Option<String>)>> {
        let Some(connection) = self.connect(false)? else {
            return Ok(None);
        };
        let row: Option<(String, Option<String>)> = connection
            .query_row(
                "SELECT envelope, mission_scope FROM mail WHERE id = ?1",
                [id.as_str()],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        row.map(|(raw, scope)| Ok((decode(&raw)?, scope)))
            .transpose()
    }

    pub(super) fn mission_updates(&self) -> std::sync::Arc<tokio::sync::Notify> {
        self.mission_updates.clone()
    }

    pub(super) fn mission_events(
        &self,
        scope: &str,
        owner_id: &str,
        after: u64,
        limit: usize,
    ) -> Result<Vec<MissionMailEvent>> {
        let Ok(after) = i64::try_from(after) else {
            return Ok(Vec::new());
        };
        self.read_mission_events(scope, owner_id, after, limit, false)
    }

    fn recent_mission_events(
        &self,
        scope: &str,
        owner_id: &str,
        before: Option<u64>,
        limit: usize,
    ) -> Result<Vec<MissionMailEvent>> {
        let through = match before {
            Some(0) => return Ok(Vec::new()),
            Some(sequence) => i64::try_from(sequence - 1).unwrap_or(i64::MAX),
            None => i64::MAX,
        };
        let mut events = self.read_mission_events(scope, owner_id, through, limit, true)?;
        events.reverse();
        Ok(events)
    }

    fn read_mission_events(
        &self,
        scope: &str,
        owner_id: &str,
        cursor: i64,
        limit: usize,
        newest_first: bool,
    ) -> Result<Vec<MissionMailEvent>> {
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        let Some(connection) = self.connect_for(false, false)? else {
            return Ok(Vec::new());
        };
        let (order, comparison) = if newest_first {
            ("DESC", "<=")
        } else {
            ("ASC", ">")
        };
        let mut query = connection.prepare(&format!(
            "SELECT sequence, envelope FROM mission_mail_events
             WHERE mission_scope = ?1 AND sequence {comparison} ?2
             AND json_extract(envelope, '$.source.owner_id') = ?3
             AND json_extract(envelope, '$.destination.owner_id') = ?3
             ORDER BY sequence {order} LIMIT ?4"
        ))?;
        let rows = query.query_map(params![scope, cursor, owner_id, limit], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        })?;
        let mut events = Vec::new();
        for row in rows {
            let (sequence, raw) = row?;
            events.push(MissionMailEvent {
                sequence: u64::try_from(sequence)?,
                envelope: decode(&raw)?,
            });
        }
        Ok(events)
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
                if envelope.destination.matches_current_thread(address) {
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

    pub(super) fn list_pending_wake_thread_ids(&self, owner_id: &str) -> Result<Vec<String>> {
        let Some(connection) = self.connect_for(false, false)? else {
            return Ok(Vec::new());
        };
        let mut query = connection.prepare(
            "SELECT DISTINCT destination FROM mail
             WHERE owner = ?1
             AND json_extract(envelope, '$.delivery_mode') = 'wake_at_safe_boundary'
             AND json_extract(envelope, '$.trigger_turn') = 1
             AND (
                 json_extract(envelope, '$.status') = 'queued'
                 OR (
                     json_extract(envelope, '$.status') = 'failed'
                     AND json_extract(envelope, '$.failure.retryable') = 1
                 )
             )
             ORDER BY created_at, id",
        )?;
        let rows = query.query_map([owner_id], |row| row.get::<_, String>(0))?;
        let mut thread_ids = Vec::new();
        for row in rows {
            thread_ids.push(row?);
        }
        Ok(thread_ids)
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

    fn address(owner: &str, thread: &str) -> AgentMailAddress {
        AgentMailAddress {
            owner_id: owner.into(),
            workspace_id: "project".into(),
            thread_id: thread.into(),
            thread_only: false,
            task_id: Some(thread.into()),
            session_id: None,
        }
    }

    fn queued_envelope(owner: &str) -> AgentMailEnvelope {
        AgentMailEnvelope {
            schema_version: AGENT_MAIL_SCHEMA_VERSION,
            message_id: AgentMailMessageId::new(),
            source: address(owner, "first"),
            destination: address(owner, "second"),
            sender: AgentMailSender {
                identity: "first".into(),
                display_label: "First".into(),
            },
            summary: "Results available".into(),
            evidence: Vec::new(),
            delivery_mode: AgentMailDeliveryMode::QueueOnly,
            trigger_turn: false,
            reply_expires_at: None,
            in_reply_to: None,
            hop_count: 0,
            status: AgentMailStatus::Queued,
            created_at: Utc::now(),
            delivered_at: None,
            read_at: None,
            attempt_count: 0,
            failure: None,
            delivery_turn_id: None,
        }
    }

    #[test]
    fn imported_envelope_is_durable_and_scoped_after_restart() {
        let directory = tempfile::tempdir().unwrap();
        let mut envelope = queued_envelope("owner");
        let legacy = directory
            .path()
            .join(format!("{}.json", envelope.message_id));
        fs::write(&legacy, serde_json::to_vec(&envelope).unwrap()).unwrap();
        let store = AgentMailStore::new(directory.path().to_owned());
        assert!(
            store
                .mission_events("workspace-a:mission-1", "owner", 0, 10)
                .unwrap()
                .is_empty()
        );
        assert!(!store.database_path().exists());
        let receipt = store.load(&envelope.message_id).unwrap().unwrap();
        assert_eq!(receipt, envelope);
        envelope.status = AgentMailStatus::Canceled;
        store.save(&envelope).unwrap();
        let reopened = AgentMailStore::new(directory.path().to_owned());
        assert_eq!(
            reopened.list(Some(&address("owner", "second"))).unwrap(),
            [envelope.clone()]
        );
        let mut other = address("owner", "second");
        other.task_id = Some("later-execution".into());
        assert!(reopened.list(Some(&other)).unwrap().is_empty());
        assert_eq!(
            decode(&fs::read_to_string(legacy).unwrap()).unwrap().status,
            AgentMailStatus::Queued
        );
        assert_eq!(reopened.list(None).unwrap(), [envelope.clone()]);

        let mut first = envelope.clone();
        first.message_id = AgentMailMessageId::new();
        first.status = AgentMailStatus::Queued;
        let mut second = first.clone();
        second.message_id = AgentMailMessageId::new();
        reopened
            .save_in_scope(&first, Some("workspace-a:mission-1"))
            .unwrap();
        reopened
            .save_in_scope(&second, Some("workspace-a:mission-2"))
            .unwrap();
        first.status = AgentMailStatus::Canceled;
        reopened.save(&first).unwrap();
        reopened.save(&first).unwrap();
        let restarted = AgentMailStore::new(directory.path().to_owned());
        let initial = restarted
            .mission_events("workspace-a:mission-1", "owner", 0, 1)
            .unwrap();
        assert_eq!(initial[0].envelope.status, AgentMailStatus::Queued);
        let visible = restarted
            .mission_events("workspace-a:mission-1", "owner", initial[0].sequence, 10)
            .unwrap();
        assert_eq!(visible.len(), 1);
        assert_eq!(visible[0].envelope, first);
        assert_eq!(
            restarted
                .recent_mission_events("workspace-a:mission-1", "owner", None, 1)
                .unwrap(),
            visible
        );
        assert_ne!(
            restarted
                .recent_mission_events("workspace-a:mission-2", "owner", None, 1)
                .unwrap()[0]
                .envelope
                .message_id,
            first.message_id
        );
        assert!(
            restarted
                .mission_events("workspace-a:mission-1", "owner", u64::MAX, 10)
                .unwrap()
                .is_empty()
        );
        let other_run = restarted
            .mission_events("workspace-a:mission-2", "owner", 0, 10)
            .unwrap();
        assert_eq!(other_run.len(), 1);
        assert_eq!(other_run[0].envelope, second);
        assert!(
            restarted
                .mission_events("workspace-b:mission-1", "owner", 0, 10)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn mission_pages_keep_their_bounds_across_new_messages_and_a_restart() -> Result<()> {
        let fixture = tempfile::tempdir()?;
        let root = fixture.path().join("runtime");
        let workspace = fixture.path();
        let run = "mission-1";
        let scope = format!("{}:{run}", manager::agent_mail_workspace_id(workspace)?);
        let writer = RuntimeThreadStore::open(root.clone())?;
        for i in 0..105 {
            let mut event = queued_envelope(&writer.owner_id);
            event.summary = format!("message {i}");
            writer.mail_store.save_in_scope(&event, Some(&scope))?;
            if i % 10 == 0 {
                writer
                    .mail_store
                    .save_in_scope(&queued_envelope(&writer.owner_id), Some("elsewhere"))?;
            }
        }
        let reader = RuntimeThreadStore::open_read_only(root.clone())?.unwrap();
        let page = |before| reader.mission_mail_before(workspace, run, before, 50);
        let newest = reader.recent_mission_mail(workspace, run, 50)?;
        assert_eq!(newest, page(None)?);
        assert_eq!(newest, page(Some(u64::MAX))?);
        let upper = newest.last().unwrap().sequence + 1;
        writer
            .mail_store
            .save_in_scope(&queued_envelope(&writer.owner_id), Some(&scope))?;
        let middle = page(Some(newest[0].sequence))?;
        let oldest = page(Some(middle[0].sequence))?;
        assert_eq!([oldest.len(), middle.len(), newest.len()], [5, 50, 50]);
        for (i, event) in oldest.iter().chain(&middle).chain(&newest).enumerate() {
            assert_eq!(event.envelope.summary, format!("message {i}"));
        }
        assert!(page(Some(oldest[0].sequence))?.is_empty());
        assert!(page(Some(0))?.is_empty());
        assert!(reader.mission_mail_before(workspace, run, None, 0).is_err());
        assert!(
            reader
                .mission_mail_before(workspace, run, None, 101)
                .is_err()
        );
        assert!(
            reader
                .mission_mail_before(workspace, "mission-2", None, 50)?
                .is_empty()
        );
        drop(reader);
        drop(writer);
        let reader = RuntimeThreadStore::open_read_only(root)?.unwrap();
        assert_eq!(
            reader.mission_mail_before(workspace, run, Some(upper), 50)?,
            newest
        );
        assert_ne!(reader.recent_mission_mail(workspace, run, 50)?, newest);
        Ok(())
    }

    #[test]
    fn mission_replay_is_limited_to_both_addresses_of_the_current_owner() -> Result<()> {
        use super::super::{AGENT_MAIL_OWNER_FILE, RuntimeThreadStore, manager};

        let fixture = tempfile::tempdir()?;
        let root = fixture.path().join("runtime");
        let workspace = fixture.path();
        let run = "mission-1";
        let scope = format!("{}:{run}", manager::agent_mail_workspace_id(workspace)?);
        let old = RuntimeThreadStore::open(root.clone())?;
        let stale = queued_envelope(&old.owner_id);
        old.mail_store.save_in_scope(&stale, Some(&scope))?;
        let reader = RuntimeThreadStore::open_read_only(root.clone())?.unwrap();
        assert_eq!(
            reader.recent_mission_mail(workspace, run, 1)?[0].envelope,
            stale
        );
        drop(old);

        let owner_path = root.join(AGENT_MAIL_OWNER_FILE);
        fs::remove_file(&owner_path)?;
        assert!(reader.recent_mission_mail(workspace, run, 1)?.is_empty());
        assert!(!owner_path.exists());
        let current = RuntimeThreadStore::open(root)?;
        assert_ne!(current.owner_id, stale.source.owner_id);
        assert!(reader.recent_mission_mail(workspace, run, 1)?.is_empty());

        let good = queued_envelope(&current.owner_id);
        current.mail_store.save_in_scope(&good, Some(&scope))?;
        let mut foreign_sender = queued_envelope(&current.owner_id);
        foreign_sender
            .source
            .owner_id
            .clone_from(&stale.source.owner_id);
        current
            .mail_store
            .save_in_scope(&foreign_sender, Some(&scope))?;
        let mut foreign_recipient = queued_envelope(&current.owner_id);
        foreign_recipient
            .destination
            .owner_id
            .clone_from(&stale.destination.owner_id);
        current
            .mail_store
            .save_in_scope(&foreign_recipient, Some(&scope))?;
        let ascending = current
            .mail_store
            .mission_events(&scope, &current.owner_id, 0, 1)?;
        let descending = reader.recent_mission_mail(workspace, run, 1)?;
        assert_eq!(ascending.len(), 1);
        assert_eq!(ascending[0].envelope, good);
        assert_eq!(descending, ascending);
        assert_eq!(
            reader.mission_mail_before(workspace, run, Some(u64::MAX), 10)?,
            ascending
        );
        assert!(
            reader
                .mission_mail_before(workspace, run, Some(descending[0].sequence), 10)?
                .is_empty()
        );
        Ok(())
    }
}
