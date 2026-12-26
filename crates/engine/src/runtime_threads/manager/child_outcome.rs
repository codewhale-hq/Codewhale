use super::*;
use crate::tools::subagent::{AgentWorkerRecord, AgentWorkerStatus};
use codewhale_dependencies::Git;

pub const CHILD_OUTCOME_METADATA_KEY: &str = "child_outcome";
const CHILD_OUTCOME_VERSION: u32 = 1;
const KEPT_CLOSED_OUTCOMES: usize = 1024;
const LISTED_OUTCOMES_LIMIT: usize = 200;
const CHECKOUT_READ_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Serialize, Deserialize)]
struct OutcomePointer {
    parent_thread_id: String,
    agent_id: String,
    item_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    closed_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct OpenChildOutcome {
    pub thread_id: String,
    pub item: TurnItemRecord,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct ChildOutcomeListing {
    pub outcomes: Vec<OpenChildOutcome>,
    pub closed_agent_ids: Vec<String>,
}

fn read_outcome_pointers(entries: fs::ReadDir) -> Result<Vec<(PathBuf, OutcomePointer)>> {
    let mut pointers = Vec::new();
    for entry in entries {
        let path = entry?.path();
        if path
            .extension()
            .is_some_and(|extension| extension == "json")
            && let Ok(bytes) = fs::read(&path)
            && let Ok(pointer) = serde_json::from_slice(&bytes)
        {
            pointers.push((path, pointer));
        }
    }
    Ok(pointers)
}

fn child_outcome_field<'a>(item: &'a TurnItemRecord, field: &str) -> Option<&'a str> {
    item.metadata
        .as_ref()?
        .get(CHILD_OUTCOME_METADATA_KEY)?
        .get(field)?
        .as_str()
}

fn child_outcome_closed_at(item: &TurnItemRecord) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(child_outcome_field(item, "closed_at")?)
        .ok()
        .map(|closed_at| closed_at.with_timezone(&Utc))
}

struct WorkerCheckout {
    workspace: PathBuf,
    branch: Option<String>,
    base_revision: Option<String>,
    head_revision: Option<String>,
}

fn git_line(workspace: &Path, args: &[&str]) -> Option<String> {
    let mut command = Git::workspace_command(workspace).ok()?;
    command.args(args);
    let output = codewhale_dependencies::run_bounded_git_with_timeout(
        &mut command,
        args.first()?,
        CHECKOUT_READ_TIMEOUT,
    )
    .ok()?;
    let line = String::from_utf8(output.stdout).ok()?.trim().to_string();
    (output.status.success() && !line.is_empty()).then_some(line)
}

fn main_checkout_head(workspace: &Path) -> Option<String> {
    git_line(workspace, &["worktree", "list", "--porcelain"])?
        .lines()
        .take_while(|line| !line.is_empty())
        .find_map(|line| line.strip_prefix("HEAD ").map(str::to_string))
}

fn is_ancestor(workspace: &Path, older: &str, newer: &str) -> bool {
    git_line(workspace, &["merge-base", older, newer]).as_deref() == Some(older)
}

fn worker_base(parent: &Path, workspace: &Path, head: &str) -> Option<String> {
    let shared = git_line(parent, &["rev-parse", "--verify", "HEAD"])
        .into_iter()
        .chain(main_checkout_head(workspace))
        .find_map(|other| git_line(workspace, &["merge-base", "HEAD", &other]));
    let started_at = git_line(workspace, &["log", "-g", "--format=%H", "HEAD"])
        .and_then(|log| log.lines().last().map(str::to_string))
        .filter(|start| is_ancestor(workspace, start, head));
    match (started_at, shared) {
        (Some(start), Some(shared))
            if shared != head && is_ancestor(workspace, &start, &shared) =>
        {
            Some(shared)
        }
        (Some(start), _) => Some(start),
        (None, shared) => shared,
    }
}

fn worker_checkout(
    parent: &Path,
    workspace: PathBuf,
    branch: Option<String>,
) -> Option<WorkerCheckout> {
    let checkout = git_line(&workspace, &["rev-parse", "--show-toplevel"])?;
    if git_line(parent, &["rev-parse", "--show-toplevel"]).as_ref() == Some(&checkout) {
        return None;
    }
    let head_revision = git_line(&workspace, &["rev-parse", "--verify", "HEAD"]);
    let base_revision = head_revision
        .as_deref()
        .and_then(|head| worker_base(parent, &workspace, head));
    let branch = git_line(&workspace, &["symbolic-ref", "--short", "-q", "HEAD"]).or(branch);
    Some(WorkerCheckout {
        workspace,
        branch,
        base_revision,
        head_revision,
    })
}

impl RuntimeThreadStore {
    fn outcomes_dir(&self) -> PathBuf {
        self.items_dir.with_file_name("outcomes")
    }

    fn outcome_pointer_path(&self, parent_thread_id: &str, agent_id: &str) -> PathBuf {
        self.outcomes_dir().join(format!(
            "{}.json",
            codewhale_runtime::hashing::sha256_hex(format!("{parent_thread_id}\0{agent_id}"))
        ))
    }

    fn outcome_pointer(&self, parent_thread_id: &str, agent_id: &str) -> Option<OutcomePointer> {
        let bytes = fs::read(self.outcome_pointer_path(parent_thread_id, agent_id)).ok()?;
        serde_json::from_slice(&bytes).ok()
    }

    fn index_child_outcome(&self, parent_thread_id: &str, item: &TurnItemRecord) -> Result<()> {
        let Some(agent_id) = child_outcome_field(item, "agent_id") else {
            return Ok(());
        };
        ensure_runtime_store_dir(&self.outcomes_dir())?;
        write_json_atomic(
            &self.outcome_pointer_path(parent_thread_id, agent_id),
            &OutcomePointer {
                parent_thread_id: parent_thread_id.to_string(),
                agent_id: agent_id.to_string(),
                item_id: item.id.clone(),
                closed_at: child_outcome_closed_at(item),
            },
        )
    }

    fn list_child_outcomes(&self) -> Result<ChildOutcomeListing> {
        let mut listing = ChildOutcomeListing::default();
        let mut parents = HashMap::new();
        let entries = match fs::read_dir(self.outcomes_dir()) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(listing),
            Err(error) => return Err(error).context("Failed to read child outcomes"),
        };
        for (_, pointer) in read_outcome_pointers(entries)? {
            if pointer.closed_at.is_some() {
                listing.closed_agent_ids.push(pointer.agent_id);
                continue;
            }
            let shown = *parents
                .entry(pointer.parent_thread_id.clone())
                .or_insert_with_key(|id| {
                    self.read_thread(id, false)
                        .is_ok_and(|parent| !parent.archived)
                });
            if !shown {
                continue;
            }
            if let Ok(item) = self.load_item(&pointer.item_id) {
                if child_outcome_closed_at(&item).is_some() {
                    listing.closed_agent_ids.push(pointer.agent_id);
                } else {
                    listing.outcomes.push(OpenChildOutcome {
                        thread_id: pointer.parent_thread_id,
                        item,
                    });
                }
            }
        }
        listing
            .outcomes
            .sort_by_key(|outcome| std::cmp::Reverse(outcome.item.ended_at));
        listing.outcomes.truncate(LISTED_OUTCOMES_LIMIT);
        listing.closed_agent_ids.sort();
        listing.closed_agent_ids.dedup();
        Ok(listing)
    }

    fn prune_closed_outcomes(&self) -> Result<()> {
        let mut closed: Vec<_> = read_outcome_pointers(fs::read_dir(self.outcomes_dir())?)?
            .into_iter()
            .filter_map(|(path, pointer)| Some((pointer.closed_at?, path)))
            .collect();
        closed.sort_by_key(|(closed_at, _)| std::cmp::Reverse(*closed_at));
        for (closed_at, path) in closed.into_iter().skip(KEPT_CLOSED_OUTCOMES) {
            let unchanged = fs::read(&path)
                .ok()
                .and_then(|bytes| serde_json::from_slice::<OutcomePointer>(&bytes).ok())
                .is_some_and(|pointer| pointer.closed_at == Some(closed_at));
            if unchanged {
                remove_file_if_exists(&path)?;
            }
        }
        Ok(())
    }

    pub(super) fn remove_open_outcomes(&self, parent_thread_id: &str) -> Result<()> {
        let entries = match fs::read_dir(self.outcomes_dir()) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error).context("Failed to read child outcomes"),
        };
        for (path, pointer) in read_outcome_pointers(entries)? {
            if pointer.parent_thread_id == parent_thread_id && pointer.closed_at.is_none() {
                remove_file_if_exists(&path)?;
            }
        }
        Ok(())
    }

    fn save_outcome_close(&self, thread_id: &str, item_id: &str) -> Result<(TurnItemRecord, bool)> {
        let missing = || anyhow!("Outcome not found: {item_id}");
        let mut item = match self.load_item(item_id) {
            Ok(item) => item,
            Err(error) if store_record_missing(&error) => return Err(missing()),
            Err(error) => return Err(error),
        };
        let agent_id = child_outcome_field(&item, "agent_id")
            .ok_or_else(missing)?
            .to_string();
        if self.load_turn(&item.turn_id)?.thread_id != thread_id {
            return Err(missing());
        }
        let pointer = self.outcome_pointer(thread_id, &agent_id);
        if child_outcome_closed_at(&item).is_some() {
            let unfinished = pointer
                .is_none_or(|pointer| pointer.item_id == item.id && pointer.closed_at.is_none());
            return Ok((item, unfinished));
        }
        item.metadata
            .as_mut()
            .and_then(|metadata| metadata.get_mut(CHILD_OUTCOME_METADATA_KEY))
            .and_then(Value::as_object_mut)
            .ok_or_else(missing)?
            .insert("closed_at".to_string(), json!(Utc::now()));
        self.save_item(&item)?;
        Ok((item, true))
    }

    fn index_outcome_close(&self, thread_id: &str, item: &TurnItemRecord) -> Result<()> {
        let agent_id = child_outcome_field(item, "agent_id").unwrap_or_default();
        if self
            .outcome_pointer(thread_id, agent_id)
            .is_none_or(|pointer| pointer.item_id == item.id)
        {
            self.index_child_outcome(thread_id, item)?;
            if let Err(error) = self.prune_closed_outcomes() {
                tracing::warn!("Older closed outcomes were not pruned: {error:#}");
            }
        }
        Ok(())
    }
}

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
        let isolated = record
            .spec
            .launch_manifest
            .as_ref()
            .is_some_and(|manifest| manifest.worktree);
        let checkout = if isolated {
            let parent = self.workspace.clone();
            let child = record.spec.workspace.clone();
            let branch = record.spec.git_branch.clone();
            tokio::task::spawn_blocking(move || {
                worker_checkout(&parent, child.canonicalize().ok()?, branch)
            })
            .await
            .context("child checkout read failed")?
        } else {
            None
        };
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

        let mut metadata = json!({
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
        if let Some(checkout) = checkout
            && let Some(outcome) = metadata[CHILD_OUTCOME_METADATA_KEY].as_object_mut()
        {
            outcome.insert("workspace".to_string(), json!(checkout.workspace));
            outcome.insert("branch".to_string(), json!(checkout.branch));
            outcome.insert("base_revision".to_string(), json!(checkout.base_revision));
            outcome.insert("head_revision".to_string(), json!(checkout.head_revision));
        }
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
        let store = self.store.clone();
        let parent = self.thread_id.clone();
        let indexed = item.clone();
        tokio::task::spawn_blocking(move || store.index_child_outcome(&parent, &indexed))
            .await
            .context("child outcome index failed")??;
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
            Ok(thread) => Ok(thread.whale_id.is_some()),
            Err(error) if store_record_missing(&error) => Ok(false),
            Err(error) => Err(error),
        }
    }

    pub async fn list_child_outcomes(&self) -> Result<ChildOutcomeListing> {
        let store = self.store.clone();
        tokio::task::spawn_blocking(move || store.list_child_outcomes())
            .await
            .context("child outcome listing failed")?
    }

    pub async fn close_child_outcome(
        &self,
        thread_id: &str,
        item_id: &str,
    ) -> Result<TurnItemRecord> {
        let runtime = self.clone();
        let (thread_id, item_id) = (thread_id.to_string(), item_id.to_string());
        tokio::spawn(async move { runtime.finish_outcome_close(thread_id, item_id).await })
            .await
            .context("child outcome close failed")?
    }

    async fn finish_outcome_close(
        &self,
        thread_id: String,
        item_id: String,
    ) -> Result<TurnItemRecord> {
        let projection = self.projection_lock(&thread_id);
        let _projection = projection.lock().await;
        let store = self.store.clone();
        let thread = thread_id.clone();
        let (item, unfinished) =
            tokio::task::spawn_blocking(move || store.save_outcome_close(&thread, &item_id))
                .await
                .context("child outcome close failed")??;
        if unfinished {
            self.emit_event(
                &thread_id,
                Some(&item.turn_id),
                Some(&item.id),
                "item.completed",
                json!({ "item": item }),
            )
            .await?;
            let store = self.store.clone();
            let closed = item.clone();
            tokio::task::spawn_blocking(move || store.index_outcome_close(&thread_id, &closed))
                .await
                .context("child outcome index failed")??;
        }
        Ok(item)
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
        self.change_thread_pull_request(thread_id, pull_request, false)
            .await?
            .context("Unable to attach pull request")
    }

    pub async fn change_thread_pull_request(
        &self,
        thread_id: &str,
        pull_request: crate::runtime_threads::ThreadPullRequestRef,
        detach: bool,
    ) -> Result<Option<ThreadRecord>> {
        let store = self.store.clone();
        let selected = thread_id.to_string();
        let (thread, changed) =
            tokio::task::spawn_blocking(move || -> Result<(Option<ThreadRecord>, bool)> {
                let _thread_mutation = store.thread_mutation.lock();
                let mut thread = store
                    .load_thread(&selected)
                    .with_context(|| format!("Thread not found: {selected}"))?;
                let matches = thread.pull_request.as_ref().is_some_and(|current| {
                    current.url == pull_request.url
                        && current.state == pull_request.state
                        && current.head_sha == pull_request.head_sha
                });
                if detach && thread.pull_request.is_some() && !matches {
                    return Ok((None, false));
                }
                if (detach && thread.pull_request.is_none()) || (!detach && matches) {
                    return Ok((Some(thread), false));
                }
                thread.pull_request = (!detach).then_some(pull_request);
                thread.updated_at = Utc::now();
                store.save_thread(&thread)?;
                Ok((Some(thread), true))
            })
            .await
            .context("thread pull request update failed")??;
        if !changed {
            return Ok(thread);
        }
        let thread = thread.context("Missing updated thread")?;
        self.emit_event(
            &thread.id,
            None,
            None,
            "thread.updated",
            json!({ "thread": thread.clone(), "changes": { "pull_request": thread.pull_request } }),
        )
        .await?;
        Ok(Some(thread))
    }
}
