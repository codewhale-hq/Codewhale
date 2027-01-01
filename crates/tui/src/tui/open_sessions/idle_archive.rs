use std::collections::{BTreeMap, HashSet};
use std::io::{self, Read};

use codewhale_engine::session_manager::{SavedSession, SessionMetadata, SessionMutator};
use codewhale_models::{ContentBlock, Role};
use codewhale_runtime::settings::Settings;
use codewhale_util::files::WorkspaceFile;
use serde::de::DeserializeOwned;

use super::*;

pub(crate) struct Scope {
    workspace: PathBuf,
    current: Option<String>,
}

impl Scope {
    pub(crate) fn new(app: &App) -> Self {
        Self {
            workspace: app.workspace.clone(),
            current: app.current_session_id.clone(),
        }
    }

    pub(crate) fn apply(
        &self,
        manager: &SessionManager,
        rows: &mut [SessionMetadata],
        recovery: &HashSet<String>,
    ) {
        let Some(days) = saved_days() else {
            return;
        };
        let Ok(Some(home)) = codewhale_paths::codewhale_home() else {
            return;
        };
        let _ = Sweep {
            scope: self,
            home: &home,
            manager,
            days,
            now: chrono::Utc::now().timestamp(),
        }
        .run(rows, recovery);
    }
}

fn saved_days() -> Option<i64> {
    let saved = Settings::load_persisted_read_only().ok()?;
    if !saved.is_set("archive_idle") {
        return None;
    }
    match saved.archive_idle.as_str() {
        "1" | "3" | "7" | "30" => saved.archive_idle.parse().ok(),
        _ => None,
    }
}

struct Sweep<'a> {
    scope: &'a Scope,
    home: &'a Path,
    manager: &'a SessionManager,
    days: i64,
    now: i64,
}

#[derive(Serialize, Deserialize)]
struct Check {
    checked: i64,
    days: i64,
    archived: bool,
}

struct Tabs {
    sessions: StoredSessions,
    marks: AgentViewMarks,
    pins: HashSet<String>,
}

fn read<T: DeserializeOwned>(root: &Path, name: &str) -> io::Result<Option<T>> {
    let file = WorkspaceFile::open_resolved_root(root, Path::new(name), false)
        .and_then(|file| file.open_file_shared());
    let file = match file {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        other => other?,
    };
    let mut data = Vec::new();
    file.take(1_048_577).read_to_end(&mut data)?;
    if data.len() > 1_048_576 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(Some(serde_json::from_slice(&data)?))
}

impl Tabs {
    fn load(home: &Path) -> io::Result<Self> {
        Ok(Self {
            sessions: read(home, "open_sessions.json")?.ok_or(io::ErrorKind::NotFound)?,
            marks: read(home, "agent_view_marks.json")?.ok_or(io::ErrorKind::NotFound)?,
            pins: read(home, "agent_board_pins.json")?.unwrap_or_default(),
        })
    }

    fn eligible(&self, row: &SessionMetadata, cutoff: i64) -> bool {
        let id = board_id(&row.id);
        let updated = row.updated_at.timestamp();
        !row.archived
            && updated <= cutoff
            && row.parent_session_id.is_none()
            && row.forked_from_message_count.is_none()
            && row.exec_route_binding.is_none()
            && row.spawn_depth == 0
            && row.mode.as_deref() != Some("exec")
            && self.sessions.is_closed(&row.id)
            && !self.sessions.open.contains(&row.id)
            && !self.pins.contains(&id)
            && !self.marks.is_session_unread(&id, updated)
            && self.marks.seen.get(&id).is_some_and(|seen| *seen <= cutoff)
    }
}

impl Sweep<'_> {
    fn run(&self, rows: &mut [SessionMetadata], recovery: &HashSet<String>) -> io::Result<()> {
        let tabs = Tabs::load(self.home)?;
        if tabs.sessions.closed.is_empty() {
            return Ok(());
        }
        let lock =
            WorkspaceFile::open_resolved_root(self.home, Path::new("archive_idle.lock"), true)?
                .open_update(true, false)?;
        if lock.try_lock().is_err() {
            return Ok(());
        }
        let state = "archive_idle.json";
        let mut checked: BTreeMap<String, Check> = read(self.home, state)?.unwrap_or_default();
        checked.retain(|id, _| tabs.sessions.is_closed(id));
        let file = WorkspaceFile::open_resolved_root(self.home, Path::new(state), true)?;
        let cutoff = self.now - self.days * 86_400;
        for row in rows
            .iter_mut()
            .filter(|row| {
                self.scope.workspace == row.workspace
                    && self.scope.current.as_deref() != Some(&row.id)
                    && !recovery.contains(&row.id)
                    && tabs.eligible(row, cutoff)
            })
            .take(50)
        {
            if checked.get(&row.id).is_some_and(|last| {
                last.archived && row.updated_at.timestamp() <= last.checked
                    || last.days == self.days && self.now.saturating_sub(last.checked) < 6 * 3600
            }) {
                continue;
            }
            let mut record = Check {
                checked: self.now,
                days: self.days,
                archived: false,
            };
            if let Ok(Some(metadata)) = self.archive(row, cutoff) {
                *row = metadata;
                record.archived = true;
            }
            checked.insert(row.id.clone(), record);
            file.replace(&serde_json::to_vec(&checked)?)?;
        }
        Ok(())
    }

    fn archive(
        &self,
        row: &SessionMetadata,
        cutoff: i64,
    ) -> anyhow::Result<Option<SessionMetadata>> {
        let manager = self.manager;
        let id = &row.id;
        let _saved = manager.reserve_session_for_external_write(id)?;
        let _input = manager.acquire_offline_queue_lease(id)?;
        let queues = manager.sessions_dir().join("checkpoints");
        if manager.session_has_checkpoint(id)
            || manager.legacy_checkpoint_origin()?.as_deref() == Some(id.as_str())
            || manager.load_session_goal(id)?.is_some()
            || read::<serde_json::Value>(&queues, "offline_queue.json")?.is_some()
            || read::<serde_json::Value>(&queues, &format!("{id}.offline_queue.json"))?.is_some()
        {
            return Ok(None);
        }
        let saved = manager.inspect_session_snapshot_bounded(id, 2 * 1024 * 1024)?;
        let meta = &saved.metadata;
        if meta.id != *id
            || meta.workspace != row.workspace
            || meta.updated_at != row.updated_at
            || !finished(&saved)
        {
            return Ok(None);
        }
        let _runtime = if let Some(binding) = &meta.runtime_store {
            let Some(held) = binding.try_hold()? else {
                return Ok(None);
            };
            if held.keep_reason()?.is_some() {
                return Ok(None);
            }
            Some(held)
        } else {
            None
        };
        if !Tabs::load(self.home)?.eligible(meta, cutoff) || saved_days() != Some(self.days) {
            return Ok(None);
        }
        Ok(Some(manager.set_session_archived(
            id,
            true,
            SessionMutator::Owner,
        )?))
    }
}

fn finished(saved: &SavedSession) -> bool {
    saved.session_role.is_none()
        && !saved.fleet_coordination_mode
        && saved.work_state.as_ref().is_none_or(|work| work.is_empty())
        && saved.messages.iter().any(|message| message.role == Role::User)
        && saved.messages.last().is_some_and(|message| {
            message.role == Role::Assistant
                && !message.content.is_empty()
                && message.content.iter().all(|part| matches!(part, ContentBlock::Text { text, .. } if !text.trim().is_empty()))
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use codewhale_engine::session_manager::{
        OfflineQueueState, QueuedSessionMessage, create_saved_session_with_id_and_mode,
    };

    fn sample(id: &str, root: &Path) -> SavedSession {
        let messages = [Role::User, Role::Assistant].map(|role| codewhale_models::Message {
            role,
            content: vec![ContentBlock::Text {
                text: "A saved turn".to_owned(),
                cache_control: None,
            }],
        });
        let mut saved = create_saved_session_with_id_and_mode(
            id.to_owned(),
            &messages,
            "test",
            root,
            2,
            None,
            None,
        );
        let then = chrono::Utc::now() - chrono::Duration::days(10);
        saved.metadata.created_at = then;
        saved.metadata.updated_at = then;
        saved
    }

    #[test]
    fn only_closed_read_finished_sessions_are_archived_and_restore_sticks() {
        let _lock = crate::test_support::lock_test_env();
        let root = tempfile::tempdir().unwrap();
        let home = root.path();
        let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", home);
        let manager = SessionManager::new(home.join("sessions"))
            .unwrap()
            .for_resume();
        let scope = Scope {
            current: Some("current".to_owned()),
            workspace: home.to_owned(),
        };
        let mut tabs = StoredSessions::default();
        let mut marks = AgentViewMarks::default();
        for id in [
            "ready",
            "current",
            "unknown",
            "pinned",
            "unread",
            "new",
            "open",
            "recovery",
            "draft",
            "busy",
            "other",
            "child",
            "waiting",
            "recently-seen",
            "changed",
            "unconfirmed",
            "reserved-input",
            "checkpoint",
        ] {
            let mut saved = sample(id, home);
            match id {
                "other" => saved.metadata.workspace = home.join("other"),
                "child" => saved.metadata.parent_session_id = Some("ready".to_owned()),
                "waiting" => saved.messages.last_mut().unwrap().role = Role::User,
                "unconfirmed" => saved.messages.first_mut().unwrap().role = Role::Assistant,
                "new" => saved.metadata.updated_at = chrono::Utc::now(),
                _ => {}
            }
            manager.save_session(&saved).unwrap();
            if id == "checkpoint" {
                manager.save_checkpoint(&saved).unwrap();
            }
            if id == "open" {
                tabs.open(id);
            } else {
                tabs.close(id);
            }
            if id != "unknown" {
                marks.mark_id_seen(&board_id(id), saved.metadata.updated_at.timestamp());
            }
        }
        marks.mark_id_seen(&board_id("recently-seen"), chrono::Utc::now().timestamp());
        *marks.seen.get_mut(&board_id("changed")).unwrap() -= 1;
        marks.unread.insert(board_id("unread"));
        marks.save(&home.join("agent_view_marks.json"));
        tabs.save(&home.join("open_sessions.json"));
        crate::tui::agent_board::save_pins(
            &home.join("agent_board_pins.json"),
            &HashSet::from([board_id("pinned")]),
        );
        manager
            .save_offline_queue_state(
                &OfflineQueueState {
                    draft: Some(QueuedSessionMessage {
                        display: "unsent".to_owned(),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                Some("draft"),
            )
            .unwrap();
        let _lease = manager.reserve_session_for_external_write("busy").unwrap();
        let _input = manager
            .acquire_offline_queue_lease("reserved-input")
            .unwrap();
        let (mut rows, mut recovery, warning) = manager.list_session_headers().unwrap();
        assert_eq!(warning, None);
        recovery.insert("recovery".to_owned());
        let excluded_files = || {
            tabs.closed
                .iter()
                .filter(|row| row.id != "ready")
                .map(|row| {
                    let mut data = Vec::new();
                    let name = format!("{}.json", row.id);
                    WorkspaceFile::open_resolved_root(
                        manager.sessions_dir(),
                        Path::new(&name),
                        false,
                    )
                    .unwrap()
                    .open_file_shared()
                    .unwrap()
                    .read_to_end(&mut data)
                    .unwrap();
                    data
                })
                .collect::<Vec<_>>()
        };
        let original = excluded_files();
        assert_eq!(saved_days(), None);
        scope.apply(&manager, &mut rows, &recovery);
        assert!(!rows.iter().any(|row| row.archived));
        Settings::edit_persisted_key("archive_idle", Some("7")).unwrap();
        assert_eq!(saved_days(), Some(7));
        scope.apply(&manager, &mut rows, &recovery);
        assert_eq!(
            rows.iter()
                .filter(|row| row.archived)
                .map(|row| row.id.as_str())
                .collect::<Vec<_>>(),
            ["ready"]
        );
        assert_eq!(original, excluded_files());
        let saved = manager.load_session("ready").unwrap();
        assert!(saved.metadata.archived);
        assert_eq!(saved.messages.len(), 2);
        let restored = manager
            .set_session_archived("ready", false, SessionMutator::External)
            .unwrap();
        let mut restored = [restored];
        Sweep {
            scope: &scope,
            home,
            manager: &manager,
            days: 7,
            now: chrono::Utc::now().timestamp() + 86_400,
        }
        .run(&mut restored, &recovery)
        .unwrap();
        assert!(!manager.load_session("ready").unwrap().metadata.archived);
        assert_eq!(
            manager
                .load_offline_queue_state("draft")
                .unwrap()
                .unwrap()
                .draft
                .unwrap()
                .display,
            "unsent"
        );
    }

    #[test]
    fn invalid_pin_state_is_never_an_empty_pin_list() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path();
        StoredSessions::default().save(&home.join("open_sessions.json"));
        AgentViewMarks::default().save(&home.join("agent_view_marks.json"));
        assert!(Tabs::load(home).unwrap().pins.is_empty());
        WorkspaceFile::open_resolved_root(home, Path::new("agent_board_pins.json"), true)
            .unwrap()
            .replace(b"[broken")
            .unwrap();
        assert!(Tabs::load(home).is_err());
    }

    #[test]
    fn incomplete_last_turn_or_fleet_ownership_blocks_idle_archive() {
        let mut saved = sample("waiting", Path::new("/test"));
        assert!(finished(&saved));
        saved.fleet_coordination_mode = true;
        assert!(!finished(&saved));
        saved.fleet_coordination_mode = false;
        saved.messages.last_mut().unwrap().content.clear();
        assert!(!finished(&saved));
        saved.messages.pop();
        assert!(!finished(&saved));
    }
}
