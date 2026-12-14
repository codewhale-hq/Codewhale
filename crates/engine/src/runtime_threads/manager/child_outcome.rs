use super::*;
use crate::tools::github::cli::{BranchPullRequestLookup, lookup_branch_pull_request};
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
    Existing(Box<TurnItemRecord>),
    Fresh {
        parent: Box<ThreadRecord>,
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
        let due = self
            .manager
            .read()
            .await
            .list_worker_records_for_session(&self.thread_id)
            .into_iter()
            .filter(|record| {
                record.parent_outcome_due()
                    && record
                        .parent_outcome
                        .as_ref()
                        .is_some_and(|obligation| obligation.parent_thread_id == self.thread_id)
            })
            .collect::<Vec<_>>();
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
        let plan = self.child_outcome_plan(&record, &item_id).await?;
        let (parent, child) = match plan {
            PostPlan::Wait => return Ok(false),
            PostPlan::Void => {
                self.mark_child_outcome_posted(&agent_id, terminal_seq)
                    .await?;
                return Ok(false);
            }
            PostPlan::Existing(item) => {
                let _projection = self.projection.lock().await;
                self.save_item(&item).await?;
                drop(_projection);
                self.mark_child_outcome_posted(&agent_id, terminal_seq)
                    .await?;
                return Ok(false);
            }
            PostPlan::Fresh { parent, child } => (parent, child),
        };

        let (pull_request, lookup) =
            match child.as_ref().and_then(|child| child.pull_request.clone()) {
                Some(recorded) => (Some(recorded), BranchPullRequestLookup::Skipped),
                None => {
                    let lookup = lookup_branch_pull_request(
                        &record.spec.workspace,
                        &parent.workspace,
                        self.network_policy.as_deref(),
                    )
                    .await;
                    let found = match &lookup {
                        BranchPullRequestLookup::Found(pull_request) => Some(pull_request.clone()),
                        _ => None,
                    };
                    if let (Some(pull_request), Some(child)) = (found.as_ref(), child.as_ref()) {
                        self.record_child_pull_request(&child.id, pull_request.clone())
                            .await?;
                    }
                    (found, lookup)
                }
            };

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

        let _projection = self.projection.lock().await;
        let store = self.store.clone();
        let selected_item = item_id.clone();
        let selected_thread = self.thread_id.clone();
        let current = tokio::task::spawn_blocking(move || -> Result<_> {
            let existing = store.load_item(&selected_item).ok();
            let parent = store.load_thread(&selected_thread)?;
            Ok((existing, parent.latest_turn_id))
        })
        .await
        .context("child outcome lookup failed")??;
        let turn_id = match current {
            (Some(existing), _) => {
                self.save_item(&existing).await?;
                drop(_projection);
                self.mark_child_outcome_posted(&agent_id, terminal_seq)
                    .await?;
                return Ok(false);
            }
            (None, None) => return Ok(false),
            (None, Some(turn_id)) => turn_id,
        };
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
                "pull_request_lookup": lookup.as_str(),
                "origin_turn_id": record.runtime_origin_turn_id,
                "terminal_seq": terminal_seq,
                "finished_at": finished_at,
            }
        });
        let now = Utc::now();
        let item = TurnItemRecord {
            schema_version: CURRENT_RUNTIME_SCHEMA_VERSION,
            id: item_id,
            turn_id: turn_id.clone(),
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
        self.save_item(&item).await?;
        self.emit_event(
            &self.thread_id,
            Some(&turn_id),
            Some(&item.id),
            "item.completed",
            json!({ "item": item }),
        )
        .await?;
        drop(_projection);
        self.mark_child_outcome_posted(&agent_id, terminal_seq)
            .await?;
        Ok(true)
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
            if let Ok(existing) = store.load_item(&item_id) {
                return Ok(PostPlan::Existing(Box::new(existing)));
            }
            let Ok(parent) = store.load_thread(&parent_id) else {
                return Ok(PostPlan::Void);
            };
            if parent.whale_id.is_none() || parent.archived {
                return Ok(PostPlan::Void);
            }
            if parent.latest_turn_id.is_none() {
                return Ok(PostPlan::Wait);
            }
            let child = child_id.and_then(|id| store.load_thread(&id).ok());
            Ok(PostPlan::Fresh {
                parent: Box::new(parent),
                child: child.map(Box::new),
            })
        })
        .await
        .context("child outcome plan failed")?
    }

    async fn record_child_pull_request(
        &self,
        child_thread_id: &str,
        pull_request: crate::runtime_threads::ThreadPullRequestRef,
    ) -> Result<()> {
        let store = self.store.clone();
        let child_thread_id = child_thread_id.to_string();
        tokio::task::spawn_blocking(move || -> Result<()> {
            let _thread_mutation = store.thread_mutation.lock();
            let mut thread = store.load_thread(&child_thread_id)?;
            if thread.pull_request.is_none() {
                thread.pull_request = Some(pull_request);
                store.save_thread(&thread)?;
            }
            Ok(())
        })
        .await
        .context("child pull request persistence failed")?
    }

    async fn mark_child_outcome_posted(&self, agent_id: &str, terminal_seq: u64) -> Result<()> {
        self.manager
            .write()
            .await
            .mark_parent_outcome_posted(agent_id, terminal_seq)
    }
}

impl RuntimeThreadManager {
    #[must_use]
    pub fn thread_reports_child_outcomes(&self, thread_id: &str) -> bool {
        self.store
            .load_thread(thread_id)
            .is_ok_and(|thread| thread.whale_id.is_some() && !thread.archived)
    }

    #[cfg(test)]
    pub(crate) async fn reconcile_child_outcomes_for_test(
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
            network_policy: None,
            child_outcomes: Arc::new(Mutex::new(())),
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
