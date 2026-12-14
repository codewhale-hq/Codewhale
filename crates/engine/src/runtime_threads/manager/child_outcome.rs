use super::*;
use crate::tools::subagent::{AgentWorkerRecord, AgentWorkerStatus};

pub const CHILD_OUTCOME_METADATA_KEY: &str = "child_outcome";
const CHILD_OUTCOME_VERSION: u32 = 1;

#[must_use]
pub fn child_outcome_item_id(parent_thread_id: &str, agent_id: &str, terminal_seq: u64) -> String {
    format!(
        "item_{}",
        codewhale_runtime::hashing::sha256_hex(format!(
            "child_outcome\0{parent_thread_id}\0{agent_id}\0{terminal_seq}"
        ))
    )
}

fn child_outcome_state(record: &AgentWorkerRecord) -> &'static str {
    match record.status {
        AgentWorkerStatus::Completed => "completed",
        AgentWorkerStatus::Failed if record.limit_kind.is_some() => "budget_exhausted",
        AgentWorkerStatus::Cancelled => "cancelled",
        AgentWorkerStatus::Interrupted => "interrupted",
        _ => "failed",
    }
}

fn child_outcome_verb(state: &str) -> &'static str {
    match state {
        "completed" => "finished",
        "cancelled" => "stopped",
        "interrupted" => "interrupted",
        _ => "failed",
    }
}

enum PostPlan {
    Void,
    Wait,
    Existing(Box<TurnItemRecord>, bool),
    Fresh {
        turn_id: String,
        child: Option<Box<ThreadRecord>>,
    },
}

impl RuntimeWorkerEventSink {
    pub(super) fn spawn_child_outcome_reconcile(self: &Arc<Self>) {
        let sink = Arc::clone(self);
        tokio::spawn(async move {
            if let Err(error) = sink.reconcile_child_outcomes().await {
                tracing::warn!(
                    thread_id = %sink.thread_id,
                    "Child outcome reconciliation failed: {error:#}"
                );
            }
        });
    }

    pub(super) async fn reconcile_child_outcomes(&self) -> Result<usize> {
        let _serial = self.child_outcomes.lock().await;
        let mut due = self
            .manager
            .read()
            .await
            .list_worker_records_for_session(&self.thread_id);
        let pending = |record: &AgentWorkerRecord| {
            record.parent_outcome_due()
                && record
                    .parent_outcome
                    .as_ref()
                    .is_some_and(|obligation| obligation.parent_thread_id == self.thread_id)
        };
        due.retain(pending);
        if !due.is_empty() {
            let manager = self.manager.read().await;
            let needs_adoption = due
                .iter()
                .any(|record| !manager.owns_store_record(&record.spec.worker_id));
            drop(manager);
            if needs_adoption {
                let workers = Arc::clone(&self.manager);
                let parent = self.thread_id.clone();
                due = tokio::task::spawn_blocking(move || {
                    workers.blocking_write().with_store_transaction(|manager| {
                        let mut records = manager.list_worker_records_for_session(&parent);
                        records.retain(|record| manager.owns_store_record(&record.spec.worker_id));
                        Ok(records)
                    })
                })
                .await
                .context("child outcome adoption failed")??;
                due.retain(pending);
            }
        }
        let mut posted = 0;
        let mut failure = None;
        for record in due {
            match self.post_child_outcome(record).await {
                Ok(true) => posted += 1,
                Ok(false) => {}
                Err(error) => failure = Some(error),
            }
        }
        match failure {
            Some(error) => Err(error),
            None => Ok(posted),
        }
    }

    async fn post_child_outcome(&self, record: AgentWorkerRecord) -> Result<bool> {
        let _owner = self
            .owner
            .upgrade()
            .context("Runtime event owner has closed")?;
        let Some(terminal_seq) = record.terminal_seq() else {
            return Ok(false);
        };
        let agent_id = record.spec.worker_id.clone();
        let item_id = child_outcome_item_id(&self.thread_id, &agent_id, terminal_seq);
        let projection = self.projection.lock().await;
        let (turn_id, child) = match self.child_outcome_plan(&record, &item_id).await? {
            PostPlan::Wait => return Ok(false),
            PostPlan::Void => {
                drop(projection);
                self.mark_child_outcome_posted(&agent_id, terminal_seq)
                    .await?;
                return Ok(false);
            }
            PostPlan::Existing(item, emitted) => {
                self.save_outcome(&item, !emitted).await?;
                drop(projection);
                self.mark_child_outcome_posted(&agent_id, terminal_seq)
                    .await?;
                return Ok(!emitted);
            }
            PostPlan::Fresh { turn_id, child } => (turn_id, child),
        };
        let pull_request = child.as_ref().and_then(|child| child.pull_request.as_ref());
        let state = child_outcome_state(&record);
        let title = child
            .as_ref()
            .and_then(|child| child.title.as_deref())
            .map(str::trim)
            .filter(|title| !title.is_empty())
            .map(str::to_string)
            .or_else(|| record.spec.session_name.clone())
            .unwrap_or_else(|| agent_id.clone());
        let summary_source = record
            .result_summary
            .as_deref()
            .or(record.error.as_deref())
            .or(record.latest_message.as_deref())
            .unwrap_or_default();
        let summary = summarize_text(summary_source, SUMMARY_LIMIT);
        let finished_at = record
            .completed_at_ms
            .and_then(|ms| i64::try_from(ms).ok())
            .and_then(DateTime::<Utc>::from_timestamp_millis)
            .unwrap_or_else(Utc::now);
        let headline = summarize_text(
            &format!("Session \"{title}\" {}", child_outcome_verb(state)),
            SUMMARY_LIMIT,
        );

        let metadata = json!({
            CHILD_OUTCOME_METADATA_KEY: {
                "version": CHILD_OUTCOME_VERSION,
                "agent_id": agent_id,
                "child_thread_id": record.runtime_thread_id,
                "title": title,
                "edge": "spawned",
                "state": state,
                "continuable": record.status == AgentWorkerStatus::Interrupted,
                "summary": summary,
                "pull_request": pull_request,
                "pull_request_lookup": "skipped",
                "origin_turn_id": record.runtime_origin_turn_id,
                "terminal_seq": terminal_seq,
                "finished_at": finished_at,
            }
        });
        let now = Utc::now();
        let item = TurnItemRecord {
            schema_version: CURRENT_RUNTIME_SCHEMA_VERSION,
            id: item_id,
            turn_id,
            kind: TurnItemKind::Status,
            status: TurnItemLifecycleStatus::Completed,
            summary: headline,
            detail: (!summary.is_empty()).then_some(summary),
            metadata: Some(metadata),
            artifact_refs: Vec::new(),
            artifacts: Vec::new(),
            started_at: Some(now),
            ended_at: Some(now),
        };
        self.save_outcome(&item, true).await?;
        drop(projection);
        self.mark_child_outcome_posted(&agent_id, terminal_seq)
            .await?;
        Ok(true)
    }

    async fn save_outcome(&self, item: &TurnItemRecord, emit: bool) -> Result<()> {
        self.save_item(item).await?;
        if emit {
            self.emit_event(
                &self.thread_id,
                Some(&item.turn_id),
                Some(&item.id),
                "item.completed",
                json!({ "item": item }),
            )
            .await?;
        }
        Ok(())
    }

    async fn child_outcome_plan(
        &self,
        record: &AgentWorkerRecord,
        item_id: &str,
    ) -> Result<PostPlan> {
        let store = self.store.clone();
        let item_id = item_id.to_string();
        let parent_id = self.thread_id.clone();
        let child_id = record.runtime_thread_id.clone();
        tokio::task::spawn_blocking(move || -> Result<PostPlan> {
            let parent = match store.load_thread(&parent_id) {
                Ok(parent) => parent,
                Err(error) if store_record_missing(&error) => return Ok(PostPlan::Void),
                Err(error) => return Err(error),
            };
            if parent.whale_id.is_none() {
                return Ok(PostPlan::Void);
            }
            if parent.archived {
                return Ok(PostPlan::Wait);
            }
            match store.load_item(&item_id) {
                Ok(existing) => {
                    let emitted = store.contains_event(
                        &parent_id,
                        &RuntimeEventMatch::ItemCompleted { item_id },
                    )?;
                    return Ok(PostPlan::Existing(Box::new(existing), emitted));
                }
                Err(error) if store_record_missing(&error) => {}
                Err(error) => return Err(error),
            }
            let Some(turn_id) = parent.latest_turn_id else {
                return Ok(PostPlan::Wait);
            };
            let child = match child_id
                .as_deref()
                .map(|id| store.load_thread(id))
                .transpose()
            {
                Ok(child) => child,
                Err(error) if store_record_missing(&error) => None,
                Err(error) => return Err(error),
            };
            Ok(PostPlan::Fresh {
                turn_id,
                child: child.map(Box::new),
            })
        })
        .await
        .context("child outcome plan failed")?
    }

    async fn mark_child_outcome_posted(&self, agent_id: &str, terminal_seq: u64) -> Result<()> {
        self.manager
            .write()
            .await
            .mark_parent_outcome_posted(agent_id, terminal_seq)
    }
}

impl RuntimeThreadManager {
    pub(crate) fn thread_reports_child_outcomes(&self, thread_id: &str) -> Result<bool> {
        match self.store.load_thread(thread_id) {
            Ok(thread) => Ok(thread.whale_id.is_some() && !thread.archived),
            Err(error) if store_record_missing(&error) => Ok(false),
            Err(error) => Err(error),
        }
    }

    pub(super) fn child_outcome_lock(&self, thread_id: &str) -> Arc<Mutex<()>> {
        self.projection_lock(&format!("child-outcomes/{thread_id}"))
    }

    pub(super) async fn reconcile_restored_home(&self, thread: &ThreadRecord) -> Result<usize> {
        let workers = self.subagent_manager().await?;
        self.reconcile_child_outcomes_for_thread(thread, workers)
            .await
    }

    pub(crate) async fn reconcile_child_outcomes_for_thread(
        &self,
        thread: &ThreadRecord,
        workers: SharedSubAgentManager,
    ) -> Result<usize> {
        RuntimeWorkerEventSink {
            thread_id: thread.id.clone(),
            workspace: thread.workspace.clone(),
            manager: workers,
            store: self.store.clone(),
            projection: self.projection_lock(&thread.id),
            event_emit: self.event_emit.clone(),
            event_tx: self.event_tx.clone(),
            notices: self.notices.clone(),
            owner: Arc::downgrade(&self._process_owner_lock),
            child_outcomes: self.child_outcome_lock(&thread.id),
        }
        .reconcile_child_outcomes()
        .await
    }

    pub async fn set_thread_pull_request(
        &self,
        thread_id: &str,
        pull_request: crate::runtime_threads::ThreadPullRequestRef,
    ) -> Result<ThreadRecord> {
        let store = self.store.clone();
        let selected = thread_id.to_string();
        let thread = tokio::task::spawn_blocking(move || -> Result<ThreadRecord> {
            let _thread_mutation = store.thread_mutation.lock();
            let mut thread = store
                .load_thread(&selected)
                .with_context(|| format!("Thread not found: {selected}"))?;
            if thread.pull_request.as_ref().is_some_and(|current| {
                current.url == pull_request.url
                    && current.state == pull_request.state
                    && current.head_sha == pull_request.head_sha
            }) {
                return Ok(thread);
            }
            thread.pull_request = Some(pull_request);
            thread.updated_at = Utc::now();
            store.save_thread(&thread)?;
            Ok(thread)
        })
        .await
        .context("thread pull request update failed")??;
        self.emit_event(
            &thread.id,
            None,
            None,
            "thread.updated",
            json!({ "thread": thread.clone(), "changes": { "pull_request": thread.pull_request } }),
        )
        .await?;
        Ok(thread)
    }
}
