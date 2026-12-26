use anyhow::{Context as _, Result};
use chrono::Utc;
use codewhale_models::turn_classify::is_wire_compaction_checkpoint_message;
use codewhale_models::{ContentBlock, Message, Role};
use std::path::PathBuf;
use std::time::Duration;

use super::{RuntimeThreadManager, ThreadOrigin};
use crate::core::ops::Op;
use crate::tools::subagent::{
    AgentWorkerRecord, AgentWorkerStatus, SharedSubAgentManager, SubAgentAssignment,
    build_assignment_prompt, load_subagent_transcript_artifact,
};

const IMPORT_CHECKS: usize = 30;
const IMPORT_WAIT: Duration = Duration::from_millis(200);
const REGISTRATION_WINDOW_MS: i64 = 5_000;

enum Import {
    Added,
    Busy,
    Nothing,
}

fn is_finished(record: &AgentWorkerRecord) -> bool {
    record.status.is_terminal() && record.status != AgentWorkerStatus::Interrupted
}

fn may_still_register(record: &AgentWorkerRecord) -> bool {
    record.runtime_thread_id.is_none()
        && record
            .completed_at_ms
            .and_then(|at| i64::try_from(at).ok())
            .is_some_and(|at| Utc::now().timestamp_millis() - at < REGISTRATION_WINDOW_MS)
}

fn assignment_prefix(record: &AgentWorkerRecord) -> String {
    let assignment = SubAgentAssignment {
        objective: record.spec.objective.clone(),
        role: record.spec.role.clone(),
        native_preset: None,
    };
    build_assignment_prompt("", &assignment, &record.spec.agent_type)
}

fn is_assignment_message(message: &Message, prefix: &str) -> bool {
    message.role == Role::User
        && matches!(
            message.content.first(),
            Some(ContentBlock::Text { text, .. }) if text.starts_with(prefix)
        )
}

fn chat_history(mut messages: Vec<Message>, record: &AgentWorkerRecord) -> Result<Vec<Message>> {
    let prefix = assignment_prefix(record);
    let task = messages
        .iter()
        .enumerate()
        .rev()
        .find_map(|(index, message)| is_assignment_message(message, &prefix).then_some(index));
    match task {
        Some(start) => {
            messages.drain(..start);
            messages[0].content = vec![ContentBlock::Text {
                text: record.spec.objective.clone(),
                cache_control: None,
            }];
        }
        None => anyhow::ensure!(
            !record.spec.fork_context,
            "the worker's own messages cannot be told apart from its parent's"
        ),
    }
    messages.retain(|message| !is_wire_compaction_checkpoint_message(message));
    Ok(messages)
}

fn chat_title(record: &AgentWorkerRecord) -> String {
    record
        .spec
        .session_name
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map_or_else(
            || {
                let line = record.spec.objective.trim().lines().next().unwrap_or("");
                codewhale_util::utils::truncate_with_ellipsis(line, 80, "...")
            },
            str::to_string,
        )
}

impl RuntimeThreadManager {
    pub(super) fn spawn_worker_history_import(
        &self,
        owner_thread_id: &str,
        workers: SharedSubAgentManager,
    ) {
        let manager = self.clone();
        let owner = owner_thread_id.to_string();
        tokio::spawn(async move {
            for _ in 0..IMPORT_CHECKS {
                if !manager
                    .import_ready_histories(&owner, workers.clone())
                    .await
                    .1
                {
                    return;
                }
                tokio::select! {
                    () = manager.cancel_token.cancelled() => return,
                    () = tokio::time::sleep(IMPORT_WAIT) => {}
                }
            }
        });
    }

    #[cfg(test)]
    pub(crate) async fn import_worker_histories(
        &self,
        owner_thread_id: &str,
        workers: SharedSubAgentManager,
    ) -> usize {
        self.import_ready_histories(owner_thread_id, workers)
            .await
            .0
    }

    async fn import_ready_histories(
        &self,
        owner_thread_id: &str,
        workers: SharedSubAgentManager,
    ) -> (usize, bool) {
        let (state_root, records) = {
            let workers = workers.read().await;
            (
                workers.state_root.clone(),
                workers.list_worker_records_for_session(owner_thread_id),
            )
        };
        let mut imported = 0;
        let mut waiting = false;
        for record in records.into_iter().filter(is_finished) {
            if may_still_register(&record) {
                waiting = true;
                continue;
            }
            match self
                .import_worker_history(state_root.clone(), &record)
                .await
            {
                Ok(Import::Added) => imported += 1,
                Ok(Import::Nothing) => {}
                Ok(Import::Busy) => waiting = true,
                Err(error) => tracing::warn!(
                    agent_id = %record.spec.worker_id,
                    "Worker history was not added to its chat: {error:#}"
                ),
            }
        }
        (imported, waiting)
    }

    async fn import_worker_history(
        &self,
        state_root: PathBuf,
        record: &AgentWorkerRecord,
    ) -> Result<Import> {
        let Some(thread_id) = record.runtime_thread_id.clone() else {
            return Ok(Import::Nothing);
        };
        let agent_id = record.spec.worker_id.clone();
        let store = self.store.clone();
        let chat = thread_id.clone();
        let messages = tokio::task::spawn_blocking(move || {
            let empty_worker_chat = store.load_thread(&chat).is_ok_and(|thread| {
                thread.origin == Some(ThreadOrigin::Subagent)
                    && thread.task_id.as_deref() == Some(agent_id.as_str())
                    && thread.latest_turn_id.is_none()
                    && !thread.archived
            });
            if !empty_worker_chat {
                return Ok(Vec::new());
            }
            match load_subagent_transcript_artifact(&state_root, &agent_id) {
                Err(error)
                    if error
                        .downcast_ref::<std::io::Error>()
                        .is_some_and(|io| io.kind() == std::io::ErrorKind::NotFound) =>
                {
                    Ok(Vec::new())
                }
                messages => messages,
            }
        })
        .await
        .context("worker history read failed")??;
        if messages.is_empty() {
            return Ok(Import::Nothing);
        }
        let messages = chat_history(messages, record)?;
        let _engine_load = self.engine_load.lock().await;
        let idle_engine = {
            let mut active = self.active.lock().await;
            if let Some(state) = active.engines.get(&thread_id) {
                if state.active_turn.is_some() {
                    return Ok(Import::Nothing);
                }
                let children = state.engine.subagent_manager();
                let live_children = children.try_read().map_or(true, |children| {
                    children.live_count_for_session(&thread_id) > 0
                });
                let command = self
                    .pending_commands
                    .lock()
                    .keys()
                    .any(|(thread, _)| thread == &thread_id);
                if live_children || command {
                    return Ok(Import::Busy);
                }
            }
            active.lru.retain(|entry| entry != &thread_id);
            active.engines.remove(&thread_id).map(|state| state.engine)
        };
        if let Some(engine) = idle_engine {
            self.auto_review_blocks.lock().remove(&thread_id);
            let _ = engine.send(Op::Shutdown).await;
        }
        let added = self
            .seed_empty_thread_from_messages(&thread_id, &messages, &chat_title(record))
            .await?;
        Ok(if added {
            Import::Added
        } else {
            Import::Nothing
        })
    }
}
