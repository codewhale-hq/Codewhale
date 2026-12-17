//! Session management for resuming conversations.
//!
//! This module provides functionality for:
//! - Saving sessions to disk
//! - Listing previous sessions
//! - Resuming sessions by ID
//! - Managing session lifecycle

use crate::approval_log::{ApprovalReceipt, ApprovalReceiptStore, ApprovalReplay};
use crate::model_routing::AutoRouteReceipt;
use crate::project_context::find_git_root;
use crate::route_runtime::ContextWindowResolution;
use crate::tools::goal::{GoalPauseReason, GoalSnapshot};
use crate::tools::plan::PlanSnapshot;
use crate::tools::todo::TodoListSnapshot;
use chrono::{DateTime, Utc};
use codewhale_config::ProviderKind;
use codewhale_core::ContextReference;
#[cfg(test)]
use codewhale_core::{ContextReferenceKind, ContextReferenceSource};
use codewhale_models::reasoning_effort_tier::ReasoningEffortTier;
use codewhale_models::turn_classify::same_recorded_turn;
use codewhale_models::{ContentBlock, Message, SystemPrompt};
use codewhale_runtime::artifacts::ArtifactRecord;
use codewhale_runtime::session_tree::{
    SessionEntry, SessionEntryKind, SessionImportContainer, SessionJournal,
};
use codewhale_util::utils::{sync_directory, write_atomic};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, OpenOptions};
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use uuid::Uuid;

/// Maximum active transcripts to retain separately for exec and interactive modes.
///
/// A transcript that falls out of this window is archived, never unlinked
/// (#6136); archived records sit outside the cap until the user prunes them,
/// and empty auto-created stubs are capped separately (#6137).
const MAX_SESSIONS: usize = 50;
/// Maximum empty auto-created stubs ("New Session", zero messages) to keep.
///
/// The product writes one per boot; they are junk that must never occupy a
/// transcript's slot in the cap (#6137).
const MAX_EMPTY_SESSION_STUBS: usize = 10;
/// Maximum session title length, in `char`s. Matches the bound the session
/// picker's rename prompt has always enforced.
pub const MAX_SESSION_TITLE_CHARS: usize = 100;
pub const WORK_GRAPH_IMPORT_ARCHIVE_DIR: &str = ".work-graph-import-archive";
/// Per-session JSONL sidecar holding journal entries a bounded save moved out
/// of the session document (#6842): `<sessions>/.journal-archive/<id>.jsonl`.
pub const JOURNAL_ARCHIVE_DIR: &str = ".journal-archive";
const JOURNAL_ARCHIVE_ROTATE_BYTES: u64 = 4 * 1024 * 1024;
const JOURNAL_ARCHIVE_XZ_LEVEL: u32 = 1;
pub const JOURNAL_ARCHIVE_DOCTOR_WARN_BYTES: u64 = 64 * 1024 * 1024;
const JOURNAL_ARCHIVE_SEGMENT_SUFFIX: &str = ".jsonl.xz";
pub const DEFAULT_SESSION_TRIM_TARGET_BYTES: u64 = 7 * 1024 * 1024;
pub const MIN_SESSION_TRIM_TARGET_BYTES: u64 = 512 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct JournalArchiveSummary {
    pub unique_entries: usize,
    pub duplicate_lines: usize,
    pub total_bytes: u64,
    pub raw_bytes: u64,
    pub compressed_bytes: u64,
    pub segment_count: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum JournalArchiveSessionStatus {
    Active,
    Archived,
    Orphaned,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct JournalArchiveRecord {
    pub session_id: String,
    pub status: JournalArchiveSessionStatus,
    pub segment_count: usize,
    pub compressed_segments: usize,
    pub has_hot_tail: bool,
    pub raw_bytes: u64,
    pub compressed_bytes: u64,
    pub total_bytes: u64,
    pub modified_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct JournalArchiveInventory {
    pub archive_dir: PathBuf,
    pub present: bool,
    pub sessions: Vec<JournalArchiveRecord>,
    pub total_bytes: u64,
    pub raw_bytes: u64,
    pub compressed_bytes: u64,
    pub compressed_segments: usize,
    pub orphaned_sessions: usize,
    pub orphaned_bytes: u64,
    pub unreadable: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct JournalArchiveCompactEntry {
    pub session_id: String,
    pub before_bytes: u64,
    pub after_bytes: u64,
    pub unique_entries: usize,
    pub duplicate_lines_removed: usize,
    pub before_segments: usize,
    pub after_segments: usize,
    pub applied: bool,
    pub session_is_live: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct JournalArchiveCompactReport {
    pub applied: bool,
    pub entries: Vec<JournalArchiveCompactEntry>,
    pub before_bytes: u64,
    pub after_bytes: u64,
    pub duplicate_lines_removed: usize,
    pub skipped_live_sessions: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct JournalArchivePruneOptions {
    pub orphans_only: bool,
    pub session_id: Option<String>,
    pub older_than_days: Option<u64>,
    pub apply: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct JournalArchivePruneTarget {
    pub session_id: String,
    pub status: JournalArchiveSessionStatus,
    pub bytes: u64,
    pub segment_count: usize,
    pub modified_at: Option<DateTime<Utc>>,
    pub session_is_live: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct JournalArchivePruneReport {
    pub applied: bool,
    pub orphans_only: bool,
    pub targets: Vec<JournalArchivePruneTarget>,
    pub removed_bytes: u64,
    pub removed_files: usize,
    pub skipped_live_sessions: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionTrimReport {
    pub session_id: String,
    pub applied: bool,
    pub target_bytes: u64,
    pub before_file_bytes: u64,
    pub before_carried_bytes: u64,
    pub after_file_bytes: u64,
    pub after_carried_bytes: u64,
    pub before_journal_entries: usize,
    pub after_journal_entries: usize,
    pub before_active_entries: usize,
    pub after_active_entries: usize,
    pub archived_off_branch_entries: usize,
    pub archived_active_entries: usize,
    pub pruned_ended_operations: bool,
    pub archive_path: Option<PathBuf>,
    pub session_is_live: bool,
}

struct SessionTrimPlan {
    candidate: SavedSession,
    entries_to_archive: Vec<SessionEntry>,
    before_carried_bytes: u64,
    after_file_bytes: u64,
    after_carried_bytes: u64,
    before_journal_entries: usize,
    after_journal_entries: usize,
    before_active_entries: usize,
    after_active_entries: usize,
    archived_off_branch_entries: usize,
    archived_active_entries: usize,
    pruned_ended_operations: bool,
}
/// Off-branch entries a session document may carry before an autosave
/// archives the excess. Together with [`JOURNAL_RETAINED_DEAD_ENTRIES`] this
/// keeps a compacted journal far below `MAX_CANONICAL_HISTORY_ENTRIES`. A
/// document whose file is already over `MAX_CANONICAL_HISTORY_BYTES` archives
/// every off-branch entry instead.
const JOURNAL_PRUNE_DEAD_THRESHOLD: usize = 4_096;
/// Recent off-branch entries kept in the document after archiving, so `/tree`
/// and `/branch` stay cheap for recent history.
const JOURNAL_RETAINED_DEAD_ENTRIES: usize = 1_024;
#[derive(Clone, Copy)]
enum JournalPrune {
    Keep,
    Excess,
    AllOffBranch,
}
const SESSION_GOALS_DIR: &str = ".goals";
const CURRENT_SESSION_GOAL_SCHEMA_VERSION: u32 = 2;
const MAX_SESSION_GOAL_OBJECTIVE_CHARS: usize = 8_192;
const MAX_SESSION_GOAL_FILE_BYTES: u64 = 64 * 1_024;
pub const CURRENT_SESSION_SCHEMA_VERSION: u32 = 2;
pub const SESSION_METADATA_READ_LIMIT: usize = 16 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionObservation {
    sessions_dir: PathBuf,
    session_id: String,
    document_sha256: Option<String>,
    checkpoint_sha256: Option<String>,
}

impl SessionObservation {
    pub(crate) fn same_session_target(&self, other: &Self) -> bool {
        self.sessions_dir == other.sessions_dir && self.session_id == other.session_id
    }

    pub(crate) fn same_checkpoint(&self, other: &Self) -> bool {
        self.sessions_dir == other.sessions_dir
            && self.session_id == other.session_id
            && self.checkpoint_sha256 == other.checkpoint_sha256
    }
}

#[derive(Debug, Clone)]
pub struct NativeSessionMutation {
    before: SessionObservation,
    after: SessionObservation,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionWriteOwner {
    Submission(String),
    Engine(crate::core::ops::SessionSnapshotSource),
    Control(crate::core::ops::SessionControlId),
}

impl SessionWriteOwner {
    pub fn snapshot_source(&self) -> Option<crate::core::ops::SessionSnapshotSource> {
        match self {
            Self::Engine(source) => Some(source.clone()),
            Self::Control(id) => Some(crate::core::ops::SessionSnapshotSource::control(id.clone())),
            Self::Submission(_) => None,
        }
    }

    pub fn matches_source(&self, source: &crate::core::ops::SessionSnapshotSource) -> bool {
        match self {
            Self::Submission(id) => source.submission_id.as_deref() == Some(id.as_str()),
            Self::Engine(own) => own == source,
            Self::Control(id) => source.control_id.as_ref() == Some(id),
        }
    }

    pub fn same_execution(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Engine(a), Self::Engine(b)) => a == b,
            (Self::Submission(a), Self::Submission(b)) => a == b,
            (Self::Submission(id), Self::Engine(source))
            | (Self::Engine(source), Self::Submission(id)) => {
                source.submission_id.as_ref() == Some(id)
            }
            (Self::Control(a), Self::Control(b)) => a == b,
            _ => false,
        }
    }

    pub fn control() -> Self {
        Self::Control(crate::core::ops::SessionControlId::new())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionPublicationKind {
    Checkpoint,
    Snapshot,
    Completion,
}

#[derive(Debug, Clone)]
struct NativeCheckpointAuthority {
    sha256: String,
    owner: SessionWriteOwner,
}

#[derive(Debug, Clone)]
struct SessionPublicationBase {
    observation: SessionObservation,
    checkpoint: Option<NativeCheckpointAuthority>,
}

#[derive(Debug, Clone)]
pub struct SessionPublication {
    pub path: PathBuf,
    pub metadata: SessionMetadata,
    observation: SessionObservation,
    pub checkpoint_receipt: crate::core::events::SessionCheckpointReceipt,
    checkpoint: Option<NativeCheckpointAuthority>,
}

impl SessionPublication {
    pub fn observation(&self) -> &SessionObservation {
        &self.observation
    }

    fn base(&self) -> SessionPublicationBase {
        SessionPublicationBase {
            observation: self.observation.clone(),
            checkpoint: self.checkpoint.clone(),
        }
    }

    pub fn write_receipt(&self) -> SessionWriteReceipt {
        SessionWriteReceipt::from_base(self.base())
    }
}

#[derive(Debug, Clone)]
pub struct SessionWriteReceipt(Arc<Mutex<SessionWriteState>>);

#[derive(Debug)]
enum SessionWriteState {
    Observed(SessionPublicationBase),
    Pending {
        predecessor: SessionWriteReceipt,
        owner: SessionWriteOwner,
        publication_id: String,
        checkpoint_predecessor: Option<SessionWriteOwner>,
        acknowledgement_required: bool,
        result: Option<Result<Box<SessionPublication>, String>>,
        closed: bool,
    },
}

impl SessionWriteReceipt {
    fn session_scope(&self, require_open: bool) -> io::Result<(PathBuf, String)> {
        let predecessor = match &*self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
        {
            SessionWriteState::Observed(base) => {
                return Ok((
                    base.observation.sessions_dir.clone(),
                    base.observation.session_id.clone(),
                ));
            }
            SessionWriteState::Pending { closed: true, .. } if require_open => {
                return Err(io::Error::new(
                    io::ErrorKind::ResourceBusy,
                    "session producer was refused",
                ));
            }
            SessionWriteState::Pending {
                result: Some(Err(_)),
                acknowledgement_required: true,
                ..
            } if require_open => {
                return Err(io::Error::new(
                    io::ErrorKind::ResourceBusy,
                    "session checkpoint acknowledgement failed",
                ));
            }
            SessionWriteState::Pending {
                result: Some(Ok(publication)),
                ..
            } => {
                return Ok((
                    publication.observation.sessions_dir.clone(),
                    publication.observation.session_id.clone(),
                ));
            }
            SessionWriteState::Pending { predecessor, .. } => predecessor.clone(),
        };
        predecessor.session_scope(require_open)
    }

    pub fn usage_origin(
        &self,
        scope: crate::cost_status::CostScopeToken,
    ) -> io::Result<crate::cost_status::NativeUsageOrigin> {
        let (store, session) = self.session_scope(true)?;
        Ok(crate::cost_status::NativeUsageOrigin::session(
            scope, store, session,
        ))
    }

    pub fn project_usage_record(
        &self,
        record: &crate::cost_status::RuntimeUsageRecord,
        cost: &mut SessionCostSnapshot,
    ) -> io::Result<Option<(u64, u64)>> {
        let mut candidate = cost.clone();
        let delta = candidate.project_usage_record(record)?;
        *cost = candidate;
        Ok(Some(delta))
    }

    fn from_base(base: SessionPublicationBase) -> Self {
        Self(Arc::new(Mutex::new(SessionWriteState::Observed(base))))
    }

    pub(crate) fn observed(observation: SessionObservation) -> Self {
        Self::from_base(SessionPublicationBase {
            observation,
            checkpoint: None,
        })
    }

    pub fn capture(&self, owner: SessionWriteOwner) -> io::Result<Self> {
        self.capture_with_id(owner, Uuid::new_v4().to_string())
    }

    pub(crate) fn capture_history_control(
        &self,
        operation: &crate::runtime_threads::RuntimeHistoryOperation,
    ) -> io::Result<Self> {
        let id = operation
            .session_publication_id()
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error.to_string()))?;
        self.capture_with_id(
            SessionWriteOwner::Control(crate::core::ops::SessionControlId::for_admitted_history(
                id.clone(),
            )),
            id,
        )
    }

    fn capture_with_id(
        &self,
        owner: SessionWriteOwner,
        publication_id: String,
    ) -> io::Result<Self> {
        let (resolved, retry) = match &*self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
        {
            SessionWriteState::Observed(base) => (Some(base.clone()), false),
            SessionWriteState::Pending {
                result: Some(Ok(publication)),
                ..
            } => (Some(publication.base()), false),
            SessionWriteState::Pending { closed: true, .. } => {
                return Err(io::Error::new(
                    io::ErrorKind::ResourceBusy,
                    "session publication was refused or superseded before its write",
                ));
            }
            SessionWriteState::Pending {
                result: Some(Err(_)),
                acknowledgement_required: true,
                ..
            } => {
                return Err(io::Error::new(
                    io::ErrorKind::ResourceBusy,
                    "checkpoint acknowledgement failed; recover or retry that captured checkpoint before publishing its successor",
                ));
            }
            SessionWriteState::Pending {
                result: Some(Err(_)),
                ..
            } => (None, true),
            SessionWriteState::Pending { result: None, .. } => (None, false),
        };
        let predecessor = if let Some(base) = resolved {
            Self::from_base(base)
        } else if retry {
            Self::from_base(self.retry_base()?)
        } else {
            self.clone()
        };
        Ok(Self(Arc::new(Mutex::new(SessionWriteState::Pending {
            predecessor,
            owner,
            publication_id,
            checkpoint_predecessor: None,
            acknowledgement_required: false,
            result: None,
            closed: false,
        }))))
    }

    fn retry_base(&self) -> io::Result<SessionPublicationBase> {
        let mut current = self.clone();
        loop {
            let next = match &*current
                .0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
            {
                SessionWriteState::Observed(base) => return Ok(base.clone()),
                SessionWriteState::Pending {
                    result: Some(Ok(publication)),
                    ..
                } => return Ok(publication.base()),
                SessionWriteState::Pending { closed: true, .. } => {
                    return Err(io::Error::new(
                        io::ErrorKind::ResourceBusy,
                        "refused or superseded publication cannot grant retry authority",
                    ));
                }
                SessionWriteState::Pending {
                    acknowledgement_required: true,
                    result: Some(Err(_)),
                    ..
                } => {
                    return Err(io::Error::new(
                        io::ErrorKind::ResourceBusy,
                        "failed checkpoint acknowledgement cannot grant successor publication authority",
                    ));
                }
                SessionWriteState::Pending {
                    result: Some(Err(_)),
                    predecessor,
                    ..
                } => predecessor.clone(),
                SessionWriteState::Pending { result: None, .. } => {
                    return Err(io::Error::new(
                        io::ErrorKind::ResourceBusy,
                        "retry predecessor still owes its real publication acknowledgement",
                    ));
                }
            };
            current = next;
        }
    }

    fn base(&self) -> io::Result<SessionPublicationBase> {
        match &*self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
        {
            SessionWriteState::Observed(base) => Ok(base.clone()),
            SessionWriteState::Pending {
                result: Some(Ok(publication)),
                ..
            } => Ok(publication.base()),
            SessionWriteState::Pending {
                result: Some(Err(error)),
                ..
            } => Err(io::Error::new(io::ErrorKind::ResourceBusy, error.clone())),
            SessionWriteState::Pending { result: None, .. } => Err(io::Error::new(
                io::ErrorKind::ResourceBusy,
                "session publication predecessor has not acknowledged its write",
            )),
        }
    }

    pub fn adopt_mutation(&self, mutation: &NativeSessionMutation) -> io::Result<Self> {
        let before = &mutation.before;
        let after = &mutation.after;
        let mut base = self.base()?;
        if &base.observation != before
            || before.sessions_dir != after.sessions_dir
            || before.session_id != after.session_id
            || before.checkpoint_sha256 != after.checkpoint_sha256
        {
            return Err(io::Error::new(
                io::ErrorKind::ResourceBusy,
                "lifecycle mutation did not replace this captured session source",
            ));
        }
        base.observation = after.clone();
        Ok(Self::from_base(base))
    }

    pub(crate) fn targets(&self, sessions_dir: &Path, id: &str) -> io::Result<bool> {
        let base = self.base()?;
        Ok(base.observation.sessions_dir == sessions_dir && base.observation.session_id == id)
    }

    pub fn observation(&self) -> io::Result<SessionObservation> {
        self.base().map(|base| base.observation)
    }

    fn expected(&self) -> io::Result<SessionPublicationBase> {
        let predecessor = match &*self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
        {
            SessionWriteState::Pending { closed: true, .. } => {
                return Err(io::Error::new(
                    io::ErrorKind::ResourceBusy,
                    "session publication was refused or superseded before its write",
                ));
            }
            SessionWriteState::Pending { predecessor, .. } => predecessor.clone(),
            SessionWriteState::Observed(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "session publication has no captured native producer",
                ));
            }
        };
        predecessor.base()
    }

    pub fn require_checkpoint_acknowledgement(&self) {
        if let SessionWriteState::Pending {
            acknowledgement_required,
            ..
        } = &mut *self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
        {
            *acknowledgement_required = true;
        }
    }

    pub fn publication_id(&self) -> Option<String> {
        match &*self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
        {
            SessionWriteState::Pending { publication_id, .. } => Some(publication_id.clone()),
            SessionWriteState::Observed(_) => None,
        }
    }

    pub fn owner(&self) -> Option<SessionWriteOwner> {
        match &*self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
        {
            SessionWriteState::Pending { owner, .. } => Some(owner.clone()),
            SessionWriteState::Observed(_) => None,
        }
    }

    fn checkpoint_predecessor(&self) -> Option<SessionWriteOwner> {
        match &*self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
        {
            SessionWriteState::Pending {
                checkpoint_predecessor,
                ..
            } => checkpoint_predecessor.clone(),
            SessionWriteState::Observed(_) => None,
        }
    }

    pub fn is_successor_of(&self, previous: &Self) -> bool {
        if Arc::ptr_eq(&self.0, &previous.0) {
            return false;
        }
        match &*self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
        {
            SessionWriteState::Pending {
                predecessor,
                result: None,
                closed: false,
                ..
            } => Arc::ptr_eq(&predecessor.0, &previous.0),
            _ => false,
        }
    }

    pub fn coalesce_after(&self, previous: &Self, kind: SessionPublicationKind) -> bool {
        if Arc::ptr_eq(&self.0, &previous.0) {
            return false;
        }
        let mut current = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let SessionWriteState::Pending {
            predecessor,
            checkpoint_predecessor: current_checkpoint,
            result: None,
            ..
        } = &mut *current
        else {
            return false;
        };
        if !Arc::ptr_eq(&predecessor.0, &previous.0) {
            return false;
        }
        let mut prior = previous
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let SessionWriteState::Pending {
            predecessor: base,
            owner,
            checkpoint_predecessor,
            result,
            closed,
            ..
        } = &mut *prior
        else {
            return false;
        };
        if result.is_some() || *closed {
            return false;
        }
        *predecessor = base.clone();
        *current_checkpoint = if kind == SessionPublicationKind::Checkpoint {
            Some(owner.clone())
        } else {
            checkpoint_predecessor.clone()
        };
        *closed = true;
        *result = Some(Err(
            "session publication coalesced without a durable acknowledgement".into(),
        ));
        true
    }

    fn finish(&self, result: &io::Result<SessionPublication>) {
        if let SessionWriteState::Pending { result: stored, .. } = &mut *self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
        {
            *stored = Some(
                result
                    .as_ref()
                    .map(|publication| Box::new(publication.clone()))
                    .map_err(ToString::to_string),
            );
        }
    }

    pub fn refuse(&self, error: impl Into<String>) {
        if let SessionWriteState::Pending { result, closed, .. } = &mut *self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            && result.is_none()
        {
            *closed = true;
            *result = Some(Err(error.into()));
        }
    }
}

struct SessionWriteMetadata {
    saved: Option<SessionMetadata>,
    checkpoint: Option<SessionMetadata>,
}

#[derive(Default)]
struct SessionCatalog {
    records: Vec<(PathBuf, SessionMetadata)>,
    failures: Vec<(PathBuf, io::Error)>,
}

impl SessionCatalog {
    fn warning(&self) -> Option<String> {
        self.failures.first().map(|(path, error)| {
            format!(
                "{} session record(s) could not be inspected; {}: {error}",
                self.failures.len(),
                path.display()
            )
        })
    }

    fn into_complete(self) -> io::Result<Vec<(PathBuf, SessionMetadata)>> {
        if let Some((path, error)) = self.failures.into_iter().next() {
            return Err(io::Error::new(
                error.kind(),
                format!("session catalog is incomplete; {}: {error}", path.display()),
            ));
        }
        Ok(self.records)
    }
}

pub(crate) fn read_session_reference_bytes(path: &Path) -> io::Result<Vec<u8>> {
    use std::io::Read as _;
    let file = open_private_read_file(path)?;
    let mut bytes = Vec::new();
    file.take(SESSION_METADATA_READ_LIMIT as u64)
        .read_to_end(&mut bytes)?;
    if bytes.len() == SESSION_METADATA_READ_LIMIT {
        return Err(io::Error::new(
            io::ErrorKind::FileTooLarge,
            "session reference inspection exceeds 16 MiB; source left unchanged",
        ));
    }
    Ok(bytes)
}

const CURRENT_QUEUE_SCHEMA_VERSION: u32 = 1;
const LATE_USAGE_DIR: &str = ".late-usage";
const CURRENT_LATE_USAGE_SCHEMA_VERSION: u32 = 2;
const MAX_LATE_USAGE_UNRESOLVED_RECORDS_PER_SESSION: usize = 64;
const MAX_LATE_USAGE_LEDGER_BYTES: u64 = 1024 * 1024;
const LATE_USAGE_DELETED: &[u8] = b"codewhale-session-deleted-v1\n";
fn serialize_settled_reasons<S>(
    reasons: &BTreeSet<String>,
    serializer: S,
) -> Result<S::Ok, S::Error>
where
    S: serde::Serializer,
{
    use serde::Serialize as _;
    let in_progress = crate::pricing::UnpricedReason::RequestInProgress.label();
    let unknown = crate::pricing::UnpricedReason::RequestOutcomeUnknown.label();
    reasons
        .iter()
        .map(|reason| {
            if reason == in_progress {
                unknown
            } else {
                reason.as_str()
            }
        })
        .collect::<BTreeSet<_>>()
        .serialize(serializer)
}

fn is_false(value: &bool) -> bool {
    !*value
}

const LATE_USAGE_UNAVAILABLE_REASON: &str = "late_usage_ledger_unavailable";

#[derive(Clone, Copy)]
enum SessionRemoval {
    Explicit,
    Retention,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct LateUsageRecord {
    source_fingerprint: String,
    turn_fingerprint: String,
    route: crate::cost_status::EffectiveRouteEnvelope,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    usage: Option<codewhale_models::Usage>,
    #[serde(
        default,
        skip_serializing_if = "crate::cost_status::RuntimeUsageMissingReason::is_success"
    )]
    reason: crate::cost_status::RuntimeUsageMissingReason,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    decision: Option<crate::cost_status::RuntimeDecisionReceipt>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    settlement: Option<crate::cost_status::UsageSourceRevision>,
    #[serde(default, skip_serializing_if = "is_false")]
    diagnostic_only: bool,
}

impl LateUsageRecord {
    fn runtime_record(&self) -> crate::cost_status::RuntimeUsageRecord {
        let mut record = crate::cost_status::RuntimeUsageRecord::legacy(
            self.source_fingerprint.clone(),
            crate::cost_status::EffectiveRouteUsage {
                route: self.route.clone(),
                usage: self.usage.clone().unwrap_or_default(),
            },
        );
        record.settlement = self.settlement.clone();
        record
    }

    fn unresolved(&self) -> bool {
        if self.diagnostic_only {
            return false;
        }
        self.settlement.as_ref().map_or_else(
            || {
                self.usage
                    .as_ref()
                    .is_none_or(|usage| *usage == codewhale_models::Usage::default())
            },
            |revision| {
                matches!(
                    revision.coverage,
                    crate::llm_client::ProviderUsageCoverage::Missing
                        | crate::llm_client::ProviderUsageCoverage::Incomplete
                )
            },
        )
    }

    fn captured(
        turn_id: &str,
        source_id: &str,
        route: &crate::cost_status::EffectiveRouteEnvelope,
        usage: Option<&codewhale_models::Usage>,
        decision: Option<&crate::cost_status::RuntimeDecisionReceipt>,
        reason: crate::cost_status::RuntimeUsageMissingReason,
    ) -> Self {
        Self {
            source_fingerprint: crate::cost_status::usage_source_fingerprint(source_id),
            turn_fingerprint: crate::cost_status::usage_source_fingerprint(turn_id),
            route: route.sanitized_for_persistence(),
            usage: usage
                .filter(|usage| **usage != codewhale_models::Usage::default())
                .cloned(),
            reason,
            decision: decision.map(crate::cost_status::RuntimeDecisionReceipt::sanitized),
            settlement: None,
            diagnostic_only: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct LateUsageLedger {
    schema_version: u32,
    #[serde(default)]
    records: Vec<LateUsageRecord>,
    #[serde(default)]
    overflowed: bool,
}

impl Default for LateUsageLedger {
    fn default() -> Self {
        Self {
            schema_version: CURRENT_LATE_USAGE_SCHEMA_VERSION,
            records: Vec::new(),
            overflowed: false,
        }
    }
}

fn is_sha256_fingerprint(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

const fn default_session_schema_version() -> u32 {
    1
}

const fn default_queue_schema_version() -> u32 {
    CURRENT_QUEUE_SCHEMA_VERSION
}

fn normalize_managed_dir(path: PathBuf) -> std::io::Result<PathBuf> {
    if path.as_os_str().is_empty() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "managed directory path cannot be empty",
        ));
    }
    if path.components().any(|component| {
        matches!(
            component,
            Component::ParentDir | Component::Prefix(_) | Component::RootDir
        )
    }) && path.is_relative()
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "managed directory path cannot contain traversal components",
        ));
    }
    if path.is_absolute() {
        return Ok(path);
    }
    std::env::current_dir().map(|cwd| cwd.join(path))
}

/// Open (creating if needed) an advisory-lock sidecar that is owner-only
/// (0600), one regular link, and never followed through a symlink.
pub fn open_private_lock_file(path: &Path) -> io::Result<fs::File> {
    let mut options = OpenOptions::new();
    options.create(true).read(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK);
        let file = options.open(path)?;
        validate_private_regular_file(&file, path)?;
        codewhale_config::private_directory::tighten_mode_of(&file, path, 0o600)
            .map_err(|error| std::io::Error::other(error.to_string()))?;
        Ok(file)
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt as _;
        use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
        let file = options.open(path)?;
        validate_private_regular_file(&file, path)?;
        Ok(file)
    }
    #[cfg(all(not(unix), not(windows)))]
    {
        let file = options.open(path)?;
        validate_private_regular_file(&file, path)?;
        Ok(file)
    }
}

fn open_private_read_file(path: &Path) -> io::Result<fs::File> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt as _;
        use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = options.open(path)?;
    validate_private_regular_file(&file, path)?;
    Ok(file)
}

#[cfg(unix)]
fn validate_private_regular_file(file: &fs::File, path: &Path) -> io::Result<()> {
    use std::os::unix::fs::MetadataExt as _;

    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.nlink() != 1 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "private sidecar file {} must be one regular filesystem link",
                path.display()
            ),
        ));
    }
    Ok(())
}

#[cfg(windows)]
fn validate_private_regular_file(file: &fs::File, path: &Path) -> io::Result<()> {
    use std::os::windows::fs::MetadataExt as _;
    use std::os::windows::io::AsRawHandle as _;
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_REPARSE_POINT, GetFileInformationByHandle,
    };

    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "private sidecar file {} must be a non-reparse regular file",
                path.display()
            ),
        ));
    }
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: `file` keeps the handle valid and `info` is writable for the call.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    if info.nNumberOfLinks != 1 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "private sidecar file {} must have exactly one filesystem link",
                path.display()
            ),
        ));
    }
    Ok(())
}

#[cfg(all(not(unix), not(windows)))]
fn validate_private_regular_file(file: &fs::File, path: &Path) -> io::Result<()> {
    if !file.metadata()?.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("private sidecar file {} must be regular", path.display()),
        ));
    }
    Ok(())
}

/// Persisted queued message for offline/degraded mode.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QueuedSessionMessage {
    pub display: String,
    #[serde(default)]
    pub skill_instruction: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub fleet_coordination: bool,
    #[serde(default)]
    pub skill_provenance: Option<codewhale_skills::SkillProvenance>,
}

/// Persisted queue state for recovery after restart/crash.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OfflineQueueState {
    #[serde(default = "default_queue_schema_version")]
    pub schema_version: u32,
    /// Session ID this queue belongs to. Redundant with the per-session file
    /// name it is stored under; the UI's restore path still compares it
    /// against the live session before adopting the messages.
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub messages: Vec<QueuedSessionMessage>,
    #[serde(default)]
    pub draft: Option<QueuedSessionMessage>,
}

/// Result of explicitly repairing a persisted session for process resume.
///
/// Normal snapshot reads must not infer that an unmatched tool call crashed:
/// an embedding host can persist and inspect a session while that tool is
/// still running. Hosts should use [`SessionManager::load_session_snapshot`]
/// during normal operation and reserve this recovery path for a known process
/// or engine restart.
#[derive(Debug, Clone)]
pub struct SessionRecovery {
    pub session: SavedSession,
    pub changed: bool,
    pub repaired_call_count: usize,
    pub duplicate_result_count: usize,
    pub orphan_result_count: usize,
}

impl Default for OfflineQueueState {
    fn default() -> Self {
        Self {
            schema_version: CURRENT_QUEUE_SCHEMA_VERSION,
            session_id: None,
            messages: Vec::new(),
            draft: None,
        }
    }
}

/// Durable context-reference metadata attached to a user message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionContextReference {
    pub message_index: usize,
    pub reference: ContextReference,
}

/// Session metadata stored with each saved session
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionMetadata {
    /// Unique session identifier
    pub id: String,
    /// Actual host Runtime authority; independent of the conversation id.
    /// Legacy/imported conversations have no binding until saved by a host.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime_store: Option<crate::runtime_threads::RuntimeStoreBinding>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub publication_id: Option<String>,
    #[serde(skip)]
    pub native_mutation_observation: Option<NativeSessionMutation>,
    /// Human-readable title (derived from first message)
    pub title: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub title_is_custom: bool,
    /// When the session was created
    pub created_at: DateTime<Utc>,
    /// When the session was last updated
    pub updated_at: DateTime<Utc>,
    /// Number of messages in the session
    pub message_count: usize,
    /// Total tokens used
    pub total_tokens: u64,
    /// Model used for the session
    pub model: String,
    /// Provider used for the session model. Defaults for legacy saved sessions.
    #[serde(default = "default_model_provider")]
    pub model_provider: String,
    /// Exact configured provider key. This is separate from `model_provider`
    /// so old consumers can keep treating that field as the built-in provider
    /// kind (`custom` for every named custom route).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_provider_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exec_route_binding: Option<crate::route_receipt::ExecRouteBinding>,
    /// Workspace directory
    pub workspace: PathBuf,
    /// Optional mode label (agent/plan/etc.)
    #[serde(default)]
    pub mode: Option<String>,
    /// Accumulated cost data for persisted billing and high-water mark.
    #[serde(default)]
    pub cost: SessionCostSnapshot,
    /// Source session id when this session was created with `deepseek fork`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_session_id: Option<String>,
    /// Source message count at fork time. This is intentionally coarse:
    /// current saved sessions are linear JSON files, not per-entry trees.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forked_from_message_count: Option<usize>,
    /// Cumulative turn duration in seconds (sum of completed turn elapsed
    /// times). Persisted so the footer "worked" chip survives restarts
    /// (#2038).
    #[serde(default)]
    pub cumulative_turn_secs: u64,
    /// Durable archive flag (#2934 / #4397). Archived sessions stay on disk
    /// and stay loadable; they are hidden from the default browse surfaces
    /// and are never chosen by auto-resume.
    ///
    /// This mirrors `ThreadRecord::archived` in [`crate::runtime_threads`] so
    /// the TUI session surfaces and the Runtime API/web dashboard project the
    /// same lifecycle field instead of two divergent notions of "put away".
    /// Additive and `skip_serializing_if`-guarded: sessions written before
    /// v0.9.2 load as `archived = false` and round-trip byte-identically
    /// until the flag is actually set.
    #[serde(default, skip_serializing_if = "is_not_archived")]
    pub archived: bool,
    #[serde(default)]
    pub spawn_depth: u32,
}

fn is_not_archived(archived: &bool) -> bool {
    !*archived
}

/// Sessions currently owned by an in-process interactive surface (the TUI).
///
/// A saved session is a file, and a running TUI holds the authoritative copy
/// in memory: it autosaves the whole document from `App` state. That makes an
/// out-of-band write to the *same* session unsafe — the next autosave would
/// silently revert it. Rather than let that happen quietly, the owner claims
/// the id here and any external writer is refused.
///
/// A static registry rather than a field on `RuntimeApiState` because the
/// embedded Runtime API runs inside the TUI process. A standalone
/// `codewhale web` has an empty registry, so external writers consult
/// [`SessionManager::is_session_live_anywhere`], which also sees the
/// cross-process lease a TUI in another process holds.
static LIVE_SESSIONS: std::sync::OnceLock<std::sync::RwLock<std::collections::HashSet<String>>> =
    std::sync::OnceLock::new();

fn live_sessions() -> &'static std::sync::RwLock<std::collections::HashSet<String>> {
    LIVE_SESSIONS.get_or_init(Default::default)
}

/// Who is asking to mutate a saved session.
///
/// This is an authority distinction, not a convenience one: the owner may
/// write because it will update its in-memory copy in the same step; anyone
/// else may not, because it cannot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionMutator {
    /// The in-process surface that currently owns the session (the TUI). It
    /// is responsible for updating its cached metadata atomically with the
    /// write — see `App::apply_session_mutation`.
    Owner,
    /// Any other writer: the Runtime API, the web dashboard, a second
    /// process. Refused while the session is claimed.
    External,
}

/// Set the claimed session to exactly `session_id` (or nothing).
///
/// The TUI owns at most one session at a time, so switching sessions must
/// release the previous claim in the same step — otherwise a `/new` would
/// leave the old id permanently locked against the dashboard.
pub fn set_live_session(session_id: Option<&str>) {
    let session_id = session_id.map(str::trim).filter(|id| !id.is_empty());
    if let Ok(mut live) = live_sessions().write() {
        live.clear();
        if let Some(id) = session_id {
            live.insert(id.to_string());
        }
    }
    // A lease for any other session is released with the claim it backed.
    if let Ok(mut lease) = LIVE_SESSION_LEASE.lock()
        && lease.as_ref().map(|(id, _)| id.as_str()) != session_id
    {
        *lease = None;
    }
}

/// The cross-process half of the live claim (#6144): an exclusive lock on
/// `.late-usage/<id>.live`, held for as long as this process owns the
/// session. The registry above only protects against writers in this
/// process; a standalone `codewhale serve` or a second TUI could still
/// rewrite or delete the document an interactive session is about to
/// autosave over. This lock is separate from the per-write `<id>.lock`, so the
/// owner's own saves never contend with it. It is a liveness signal only —
/// the file carries no data. `None` for the file records a lease that could
/// not be taken (another process holds it), so it is not retried per save.
static LIVE_SESSION_LEASE: std::sync::Mutex<Option<(String, Option<fs::File>)>> =
    std::sync::Mutex::new(None);

/// Lock attempts [`SessionManager::reserve_session_for_attach`] makes
/// before it treats contention as a running owner.
const LIVE_LEASE_ATTACH_ATTEMPTS: u32 = 3;

/// The refusal for attaching to a session another process has open.
pub fn session_open_elsewhere(session_id: &str) -> std::io::Error {
    std::io::Error::new(
        std::io::ErrorKind::ResourceBusy,
        format!(
            "session {session_id} is open in another Codewhale window. \
             Continue it there, or run `codewhale fork {session_id}` to work on a copy"
        ),
    )
}

/// A reservation of a session's cross-process live lease, taken by
/// [`SessionManager::reserve_session_for_attach`] before a surface attaches.
/// Dropping it releases the reservation; [`Self::commit`] makes the session
/// this process's live session and releases the previous one's lease.
#[must_use = "an uncommitted reservation is released when dropped"]
#[derive(Debug)]
pub struct SessionLease {
    id: String,
    /// `None` when this process already holds the session's lease.
    file: Option<fs::File>,
}

impl SessionLease {
    /// Make the reserved session this process's live session. Called after
    /// the attach has been validated and applied, so a failed attach never
    /// costs the session this process already owns its lease.
    pub fn commit(self) {
        set_live_session(Some(&self.id));
        if let Some(file) = self.file
            && let Ok(mut lease) = LIVE_SESSION_LEASE.lock()
        {
            *lease = Some((self.id, Some(file)));
        }
    }
}

/// Is this session currently owned by **this process's** interactive surface?
///
/// The registry is process-local. Reclamation must not treat a missing entry
/// here as proof that no other Codewhale process still owns the directory.
#[must_use]
pub fn is_live_session(session_id: &str) -> bool {
    live_sessions()
        .read()
        .is_ok_and(|live| live.contains(session_id))
}

/// The error an external writer gets when the session is live.
///
/// `ResourceBusy` so callers can map it to a typed conflict rather than
/// pattern-matching on a message.
pub fn live_session_conflict(session_id: &str) -> std::io::Error {
    std::io::Error::new(
        std::io::ErrorKind::ResourceBusy,
        format!(
            "session '{session_id}' is open in an interactive Codewhale session; \
             change it there instead — an external write would be reverted by its next autosave"
        ),
    )
}

/// File-name stem of the sidecar mapping session ids to the session
/// instance (process boot) that created their persisted record. Lives in
/// the sessions directory next to the `<id>.json` records it describes.
const SESSION_BOOT_OWNERS_STEM: &str = "session_boot_owners";

static SESSION_BOOT_ID: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// Identity of this running session instance (one per process boot).
///
/// Mirrors the `SubAgentManager` boot id from #405: persisted records are
/// stamped with the instance that created them, so a later Codewhale
/// instance in the same workspace can tell restored rows from its own live
/// work (#4416).
#[must_use]
pub fn current_session_boot_id() -> &'static str {
    SESSION_BOOT_ID.get_or_init(|| format!("boot_{}", &Uuid::new_v4().to_string()[..12]))
}

/// Which archive states a session listing includes.
///
/// Deliberately the same three-way shape as
/// [`crate::runtime_threads::manager::ThreadListFilter`] so `/v1/sessions` and
/// `/v1/threads` answer the same `include_archived` / `archived_only` query
/// pair with the same semantics.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SessionListFilter {
    /// Only `archived = false` sessions. The browse default.
    #[default]
    ActiveOnly,
    /// Active and archived sessions, newest first.
    IncludeArchived,
    /// Only `archived = true` sessions.
    ArchivedOnly,
}

impl SessionListFilter {
    /// Resolve the `include_archived` / `archived_only` query pair the same
    /// way the threads routes do.
    #[must_use]
    pub fn from_query(include_archived: Option<bool>, archived_only: Option<bool>) -> Self {
        if archived_only.unwrap_or(false) {
            Self::ArchivedOnly
        } else if include_archived.unwrap_or(false) {
            Self::IncludeArchived
        } else {
            Self::ActiveOnly
        }
    }

    #[must_use]
    pub fn admits(self, archived: bool) -> bool {
        match self {
            Self::ActiveOnly => !archived,
            Self::IncludeArchived => true,
            Self::ArchivedOnly => archived,
        }
    }
}

fn default_model_provider() -> String {
    "deepseek".to_string()
}

impl SessionMetadata {
    pub fn set_model_provider_route(&mut self, kind: &str, identity: Option<&str>) {
        if self.exec_route_binding.is_some()
            && (self.model_provider != kind || self.model_provider_id.as_deref() != identity)
        {
            self.exec_route_binding = Some(crate::route_receipt::ExecRouteBinding::default());
        }
        self.model_provider = kind.to_string();
        self.model_provider_id = identity.map(str::to_string);
    }
}

/// Cost and high-water-mark fields persisted with each session.
///
/// The coverage fields below are persisted **alongside** the money so a restored
/// session can still say what its total covers. Without them a reload produced a
/// dollar figure with no completeness information, which then rendered as "0 of 0
/// turns priced" — a fabricated claim of a complete total. Sessions written
/// before these fields existed deserialize them from `Default`, which is
/// indistinguishable from that same false reading, so the load path detects the
/// legacy shape explicitly (see [`Self::coverage_is_legacy_unknown`]) rather than
/// trusting the defaults (#4318).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SessionCostSnapshot {
    /// Accumulated parent-turn session cost in USD.
    #[serde(default)]
    pub session_cost_usd: f64,
    /// Accumulated parent-turn session cost in CNY.
    #[serde(default)]
    pub session_cost_cny: f64,
    /// Accumulated sub-agent/background LLM cost in USD.
    #[serde(default)]
    pub subagent_cost_usd: f64,
    /// Accumulated sub-agent/background LLM cost in CNY.
    #[serde(default)]
    pub subagent_cost_cny: f64,
    /// Max-ever displayed session+subagent cost in USD (preserves #244
    /// monotonic guarantee across session restarts).
    #[serde(default)]
    pub displayed_cost_high_water_usd: f64,
    /// Max-ever displayed session+subagent cost in CNY.
    #[serde(default)]
    pub displayed_cost_high_water_cny: f64,
    /// Turns whose route was money-metered and produced an authoritative price.
    /// These are exactly the turns the persisted totals contain.
    #[serde(default)]
    pub priced_turns: u32,
    /// Money-metered (or unknown-basis) turns that produced no authoritative
    /// price, so their spend is missing from the persisted totals.
    #[serde(default)]
    pub unpriced_turns: u32,
    /// CNY-specific coverage. USD-only routes are unpriced in CNY rather than
    /// silently contributing a fabricated zero.
    #[serde(default)]
    pub cny_priced_turns: u32,
    #[serde(default)]
    pub cny_unpriced_turns: u32,
    /// Stable reason labels for the unpriced turns.
    #[serde(
        default,
        skip_serializing_if = "BTreeSet::is_empty",
        serialize_with = "serialize_settled_reasons"
    )]
    pub unpriced_reasons: BTreeSet<String>,
    #[serde(
        default,
        skip_serializing_if = "BTreeSet::is_empty",
        serialize_with = "serialize_settled_reasons"
    )]
    pub cny_unpriced_reasons: BTreeSet<String>,
    /// Token classes used on some route that carry no published price.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub unpriced_classes: BTreeSet<String>,
    /// Provenance labels of the pricing rows the totals were built from.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub pricing_provenances: BTreeSet<String>,
    /// Live-pricing downgrade receipts recorded while building the totals.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub live_pricing_defects: BTreeSet<String>,
    /// Live rows that failed validation and had no usable bundled fallback.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub live_pricing_unusable_defects: BTreeSet<String>,
    /// Redacted per-route receipts: provider, configured identity, wire model,
    /// billing surface, endpoint fingerprint, billing mode, currency. Never a URL, a
    /// credential, or a filesystem path.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub route_receipts: BTreeSet<String>,
    /// Redacted provider-response identities already settled by their owning
    /// parent or routed projection. Worker records persist the same fingerprints.
    #[serde(
        default,
        skip_serializing_if = "crate::cost_status::OrderedFingerprintSet::is_empty"
    )]
    pub usage_source_fingerprints: crate::cost_status::OrderedFingerprintSet,
    #[serde(skip)]
    pub pinned_late_usage_fingerprints: std::collections::HashSet<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub accounted_usage_sources: BTreeMap<String, crate::cost_status::UsageSourceContribution>,
    /// Written by builds that track coverage, so a reader can tell "this session
    /// genuinely had zero money-metered turns" apart from "this session predates
    /// coverage tracking". Absent on legacy rows.
    #[serde(default)]
    pub coverage_recorded: bool,
}

impl SessionCostSnapshot {
    pub fn project_usage_record(
        &mut self,
        record: &crate::cost_status::RuntimeUsageRecord,
    ) -> io::Result<(u64, u64)> {
        let key = crate::cost_status::usage_source_fingerprint(&record.source_id);
        self.project_usage_record_by_key(&key, record)
    }

    pub(crate) fn project_usage_record_by_key(
        &mut self,
        key: &str,
        record: &crate::cost_status::RuntimeUsageRecord,
    ) -> io::Result<(u64, u64)> {
        let key = key.to_string();
        let previous = self.accounted_usage_sources.get(&key);
        if let Some(previous) = previous {
            previous.validate()?;
        }
        if previous.is_some_and(|previous| previous.record == *record) {
            return Ok((0, 0));
        }
        if self.usage_source_fingerprints.contains(&key) && previous.is_none() {
            return Ok((0, 0));
        }
        if record.route_conflicts_with(previous.map(|previous| &previous.record)) {
            tracing::warn!(
                source_id = %record.source_id,
                "usage source changed its captured route; recording unknown cost"
            );
            self.unpriced_reasons
                .insert("request_outcome_unknown".to_string());
            self.cny_unpriced_reasons
                .insert("request_outcome_unknown".to_string());
            return Ok((0, 0));
        }
        if !record.supersedes(previous.map(|previous| &previous.record)) {
            return Ok((0, 0));
        }
        let unknown_fallback;
        let record = if let Err(error) = record.validate() {
            tracing::warn!(%error, source_id = %record.source_id, "usage record validation failed; continuing with unknown cost");
            unknown_fallback = crate::cost_status::unknown_cost_record(
                &record.source_id,
                &record.usage.route,
                record.usage.usage.clone(),
            );
            &unknown_fallback
        } else {
            record
        };
        let next = crate::cost_status::UsageSourceContribution::for_record(record);
        let old_tokens =
            previous.map_or(0, crate::cost_status::UsageSourceContribution::total_tokens);
        let new_tokens = next.total_tokens();
        let old_usd = previous.map_or(0.0, |previous| previous.usd);
        let old_cny = previous.map_or(0.0, |previous| previous.cny);
        let (usd, cny) = if next.owner() == crate::cost_status::UsageSpendOwner::Primary {
            (&mut self.session_cost_usd, &mut self.session_cost_cny)
        } else {
            (&mut self.subagent_cost_usd, &mut self.subagent_cost_cny)
        };
        if *usd + f64::EPSILON < old_usd || *cny + f64::EPSILON < old_cny {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "usage projection is missing its prior monetary contribution",
            ));
        }
        if previous.is_some_and(|old| {
            self.priced_turns < old.priced
                || self.unpriced_turns < old.unpriced
                || self.cny_priced_turns < old.cny_priced
                || self.cny_unpriced_turns < old.cny_unpriced
        }) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "usage projection is missing its prior coverage contribution",
            ));
        }
        let updated = crate::pricing::CostEstimate {
            usd: (*usd - old_usd).max(0.0),
            cny: (*cny - old_cny).max(0.0),
        }
        .saturating_add(crate::pricing::CostEstimate {
            usd: next.usd,
            cny: next.cny,
        });
        *usd = updated.usd;
        *cny = updated.cny;
        let replace = |total: &mut u32, old: u32, new: u32| {
            *total = total.saturating_sub(old).saturating_add(new);
        };
        replace(
            &mut self.priced_turns,
            previous.map_or(0, |old| old.priced),
            next.priced,
        );
        replace(
            &mut self.unpriced_turns,
            previous.map_or(0, |old| old.unpriced),
            next.unpriced,
        );
        replace(
            &mut self.cny_priced_turns,
            previous.map_or(0, |old| old.cny_priced),
            next.cny_priced,
        );
        replace(
            &mut self.cny_unpriced_turns,
            previous.map_or(0, |old| old.cny_unpriced),
            next.cny_unpriced,
        );
        let audit = record.usage.route.audit_frozen(&record.usage.usage);
        if let Some(provenance) = audit.provenance.as_ref() {
            self.pricing_provenances
                .insert(provenance.label().to_string());
        }
        if let Some(defect) = audit.live_pricing_defect.as_ref() {
            let defects = if audit.estimate.is_some() {
                &mut self.live_pricing_defects
            } else {
                &mut self.live_pricing_unusable_defects
            };
            defects.insert(defect.label().to_string());
        }
        if audit.counts_toward_money_coverage() {
            self.unpriced_classes.extend(
                audit
                    .unpriced_classes
                    .iter()
                    .map(|class| class.label().to_string()),
            );
        }
        self.route_receipts
            .insert(record.usage.route.receipt(&audit));
        if let Some(reason) = audit.unpriced_reason {
            self.unpriced_reasons.insert(reason.label().to_string());
            self.cny_unpriced_reasons.insert(reason.label().to_string());
        }
        if let Some(revision) = record.settlement.as_ref()
            && matches!(
                revision.coverage,
                crate::llm_client::ProviderUsageCoverage::Missing
                    | crate::llm_client::ProviderUsageCoverage::Incomplete
            )
        {
            let label = if revision.is_reservation() {
                crate::pricing::UnpricedReason::RequestInProgress.label()
            } else {
                revision.reason.unwrap_or_default().label()
            };
            self.unpriced_reasons.insert(label.to_string());
            self.cny_unpriced_reasons.insert(label.to_string());
        }
        self.usage_source_fingerprints.insert(key.clone());
        self.accounted_usage_sources.insert(key, next);
        crate::cost_status::prune_settled_missing_reasons(
            &self.accounted_usage_sources,
            self.unpriced_turns,
            self.cny_unpriced_turns,
            &mut self.unpriced_reasons,
            &mut self.cny_unpriced_reasons,
        );
        let total = self.total_estimate();
        self.displayed_cost_high_water_usd = self.displayed_cost_high_water_usd.max(total.usd);
        self.displayed_cost_high_water_cny = self.displayed_cost_high_water_cny.max(total.cny);
        Ok((old_tokens, new_tokens))
    }

    /// Session + subagent spend as **one** dual-currency accumulator.
    ///
    /// The persisted USD and CNY columns are projections of per-turn
    /// [`crate::pricing::CostEstimate`]s that were accumulated jointly; every
    /// display total is derived from this single fold so the two currencies
    /// cannot be re-summed by separate code paths that then drift (#4939).
    /// CNY is *not* an FX multiple of USD: a turn carries CNY only when its
    /// route published an authoritative CNY row (provider-published
    /// dual-currency pricing, e.g. DeepSeek's CNY table), and a USD-only turn
    /// contributes exactly zero CNY while `cny_unpriced_turns` records the gap.
    #[must_use]
    pub fn total_estimate(&self) -> crate::pricing::CostEstimate {
        crate::pricing::CostEstimate {
            usd: self.session_cost_usd,
            cny: self.session_cost_cny,
        }
        .saturating_add(crate::pricing::CostEstimate {
            usd: self.subagent_cost_usd,
            cny: self.subagent_cost_cny,
        })
    }

    /// Session + subagent cost in USD.
    pub fn total_usd(&self) -> f64 {
        self.total_estimate()
            .amount(codewhale_config::pricing::CostCurrency::Usd)
    }

    /// Session + subagent cost in CNY.
    pub fn total_cny(&self) -> f64 {
        self.total_estimate()
            .amount(codewhale_config::pricing::CostCurrency::Cny)
    }

    /// Whether this snapshot's coverage state must be shown as unknown.
    ///
    /// True when the snapshot has no coverage evidence — the signature of a
    /// session written before coverage was persisted. Reporting any such
    /// session as "0 of 0 priced" would claim completeness without evidence,
    /// including when the saved amount is zero.
    #[must_use]
    pub fn coverage_is_legacy_unknown(&self) -> bool {
        !self.coverage_recorded
    }
}

impl SessionMetadata {
    /// Copy cost fields from another metadata (used when forking a session).
    pub fn copy_cost_from(&mut self, other: &SessionMetadata) {
        self.cost = other.cost.clone();
    }

    /// Record additive lineage metadata for a forked saved session.
    pub fn mark_forked_from(&mut self, parent: &SessionMetadata) {
        self.parent_session_id = Some(parent.id.clone());
        self.forked_from_message_count = Some(parent.message_count);
    }
}

/// Durable Work-panel state. Optional on [`SavedSession`] so every session
/// written before v0.8.68 remains loadable without migration.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct SessionWorkState {
    /// Authoritative Work Graph. Optional so pre-Work-Graph sessions and old
    /// binaries continue to exchange fully populated Plan/To-do views.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub graph: Option<crate::work_graph::WorkGraphSnapshot>,
    #[serde(default, skip_serializing_if = "TodoListSnapshot::is_empty")]
    pub todos: TodoListSnapshot,
    #[serde(default, skip_serializing_if = "PlanSnapshot::is_empty")]
    pub plan: PlanSnapshot,
}

/// Bounded goal projection persisted beside the owning saved session.
///
/// This intentionally excludes completion prose, verifier output, transcripts,
/// and filesystem evidence. The saved session already owns conversation
/// history; restart only needs the typed control state that makes the next turn
/// continue the same objective without trusting text reconstructed from it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SessionGoalState {
    #[serde(default = "current_session_goal_schema_version")]
    pub schema_version: u32,
    pub objective: String,
    pub status: SessionGoalStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_budget: Option<u32>,
    #[serde(default)]
    pub tokens_used: u64,
    #[serde(default)]
    pub time_used_seconds: u64,
    #[serde(default)]
    pub continuation_count: u32,
    #[serde(default)]
    pub elapsed_seconds: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pause_reason: Option<GoalPauseReason>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub goal_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_gap_fingerprint: Option<String>,
    #[serde(default)]
    pub repeated_gap_count: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_gap_pass: Option<u32>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SessionGoalStatus {
    Active,
    Paused,
    Complete,
    Blocked,
}

const fn current_session_goal_schema_version() -> u32 {
    CURRENT_SESSION_GOAL_SCHEMA_VERSION
}

impl SessionGoalState {
    /// Convert a runtime update into the durable, bounded session contract.
    /// The canonical empty runtime snapshot removes the sidecar.
    pub fn from_runtime(snapshot: &GoalSnapshot) -> io::Result<Option<Self>> {
        if snapshot.objective.is_none() && snapshot.status.trim() == "none" {
            return Ok(None);
        }
        let objective = snapshot
            .objective
            .as_deref()
            .map(str::trim)
            .filter(|objective| !objective.is_empty())
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidData, "goal snapshot has no objective")
            })?;
        let status = match snapshot.status.trim() {
            "active" => SessionGoalStatus::Active,
            "paused" => SessionGoalStatus::Paused,
            "complete" => SessionGoalStatus::Complete,
            "blocked" => SessionGoalStatus::Blocked,
            other => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("goal snapshot has unsupported status '{other}'"),
                ));
            }
        };
        let state = Self {
            schema_version: CURRENT_SESSION_GOAL_SCHEMA_VERSION,
            objective: objective.to_string(),
            status,
            token_budget: snapshot.token_budget,
            tokens_used: snapshot.tokens_used,
            time_used_seconds: snapshot.time_used_seconds,
            continuation_count: snapshot.continuation_count,
            elapsed_seconds: snapshot.elapsed_seconds.unwrap_or_default(),
            pause_reason: snapshot.pause_reason,
            goal_id: snapshot.goal_id.clone(),
            last_gap_fingerprint: snapshot.last_gap_fingerprint.clone(),
            repeated_gap_count: snapshot.repeated_gap_count,
            last_gap_pass: snapshot.last_gap_pass,
        };
        state.validate()?;
        Ok(Some(state))
    }

    pub fn validate(&self) -> io::Result<()> {
        if self.schema_version > CURRENT_SESSION_GOAL_SCHEMA_VERSION {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "Session goal schema v{} is newer than supported v{}",
                    self.schema_version, CURRENT_SESSION_GOAL_SCHEMA_VERSION
                ),
            ));
        }
        let objective = self.objective.trim();
        if objective.is_empty() || objective.chars().count() > MAX_SESSION_GOAL_OBJECTIVE_CHARS {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "Session goal objective must contain 1..={MAX_SESSION_GOAL_OBJECTIVE_CHARS} characters"
                ),
            ));
        }
        if self
            .goal_id
            .as_ref()
            .is_some_and(|id| id.is_empty() || id.len() > 128)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid session goal revision",
            ));
        }
        codewhale_protocol::validate_goal_stall_state(
            self.last_gap_fingerprint.as_deref(),
            self.repeated_gap_count,
            self.last_gap_pass,
            self.continuation_count,
        )
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
    }

    #[must_use]
    pub fn to_runtime_snapshot(&self) -> GoalSnapshot {
        GoalSnapshot {
            goal_id: self.goal_id.clone(),
            objective: Some(self.objective.clone()),
            status: match self.status {
                SessionGoalStatus::Active => "active",
                SessionGoalStatus::Paused => "paused",
                SessionGoalStatus::Complete => "complete",
                SessionGoalStatus::Blocked => "blocked",
            }
            .to_string(),
            token_budget: self.token_budget,
            tokens_used: self.tokens_used,
            time_used_seconds: self.time_used_seconds,
            continuation_count: self.continuation_count,
            elapsed_seconds: Some(self.elapsed_seconds),
            evidence: None,
            blocker: None,
            pause_reason: self.pause_reason,
            completion_verification: None,
            advisories: Vec::new(),
            last_gap_fingerprint: self.last_gap_fingerprint.clone(),
            repeated_gap_count: self.repeated_gap_count,
            last_gap_pass: self.last_gap_pass,
            progress: None,
        }
    }
}

impl SessionWorkState {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.graph
            .as_ref()
            .is_none_or(crate::work_graph::WorkGraphSnapshot::is_empty)
            && self.todos.is_empty()
            && self.plan.is_empty()
    }
}

/// Latest concrete Auto route and the decision receipt that produced it.
///
/// This is additive, optional session metadata: sessions written before
/// v0.9.1 deserialize with no receipt and keep their legacy restore behavior.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedAutoRouteReceipt {
    pub provider: ProviderKind,
    pub provider_identity: String,
    pub model: String,
    pub receipt: AutoRouteReceipt,
    /// Canonical effective reasoning receipt for the selected route, including
    /// routes where a concrete tier cannot be proven. Optional so older
    /// sessions remain loadable.
    pub effective_reasoning_effort: Option<ReasoningEffortTier>,
    pub context_window: Option<ContextWindowResolution>,
}

#[derive(Serialize, Deserialize)]
struct SavedAutoRouteReceiptWire {
    provider: String,
    provider_identity: String,
    model: String,
    receipt: AutoRouteReceipt,
    /// Canonical effective reasoning receipt for the selected route, including
    /// routes where a concrete tier cannot be proven. Optional so older
    /// sessions remain loadable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    effective_reasoning_effort: Option<ReasoningEffortTier>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "read_saved_context_window"
    )]
    context_window: Option<ContextWindowResolution>,
}

fn read_saved_context_window<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<ContextWindowResolution>, D::Error> {
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(serde_json::from_value::<ContextWindowResolution>(value)
        .ok()
        .filter(|window| window.tokens > 0))
}

impl Serialize for SavedAutoRouteReceipt {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        let provider = codewhale_config::descriptors::tui_wire_tag_for_route(
            self.provider,
            &self.provider_identity,
        )
        .ok_or_else(|| serde::ser::Error::custom("contradictory saved provider identity"))?;
        SavedAutoRouteReceiptWire {
            provider: provider.into(),
            provider_identity: self.provider_identity.clone(),
            model: self.model.clone(),
            receipt: self.receipt.clone(),
            effective_reasoning_effort: self.effective_reasoning_effort,
            context_window: self.context_window,
        }
        .serialize(serializer)
    }
}
impl<'de> Deserialize<'de> for SavedAutoRouteReceipt {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let wire = SavedAutoRouteReceiptWire::deserialize(deserializer)?;
        let provider = codewhale_config::descriptors::kind_from_tui_wire_tag(
            &wire.provider,
            &wire.provider_identity,
        )
        .ok_or_else(|| serde::de::Error::custom("contradictory saved provider identity"))?;
        Ok(Self {
            provider,
            provider_identity: wire.provider_identity,
            model: wire.model,
            receipt: wire.receipt,
            effective_reasoning_effort: wire.effective_reasoning_effort,
            context_window: wire.context_window,
        })
    }
}

/// Most turn outcomes one session record keeps; the oldest drop first.
pub const MAX_SAVED_TURN_OUTCOMES: usize = 64;
/// Longest error text one saved outcome keeps, in `char`s.
const MAX_SAVED_TURN_OUTCOME_ERROR_CHARS: usize = 4_000;

/// A turn that ended `Failed`, as the person saw it end.
///
/// The transcript only holds messages, so before this record a failed turn
/// left nothing but the user's prompt behind: once the TUI closed, resume,
/// export, and the app had no way to say why the turn stopped. The error is
/// the text the live transcript showed, passed through the shared secret
/// redactor before it is stored.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SavedTurnOutcome {
    pub status: crate::core::events::TurnOutcomeStatus,
    /// User-facing error text, secrets redacted.
    pub error: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cause: Option<crate::llm_error_envelope::ProviderFailureCause>,
    pub ended_at: DateTime<Utc>,
    /// Transcript messages that existed when the turn ended. Resume places
    /// the notice after that many messages (clamped to the transcript).
    pub after_message_count: usize,
}

impl SavedTurnOutcome {
    /// Build the persisted record for a failed turn. Redacts before bounding
    /// so a cut can never leave half a secret behind.
    pub fn failed(error: &str, after_message_count: usize) -> Self {
        Self::failed_with_cause(error, None, None, after_message_count)
    }

    pub fn failed_with_code(error: &str, code: Option<&str>, after_message_count: usize) -> Self {
        Self::failed_with_cause(error, code, None, after_message_count)
    }

    pub fn failed_with_cause(
        error: &str,
        code: Option<&str>,
        cause: Option<crate::llm_error_envelope::ProviderFailureCause>,
        after_message_count: usize,
    ) -> Self {
        let redacted = codewhale_sanitize::redact::redact_secrets(error.trim());
        let error = if redacted.chars().count() > MAX_SAVED_TURN_OUTCOME_ERROR_CHARS {
            let mut cut: String = redacted
                .chars()
                .take(MAX_SAVED_TURN_OUTCOME_ERROR_CHARS)
                .collect();
            cut.push('…');
            cut
        } else {
            redacted
        };
        let code = code
            .map(|value| value.trim().trim_matches(['[', ']']).trim())
            .filter(|value| !value.is_empty())
            .map(codewhale_sanitize::redact::redact_secrets);
        Self {
            status: crate::core::events::TurnOutcomeStatus::Failed,
            error,
            code,
            cause,
            ended_at: Utc::now(),
            after_message_count,
        }
    }
}

/// Append `outcome`, keeping only the newest [`MAX_SAVED_TURN_OUTCOMES`].
pub fn push_turn_outcome(outcomes: &mut Vec<SavedTurnOutcome>, outcome: SavedTurnOutcome) {
    outcomes.push(outcome);
    if outcomes.len() > MAX_SAVED_TURN_OUTCOMES {
        let excess = outcomes.len() - MAX_SAVED_TURN_OUTCOMES;
        outcomes.drain(..excess);
    }
}

/// A saved session containing full conversation history
/// Starting with v0.9.5 (#5262) the canonical history is the append-only entry journal (`journal` / `leaf_id`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedSession {
    #[serde(skip)]
    pub write_receipt: Option<SessionWriteReceipt>,
    /// Schema version for migration compatibility
    #[serde(default = "default_session_schema_version")]
    pub schema_version: u32,
    /// Session metadata
    pub metadata: SessionMetadata,
    /// Conversation messages — derived from the journal's active branch (kept for compat).
    pub messages: Vec<Message>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub journal: Option<SessionJournal>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub leaf_id: Option<String>,
    /// System prompt if any
    pub system_prompt: Option<String>,
    /// Compact linked context references for user-visible `@path` and
    /// `/attach` mentions. Optional for backward-compatible session loads.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub context_references: Vec<SessionContextReference>,
    /// Metadata registry of large outputs produced during this session.
    /// Artifact contents are stored in the session-owned artifact directory.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub artifacts: Vec<ArtifactRecord>,
    /// Session-owned approval evidence. The append-only sidecar is canonical
    /// during a live turn; this projection makes saved snapshots self-
    /// describing without putting receipts in the model transcript.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub approval_receipts: Vec<ApprovalReceipt>,
    /// To-do and plan state shown in the Work sidebar.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work_state: Option<SessionWorkState>,
    /// User-configured tab/window title for this session (`/title`), shown as
    /// `[title] …` in front of the terminal window title. Optional for
    /// backward-compatible session loads; absent sessions use the `title`
    /// config default instead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub composer_color: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub fleet_coordination_mode: bool,
    /// Most recent accepted/completed Auto decision, when the saved model mode
    /// is `auto`. Optional for backward-compatible session loads.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_auto_route: Option<SavedAutoRouteReceipt>,
    /// Turns that ended `Failed`, oldest first, bounded to
    /// [`MAX_SAVED_TURN_OUTCOMES`]. Not model context: the terminal-outcome
    /// record resume, export, and the Runtime API read back.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub turn_outcomes: Vec<SavedTurnOutcome>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub delegated_writes: std::collections::BTreeMap<u64, Vec<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "read_saved_agent_preset"
    )]
    pub agent_preset: Option<String>,
    /// Conversation-scoped identity saved with the session, so a resumed
    /// conversation keeps the role it was created with. Absent for sessions
    /// created before roles existed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_role: Option<crate::session_roles::SessionRole>,
}

fn read_saved_agent_preset<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(
        match <Option<serde_json::Value> as serde::Deserialize>::deserialize(deserializer)? {
            None | Some(serde_json::Value::Null) => None,
            Some(serde_json::Value::String(id)) => Some(id),
            Some(other) => Some(other.to_string()),
        },
    )
}

impl SavedSession {
    pub fn capture_publication(
        &mut self,
        owner: SessionWriteOwner,
    ) -> io::Result<SessionWriteReceipt> {
        let receipt = self
            .write_receipt
            .as_ref()
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::ResourceBusy,
                    "session source was not admitted; reopen it before publishing",
                )
            })?
            .capture(owner)?;
        if !self.metadata.cost.accounted_usage_sources.is_empty() {
            self.schema_version = self.schema_version.max(CURRENT_SESSION_SCHEMA_VERSION);
        }
        self.metadata.publication_id = receipt.publication_id();
        self.write_receipt = Some(receipt.clone());
        Ok(receipt)
    }

    pub fn adopt_publication(&mut self, publication: &SessionPublication) {
        self.metadata = publication.metadata.clone();
        self.write_receipt = Some(publication.write_receipt());
    }

    /// Drop the journal-derived compatibility projection before an async
    /// persistence request takes ownership. Disk serialization restores it.
    pub fn compact_for_persistence_queue(&mut self) {
        if self.journal.is_some() {
            self.messages = Vec::new();
        }
    }

    pub fn transport_form(&self) -> Self {
        let mut carried = self.clone();
        if self
            .journal
            .as_ref()
            .is_some_and(|journal| journal.to_messages() == self.messages)
        {
            carried.compact_for_persistence_queue();
        }
        carried
    }

    /// Bring `messages` and the journal into the shape the on-disk schema
    /// expects, in place.
    ///
    /// This used to be `storage_compatible_copy`, which cloned the whole
    /// session to do it. On the debounced persistence path the caller already
    /// owns the value and `compact_for_persistence_queue` has already emptied
    /// `messages`, so the clone was pure waste — two full deep copies of the
    /// history per write (#6214 T3).
    ///
    /// The no-op cases are load-bearing and must stay no-ops: with no journal,
    /// or with `messages` already equal to the journal's active branch, the
    /// session serializes exactly as it arrived — including a
    /// `metadata.message_count` that disagrees with `messages.len()`. Rewriting
    /// that count here would silently edit live data on every save.
    pub fn make_storage_compatible(&mut self) {
        let Some(journal) = self.journal.as_mut() else {
            return;
        };
        if self.messages.is_empty() {
            self.messages = journal.to_messages();
        } else {
            if self.messages == journal.to_messages() {
                return;
            }
            let report = journal.rebranch_active_messages(&self.messages);
            self.leaf_id.clone_from(&journal.leaf_id);
            if report.kept_recorded_metadata {
                self.messages = journal.to_messages();
            }
        }
        self.metadata.message_count = self.messages.len();
    }

    pub fn ensure_journal(&mut self) {
        if self.journal.is_some() {
            if self.leaf_id.is_none() {
                self.leaf_id = self.journal.as_ref().and_then(|j| j.leaf_id.clone());
            }
            let active = self
                .journal
                .as_ref()
                .map(|j| j.to_messages())
                .unwrap_or_default();
            if !active.is_empty() {
                self.messages = active;
                self.metadata.message_count = self.messages.len();
            }
            return;
        }
        let journal =
            SessionJournal::from_messages(self.messages.clone(), self.metadata.spawn_depth);
        self.leaf_id = journal.leaf_id.clone();
        self.journal = Some(journal);
    }
    pub fn journal_branch_to(&mut self, entry_id: &str) -> Result<(), String> {
        self.ensure_journal();
        let journal = self.journal.as_mut().expect("journal ensured");
        journal.branch_to(entry_id)?;
        self.leaf_id = journal.leaf_id.clone();
        let messages = journal.to_messages();
        let unchanged = self
            .messages
            .iter()
            .zip(&messages)
            .take_while(|(old, new)| same_recorded_turn(old, new))
            .count();
        self.turn_outcomes
            .retain(|outcome| outcome.after_message_count <= unchanged);
        self.messages = messages;
        self.metadata.message_count = self.messages.len();
        self.metadata.updated_at = Utc::now();
        Ok(())
    }
    /// `created_at` of the active branch's message entries, in order — the
    /// stamps a resumed session hands back to the live message log so the
    /// next save preserves append times instead of rewriting them to resume
    /// time.
    pub fn journal_message_stamps(&self) -> Vec<DateTime<Utc>> {
        self.journal
            .as_ref()
            .map(|journal| {
                journal
                    .root_to_leaf()
                    .iter()
                    .filter(|entry| {
                        matches!(
                            *entry.kind,
                            codewhale_runtime::session_tree::SessionEntryKind::Message { .. }
                        )
                    })
                    .map(|entry| entry.created_at)
                    .collect()
            })
            .unwrap_or_default()
    }
    pub fn export_container(&self, source: &str) -> SessionImportContainer {
        let journal = self.journal.clone().unwrap_or_else(|| {
            SessionJournal::from_messages(self.messages.clone(), self.metadata.spawn_depth)
        });
        SessionImportContainer::new(
            source.to_string(),
            &journal,
            serde_json::to_value(&self.metadata).ok(),
        )
    }
    pub fn import_foreign(
        container: SessionImportContainer,
        workspace: PathBuf,
        model: String,
    ) -> Result<Self, String> {
        let journal = container.into_journal()?;
        validate_saved_journal(&journal).map_err(|error| error.to_string())?;
        let leaf_id = journal.leaf_id.clone();
        let messages = journal.to_messages();
        let now = Utc::now();
        let spawn_depth = journal.spawn_depth.saturating_add(1);
        // Reuse the conversation-derived title so an imported session that
        // opens with runtime-owned control traffic (Operate contract, restore
        // checkpoint) is named after the real prompt, not the envelope.
        let title = conversation_derived_title(&messages)
            .unwrap_or_else(|| crate::session_manager::DEFAULT_SESSION_TITLE.to_string());
        let metadata = SessionMetadata {
            publication_id: None,
            native_mutation_observation: None,

            id: Uuid::new_v4().to_string(),
            title,
            title_is_custom: false,
            created_at: now,
            updated_at: now,
            message_count: messages.len(),
            total_tokens: 0,
            model,
            model_provider: default_model_provider(),
            model_provider_id: None,
            exec_route_binding: None,
            workspace,
            mode: None,
            cost: SessionCostSnapshot::default(),
            parent_session_id: None,
            forked_from_message_count: None,
            runtime_store: None,
            cumulative_turn_secs: 0,
            archived: false,
            spawn_depth,
        };
        let mut journal = journal;
        journal.spawn_depth = spawn_depth;
        Ok(Self {
            write_receipt: None,
            schema_version: CURRENT_SESSION_SCHEMA_VERSION,
            metadata,
            messages,
            journal: Some(journal),
            leaf_id,
            system_prompt: None,
            context_references: Vec::new(),
            artifacts: Vec::new(),
            approval_receipts: Vec::new(),
            work_state: None,
            window_title: None,
            composer_color: None,
            fleet_coordination_mode: false,
            last_auto_route: None,
            turn_outcomes: Vec::new(),
            delegated_writes: std::collections::BTreeMap::new(),
            agent_preset: None,
            session_role: None,
        })
    }
}

/// Validate every stored branch before deriving a projection. The journal's
/// traversal safely stops on malformed edges, but persistence must refuse such
/// a document instead of treating a truncated path as the complete conversation.
fn validate_saved_journal(journal: &SessionJournal) -> io::Result<()> {
    let invalid = |message| io::Error::new(io::ErrorKind::InvalidData, message);
    if journal.schema_version > codewhale_runtime::session_tree::CURRENT_JOURNAL_SCHEMA_VERSION {
        return Err(invalid("saved journal schema is newer than supported"));
    }
    journal
        .validate()
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    let mut parents = std::collections::HashMap::with_capacity(journal.entries.len());
    for entry in &journal.entries {
        if entry.id.is_empty()
            || parents
                .insert(entry.id.as_str(), entry.parent_id.as_deref())
                .is_some()
        {
            return Err(invalid(
                "saved journal contains an empty or duplicate entry id",
            ));
        }
    }
    let mut colors = std::collections::HashMap::with_capacity(parents.len());
    for id in parents.keys().copied() {
        let mut cursor = Some(id);
        let mut path = Vec::new();
        while let Some(id) = cursor {
            match colors.get(id) {
                Some(1) => return Err(invalid("saved journal contains a cycle")),
                Some(2) => break,
                _ => {
                    colors.insert(id, 1);
                    path.push(id);
                    cursor = parents[id];
                }
            }
        }
        for id in path {
            colors.insert(id, 2);
        }
    }
    Ok(())
}

/// Archived ids per session that the live app has not yet dropped from its
/// in-memory journal. A bounded save records them only after its document
/// write lands; the UI takes them on its next snapshot (no I/O) so RAM
/// matches disk, and a racing save skips re-appending ids still listed here.
fn archived_journal_ids()
-> &'static std::sync::Mutex<std::collections::HashMap<String, std::collections::HashSet<String>>> {
    static IDS: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<String, std::collections::HashSet<String>>>,
    > = std::sync::OnceLock::new();
    IDS.get_or_init(Default::default)
}

/// Take the ids a bounded save archived for `session_id`, for the live
/// journal to drop. Never touches the disk.
pub fn take_archived_journal_ids(session_id: &str) -> std::collections::HashSet<String> {
    archived_journal_ids()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .remove(session_id)
        .unwrap_or_default()
}

#[derive(Deserialize)]
struct ArchiveEntryId {
    id: String,
}

fn is_valid_journal_archive_session_id(id: &str) -> bool {
    if id.is_empty() || id.starts_with('.') {
        return false;
    }
    let mut components = Path::new(id).components();
    matches!(components.next(), Some(Component::Normal(_))) && components.next().is_none()
}

fn journal_archive_path(sessions_dir: &Path, session_id: &str) -> io::Result<PathBuf> {
    let id = session_id.trim();
    if !is_valid_journal_archive_session_id(id) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid session id for journal archive",
        ));
    }
    Ok(sessions_dir
        .join(JOURNAL_ARCHIVE_DIR)
        .join(format!("{id}.jsonl")))
}

fn journal_archive_segment_path(
    sessions_dir: &Path,
    session_id: &str,
    seq: u32,
) -> io::Result<PathBuf> {
    let id = session_id.trim();
    if !is_valid_journal_archive_session_id(id) || seq == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid session id or segment sequence for journal archive",
        ));
    }
    Ok(sessions_dir
        .join(JOURNAL_ARCHIVE_DIR)
        .join(format!("{id}.{seq:06}{JOURNAL_ARCHIVE_SEGMENT_SUFFIX}")))
}

fn parse_journal_archive_filename(name: &str) -> Option<(String, Option<u32>)> {
    if name.starts_with('.') {
        return None;
    }
    if let Some(stem) = name.strip_suffix(JOURNAL_ARCHIVE_SEGMENT_SUFFIX) {
        let (session_id, seq_str) = stem.rsplit_once('.')?;
        if !is_valid_journal_archive_session_id(session_id)
            || seq_str.is_empty()
            || seq_str.len() > 10
            || !seq_str.bytes().all(|byte| byte.is_ascii_digit())
        {
            return None;
        }
        let seq = seq_str.parse::<u32>().ok().filter(|seq| *seq >= 1)?;
        return Some((session_id.to_string(), Some(seq)));
    }
    if let Some(session_id) = name.strip_suffix(".jsonl")
        && is_valid_journal_archive_session_id(session_id)
    {
        return Some((session_id.to_string(), None));
    }
    None
}

fn checked_existing_journal_archive_dir(sessions_dir: &Path) -> io::Result<Option<PathBuf>> {
    let dir = sessions_dir.join(JOURNAL_ARCHIVE_DIR);
    match fs::symlink_metadata(&dir) {
        Ok(metadata) => {
            if codewhale_util::path_identity::metadata_is_link_or_reparse(&metadata) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "journal archive directory is a link",
                ));
            }
            if !metadata.is_dir() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "journal archive path is not a directory",
                ));
            }
            Ok(Some(dir))
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn list_journal_archive_segments(
    sessions_dir: &Path,
    session_id: &str,
) -> io::Result<Vec<(u32, PathBuf)>> {
    let id = session_id.trim();
    if !is_valid_journal_archive_session_id(id) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid session id for journal archive",
        ));
    }
    let Some(dir) = checked_existing_journal_archive_dir(sessions_dir)? else {
        return Ok(Vec::new());
    };
    let mut segments = Vec::new();
    for entry in fs::read_dir(&dir)? {
        let entry = entry?;
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if let Some((parsed_id, Some(seq))) = parse_journal_archive_filename(&name)
            && parsed_id == id
        {
            segments.push((seq, entry.path()));
        }
    }
    segments.sort_by_key(|(seq, _)| *seq);
    Ok(segments)
}

fn read_bounded_line<R: io::BufRead>(
    reader: &mut R,
    buf: &mut Vec<u8>,
    max_line_bytes: usize,
    path: &Path,
    line_no: usize,
) -> io::Result<Option<bool>> {
    buf.clear();
    let mut total = 0usize;
    loop {
        let available = match reader.fill_buf() {
            Ok(available) => available,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        if available.is_empty() {
            return Ok(if total == 0 { None } else { Some(false) });
        }
        if let Some(pos) = available.iter().position(|&byte| byte == b'\n') {
            let take = pos + 1;
            total = total.saturating_add(take);
            if total > max_line_bytes {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!(
                        "journal archive {} line {} exceeds {} byte limit",
                        path.display(),
                        line_no,
                        max_line_bytes
                    ),
                ));
            }
            buf.extend_from_slice(&available[..take]);
            reader.consume(take);
            return Ok(Some(true));
        }
        let chunk_len = available.len();
        total = total.saturating_add(chunk_len);
        if total > max_line_bytes {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "journal archive {} line {} exceeds {} byte limit",
                    path.display(),
                    line_no,
                    max_line_bytes
                ),
            ));
        }
        buf.extend_from_slice(available);
        reader.consume(chunk_len);
    }
}

fn stream_journal_archive_lines<R: io::BufRead>(
    reader: &mut R,
    path: &Path,
    allow_torn_eof: bool,
    mut on_line: impl FnMut(&str) -> Result<(), serde_json::Error>,
) -> io::Result<()> {
    let mut buf = Vec::new();
    let mut line_no = 0usize;
    while let Some(ended_with_newline) = read_bounded_line(
        reader,
        &mut buf,
        SESSION_METADATA_READ_LIMIT,
        path,
        line_no + 1,
    )? {
        let text = match std::str::from_utf8(&buf) {
            Ok(text) => text,
            Err(error) if allow_torn_eof && !ended_with_newline => {
                tracing::warn!(
                    path = %path.display(),
                    %error,
                    "skipping torn final journal-archive line"
                );
                break;
            }
            Err(error) => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!(
                        "journal archive {} line {}: {error}",
                        path.display(),
                        line_no + 1
                    ),
                ));
            }
        };
        let trimmed = text.trim();
        if trimmed.is_empty() {
            continue;
        }
        line_no += 1;
        match on_line(trimmed) {
            Ok(()) => {}
            Err(error) if allow_torn_eof && !ended_with_newline => {
                tracing::warn!(
                    path = %path.display(),
                    %error,
                    "skipping torn final journal-archive line"
                );
                break;
            }
            Err(error) => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("journal archive {} line {line_no}: {error}", path.display()),
                ));
            }
        }
    }
    Ok(())
}

fn stream_journal_archive_segment_ids(
    segments: &[(u32, PathBuf)],
) -> io::Result<std::collections::HashSet<String>> {
    let mut seen = std::collections::HashSet::new();
    for (_, seg_path) in segments {
        let file = open_private_read_file(seg_path)?;
        let mut reader = io::BufReader::new(liblzma::read::XzDecoder::new(file));
        stream_journal_archive_lines(&mut reader, seg_path, false, |line| {
            let entry: ArchiveEntryId = serde_json::from_str(line)?;
            seen.insert(entry.id);
            Ok(())
        })?;
    }
    Ok(seen)
}

/// Every entry archived for `session_id`, oldest first, deduplicated by id
/// (a save that crashed before its document landed re-archives the same
/// entries). A torn final line — a crash mid-append, whose entries are still
/// in the document — is skipped; damage anywhere else is an error.
pub fn load_journal_archive(
    sessions_dir: &Path,
    session_id: &str,
) -> io::Result<Vec<SessionEntry>> {
    let path = journal_archive_path(sessions_dir, session_id)?;
    let segments = list_journal_archive_segments(sessions_dir, session_id)?;
    let mut seen = std::collections::HashSet::new();
    let mut entries = Vec::new();
    for (_, seg_path) in segments {
        let file = open_private_read_file(&seg_path)?;
        let mut reader = io::BufReader::new(liblzma::read::XzDecoder::new(file));
        stream_journal_archive_lines(&mut reader, &seg_path, false, |line| {
            let entry: SessionEntry = serde_json::from_str(line)?;
            if seen.insert(entry.id.clone()) {
                entries.push(entry);
            }
            Ok(())
        })?;
    }
    let file = match open_private_read_file(&path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(entries),
        Err(error) => return Err(error),
    };
    let mut reader = io::BufReader::new(file);
    stream_journal_archive_lines(&mut reader, &path, true, |line| {
        let entry: SessionEntry = serde_json::from_str(line)?;
        if seen.insert(entry.id.clone()) {
            entries.push(entry);
        }
        Ok(())
    })?;
    Ok(entries)
}

pub fn load_journal_archive_ids(
    sessions_dir: &Path,
    session_id: &str,
) -> io::Result<std::collections::HashSet<String>> {
    let path = journal_archive_path(sessions_dir, session_id)?;
    let segments = list_journal_archive_segments(sessions_dir, session_id)?;
    let mut seen = stream_journal_archive_segment_ids(&segments)?;
    let file = match open_private_read_file(&path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(seen),
        Err(error) => return Err(error),
    };
    let mut reader = io::BufReader::new(file);
    stream_journal_archive_lines(&mut reader, &path, true, |line| {
        let entry: ArchiveEntryId = serde_json::from_str(line)?;
        seen.insert(entry.id);
        Ok(())
    })?;
    Ok(seen)
}

fn serialize_saved_session(mut session: SavedSession) -> io::Result<String> {
    if let Some(journal) = session.journal.as_ref() {
        validate_saved_journal(journal)?;
    }
    session.make_storage_compatible();
    serde_json::to_string(&session)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}

/// Repair dangling tool-call/result pairs in an already-loaded session and
/// rebranch its journal to the repaired messages. Returns the repair receipt;
/// callers decide whether the result gets persisted (`SessionManager::resume_*`
/// does, foreign `/load` files do not).
pub fn repair_recovered_session(
    session: &mut SavedSession,
) -> codewhale_runtime::tool_history_repair::ToolRepairReceipt {
    let repair =
        codewhale_runtime::tool_history_repair::repair_tool_call_pairs(&mut session.messages);
    if !repair.is_empty() {
        if let Some(journal) = session.journal.as_mut() {
            journal.rebranch_active_messages(&session.messages);
            session.leaf_id = journal.leaf_id.clone();
        }
        session.metadata.message_count = session.messages.len();
        tracing::warn!(
            session_id = %session.metadata.id,
            repaired_call_ids = ?repair.repaired_call_ids,
            duplicate_result_ids = ?repair.duplicate_result_ids,
            orphan_result_ids = ?repair.orphan_result_ids,
            "repaired persisted tool call/result history"
        );
    }
    repair
}

/// Manager for session persistence operations
#[derive(Debug)]
pub struct SessionManager {
    /// Directory where sessions are stored
    sessions_dir: PathBuf,
    /// Re-entrancy guard: archiving a record saves it, and every save runs
    /// retention. Without this, a backlog past the cap would nest one
    /// cleanup per archived transcript instead of draining in one pass.
    retention_in_progress: AtomicBool,
}

/// One interactive editor owns a session's unsent text until its last queued
/// write finishes. The stable lock file is never unlinked: replacing it would
/// let two processes lock different files for the same session.
#[derive(Debug)]
pub struct OfflineQueueLease {
    session_id: String,
    _file: fs::File,
}

impl OfflineQueueLease {
    pub fn session_id(&self) -> &str {
        &self.session_id
    }
}

impl Drop for OfflineQueueLease {
    fn drop(&mut self) {
        // A forked child can briefly retain the same open-file description.
        // Release the editor's lock now, rather than waiting for every inherited
        // descriptor to close, as RuntimeProcessOwnerLock does on shutdown.
        #[cfg(all(unix, not(target_os = "solaris")))]
        {
            use std::os::fd::AsRawFd as _;
            // SAFETY: the lease still owns this descriptor throughout Drop.
            unsafe {
                libc::flock(self._file.as_raw_fd(), libc::LOCK_UN);
            }
        }
        #[cfg(windows)]
        {
            use std::os::windows::io::AsRawHandle as _;
            use windows_sys::Win32::Storage::FileSystem::UnlockFile;
            // SAFETY: the lease owns the handle; fd-lock locks byte 0 only.
            unsafe {
                UnlockFile(self._file.as_raw_handle() as _, 0, 0, 1, 0);
            }
        }
        // fd-lock uses process-associated fcntl locks on Solaris. They are not
        // inherited by fork and closing this descriptor releases the lock.
    }
}

/// Origin of a crash-recovery checkpoint file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckpointSource {
    /// Per-session checkpoint file `checkpoints/<session_id>.json`.
    Session(String),
    /// Legacy single-slot checkpoint file `checkpoints/latest.json`.
    Legacy,
}

/// A crash-recovery checkpoint file discovered on disk (metadata only —
/// callers load the session content separately).
#[derive(Debug, Clone)]
pub struct CheckpointRef {
    pub source: CheckpointSource,
    pub path: PathBuf,
    pub modified: std::time::SystemTime,
}

/// File names in `checkpoints/` that are never per-session checkpoints.
const LEGACY_CHECKPOINT_FILE: &str = "latest.json";
/// Pre-per-session global offline queue, still read once for migration.
const OFFLINE_QUEUE_FILE: &str = "offline_queue.json";
/// Per-session offline queue file: `checkpoints/<session_id>.offline_queue.json`.
const OFFLINE_QUEUE_SUFFIX: &str = ".offline_queue.json";

pub fn is_offline_queue_file(name: &str) -> bool {
    name == OFFLINE_QUEUE_FILE || name.ends_with(OFFLINE_QUEUE_SUFFIX)
}

impl SessionManager {
    fn approval_receipt_store(&self) -> ApprovalReceiptStore {
        ApprovalReceiptStore::new(self.sessions_dir.clone())
    }

    fn hydrate_approval_receipts(&self, session: &mut SavedSession) -> io::Result<()> {
        if let Some(durable) = self
            .approval_receipt_store()
            .load_if_present(&session.metadata.id)?
        {
            // Only a missing log permits legacy embedded evidence to stand.
            // An empty or torn-first log must not resurrect an old approval.
            session.approval_receipts = durable;
        }
        ApprovalReplay::from_receipts(&session.approval_receipts)
            .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
        Ok(())
    }

    /// Reconstruct completed approvals and interrupted unmatched asks for one
    /// session without consulting the model transcript.
    pub fn replay_approvals(&self, session_id: &str) -> io::Result<ApprovalReplay> {
        self.approval_receipt_store().replay(session_id)
    }

    pub fn validated_session_id<'a>(&self, id: &'a str) -> std::io::Result<&'a str> {
        let trimmed = id.trim();
        if trimmed.is_empty() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "Session id cannot be empty",
            ));
        }
        if !trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!("Invalid session id '{id}'"),
            ));
        }
        if trimmed == SESSION_BOOT_OWNERS_STEM {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!("Session id '{trimmed}' collides with a reserved sessions file"),
            ));
        }
        Ok(trimmed)
    }

    /// Metadata of saved session `id`, read without loading its transcript.
    pub fn load_session_metadata_by_id(&self, id: &str) -> std::io::Result<SessionMetadata> {
        match self.with_session_read_lock(id, Self::late_usage_is_deleted) {
            Ok(true) => {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    format!("Session '{}' not found", id.trim()),
                ));
            }
            Ok(false) => {}
            Err(error) => {
                tracing::warn!(session_id = %id, %error, "late usage deletion check failed during metadata read");
            }
        }
        self.load_session_metadata_by_id_raw(id)
    }

    fn load_session_metadata_by_id_raw(&self, id: &str) -> std::io::Result<SessionMetadata> {
        let metadata = Self::load_session_metadata(&self.validated_session_path(id)?)?;
        self.validate_metadata_id(id, metadata)
    }

    fn validate_metadata_id(
        &self,
        id: &str,
        metadata: SessionMetadata,
    ) -> io::Result<SessionMetadata> {
        if metadata.id != self.validated_session_id(id)? {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "saved session metadata names a different session id",
            ));
        }
        Ok(metadata)
    }

    fn validated_session_path(&self, id: &str) -> std::io::Result<PathBuf> {
        let trimmed = self.validated_session_id(id)?;
        Ok(self.sessions_dir.join(format!("{trimmed}.json")))
    }

    fn checkpoints_dir(&self) -> PathBuf {
        self.sessions_dir.join("checkpoints")
    }

    fn session_goals_dir(&self) -> PathBuf {
        self.sessions_dir.join(SESSION_GOALS_DIR)
    }

    fn checked_existing_session_goals_dir(&self) -> std::io::Result<Option<PathBuf>> {
        let dir = self.session_goals_dir();
        let metadata = match fs::symlink_metadata(&dir) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        if metadata.file_type().is_symlink() || !metadata.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "Session goal store {} must be a real directory",
                    dir.display()
                ),
            ));
        }
        Ok(Some(dir))
    }

    fn ensure_session_goals_dir(&self) -> std::io::Result<PathBuf> {
        if let Some(dir) = self.checked_existing_session_goals_dir()? {
            return Ok(dir);
        }
        let dir = self.session_goals_dir();
        match fs::create_dir(&dir) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
        self.checked_existing_session_goals_dir()?.ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                format!("Session goal store {} was not created", dir.display()),
            )
        })
    }

    fn validated_session_goal_path(&self, session_id: &str) -> std::io::Result<PathBuf> {
        let id = self.validated_session_id(session_id)?;
        Ok(self.session_goals_dir().join(format!("{id}.json")))
    }

    fn checked_existing_session_goal_file(path: &Path) -> std::io::Result<bool> {
        let metadata = match fs::symlink_metadata(path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(error),
        };
        if metadata.file_type().is_symlink() || !metadata.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("Session goal {} must be a regular file", path.display()),
            ));
        }
        Ok(true)
    }

    fn validated_checkpoint_path(&self, session_id: &str) -> std::io::Result<PathBuf> {
        let trimmed = self.validated_session_id(session_id)?;
        // Reserved file names inside `checkpoints/` must never collide with a
        // per-session checkpoint file.
        if format!("{trimmed}.json") == LEGACY_CHECKPOINT_FILE
            || format!("{trimmed}.json") == OFFLINE_QUEUE_FILE
        {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!("Session id '{trimmed}' collides with a reserved checkpoint file"),
            ));
        }
        Ok(self.checkpoints_dir().join(format!("{trimmed}.json")))
    }

    /// Create a new `SessionManager` with the specified sessions directory
    pub fn new(sessions_dir: PathBuf) -> std::io::Result<Self> {
        let sessions_dir = normalize_managed_dir(sessions_dir)?;
        // Ensure the sessions directory exists
        fs::create_dir_all(&sessions_dir)?;
        Ok(Self {
            sessions_dir,
            retention_in_progress: AtomicBool::new(false),
        })
    }

    pub fn open_read_only(sessions_dir: PathBuf) -> io::Result<Option<Self>> {
        let sessions_dir = normalize_managed_dir(sessions_dir)?;
        match fs::metadata(&sessions_dir) {
            Ok(metadata) if metadata.is_dir() => Ok(Some(Self {
                sessions_dir,
                retention_in_progress: AtomicBool::new(false),
            })),
            Ok(_) => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "sessions root is not a directory",
            )),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    pub fn load_usage_metadata(&self, id: &str) -> io::Result<SessionMetadata> {
        let (mut metadata, ledger) = self.with_session_read_lock(id, |path| {
            let deleted = Self::late_usage_is_deleted(path);
            if matches!(deleted, Ok(true)) {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    format!("Session '{}' not found", id.trim()),
                ));
            }
            let metadata = self.load_session_metadata_by_id_raw(id)?;
            if metadata.id != id {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "session metadata id does not match its record",
                ));
            }
            let ledger = match deleted {
                Ok(false) => Self::load_late_usage_unlocked(path),
                Ok(true) => unreachable!(),
                Err(error) => Err(error),
            };
            Ok((metadata, ledger))
        })?;
        Self::apply_late_usage_result(&mut metadata, ledger);
        Ok(metadata)
    }

    /// Create a `SessionManager` using the default location.
    pub fn default_location() -> std::io::Result<Self> {
        Self::new(default_sessions_dir()?)
    }

    /// Return the resolved sessions directory path.
    pub fn sessions_dir(&self) -> &Path {
        &self.sessions_dir
    }

    pub fn exec_route_binding_key(sessions_dir: &Path, create: bool) -> anyhow::Result<[u8; 32]> {
        use ring::rand::SecureRandom as _;
        let directory = sessions_dir.join(".exec-route");
        let directory = if create {
            codewhale_config::private_directory::PrivateDirectory::open(&directory)?
        } else {
            codewhale_config::private_directory::PrivateDirectory::inspect(&directory)?
        };
        let name = "key";
        let read = || -> anyhow::Result<Option<[u8; 32]>> {
            directory
                .read_private_receipt(name, 32)?
                .map(|(bytes, _)| {
                    bytes
                        .try_into()
                        .map_err(|_| anyhow::anyhow!("invalid exec route binding key"))
                })
                .transpose()
        };
        if let Some(key) = read()? {
            return Ok(key);
        }
        anyhow::ensure!(create, "exec route binding key is missing");
        let mut key = [0u8; 32];
        ring::rand::SystemRandom::new()
            .fill(&mut key)
            .map_err(|_| anyhow::anyhow!("could not generate an exec route binding key"))?;
        if let Err(error) = directory.write_owned_file(name, &key, false) {
            return read()?.ok_or(error);
        }
        Ok(key)
    }

    /// The live-lease file for `session_id`; see [`set_live_session`].
    fn live_lease_path(&self, session_id: &str, create_dir: bool) -> io::Result<PathBuf> {
        let (late_path, _) = if create_dir {
            self.ensure_late_usage_paths(session_id)?
        } else {
            self.late_usage_paths(session_id)?
        };
        Ok(late_path.with_extension("live"))
    }

    /// Claim `session_id` for this process's interactive surface: the
    /// in-process registry ([`set_live_session`]) plus the cross-process
    /// lease in this store, so writers in other processes see it too.
    ///
    /// Known limitation: this claim is best-effort. Attach paths reserve the
    /// lease up front ([`Self::reserve_session_for_attach`]), but a session
    /// that starts fresh is claimed only at its first snapshot, and a claim
    /// that loses the lock to another process's probe or external write, or
    /// cannot open the lease file, runs unleased until a later snapshot
    /// retries it (an open failure is logged only at debug). In that window
    /// another process's external writer can take the lease and write, and
    /// this session's next autosave reverts that write.
    pub fn claim_live_session(&self, session_id: &str) {
        set_live_session(Some(session_id));
        let id = session_id.trim();
        let Ok(mut lease) = LIVE_SESSION_LEASE.lock() else {
            return;
        };
        // A lease already held is kept. One that could not be taken is tried
        // again: another process's liveness probe briefly holds the same lock,
        // and a claim that lost that race once must not run unleased for the
        // rest of the session.
        let retry = match lease.as_ref() {
            Some((held, Some(_))) if held == id => return,
            Some((held, None)) => held == id,
            _ => false,
        };
        let file = self.live_lease_path(id, true).and_then(|path| {
            let file = open_private_lock_file(&path)?;
            Ok(codewhale_util::lock::try_lock_file_exclusive(&file)?.then_some(file))
        });
        match &file {
            Ok(Some(_)) => {}
            Ok(None) if !retry => tracing::warn!(
                session_id = id,
                "another Codewhale process already holds this session open"
            ),
            Ok(None) => {}
            Err(error) => {
                tracing::debug!(session_id = id, %error, "session live lease unavailable");
            }
        }
        *lease = Some((id.to_string(), file.ok().flatten()));
    }

    /// Reserve `session_id` before attaching to it (`resume`, `--continue`,
    /// `exec --resume`, the session picker, `/load`). Unlike
    /// [`Self::claim_live_session`], which records whatever it gets, this
    /// refuses with `ResourceBusy` when another process holds the session
    /// open: attaching anyway gives the document two autosaving writers, and
    /// the last save silently drops the other's turns. Taking the lock is the
    /// check, so nothing can claim the session between a check and the attach.
    ///
    /// The reservation does not touch the session this process owns now: that
    /// claim and its lease stay until [`SessionLease::commit`], which the
    /// caller runs only once the new session is loaded and applied. Dropping
    /// the reservation (a load or apply that failed) releases it and leaves
    /// the current session leased.
    ///
    /// It fails closed: a lease that cannot be opened or locked is an error,
    /// not an unguarded attach.
    pub fn reserve_session_for_attach(&self, session_id: &str) -> io::Result<SessionLease> {
        let id = self.validated_session_id(session_id)?;
        if LIVE_SESSION_LEASE
            .lock()
            .is_ok_and(|lease| matches!(lease.as_ref(), Some((held, Some(_))) if held == id))
        {
            return Ok(SessionLease {
                id: id.to_string(),
                file: None,
            });
        }
        let lease_unavailable = |error: io::Error| {
            io::Error::new(
                error.kind(),
                format!("could not take session {id}'s live lease: {error}"),
            )
        };
        let file = self
            .live_lease_path(id, true)
            .and_then(|path| open_private_lock_file(&path))
            .map_err(lease_unavailable)?;
        // A liveness probe from another process holds this lock for a moment;
        // a few short retries tell that apart from a running owner.
        for attempt in 0..LIVE_LEASE_ATTACH_ATTEMPTS {
            if codewhale_util::lock::try_lock_file_exclusive(&file).map_err(lease_unavailable)? {
                return Ok(SessionLease {
                    id: id.to_string(),
                    file: Some(file),
                });
            }
            if attempt + 1 < LIVE_LEASE_ATTACH_ATTEMPTS {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
        Err(session_open_elsewhere(id))
    }

    /// Hold the existing live lease throughout an external mutation. A
    /// liveness probe releases its lock before returning and cannot protect
    /// the subsequent read/write from another surface attaching meanwhile.
    ///
    /// Refuses with `ResourceBusy` when an interactive session in this or
    /// another process holds the session, and with `InvalidInput` for a
    /// malformed id. It may sleep briefly between lock attempts (see
    /// [`Self::reserve_session_for_attach`]), so async callers run it under
    /// `spawn_blocking`. Keep the returned lease alive until the write lands.
    pub fn reserve_session_for_external_write(&self, id: &str) -> io::Result<SessionLease> {
        let live = live_sessions()
            .read()
            .map_err(|_| io::Error::other("session ownership registry unavailable"))?;
        if live.contains(id.trim()) {
            return Err(live_session_conflict(id));
        }
        drop(live);
        let lease = self.reserve_session_for_attach(id)?;
        // A same-process attach may have committed after the registry read.
        // Its already-held lease is borrowed, never ours to mutate through.
        if lease.file.is_none() {
            return Err(live_session_conflict(id));
        }
        Ok(lease)
    }

    /// Is `session_id` open in an interactive session in this process *or any
    /// other*? A read-only hint for listings and recovery candidates (the
    /// session picker, interrupted-work discovery, retention's candidate
    /// scan). It never authorizes a write: the probe releases its lock before
    /// returning, so every mutation — rename, archive, delete, the Runtime
    /// API's export and save, `scrub-secrets` — holds
    /// [`Self::reserve_session_for_external_write`] across its load and save
    /// instead (#6144).
    ///
    /// Fails closed: a malformed id, or a lease that cannot be opened, reads
    /// as live, so a caller skips it rather than acting on it. Callers that
    /// must tell a malformed id apart (a 400, not a 409) validate first or
    /// reserve the lease, which reports `InvalidInput`.
    ///
    #[must_use]
    pub fn is_session_live_anywhere(&self, session_id: &str) -> bool {
        if is_live_session(session_id) {
            return true;
        }
        let Ok(path) = self.live_lease_path(session_id, false) else {
            return true;
        };
        let file = match open_private_read_file(&path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return false,
            Err(_) => return true,
        };
        // Contention means a live holder; acquiring proves none, and the
        // probe's lock is released when `file` drops here.
        !matches!(
            codewhale_util::lock::try_lock_file_exclusive(&file),
            Ok(true)
        )
    }

    /// Hold `session_id`'s live lease the way another running Codewhale
    /// process does: an OS lock on its own open file description.
    #[cfg(any(test, feature = "test-support"))]
    pub fn hold_live_lease_elsewhere(&self, session_id: &str) -> fs::File {
        let path = self.live_lease_path(session_id, true).expect("lease path");
        let lease = open_private_lock_file(&path).expect("open lease");
        assert!(codewhale_util::lock::try_lock_file_exclusive(&lease).expect("lock lease"));
        lease
    }

    /// Whether a saved document exists for `session_id`.
    #[must_use]
    pub fn session_document_exists(&self, session_id: &str) -> bool {
        self.validated_session_path(session_id)
            .is_ok_and(|path| path.is_file())
    }

    fn late_usage_paths(&self, session_id: &str) -> io::Result<(PathBuf, PathBuf)> {
        let session_id = self.validated_session_id(session_id)?;
        let dir = self.sessions_dir.join(LATE_USAGE_DIR);
        match fs::symlink_metadata(&dir) {
            Ok(metadata) => {
                #[cfg(windows)]
                let linked = {
                    use std::os::windows::fs::MetadataExt as _;
                    metadata.file_attributes()
                        & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT
                        != 0
                };
                #[cfg(not(windows))]
                let linked = metadata.file_type().is_symlink();
                if linked || !metadata.is_dir() {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "late usage store must be a real directory",
                    ));
                }
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        Ok((
            dir.join(format!("{session_id}.json")),
            dir.join(format!("{session_id}.lock")),
        ))
    }

    fn ensure_late_usage_paths(&self, session_id: &str) -> io::Result<(PathBuf, PathBuf)> {
        self.late_usage_paths(session_id)?;
        let dir = self.sessions_dir.join(LATE_USAGE_DIR);
        match fs::create_dir(&dir) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
        let paths = self.late_usage_paths(session_id)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            let handle = OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
                .open(&dir)?;
            codewhale_config::private_directory::tighten_mode_of(&handle, &dir, 0o700)
                .map_err(|error| std::io::Error::other(error.to_string()))?;
        }
        Ok(paths)
    }

    /// A deletion marker and its stable lock survive deletion, without any
    /// route or usage data. A captured callback must never recreate the ledger.
    fn late_usage_is_deleted(path: &Path) -> io::Result<bool> {
        use std::io::Read as _;
        let tombstone = match open_private_read_file(&path.with_extension("deleted")) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(error),
        };
        let mut marker = Vec::with_capacity(LATE_USAGE_DELETED.len());
        tombstone
            .take(u64::try_from(LATE_USAGE_DELETED.len()).unwrap_or(u64::MAX) + 1)
            .read_to_end(&mut marker)?;
        if marker != LATE_USAGE_DELETED {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid late usage deletion marker",
            ));
        }
        Ok(true)
    }

    fn write_late_usage_ledger(path: &Path, ledger: &LateUsageLedger) -> io::Result<()> {
        let mut bytes = serde_json::to_vec(ledger)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        let limit = usize::try_from(MAX_LATE_USAGE_LEDGER_BYTES).unwrap_or(usize::MAX);
        if bytes.len() > limit {
            let mut remaining_bytes = bytes.len();
            let mut pruned = 0;
            for record in ledger
                .records
                .iter()
                .filter(|record| record.diagnostic_only)
            {
                let record_len = serde_json::to_vec(record)
                    .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?
                    .len();
                pruned += 1;
                let comma = usize::from(pruned < ledger.records.len());
                remaining_bytes -= record_len + comma;
                if remaining_bytes <= limit {
                    break;
                }
            }
            if remaining_bytes > limit {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "late usage ledger exceeds its size bound",
                ));
            }
            let mut compacted = ledger.clone();
            let mut remaining = pruned;
            compacted.records.retain(|record| {
                if record.diagnostic_only && remaining > 0 {
                    remaining -= 1;
                    return false;
                }
                true
            });
            bytes = serde_json::to_vec(&compacted)
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
            tracing::warn!(
                pruned,
                "compacted late usage diagnostic receipts to fit the ledger bound"
            );
        }
        let parent = path.parent().ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "usage ledger has no parent")
        })?;
        let name = path.file_name().ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "usage ledger has no basename")
        })?;
        codewhale_util::files::WorkspaceFile::open_resolved_root(parent, Path::new(name), false)?
            .replace(&bytes)?;
        Self::sync_late_usage_ledger(path)
    }

    fn sync_late_usage_ledger(path: &Path) -> io::Result<()> {
        let parent = path.parent().ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "usage ledger has no parent")
        })?;
        let name = path.file_name().ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "usage ledger has no basename")
        })?;
        let ledger = codewhale_util::files::WorkspaceFile::open_resolved_root(
            parent,
            Path::new(name),
            false,
        )?;
        ledger.open_update(false, false)?.sync_all()?;
        ledger.sync_parent()?;
        #[cfg(unix)]
        for directory in [parent, parent.parent().unwrap_or(parent)] {
            if let (Some(ancestor), Some(name)) = (directory.parent(), directory.file_name()) {
                codewhale_util::files::WorkspaceFile::open_resolved_root(
                    ancestor,
                    Path::new(name),
                    false,
                )?
                .sync_parent()?;
            }
        }
        Ok(())
    }

    fn load_late_usage_unlocked(path: &Path) -> io::Result<LateUsageLedger> {
        let file = match open_private_read_file(path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(LateUsageLedger::default());
            }
            Err(error) => return Err(error),
        };
        let metadata = file.metadata()?;
        if metadata.len() > MAX_LATE_USAGE_LEDGER_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "late usage ledger {} exceeds its size bound",
                    path.display()
                ),
            ));
        }
        use std::io::Read as _;
        let mut raw = Vec::with_capacity(
            usize::try_from(metadata.len().min(MAX_LATE_USAGE_LEDGER_BYTES)).unwrap_or(0),
        );
        file.take(MAX_LATE_USAGE_LEDGER_BYTES.saturating_add(1))
            .read_to_end(&mut raw)?;
        if u64::try_from(raw.len()).unwrap_or(u64::MAX) > MAX_LATE_USAGE_LEDGER_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "late usage ledger {} exceeds its size bound",
                    path.display()
                ),
            ));
        }
        let ledger: LateUsageLedger = serde_json::from_slice(&raw)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        if !(1..=CURRENT_LATE_USAGE_SCHEMA_VERSION).contains(&ledger.schema_version)
            || (ledger.schema_version < 2
                && ledger
                    .records
                    .iter()
                    .any(|record| record.settlement.is_some()))
            || ledger
                .records
                .iter()
                .filter(|record| record.unresolved())
                .count()
                > MAX_LATE_USAGE_UNRESOLVED_RECORDS_PER_SESSION
            || ledger.records.iter().any(|record| {
                record.runtime_record().validate().is_err()
                    || !is_sha256_fingerprint(&record.source_fingerprint)
                    || !is_sha256_fingerprint(&record.turn_fingerprint)
                    || record.decision.as_ref().is_some_and(|r| !r.is_bounded())
            })
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "late usage ledger has an unsupported or unbounded shape",
            ));
        }
        Ok(ledger)
    }

    fn with_session_write_admission<T>(
        &self,
        session_id: &str,
        write: impl FnOnce() -> io::Result<T>,
    ) -> io::Result<Option<T>> {
        let (path, lock_path) = self.ensure_late_usage_paths(session_id)?;
        let lock_file = open_private_lock_file(&lock_path)?;
        let mut lock = fd_lock::RwLock::new(lock_file);
        let _guard = lock.write()?;
        if Self::late_usage_is_deleted(&path)? {
            Self::sync_late_usage_ledger(&path.with_extension("deleted"))?;
            return Ok(None);
        }
        write().map(Some)
    }

    fn with_session_observation<T>(
        &self,
        session_id: &str,
        observe: impl FnOnce() -> io::Result<T>,
    ) -> io::Result<Option<T>> {
        self.with_session_read_lock(session_id, |path| {
            if Self::late_usage_is_deleted(path)? {
                return Ok(None);
            }
            observe().map(Some)
        })
    }

    /// Run an out-of-band rewrite of a session's files (`scrub-secrets`)
    /// under the same per-session lock every save takes, so it cannot
    /// interleave with a save, and while holding the session's live lease, so
    /// no interactive session holds the conversation in memory to put the old
    /// content back on its next autosave. `None` when the session was
    /// deleted; an invalid id is an `InvalidInput` error, and a session open
    /// in an interactive surface is `ResourceBusy`, left untouched.
    ///
    /// The lease is taken inside the save lock with non-blocking attempts, so
    /// the reverse order elsewhere (lease, then a save) cannot deadlock: one
    /// side reports busy instead.
    pub fn with_session_file_lock<T>(
        &self,
        session_id: &str,
        rewrite: impl FnOnce() -> io::Result<T>,
    ) -> io::Result<Option<T>> {
        let session_id = self.validated_session_id(session_id)?;
        self.with_session_write_admission(session_id, || {
            let _lease = self.reserve_session_for_external_write(session_id)?;
            rewrite()
        })
    }

    /// Serialize active accounting admission with deletion of its origin.
    /// A retired origin is handled without running the callback. Callers must
    /// release this boundary before attempting a late-usage append, which
    /// independently checks retirement under the same stable lock.
    pub fn with_live_session_origin(
        &self,
        session_id: &str,
        accept: impl FnOnce() -> bool,
    ) -> io::Result<Option<bool>> {
        self.with_session_write_admission(session_id, || Ok(accept()))
    }

    fn retired_session_write_error() -> io::Error {
        io::Error::new(io::ErrorKind::NotFound, "session was deleted")
    }

    fn persist_late_usage_record(
        &self,
        session_id: &str,
        incoming: LateUsageRecord,
    ) -> io::Result<bool> {
        let (path, lock_path) = self.ensure_late_usage_paths(session_id)?;
        let lock_file = open_private_lock_file(&lock_path)?;
        let mut lock = fd_lock::RwLock::new(lock_file);
        let _guard = lock.write()?;
        if Self::late_usage_is_deleted(&path)? {
            // Handled, rather than a failed sink that should queue a retry.
            Self::sync_late_usage_ledger(&path.with_extension("deleted"))?;
            return Ok(true);
        }
        self.persist_late_usage_record_admitted(&path, incoming)
    }

    fn persist_late_usage_record_admitted(
        &self,
        path: &Path,
        incoming: LateUsageRecord,
    ) -> io::Result<bool> {
        let mut ledger = Self::load_late_usage_unlocked(path)?;
        let original = ledger.clone();
        let source_fingerprint = incoming.source_fingerprint.clone();
        if let Some(record) = ledger
            .records
            .iter_mut()
            .find(|record| record.source_fingerprint == source_fingerprint)
        {
            if record.turn_fingerprint != incoming.turn_fingerprint
                || record.route != incoming.route
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "late usage source changed its captured origin or route",
                ));
            }
            if record.settlement.is_some()
                && record.usage != incoming.usage
                && incoming.decision.is_none()
            {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "serialized usage cannot replace a native source revision",
                ));
            }
            let mut changed = false;
            if record.settlement.is_none()
                && record
                    .usage
                    .as_ref()
                    .is_none_or(|usage| *usage == codewhale_models::Usage::default())
                && let Some(usage) = incoming.usage.as_ref()
            {
                record.usage = Some(usage.clone());
                if !incoming.diagnostic_only {
                    record.diagnostic_only = false;
                }
                changed = true;
            }
            if let Some(decision) = incoming.decision.as_ref() {
                if !decision.is_bounded() {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "decision receipt exceeds its bound",
                    ));
                }
                record.decision = Some(decision.sanitized());
                changed = true;
            }
            if changed {
                Self::write_late_usage_candidate(path, &original, &ledger)?;
            }
            return Ok(true);
        }
        let known_usage = incoming.usage.as_ref();
        if known_usage.is_none()
            && ledger
                .records
                .iter()
                .filter(|record| record.unresolved())
                .count()
                == MAX_LATE_USAGE_UNRESOLVED_RECORDS_PER_SESSION
        {
            if !ledger.overflowed {
                ledger.overflowed = true;
                Self::write_late_usage_ledger(path, &ledger)?;
            }
            return Ok(true);
        }
        ledger.records.push(incoming);
        Self::write_late_usage_candidate(path, &original, &ledger)?;
        Ok(true)
    }

    /// Preserve the last complete ledger on a failed known-receipt append.
    /// Its existing overflow flag records settlement incompleteness; the error
    /// is returned, never treated as handled or a reason to repeat a provider.
    fn write_late_usage_candidate(
        path: &Path,
        original: &LateUsageLedger,
        candidate: &LateUsageLedger,
    ) -> io::Result<()> {
        match Self::write_late_usage_ledger(path, candidate) {
            Ok(()) => Ok(()),
            Err(error) => {
                if !original.overflowed {
                    let mut retained = original.clone();
                    retained.overflowed = true;
                    if let Err(gap_error) = Self::write_late_usage_ledger(path, &retained) {
                        tracing::warn!(%gap_error, "late usage settlement gap could not be persisted");
                    }
                }
                Err(error)
            }
        }
    }

    pub fn persist_late_decision_receipt(
        &self,
        session_id: &str,
        turn_id: &str,
        receipt: &crate::cost_status::RuntimeDecisionReceipt,
    ) -> io::Result<bool> {
        if !receipt.is_bounded() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "decision receipt exceeds its bound",
            ));
        }
        let mut incoming = LateUsageRecord::captured(
            turn_id,
            &receipt.source_id,
            &receipt.route,
            None,
            Some(receipt),
            crate::cost_status::RuntimeUsageMissingReason::SuccessWithoutUsage,
        );
        incoming.diagnostic_only = true;
        self.persist_late_usage_record(session_id, incoming)
    }

    /// Read the bounded provider decision evidence from the existing origin ledger.
    #[cfg(any(test, feature = "test-support"))]
    pub fn decision_receipts_for_session(
        &self,
        session_id: &str,
    ) -> io::Result<Vec<crate::cost_status::RuntimeDecisionReceipt>> {
        Ok(self
            .load_late_usage(session_id)?
            .records
            .into_iter()
            .filter_map(|record| record.decision)
            .collect())
    }

    pub fn persist_runtime_usage_record(
        &self,
        session_id: &str,
        record: &crate::cost_status::RuntimeUsageRecord,
    ) -> io::Result<bool> {
        self.with_session_write_admission(session_id, || {
            self.persist_runtime_usage_record_admitted(session_id, session_id, record)
        })
        .map(|handled| handled.unwrap_or(true))
    }

    pub(crate) fn persist_runtime_usage_record_admitted(
        &self,
        session_id: &str,
        turn_id: &str,
        record: &crate::cost_status::RuntimeUsageRecord,
    ) -> io::Result<bool> {
        let (path, _) = self.late_usage_paths(session_id)?;
        let mut ledger = Self::load_late_usage_unlocked(&path)?;
        let original = ledger.clone();
        let key = crate::cost_status::usage_source_fingerprint(&record.source_id);
        let index = ledger
            .records
            .iter()
            .position(|old| old.source_fingerprint == key);
        let previous = index.map(|index| &ledger.records[index]);
        if previous.is_some_and(|old| {
            old.turn_fingerprint != crate::cost_status::usage_source_fingerprint(turn_id)
                || old.route != record.usage.route.sanitized_for_persistence()
        }) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "usage source changed its captured origin or route",
            ));
        }
        let previous_record = previous.filter(|old| !old.diagnostic_only).map(|old| {
            let mut record = crate::cost_status::RuntimeUsageRecord::legacy(
                old.source_fingerprint.clone(),
                crate::cost_status::EffectiveRouteUsage {
                    route: old.route.clone(),
                    usage: old.usage.clone().unwrap_or_default(),
                },
            );
            record.settlement = old.settlement.clone();
            record
        });
        if !record.supersedes(previous_record.as_ref()) {
            Self::sync_late_usage_ledger(&path)?;
            return Ok(true);
        }
        let unresolved = record.settlement.as_ref().is_some_and(|revision| {
            matches!(
                revision.coverage,
                crate::llm_client::ProviderUsageCoverage::Missing
                    | crate::llm_client::ProviderUsageCoverage::Incomplete
            )
        });
        if index.is_none()
            && unresolved
            && ledger.records.iter().filter(|old| old.unresolved()).count()
                >= MAX_LATE_USAGE_UNRESOLVED_RECORDS_PER_SESSION
        {
            return Err(io::Error::new(
                io::ErrorKind::StorageFull,
                "late usage unresolved-source capacity reached; exact receipt retained",
            ));
        }
        let mut incoming = LateUsageRecord::captured(
            turn_id,
            &record.source_id,
            &record.usage.route,
            Some(&record.usage.usage),
            None,
            record
                .settlement
                .as_ref()
                .and_then(|revision| revision.reason)
                .unwrap_or_default(),
        );
        incoming.usage = Some(record.usage.usage.clone());
        incoming.settlement = record.settlement.clone();
        ledger.schema_version = CURRENT_LATE_USAGE_SCHEMA_VERSION;
        if let Some(index) = index {
            incoming.decision = ledger.records[index].decision.clone();
            ledger.records[index] = incoming;
        } else {
            ledger.records.push(incoming);
        }
        Self::write_late_usage_candidate(&path, &original, &ledger)?;
        Ok(true)
    }

    pub fn has_native_usage_records(&self, session_id: &str) -> io::Result<bool> {
        self.with_session_write_admission(session_id, || {
            let (path, _) = self.late_usage_paths(session_id)?;
            Ok(Self::load_late_usage_unlocked(&path)?
                .records
                .iter()
                .any(|record| record.settlement.is_some() && !record.diagnostic_only))
        })?
        .ok_or_else(Self::retired_session_write_error)
    }

    pub(crate) fn persist_legacy_usage_admitted(
        &self,
        session_id: &str,
        turn_id: &str,
        record: &crate::cost_status::RuntimeUsageRecord,
    ) -> io::Result<bool> {
        let (path, _) = self.late_usage_paths(session_id)?;
        self.persist_late_usage_record_admitted(
            &path,
            LateUsageRecord::captured(
                turn_id,
                &record.source_id,
                &record.usage.route,
                Some(&record.usage.usage),
                None,
                crate::cost_status::RuntimeUsageMissingReason::SuccessWithoutUsage,
            ),
        )
    }

    pub fn persist_late_runtime_usage(
        &self,
        session_id: &str,
        turn_id: &str,
        record: &crate::cost_status::RuntimeUsageRecord,
    ) -> io::Result<bool> {
        self.persist_late_usage_record(
            session_id,
            LateUsageRecord::captured(
                turn_id,
                &record.source_id,
                &record.usage.route,
                Some(&record.usage.usage),
                None,
                crate::cost_status::RuntimeUsageMissingReason::SuccessWithoutUsage,
            ),
        )
    }

    pub fn persist_late_runtime_drop(
        &self,
        session_id: &str,
        turn_id: &str,
        record: &crate::cost_status::RuntimeUsageDropRecord,
    ) -> io::Result<bool> {
        self.persist_late_usage_record(
            session_id,
            LateUsageRecord::captured(
                turn_id,
                &record.source_id,
                &record.route,
                None,
                None,
                record.reason,
            ),
        )
    }

    fn with_session_read_lock<T>(
        &self,
        session_id: &str,
        read: impl FnOnce(&Path) -> io::Result<T>,
    ) -> io::Result<T> {
        let (path, lock_path) = self.late_usage_paths(session_id)?;
        let lock_file = match open_private_read_file(&lock_path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                // Atomic replacement makes a copied ledger readable without
                // creating a lock. No writer can have published a tombstone
                // without first creating the stable lock.
                return read(&path);
            }
            Err(error) => return Err(error),
        };
        let lock = fd_lock::RwLock::new(lock_file);
        let _guard = lock.read()?;
        read(&path)
    }

    fn load_late_usage(&self, session_id: &str) -> io::Result<LateUsageLedger> {
        self.with_session_read_lock(session_id, |path| {
            if Self::late_usage_is_deleted(path)? {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    "session accounting was deleted",
                ));
            }
            Self::load_late_usage_unlocked(path)
        })
    }

    fn apply_late_usage_to_metadata(&self, metadata: &mut SessionMetadata) {
        let ledger = self.load_late_usage(&metadata.id);
        Self::apply_late_usage_result(metadata, ledger);
    }

    fn late_usage_unavailable_fingerprint(session_id: &str) -> String {
        crate::cost_status::usage_source_fingerprint(&format!(
            "late-usage-unavailable:{}",
            crate::cost_status::usage_source_fingerprint(session_id)
        ))
    }

    fn late_usage_overflow_fingerprint(session_id: &str) -> String {
        crate::cost_status::usage_source_fingerprint(&format!(
            "late-usage-overflow:{}",
            crate::cost_status::usage_source_fingerprint(session_id)
        ))
    }

    fn compact_usage_source_fingerprints_admitted(&self, metadata: &mut SessionMetadata) {
        if metadata.cost.usage_source_fingerprints.len()
            <= crate::cost_status::MAX_USAGE_SOURCE_FINGERPRINTS
        {
            return;
        }
        let late_path = match self.late_usage_paths(&metadata.id) {
            Ok((path, _)) => path,
            Err(_) => return,
        };
        let ledger = match Self::load_late_usage_unlocked(&late_path) {
            Ok(ledger) => ledger,
            Err(_) => return,
        };
        let mut pinned = std::collections::HashSet::with_capacity(
            ledger.records.len() + metadata.cost.accounted_usage_sources.len() + 2,
        );
        pinned.insert(Self::late_usage_unavailable_fingerprint(&metadata.id));
        pinned.insert(Self::late_usage_overflow_fingerprint(&metadata.id));
        for record in &ledger.records {
            pinned.insert(record.source_fingerprint.clone());
        }
        for key in metadata.cost.accounted_usage_sources.keys() {
            pinned.insert(key.clone());
        }
        metadata
            .cost
            .usage_source_fingerprints
            .compact_keeping_pinned(crate::cost_status::MAX_USAGE_SOURCE_FINGERPRINTS, |fp| {
                pinned.contains(fp)
            });
        metadata.cost.pinned_late_usage_fingerprints = pinned;
    }

    fn apply_late_usage_result(
        metadata: &mut SessionMetadata,
        ledger: io::Result<LateUsageLedger>,
    ) {
        let unavailable_fp = Self::late_usage_unavailable_fingerprint(&metadata.id);
        let overflow_fp = Self::late_usage_overflow_fingerprint(&metadata.id);
        metadata.cost.pinned_late_usage_fingerprints.clear();
        metadata
            .cost
            .pinned_late_usage_fingerprints
            .insert(unavailable_fp.clone());
        metadata
            .cost
            .pinned_late_usage_fingerprints
            .insert(overflow_fp.clone());
        let ledger = match ledger {
            Ok(ledger) => ledger,
            Err(_) => {
                // The transcript is independent of optional accounting data.
                // Keep a stable gap receipt even when this projection is later
                // saved; loading it again must not invent another missing call.
                if metadata
                    .cost
                    .usage_source_fingerprints
                    .insert(unavailable_fp)
                {
                    metadata.cost.unpriced_turns = metadata.cost.unpriced_turns.saturating_add(1);
                    metadata.cost.cny_unpriced_turns =
                        metadata.cost.cny_unpriced_turns.saturating_add(1);
                }
                metadata
                    .cost
                    .unpriced_reasons
                    .insert(LATE_USAGE_UNAVAILABLE_REASON.to_string());
                metadata
                    .cost
                    .cny_unpriced_reasons
                    .insert(LATE_USAGE_UNAVAILABLE_REASON.to_string());
                return;
            }
        };
        for mut record in ledger.records {
            metadata
                .cost
                .pinned_late_usage_fingerprints
                .insert(record.source_fingerprint.clone());
            if let Some(receipt) = record
                .decision
                .as_ref()
                .filter(|receipt| receipt.is_bounded())
            {
                metadata
                    .cost
                    .route_receipts
                    .insert(receipt.diagnostic_receipt());
            }
            if record.diagnostic_only {
                continue;
            }
            if record.settlement.is_some() {
                let mut source = crate::cost_status::RuntimeUsageRecord::legacy(
                    record.source_fingerprint.clone(),
                    crate::cost_status::EffectiveRouteUsage {
                        route: record.route.clone(),
                        usage: record.usage.clone().unwrap_or_default(),
                    },
                );
                source.settlement = record.settlement.clone();
                match metadata
                    .cost
                    .project_usage_record_by_key(&record.source_fingerprint, &source)
                {
                    Ok((old, new)) => {
                        metadata.total_tokens = metadata
                            .total_tokens
                            .saturating_sub(old)
                            .saturating_add(new)
                    }
                    Err(error) => {
                        tracing::warn!(%error, "saved usage projection skipped invalid entry");
                        metadata
                            .cost
                            .unpriced_reasons
                            .insert("usage_correction_unverified".into());
                        metadata
                            .cost
                            .cny_unpriced_reasons
                            .insert("usage_correction_unverified".into());
                    }
                }
                continue;
            }
            if record.usage.as_ref() == Some(&codewhale_models::Usage::default()) {
                record.usage = None;
            }
            let source_fingerprint = record.source_fingerprint.clone();
            let source = if let Some(usage) = record.usage.clone() {
                crate::cost_status::NativeUsageSource::capture(
                    source_fingerprint.clone(),
                    crate::cost_status::UsageSpendOwner::Auxiliary,
                )
                .prepare(
                    &record.route,
                    &usage,
                    crate::llm_client::ProviderUsageCoverage::Reported,
                    record.reason,
                )
            } else {
                crate::cost_status::RuntimeUsageDropRecord {
                    reason: record.reason,
                    source_id: source_fingerprint.clone(),
                    route: record.route.clone(),
                }
                .as_usage_record()
            };
            match metadata
                .cost
                .project_usage_record_by_key(&source_fingerprint, &source)
            {
                Ok((old, new)) => {
                    metadata.total_tokens = metadata
                        .total_tokens
                        .saturating_sub(old)
                        .saturating_add(new);
                }
                Err(error) => {
                    tracing::warn!(%error, "saved late usage projection skipped invalid entry");
                }
            }
        }
        if ledger.overflowed && metadata.cost.usage_source_fingerprints.insert(overflow_fp) {
            metadata.cost.unpriced_turns = metadata.cost.unpriced_turns.saturating_add(1);
            metadata.cost.cny_unpriced_turns = metadata.cost.cny_unpriced_turns.saturating_add(1);
            metadata
                .cost
                .unpriced_reasons
                .insert("late_usage_ledger_overflow".to_string());
            metadata
                .cost
                .cny_unpriced_reasons
                .insert("late_usage_ledger_overflow".to_string());
        }
    }

    /// Persist the bounded goal control state for one saved session.
    /// `None` is the canonical clear operation and is idempotent.
    pub fn save_session_goal(
        &self,
        session_id: &str,
        goal: Option<&SessionGoalState>,
    ) -> std::io::Result<()> {
        let path = self.validated_session_goal_path(session_id)?;
        let Some(goal) = goal else {
            if self.checked_existing_session_goals_dir()?.is_some() && path.exists() {
                fs::remove_file(&path)?;
                if let Some(parent) = path.parent() {
                    sync_directory(parent);
                }
            }
            return Ok(());
        };
        goal.validate()?;
        self.ensure_session_goals_dir()?;
        Self::checked_existing_session_goal_file(&path)?;
        let content = serde_json::to_string_pretty(goal)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        write_atomic(&path, content.as_bytes())
    }

    /// Load a saved session's durable goal, rejecting malformed or future
    /// records instead of silently starting a different objective.
    pub fn load_session_goal(&self, session_id: &str) -> std::io::Result<Option<SessionGoalState>> {
        let path = self.validated_session_goal_path(session_id)?;
        if self.checked_existing_session_goals_dir()?.is_none()
            || !Self::checked_existing_session_goal_file(&path)?
        {
            return Ok(None);
        }
        let file_len = fs::metadata(&path)?.len();
        if file_len > MAX_SESSION_GOAL_FILE_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "Session goal {} is {file_len} bytes; maximum is {MAX_SESSION_GOAL_FILE_BYTES}",
                    path.display()
                ),
            ));
        }
        let raw = fs::read_to_string(path)?;
        let goal: SessionGoalState = serde_json::from_str(&raw)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        goal.validate()?;
        Ok(Some(goal))
    }

    fn hydrate_recovered_runtime_binding(&self, session: &mut SavedSession) -> io::Result<()> {
        let persisted = self.load_session_write_metadata(&session.metadata.id)?;
        Self::prepare_session_write(session, &persisted, false)
    }

    fn resolve_runtime_binding(
        session: &mut SavedSession,
        persisted: Option<&SessionMetadata>,
    ) -> io::Result<()> {
        let Some(binding) = persisted.and_then(|metadata| metadata.runtime_store.as_ref()) else {
            return Ok(());
        };
        let Some(incoming) = session.metadata.runtime_store.as_ref() else {
            session.metadata.runtime_store = Some(binding.clone());
            return Ok(());
        };
        if incoming == binding {
            return Ok(());
        }
        let incoming_abandonable = incoming.is_missing_session_store().unwrap_or(false)
            || incoming.is_adoptable_empty_store().unwrap_or(false);
        if incoming_abandonable && binding.validate_existing_store().is_ok() {
            session.metadata.runtime_store = Some(binding.clone());
            return Ok(());
        }
        let persisted_abandonable = binding.is_missing_session_store().unwrap_or(false)
            || binding.is_adoptable_empty_store().unwrap_or(false);
        if !persisted_abandonable {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Session Runtime ownership changed; reopen the session before saving",
            ));
        }
        Ok(())
    }

    fn load_session_write_metadata(&self, id: &str) -> io::Result<SessionWriteMetadata> {
        let saved = match self.load_session_metadata_by_id_raw(id) {
            Ok(metadata) => Some(metadata),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(error),
        };
        let checkpoint = match Self::load_checkpoint_metadata(&self.validated_checkpoint_path(id)?)
        {
            Ok(metadata) => Some(self.validate_metadata_id(id, metadata)?),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(error),
        };
        Ok(SessionWriteMetadata { saved, checkpoint })
    }

    fn prepare_session_write(
        session: &mut SavedSession,
        persisted: &SessionWriteMetadata,
        preserve_lifecycle: bool,
    ) -> io::Result<()> {
        if !session.metadata.cost.accounted_usage_sources.is_empty() {
            session.schema_version = session.schema_version.max(CURRENT_SESSION_SCHEMA_VERSION);
        }
        for metadata in persisted.saved.iter().chain(persisted.checkpoint.iter()) {
            Self::resolve_runtime_binding(session, Some(metadata))?;
        }
        if preserve_lifecycle
            && let Some(metadata) = persisted.saved.as_ref().or(persisted.checkpoint.as_ref())
        {
            Self::preserve_lifecycle(&mut session.metadata, metadata);
        }
        Ok(())
    }

    fn preserve_lifecycle(metadata: &mut SessionMetadata, persisted: &SessionMetadata) {
        if persisted.title_is_custom
            || persisted.title != DEFAULT_SESSION_TITLE
            || persisted.message_count != 0
        {
            metadata.title.clone_from(&persisted.title);
        }
        metadata.title_is_custom = persisted.title_is_custom;
        metadata.archived = persisted.archived;
        metadata.created_at = persisted.created_at;
        if metadata.exec_route_binding.is_none()
            && let Some(binding) = persisted.exec_route_binding.as_ref()
        {
            metadata.exec_route_binding = Some(
                if metadata.model_provider == persisted.model_provider
                    && metadata.model_provider_id == persisted.model_provider_id
                {
                    binding.clone()
                } else {
                    crate::route_receipt::ExecRouteBinding::default()
                },
            );
        }
        metadata
            .parent_session_id
            .clone_from(&persisted.parent_session_id);
        metadata.forked_from_message_count = persisted.forked_from_message_count;
    }

    pub(crate) fn capture_session_write_source(&self, id: &str) -> io::Result<SessionWriteReceipt> {
        self.with_session_write_admission(id, || self.observe_session_admitted(id))?
            .map(SessionWriteReceipt::observed)
            .ok_or_else(Self::retired_session_write_error)
    }

    pub fn expect_absent_session(&self, id: &str) -> io::Result<SessionWriteReceipt> {
        let id = self.validated_session_id(id)?.to_string();
        Ok(SessionWriteReceipt::observed(SessionObservation {
            sessions_dir: self.sessions_dir.clone(),
            session_id: id,
            document_sha256: None,
            checkpoint_sha256: None,
        }))
    }

    fn hash_session_record(path: &Path) -> io::Result<Option<String>> {
        use sha2::{Digest, Sha256};
        use std::io::Read;
        let mut file = match open_private_read_file(path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                if path
                    .parent()
                    .is_some_and(|parent| parent.exists() && !parent.is_dir())
                {
                    return Err(io::Error::new(
                        io::ErrorKind::NotADirectory,
                        format!(
                            "private sidecar parent {} is not a directory",
                            path.parent().unwrap_or(path).display()
                        ),
                    ));
                }
                return Ok(None);
            }
            Err(error) => return Err(error),
        };
        let mut digest = Sha256::new();
        let mut buffer = [0_u8; 64 * 1024];
        loop {
            let count = file.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            digest.update(&buffer[..count]);
        }
        Ok(Some(codewhale_runtime::hashing::hex_bytes(
            digest.finalize(),
        )))
    }

    fn observe_session_admitted(&self, id: &str) -> io::Result<SessionObservation> {
        self.load_session_write_metadata(id)?;
        Ok(SessionObservation {
            sessions_dir: self.sessions_dir.clone(),
            session_id: self.validated_session_id(id)?.to_string(),
            document_sha256: Self::hash_session_record(&self.validated_session_path(id)?)?,
            checkpoint_sha256: Self::hash_session_record(&self.validated_checkpoint_path(id)?)?,
        })
    }

    fn validate_unadmitted_read(
        &self,
        id: &str,
        path: &Path,
        expected_sha256: &str,
        admission_held: bool,
    ) -> io::Result<bool> {
        let verify = || {
            if Self::hash_session_record(path)?.as_deref() != Some(expected_sha256) {
                return Err(io::Error::new(
                    io::ErrorKind::ResourceBusy,
                    "session record changed during recovery read; reopen it",
                ));
            }
            Ok(true)
        };
        if admission_held {
            return verify();
        }
        let mut entered = false;
        let observed = self.with_session_read_lock(id, |late_path| {
            entered = true;
            if Self::late_usage_is_deleted(late_path).unwrap_or(false) {
                return Ok(false);
            }
            verify()
        });
        match observed {
            Err(_) if !entered => {
                if self
                    .late_usage_paths(id)
                    .ok()
                    .and_then(|(late_path, _)| Self::late_usage_is_deleted(&late_path).ok())
                    == Some(true)
                {
                    return Ok(false);
                }
                verify()
            }
            result => result,
        }
    }

    fn validate_publication_admitted(
        &self,
        session: &SavedSession,
        receipt: &SessionWriteReceipt,
    ) -> io::Result<SessionPublicationBase> {
        let expected = receipt.expected()?;
        if expected.observation.sessions_dir != self.sessions_dir
            || expected.observation.session_id != session.metadata.id
            || expected.observation != self.observe_session_admitted(&session.metadata.id)?
        {
            return Err(io::Error::new(
                io::ErrorKind::ResourceBusy,
                "session document or checkpoint changed after its captured source; source retained",
            ));
        }
        Ok(expected)
    }

    fn validate_checkpoint_authority(base: &SessionPublicationBase) -> io::Result<()> {
        if let Some(hash) = base.observation.checkpoint_sha256.as_ref()
            && base
                .checkpoint
                .as_ref()
                .is_none_or(|checkpoint| &checkpoint.sha256 != hash)
        {
            return Err(io::Error::new(
                io::ErrorKind::ResourceBusy,
                "checkpoint has no native owning publication receipt; recover it explicitly before automatic publication",
            ));
        }
        Ok(())
    }

    fn publication_receipt(
        session: &SavedSession,
    ) -> io::Result<crate::core::events::SessionCheckpointReceipt> {
        Ok(crate::core::events::SessionCheckpointReceipt {
            persisted_sha256: crate::core::events::SessionCheckpointRequest::prefix_hash(
                &session.messages,
            )
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?,
            messages_len: session.messages.len(),
            projection: crate::core::events::SessionCheckpointProjection::Exact,
        })
    }

    pub fn publish_session(&self, session: &SavedSession) -> io::Result<SessionPublication> {
        self.publish_session_inner(session.clone(), JournalPrune::Keep, false)
    }

    pub fn publish_session_preserving_lifecycle(
        &self,
        session: &SavedSession,
    ) -> io::Result<SessionPublication> {
        self.publish_session_inner(session.clone(), JournalPrune::Keep, true)
    }

    pub fn publish_session_bounded(&self, session: SavedSession) -> io::Result<SessionPublication> {
        self.publish_session_inner(session, JournalPrune::Excess, true)
    }

    fn publish_session_inner(
        &self,
        mut session: SavedSession,
        prune: JournalPrune,
        preserve_lifecycle: bool,
    ) -> io::Result<SessionPublication> {
        let receipt = session
            .write_receipt
            .clone()
            .filter(|receipt| receipt.owner().is_some())
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "session publication lacks a captured native producer",
                )
            })?;
        let id = session.metadata.id.clone();
        let exec_mode = session.metadata.mode.as_deref() == Some("exec");
        let result = self
            .with_session_write_admission(&id, || {
                let base = self.validate_publication_admitted(&session, &receipt)?;
                let persisted = self.load_session_write_metadata(&id)?;
                session.make_storage_compatible();
                let checkpoint_receipt = Self::publication_receipt(&session)?;
                let metadata =
                    self.write_session_admitted(session, prune, preserve_lifecycle, &persisted)?;
                Ok(SessionPublication {
                    path: self.validated_session_path(&id)?,
                    metadata,
                    observation: self.observe_session_admitted(&id)?,
                    checkpoint_receipt,
                    checkpoint: base.checkpoint,
                })
            })
            .and_then(|result| result.ok_or_else(Self::retired_session_write_error));
        receipt.finish(&result);
        if result.is_ok()
            && let Err(error) = self.cleanup_old_sessions_for_mode(None, Some(exec_mode))
        {
            tracing::warn!(session_id = %id, %error, "session published but retention could not be inspected");
        }
        result
    }

    pub fn publish_checkpoint_owned(
        &self,
        mut session: SavedSession,
    ) -> io::Result<SessionPublication> {
        let receipt = session
            .write_receipt
            .clone()
            .filter(|receipt| receipt.owner().is_some())
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "checkpoint lacks a captured native producer",
                )
            })?;
        let id = session.metadata.id.clone();
        let result = self
            .with_session_write_admission(&id, || {
                let base = self.validate_publication_admitted(&session, &receipt)?;
                Self::validate_checkpoint_authority(&base)?;
                let persisted = self.load_session_write_metadata(&id)?;
                Self::prepare_session_write(&mut session, &persisted, true)?;
                let session_path = self.validated_session_path(&id)?;
                self.archive_before_first_graph_write(&session, &session_path)?;
                fs::create_dir_all(self.checkpoints_dir())?;
                let path = self.validated_checkpoint_path(&id)?;
                let already_persisted = path.exists() || session_path.exists();
                self.hydrate_approval_receipts(&mut session)?;
                session.make_storage_compatible();
                self.compact_usage_source_fingerprints_admitted(&mut session.metadata);
                session.metadata.publication_id = receipt.publication_id();
                let checkpoint_receipt = Self::publication_receipt(&session)?;
                let metadata = session.metadata.clone();
                let content = serialize_saved_session(session)?;
                write_atomic(&path, content.as_bytes())?;
                self.stamp_session_boot_owner_for_new_record(&id, already_persisted);
                let observation = self.observe_session_admitted(&id)?;
                let checkpoint =
                    observation
                        .checkpoint_sha256
                        .clone()
                        .map(|sha256| NativeCheckpointAuthority {
                            sha256,
                            owner: receipt
                                .owner()
                                .expect("validated native checkpoint producer"),
                        });
                Ok(SessionPublication {
                    path,
                    metadata,
                    observation,
                    checkpoint_receipt,
                    checkpoint,
                })
            })
            .and_then(|result| result.ok_or_else(Self::retired_session_write_error));
        receipt.finish(&result);
        result
    }

    pub fn publish_completed_session(
        &self,
        mut session: SavedSession,
    ) -> io::Result<(SessionPublication, io::Result<()>)> {
        let receipt = session
            .write_receipt
            .clone()
            .filter(|receipt| {
                matches!(
                    receipt.owner(),
                    Some(SessionWriteOwner::Engine(_) | SessionWriteOwner::Control(_))
                )
            })
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "completion lacks a captured terminal or control owner",
                )
            })?;
        let id = session.metadata.id.clone();
        let exec_mode = session.metadata.mode.as_deref() == Some("exec");
        let result = self
            .with_session_write_admission(&id, || {
                let base = self.validate_publication_admitted(&session, &receipt)?;
                Self::validate_checkpoint_authority(&base)?;
                if let Some(checkpoint) = base.checkpoint.as_ref() {
                    let owner = receipt
                        .owner()
                        .expect("validated native completion producer");
                    if !matches!(owner, SessionWriteOwner::Control(_))
                        && !owner.same_execution(&checkpoint.owner)
                        && receipt
                            .checkpoint_predecessor()
                            .as_ref()
                            .is_none_or(|predecessor| !owner.same_execution(predecessor))
                    {
                        return Err(io::Error::new(
                            io::ErrorKind::ResourceBusy,
                            "completion does not own its captured checkpoint predecessor",
                        ));
                    }
                }
                let persisted = self.load_session_write_metadata(&id)?;
                session.make_storage_compatible();
                let checkpoint_receipt = Self::publication_receipt(&session)?;
                let metadata =
                    self.write_session_admitted(session, JournalPrune::Excess, true, &persisted)?;
                let mut observation = self.observe_session_admitted(&id)?;
                let clear = self.clear_session_checkpoint_admitted(&id);
                if clear.is_ok() {
                    observation.checkpoint_sha256 = None;
                }
                Ok((
                    SessionPublication {
                        path: self.validated_session_path(&id)?,
                        metadata,
                        observation,
                        checkpoint_receipt,
                        checkpoint: if clear.is_ok() { None } else { base.checkpoint },
                    },
                    clear,
                ))
            })
            .and_then(|result| result.ok_or_else(Self::retired_session_write_error));
        receipt.finish(
            &result
                .as_ref()
                .map(|(publication, _)| publication.clone())
                .map_err(|error| io::Error::new(error.kind(), error.to_string())),
        );
        if result.is_ok()
            && let Err(error) = self.cleanup_old_sessions_for_mode(None, Some(exec_mode))
        {
            tracing::warn!(session_id = %id, %error, "completion published but retention could not be inspected");
        }
        result
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn save_session(&self, session: &SavedSession) -> std::io::Result<PathBuf> {
        self.save_session_owned(session.clone())
    }

    /// Save a session to disk, consuming it.
    #[cfg(any(test, feature = "test-support"))]
    pub fn save_session_owned(&self, session: SavedSession) -> std::io::Result<PathBuf> {
        self.save_session_inner(session, JournalPrune::Keep, false)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn save_session_bounded(&self, session: SavedSession) -> std::io::Result<PathBuf> {
        self.save_session_inner(session, JournalPrune::Excess, true)
    }

    /// Make a saved document whose file exceeds the full-history transport
    /// bound readable under it. The bound counts what a canonical handoff
    /// carries: compact JSON without the journal-derived `messages` copy
    /// ([`SavedSession::transport_form`]). Every off-branch journal entry is
    /// projected into the journal archive sidecar (the same durable step the
    /// autosave prune uses) and, only when the whole projected document is
    /// still over `limit`, ended non-durable unpinned Work Graph operations
    /// beyond the newest `ENDED_OPERATION_CAP` are dropped too. Then, in
    /// order: when the whole projected document fits, it is written; when the
    /// carried form already fits as loaded, nothing is written; when the
    /// projected carried form fits, the projection is written; otherwise
    /// nothing is archived or rewritten and the projected carried size is
    /// returned with whether that projection pruned ended operations. The
    /// active branch and durable or pinned operations are never touched.
    /// Known limits: a file left over `limit` is parsed whole on every bounded
    /// read, and readers that bound the whole document (Runtime API history,
    /// native fork, import merge) can see that write and still refuse.
    fn compact_oversized_session(&self, id: &str, limit: u64) -> io::Result<Option<(u64, bool)>> {
        let size = |session: &SavedSession| -> io::Result<u64> {
            serde_json::to_vec(session)
                .map(|bytes| bytes.len() as u64)
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
        };
        let project = |session: &SavedSession| -> io::Result<(u64, u64)> {
            let mut projected = session.clone();
            if let Some(journal) = projected.journal.as_mut() {
                let off_branch: std::collections::HashSet<String> =
                    journal.prune_plan(0, 0).into_iter().collect();
                journal
                    .remove_entries(&off_branch)
                    .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
                projected.leaf_id = journal.leaf_id.clone();
            }
            self.hydrate_recovered_runtime_binding(&mut projected)?;
            self.hydrate_approval_receipts(&mut projected)?;
            if let Some(journal) = projected.journal.as_ref() {
                validate_saved_journal(journal)?;
            }
            projected.make_storage_compatible();
            Ok((size(&projected)?, size(&projected.transport_form())?))
        };
        let mut session = self.load_session_snapshot_with_limit(id, None, false)?;
        session.capture_publication(SessionWriteOwner::control())?;
        let loaded = size(&session.transport_form())?;
        let (mut whole, mut carried) = project(&session)?;
        let mut pruned_operations = false;
        let session_id = session.metadata.id.clone();
        if whole > limit
            && let Some(graph) = session
                .work_state
                .as_mut()
                .and_then(|state| state.graph.as_mut())
            && crate::work_graph::evictable_operations(graph).len()
                > crate::work_graph::ENDED_OPERATION_CAP
        {
            match crate::work_graph::apply(
                graph,
                crate::work_graph::WorkGraphChange::PruneEndedOperations {
                    keep: crate::work_graph::ENDED_OPERATION_CAP,
                },
                crate::work_graph::ChangeCtx {
                    session_id: session_id.clone(),
                    now: Utc::now().timestamp_millis(),
                    idempotency_key: None,
                },
            ) {
                Ok((next, _)) => {
                    *graph = next;
                    pruned_operations = true;
                    (whole, carried) = project(&session)?;
                }
                Err(report) => tracing::warn!(
                    %session_id,
                    %report,
                    "ended-operation prune refused; keeping the full Work Graph"
                ),
            }
        }
        if whole > limit && loaded <= limit {
            return Ok(None);
        }
        if whole > limit && carried > limit {
            return Ok(Some((carried, pruned_operations)));
        }
        self.publish_session_inner(session, JournalPrune::AllOffBranch, true)?;
        Ok(None)
    }

    pub fn trim_session_for_transport(
        &self,
        id_or_prefix: &str,
        target_bytes: u64,
        apply: bool,
    ) -> io::Result<SessionTrimReport> {
        let max_bytes = codewhale_protocol::MAX_CANONICAL_HISTORY_BYTES as u64;
        if !(MIN_SESSION_TRIM_TARGET_BYTES..=max_bytes).contains(&target_bytes) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "trim target must be between {:.1} MiB and {:.1} MiB",
                    MIN_SESSION_TRIM_TARGET_BYTES as f64 / 1_048_576.0,
                    max_bytes as f64 / 1_048_576.0,
                ),
            ));
        }
        let session_id = self.resolve_trim_session_id(id_or_prefix)?;
        let path = self.validated_session_path(&session_id)?;

        if !apply {
            let file_bytes = open_private_read_file(&path)?.metadata()?.len();
            let session = self.load_session_snapshot_with_limit(&session_id, None, false)?;
            let plan = self.plan_session_trim(&session, file_bytes, target_bytes)?;
            let session_is_live = self.is_session_live_anywhere(&session_id);
            return Ok(SessionTrimReport {
                session_id,
                applied: false,
                target_bytes,
                before_file_bytes: file_bytes,
                before_carried_bytes: plan.before_carried_bytes,
                after_file_bytes: plan.after_file_bytes,
                after_carried_bytes: plan.after_carried_bytes,
                before_journal_entries: plan.before_journal_entries,
                after_journal_entries: plan.after_journal_entries,
                before_active_entries: plan.before_active_entries,
                after_active_entries: plan.after_active_entries,
                archived_off_branch_entries: plan.archived_off_branch_entries,
                archived_active_entries: plan.archived_active_entries,
                pruned_ended_operations: plan.pruned_ended_operations,
                archive_path: None,
                session_is_live,
            });
        }

        let _lease = self.reserve_session_for_external_write(&session_id)?;
        self.promote_interrupted_checkpoint(&session_id, None)?;
        let report = self
            .with_session_write_admission(&session_id, || {
                let file_bytes = open_private_read_file(&path)?.metadata()?.len();
                let session = self.load_session_snapshot_with_limit(&session_id, None, true)?;
                let plan = self.plan_session_trim(&session, file_bytes, target_bytes)?;
                if plan.entries_to_archive.is_empty() && !plan.pruned_ended_operations {
                    return Ok(SessionTrimReport {
                        session_id: session_id.clone(),
                        applied: false,
                        target_bytes,
                        before_file_bytes: file_bytes,
                        before_carried_bytes: plan.before_carried_bytes,
                        after_file_bytes: file_bytes,
                        after_carried_bytes: plan.before_carried_bytes,
                        before_journal_entries: plan.before_journal_entries,
                        after_journal_entries: plan.before_journal_entries,
                        before_active_entries: plan.before_active_entries,
                        after_active_entries: plan.before_active_entries,
                        archived_off_branch_entries: 0,
                        archived_active_entries: 0,
                        pruned_ended_operations: false,
                        archive_path: None,
                        session_is_live: false,
                    });
                }
                let archive_path = if !plan.entries_to_archive.is_empty() {
                    let already = self.load_journal_archive_ids(&session_id)?;
                    let fresh: Vec<&SessionEntry> = plan
                        .entries_to_archive
                        .iter()
                        .filter(|entry| !already.contains(&entry.id))
                        .collect();
                    self.append_journal_archive(&session_id, &fresh)?;
                    let hot_path = journal_archive_path(&self.sessions_dir, &session_id)?;
                    let reported_path = if hot_path.exists() {
                        hot_path
                    } else {
                        list_journal_archive_segments(&self.sessions_dir, &session_id)?
                            .into_iter()
                            .last()
                            .map_or(hot_path, |(_, segment)| segment)
                    };
                    Some(reported_path)
                } else {
                    None
                };
                let persisted = self.load_session_write_metadata(&session_id)?;
                self.write_session_admitted(plan.candidate, JournalPrune::Keep, true, &persisted)?;
                let after_file_bytes = open_private_read_file(&path)?.metadata()?.len();
                Ok(SessionTrimReport {
                    session_id: session_id.clone(),
                    applied: true,
                    target_bytes,
                    before_file_bytes: file_bytes,
                    before_carried_bytes: plan.before_carried_bytes,
                    after_file_bytes,
                    after_carried_bytes: plan.after_carried_bytes,
                    before_journal_entries: plan.before_journal_entries,
                    after_journal_entries: plan.after_journal_entries,
                    before_active_entries: plan.before_active_entries,
                    after_active_entries: plan.after_active_entries,
                    archived_off_branch_entries: plan.archived_off_branch_entries,
                    archived_active_entries: plan.archived_active_entries,
                    pruned_ended_operations: plan.pruned_ended_operations,
                    archive_path,
                    session_is_live: false,
                })
            })?
            .ok_or_else(Self::retired_session_write_error)?;
        if report.applied {
            self.load_session_snapshot_bounded(
                &session_id,
                codewhale_protocol::MAX_CANONICAL_HISTORY_BYTES,
            )?;
        }
        Ok(report)
    }

    fn resolve_trim_session_id(&self, id_or_prefix: &str) -> io::Result<String> {
        let trimmed = id_or_prefix.trim();
        if trimmed.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "session id must not be empty",
            ));
        }
        if let Ok(path) = self.validated_session_path(trimmed) {
            match open_private_read_file(&path) {
                Ok(_) => return Ok(trimmed.to_string()),
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
        }
        self.resolve_session_id_prefix(trimmed)
    }

    fn plan_session_trim(
        &self,
        session: &SavedSession,
        file_bytes: u64,
        target_bytes: u64,
    ) -> io::Result<SessionTrimPlan> {
        let size = |doc: &SavedSession| -> io::Result<u64> {
            serde_json::to_vec(doc)
                .map(|bytes| bytes.len() as u64)
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
        };
        let session_id = session.metadata.id.clone();
        let before_carried_bytes = size(&session.transport_form())?;
        let mut candidate = session.clone();
        candidate.ensure_journal();
        candidate.make_storage_compatible();
        self.hydrate_recovered_runtime_binding(&mut candidate)?;
        self.hydrate_approval_receipts(&mut candidate)?;
        candidate.metadata.publication_id = Some(Uuid::new_v4().to_string());

        let before_journal_entries = candidate.journal.as_ref().map_or(0, SessionJournal::len);
        let before_active_entries = candidate
            .journal
            .as_ref()
            .map_or(0, |journal| journal.root_to_leaf().len());

        if before_carried_bytes <= target_bytes {
            return Ok(SessionTrimPlan {
                candidate,
                entries_to_archive: Vec::new(),
                before_carried_bytes,
                after_file_bytes: file_bytes,
                after_carried_bytes: before_carried_bytes,
                before_journal_entries,
                after_journal_entries: before_journal_entries,
                before_active_entries,
                after_active_entries: before_active_entries,
                archived_off_branch_entries: 0,
                archived_active_entries: 0,
                pruned_ended_operations: false,
            });
        }

        let mut entries_to_archive = Vec::new();
        let mut archived_off_branch_entries = 0usize;
        if let Some(journal) = candidate.journal.as_mut() {
            let off_branch_ids: std::collections::HashSet<String> =
                journal.prune_plan(0, 0).into_iter().collect();
            if !off_branch_ids.is_empty() {
                for entry in &journal.entries {
                    if off_branch_ids.contains(&entry.id) {
                        entries_to_archive.push(entry.clone());
                    }
                }
                archived_off_branch_entries = journal
                    .remove_entries(&off_branch_ids)
                    .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
                candidate.leaf_id = journal.leaf_id.clone();
            }
        }

        let mut pruned_ended_operations = false;
        let mut carried = size(&candidate.transport_form())?;
        if carried > target_bytes
            && let Some(graph) = candidate
                .work_state
                .as_mut()
                .and_then(|state| state.graph.as_mut())
            && crate::work_graph::evictable_operations(graph).len()
                > crate::work_graph::ENDED_OPERATION_CAP
        {
            match crate::work_graph::apply(
                graph,
                crate::work_graph::WorkGraphChange::PruneEndedOperations {
                    keep: crate::work_graph::ENDED_OPERATION_CAP,
                },
                crate::work_graph::ChangeCtx {
                    session_id: session_id.clone(),
                    now: Utc::now().timestamp_millis(),
                    idempotency_key: None,
                },
            ) {
                Ok((next, _)) => {
                    *graph = next;
                    pruned_ended_operations = true;
                    carried = size(&candidate.transport_form())?;
                }
                Err(report) => tracing::warn!(
                    %session_id,
                    %report,
                    "ended-operation prune refused during trim; keeping the full Work Graph"
                ),
            }
        }

        let mut archived_active_entries = 0usize;
        if carried > target_bytes {
            let active_ids: Vec<String> = candidate
                .journal
                .as_ref()
                .map(|journal| {
                    journal
                        .root_to_leaf()
                        .into_iter()
                        .map(|entry| entry.id.clone())
                        .collect()
                })
                .unwrap_or_default();
            let active_len = active_ids.len();
            if active_len <= 1 {
                let mib = |bytes: u64| bytes as f64 / 1_048_576.0;
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!(
                        "cannot trim session {session_id} to {:.1} MiB: the session has {active_len} active entries and still carries {:.1} MiB. Run `codewhale sessions export {session_id}` to preserve a full archive",
                        mib(target_bytes),
                        mib(carried),
                    ),
                ));
            }
            let (min_tail, _) =
                Self::apply_active_trim_cut(&candidate, &active_ids, active_len - 1)?;
            let min_tail_carried = size(&min_tail.transport_form())?;
            if min_tail_carried > target_bytes {
                let mib = |bytes: u64| bytes as f64 / 1_048_576.0;
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!(
                        "cannot trim session {session_id} to {:.1} MiB: even keeping only the final entry still carries {:.1} MiB (metadata and work state cannot be dropped). Run `codewhale sessions export {session_id}` to preserve a full archive",
                        mib(target_bytes),
                        mib(min_tail_carried),
                    ),
                ));
            }

            let mut lo = 1usize;
            let mut hi = active_len - 1;
            while lo < hi {
                let mid = lo + (hi - lo) / 2;
                let (probe, _) = Self::apply_active_trim_cut(&candidate, &active_ids, mid)?;
                if size(&probe.transport_form())? <= target_bytes {
                    hi = mid;
                } else {
                    lo = mid + 1;
                }
            }
            let min_k = lo;
            let remaining = active_len - min_k;
            let max_turn_align = (min_k + remaining / 2).min(active_len - 1);
            let cut_k = {
                let journal = candidate.journal.as_ref().expect("journal ensured");
                let by_id = journal.index();
                (min_k..=max_turn_align)
                    .find(|&idx| {
                        by_id
                            .get(active_ids[idx].as_str())
                            .is_some_and(|entry| Self::is_turn_start_entry(entry))
                    })
                    .or_else(|| {
                        (min_k..active_len).find(|&idx| {
                            by_id
                                .get(active_ids[idx].as_str())
                                .is_some_and(|entry| !Self::is_tool_result_entry(entry))
                        })
                    })
                    .unwrap_or(min_k)
            };

            let (trimmed, archived_active) =
                Self::apply_active_trim_cut(&candidate, &active_ids, cut_k)?;
            archived_active_entries = archived_active.len();
            entries_to_archive.extend(archived_active);
            candidate = trimmed;
            carried = size(&candidate.transport_form())?;
        }

        if let Some(journal) = candidate.journal.as_ref() {
            validate_saved_journal(journal)?;
        }
        let after_journal_entries = candidate.journal.as_ref().map_or(0, SessionJournal::len);
        let after_active_entries = candidate
            .journal
            .as_ref()
            .map_or(0, |journal| journal.root_to_leaf().len());
        let after_file_bytes = size(&candidate)?;

        Ok(SessionTrimPlan {
            candidate,
            entries_to_archive,
            before_carried_bytes,
            after_file_bytes,
            after_carried_bytes: carried,
            before_journal_entries,
            after_journal_entries,
            before_active_entries,
            after_active_entries,
            archived_off_branch_entries,
            archived_active_entries,
            pruned_ended_operations,
        })
    }

    fn apply_active_trim_cut(
        base: &SavedSession,
        active_ids: &[String],
        cut_k: usize,
    ) -> io::Result<(SavedSession, Vec<SessionEntry>)> {
        let mut candidate = base.clone();
        let journal = candidate
            .journal
            .as_mut()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "session journal missing"))?;
        let drop_ids: std::collections::HashSet<&str> =
            active_ids[..cut_k].iter().map(String::as_str).collect();
        let new_root_id = active_ids[cut_k].as_str();
        let mut archived = Vec::with_capacity(cut_k);
        let mut kept = Vec::with_capacity(journal.entries.len().saturating_sub(cut_k));
        for mut entry in std::mem::take(&mut journal.entries) {
            if drop_ids.contains(entry.id.as_str()) {
                archived.push(entry);
            } else {
                if entry.id == new_root_id {
                    entry.parent_id = None;
                }
                kept.push(entry);
            }
        }
        journal.entries = kept;
        validate_saved_journal(journal)?;
        let before_messages = base.messages.len();
        candidate.leaf_id = journal.leaf_id.clone();
        candidate.messages = journal.to_messages();
        let dropped_messages = before_messages.saturating_sub(candidate.messages.len());
        candidate.turn_outcomes.retain_mut(|outcome| {
            if outcome.after_message_count < dropped_messages {
                false
            } else {
                outcome.after_message_count -= dropped_messages;
                true
            }
        });
        candidate.metadata.message_count = candidate.messages.len();
        Ok((candidate, archived))
    }

    fn is_tool_result_entry(entry: &SessionEntry) -> bool {
        matches!(
            entry.kind.as_ref(),
            SessionEntryKind::Message { message }
                if message.content.iter().any(|block| {
                    matches!(
                        block,
                        ContentBlock::ToolResult { .. }
                            | ContentBlock::ToolSearchToolResult { .. }
                            | ContentBlock::CodeExecutionToolResult { .. }
                            | ContentBlock::WebSearchToolResult { .. }
                            | ContentBlock::WebFetchToolResult { .. }
                    )
                })
        )
    }

    fn is_turn_start_entry(entry: &SessionEntry) -> bool {
        match entry.kind.as_ref() {
            SessionEntryKind::User { .. }
            | SessionEntryKind::Compaction { .. }
            | SessionEntryKind::BranchSummary { .. }
            | SessionEntryKind::System { .. } => true,
            SessionEntryKind::Message { message } => {
                message.role == codewhale_models::Role::User && !Self::is_tool_result_entry(entry)
            }
            SessionEntryKind::Assistant { .. } => false,
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    fn save_session_inner(
        &self,
        session: SavedSession,
        prune: JournalPrune,
        preserve_lifecycle: bool,
    ) -> io::Result<PathBuf> {
        let session_id = session.metadata.id.clone();
        let exec_mode = session.metadata.mode.as_deref() == Some("exec");
        let path = self.validated_session_path(&session_id)?;
        self.with_session_write_admission(&session_id, || {
            let persisted = self.load_session_write_metadata(&session_id)?;
            self.write_session_admitted(session, prune, preserve_lifecycle, &persisted)
        })?
        .ok_or_else(Self::retired_session_write_error)?;
        self.cleanup_old_sessions_for_mode(None, Some(exec_mode))?;
        Ok(path)
    }

    fn write_session_admitted(
        &self,
        mut session: SavedSession,
        prune: JournalPrune,
        preserve_lifecycle: bool,
        persisted: &SessionWriteMetadata,
    ) -> io::Result<SessionMetadata> {
        let session_id = session.metadata.id.clone();
        let path = self.validated_session_path(&session_id)?;
        Self::prepare_session_write(&mut session, persisted, preserve_lifecycle)?;
        let already_persisted =
            path.exists() || self.validated_checkpoint_path(&session_id)?.exists();
        self.archive_before_first_graph_write(&session, &path)?;
        let archived = match prune {
            JournalPrune::Keep => Vec::new(),
            JournalPrune::Excess => {
                let (threshold, retained) = if fs::symlink_metadata(&path).is_ok_and(|meta| {
                    meta.len() > codewhale_protocol::MAX_CANONICAL_HISTORY_BYTES as u64
                }) {
                    (0, 0)
                } else {
                    (JOURNAL_PRUNE_DEAD_THRESHOLD, JOURNAL_RETAINED_DEAD_ENTRIES)
                };
                self.archive_dead_journal_entries(&mut session, threshold, retained)
                    .unwrap_or_else(|error| {
                        tracing::warn!(%session_id, %error, "journal archive step failed; keeping the full journal");
                        Vec::new()
                    })
            }
            JournalPrune::AllOffBranch => self.archive_dead_journal_entries(&mut session, 0, 0)?,
        };
        self.hydrate_approval_receipts(&mut session)?;
        self.compact_usage_source_fingerprints_admitted(&mut session.metadata);
        session.metadata.publication_id = Some(
            session
                .write_receipt
                .as_ref()
                .and_then(SessionWriteReceipt::publication_id)
                .unwrap_or_else(|| Uuid::new_v4().to_string()),
        );
        let metadata = session.metadata.clone();
        let content = serialize_saved_session(session)?;
        write_atomic(&path, content.as_bytes())?;
        self.stamp_session_boot_owner_for_new_record(&session_id, already_persisted);
        if !archived.is_empty() {
            archived_journal_ids()
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .entry(session_id)
                .or_default()
                .extend(archived);
        }
        Ok(metadata)
    }

    fn mutate_session_lifecycle(
        &self,
        id: &str,
        mutator: SessionMutator,
        mutate: impl FnOnce(&mut SessionMetadata) -> bool,
    ) -> io::Result<SessionMetadata> {
        let _lease = (mutator == SessionMutator::External)
            .then(|| self.reserve_session_for_external_write(id))
            .transpose()?;
        let (metadata, changed) = self
            .with_session_write_admission(id, || {
                let persisted = self.load_session_write_metadata(id)?;
                let before = self.observe_session_admitted(id)?;
                let mut session = self.load_session_snapshot_with_limit(id, None, true)?;
                repair_recovered_session(&mut session);
                if !mutate(&mut session.metadata) {
                    session.metadata.native_mutation_observation = Some(NativeSessionMutation {
                        before: before.clone(),
                        after: before,
                    });
                    return Ok((session.metadata, false));
                }
                let mut metadata =
                    self.write_session_admitted(session, JournalPrune::Keep, false, &persisted)?;
                metadata.native_mutation_observation = Some(NativeSessionMutation {
                    before,
                    after: self.observe_session_admitted(id)?,
                });
                Ok((metadata, true))
            })?
            .ok_or_else(Self::retired_session_write_error)?;
        if changed {
            self.cleanup_old_sessions_for_mode(
                None,
                Some(metadata.mode.as_deref() == Some("exec")),
            )?;
        }
        Ok(metadata)
    }

    /// Save a crash-recovery checkpoint for in-flight turns.
    ///
    /// Checkpoints are keyed per session (`checkpoints/<session_id>.json`) so
    /// concurrent sessions never overwrite each other's crash-recovery state.
    #[cfg(any(test, feature = "test-support"))]
    pub fn save_checkpoint(&self, session: &SavedSession) -> std::io::Result<PathBuf> {
        self.save_checkpoint_owned(session.clone())
    }

    /// Save a crash-recovery checkpoint, consuming the session.
    #[cfg(any(test, feature = "test-support"))]
    pub fn save_checkpoint_owned(&self, session: SavedSession) -> std::io::Result<PathBuf> {
        let session_id = session.metadata.id.clone();
        let path = self.validated_checkpoint_path(&session_id)?;
        self.with_session_write_admission(&session_id, || {
            let persisted = self.load_session_write_metadata(&session_id)?;
            let mut durable_session = session;
            Self::prepare_session_write(&mut durable_session, &persisted, true)?;
            let session_path = self.validated_session_path(&session_id)?;
            self.archive_before_first_graph_write(&durable_session, &session_path)?;
            fs::create_dir_all(self.checkpoints_dir())?;
            let already_persisted = path.exists() || session_path.exists();
            self.hydrate_approval_receipts(&mut durable_session)?;
            durable_session.metadata.publication_id = Some(Uuid::new_v4().to_string());
            let content = serialize_saved_session(durable_session)?;
            write_atomic(&path, content.as_bytes())?;
            self.stamp_session_boot_owner_for_new_record(&session_id, already_persisted);
            Ok(())
        })?
        .ok_or_else(Self::retired_session_write_error)?;
        Ok(path)
    }

    fn session_boot_owners_path(&self) -> PathBuf {
        self.sessions_dir
            .join(format!("{SESSION_BOOT_OWNERS_STEM}.json"))
    }

    fn load_session_boot_owners(&self) -> BTreeMap<String, String> {
        fs::read_to_string(self.session_boot_owners_path())
            .ok()
            .and_then(|content| serde_json::from_str(&content).ok())
            .unwrap_or_default()
    }

    /// Does any durable record (session file or crash checkpoint) exist for
    /// this session id?
    fn session_record_exists(&self, session_id: &str) -> bool {
        self.validated_session_path(session_id)
            .is_ok_and(|path| path.exists())
            || self
                .validated_checkpoint_path(session_id)
                .is_ok_and(|path| path.exists())
    }

    /// Record which session instance owns `session_id`'s persisted record.
    ///
    /// Entries whose durable record no longer exists are pruned on the same
    /// write, so the sidecar cannot grow without bound.
    pub fn record_session_boot_owner(
        &self,
        session_id: &str,
        boot_id: &str,
    ) -> std::io::Result<()> {
        let id = self.validated_session_id(session_id)?.to_string();
        self.with_boot_owners_lock(|| {
            let mut owners = self.load_session_boot_owners();
            owners.retain(|owned, _| owned == &id || self.session_record_exists(owned));
            owners.insert(id, boot_id.to_string());
            let content = serde_json::to_string_pretty(&owners)
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
            write_atomic(&self.session_boot_owners_path(), content.as_bytes())
        })
    }

    /// Serialize the sidecar's read-modify-write across processes. Two
    /// processes stamping at once each read the old map and the second rename
    /// dropped the first one's entry (#6144 P8).
    fn with_boot_owners_lock<T>(&self, update: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
        let lock_file = open_private_lock_file(
            &self
                .sessions_dir
                .join(format!("{SESSION_BOOT_OWNERS_STEM}.lock")),
        )?;
        let mut lock = fd_lock::RwLock::new(lock_file);
        let _guard = lock.write()?;
        update()
    }

    /// The session-instance boot id stamped on this session's persisted
    /// record, when one was recorded.
    #[must_use]
    pub fn session_boot_owner(&self, session_id: &str) -> Option<String> {
        let id = self.validated_session_id(session_id).ok()?;
        self.load_session_boot_owners().get(id).cloned()
    }

    /// Was this session's persisted record created by a different session
    /// instance (an earlier or sibling Codewhale process)?
    ///
    /// Mirrors `SubAgentManager::is_from_prior_session` (#405): a durable
    /// record with no stamped owner predates the marker and is classified as
    /// prior-instance work, while an id with no durable record at all is
    /// this instance's own not-yet-persisted session.
    #[must_use]
    pub fn session_from_prior_instance(&self, session_id: &str) -> bool {
        match self.session_boot_owner(session_id) {
            Some(owner) => owner != current_session_boot_id(),
            None => self.session_record_exists(session_id),
        }
    }

    /// Stamp this instance as creator when a save writes the first durable
    /// record for `session_id`. A record that already existed keeps its
    /// original owner: re-serializing another instance's work (crash
    /// recovery, external mutation) must not re-badge it as ours.
    fn stamp_session_boot_owner_for_new_record(&self, session_id: &str, already_persisted: bool) {
        if already_persisted || self.session_boot_owner(session_id).is_some() {
            return;
        }
        if let Err(error) = self.record_session_boot_owner(session_id, current_session_boot_id()) {
            tracing::warn!(session_id, %error, "could not stamp session boot owner");
        }
    }

    fn clear_session_boot_owner(&self, session_id: &str) {
        let Ok(id) = self.validated_session_id(session_id) else {
            return;
        };
        let _ = self.with_boot_owners_lock(|| {
            let mut owners = self.load_session_boot_owners();
            if owners.remove(id).is_none() {
                return Ok(());
            }
            if let Ok(content) = serde_json::to_string_pretty(&owners) {
                write_atomic(&self.session_boot_owners_path(), content.as_bytes())?;
            }
            Ok(())
        });
    }

    /// Move the journal's excess off-branch entries into the archive sidecar.
    /// Order is the data-loss guard: plan on the unchanged journal, append and
    /// fsync the planned entries, and only then remove them from the document
    /// about to be written. Any failure leaves the journal whole. Returns the
    /// removed ids.
    fn archive_dead_journal_entries(
        &self,
        session: &mut SavedSession,
        dead_threshold: usize,
        dead_budget: usize,
    ) -> io::Result<Vec<String>> {
        let session_id = session.metadata.id.clone();
        let Some(journal) = session.journal.as_mut() else {
            return Ok(Vec::new());
        };
        let plan = journal.prune_plan(dead_threshold, dead_budget);
        if plan.is_empty() {
            return Ok(Vec::new());
        }
        let ids: std::collections::HashSet<String> = plan.into_iter().collect();
        // Ids a previous save archived but the live journal still carries
        // are already durable; append only the rest.
        let already = archived_journal_ids()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&session_id)
            .cloned()
            .unwrap_or_default();
        let fresh: Vec<&SessionEntry> = journal
            .entries
            .iter()
            .filter(|entry| ids.contains(&entry.id) && !already.contains(&entry.id))
            .collect();
        self.append_journal_archive(&session_id, &fresh)?;
        journal
            .remove_entries(&ids)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        session.leaf_id = journal.leaf_id.clone();
        Ok(ids.into_iter().collect())
    }

    /// Append `entries` to the session's journal archive, one JSON object per
    /// line, and fsync before returning. The sidecar is owner-only and never
    /// followed through a link.
    fn append_journal_archive(
        &self,
        session_id: &str,
        entries: &[&SessionEntry],
    ) -> io::Result<()> {
        use std::io::{Read as _, Seek as _, SeekFrom, Write as _};
        if entries.is_empty() {
            return Ok(());
        }
        let path = journal_archive_path(&self.sessions_dir, session_id)?;
        let dir = self.sessions_dir.join(JOURNAL_ARCHIVE_DIR);
        if let Ok(metadata) = fs::symlink_metadata(&dir)
            && codewhale_util::path_identity::metadata_is_link_or_reparse(&metadata)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "journal archive directory is a link",
            ));
        }
        let created_dir = !dir.exists();
        fs::create_dir_all(&dir)?;
        let mut buf = Vec::new();
        for entry in entries {
            serde_json::to_writer(&mut buf, entry)
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
            buf.push(b'\n');
        }
        let created_file = !path.exists();
        {
            let mut file = open_private_lock_file(&path)?;
            let mut start = file.seek(SeekFrom::End(0))?;
            if start > 0 {
                let mut last = [0u8; 1];
                file.seek(SeekFrom::End(-1))?;
                file.read_exact(&mut last)?;
                if last[0] != b'\n' {
                    let mut raw = Vec::new();
                    file.seek(SeekFrom::Start(0))?;
                    file.read_to_end(&mut raw)?;
                    start = raw
                        .iter()
                        .rposition(|byte| *byte == b'\n')
                        .map_or(0, |index| index as u64 + 1);
                    file.set_len(start)?;
                }
                file.seek(SeekFrom::Start(start))?;
            }
            if let Err(error) = file.write_all(&buf).and_then(|()| file.sync_all()) {
                let _ = file.set_len(start).and_then(|()| file.sync_all());
                return Err(error);
            }
        }
        #[cfg(unix)]
        if created_file || created_dir {
            // Make the new directory entries durable, not only the bytes.
            fs::File::open(&dir)?.sync_all()?;
            if created_dir {
                fs::File::open(&self.sessions_dir)?.sync_all()?;
            }
        }
        #[cfg(not(unix))]
        let _ = (created_file, created_dir);
        self.rotate_journal_archive_at_threshold(session_id, JOURNAL_ARCHIVE_ROTATE_BYTES)?;
        Ok(())
    }

    fn rotate_journal_archive_at_threshold(
        &self,
        session_id: &str,
        threshold_bytes: u64,
    ) -> io::Result<bool> {
        use std::io::Write as _;
        let hot_path = journal_archive_path(&self.sessions_dir, session_id)?;
        let hot_len = match open_private_read_file(&hot_path) {
            Ok(file) => file.metadata()?.len(),
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(error),
        };
        if hot_len < threshold_bytes {
            return Ok(false);
        }
        let segments = list_journal_archive_segments(&self.sessions_dir, session_id)?;
        let next_seq = match segments.last() {
            Some((seq, _)) => seq.checked_add(1).ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    "journal archive segment sequence exhausted",
                )
            })?,
            None => 1,
        };
        let mut seen = stream_journal_archive_segment_ids(&segments)?;
        let mut encoder = liblzma::write::XzEncoder::new(Vec::new(), JOURNAL_ARCHIVE_XZ_LEVEL);
        let mut fresh_count = 0usize;
        let mut write_error: Option<io::Error> = None;
        {
            let file = open_private_read_file(&hot_path)?;
            let mut reader = io::BufReader::new(file);
            stream_journal_archive_lines(&mut reader, &hot_path, true, |line| {
                let entry: SessionEntry = serde_json::from_str(line)?;
                if seen.insert(entry.id) {
                    fresh_count += 1;
                    if write_error.is_none()
                        && let Err(error) = encoder
                            .write_all(line.as_bytes())
                            .and_then(|()| encoder.write_all(b"\n"))
                    {
                        write_error = Some(error);
                    }
                }
                Ok(())
            })?;
        }
        if let Some(error) = write_error {
            return Err(error);
        }
        if fresh_count > 0 {
            let compressed = encoder.finish()?;
            let segment_path =
                journal_archive_segment_path(&self.sessions_dir, session_id, next_seq)?;
            write_atomic(&segment_path, &compressed)?;
        }
        let dir = self.sessions_dir.join(JOURNAL_ARCHIVE_DIR);
        match fs::remove_file(&hot_path) {
            Ok(()) => sync_directory(&dir),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        Ok(true)
    }

    /// Entries archived out of `session_id`'s journal by bounded saves.
    pub fn load_journal_archive(&self, session_id: &str) -> io::Result<Vec<SessionEntry>> {
        load_journal_archive(&self.sessions_dir, self.validated_session_id(session_id)?)
    }

    pub fn load_journal_archive_ids(
        &self,
        session_id: &str,
    ) -> io::Result<std::collections::HashSet<String>> {
        load_journal_archive_ids(&self.sessions_dir, self.validated_session_id(session_id)?)
    }

    pub fn journal_archive_summary(
        &self,
        session_id: &str,
    ) -> io::Result<Option<JournalArchiveSummary>> {
        let id = self.validated_session_id(session_id)?;
        let hot_path = journal_archive_path(&self.sessions_dir, id)?;
        let segments = list_journal_archive_segments(&self.sessions_dir, id)?;
        let mut seen = std::collections::HashSet::new();
        let mut unique_entries = 0usize;
        let mut duplicate_lines = 0usize;
        let mut compressed_bytes = 0u64;
        for (_, seg_path) in &segments {
            let file = open_private_read_file(seg_path)?;
            compressed_bytes = compressed_bytes.saturating_add(file.metadata()?.len());
            let mut reader = io::BufReader::new(liblzma::read::XzDecoder::new(file));
            stream_journal_archive_lines(&mut reader, seg_path, false, |line| {
                let entry: ArchiveEntryId = serde_json::from_str(line)?;
                if seen.insert(entry.id) {
                    unique_entries += 1;
                } else {
                    duplicate_lines += 1;
                }
                Ok(())
            })?;
        }
        let (has_hot, raw_bytes) = match open_private_read_file(&hot_path) {
            Ok(file) => {
                let len = file.metadata()?.len();
                let mut reader = io::BufReader::new(file);
                stream_journal_archive_lines(&mut reader, &hot_path, true, |line| {
                    let entry: ArchiveEntryId = serde_json::from_str(line)?;
                    if seen.insert(entry.id) {
                        unique_entries += 1;
                    } else {
                        duplicate_lines += 1;
                    }
                    Ok(())
                })?;
                (true, len)
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => (false, 0),
            Err(error) => return Err(error),
        };
        if segments.is_empty() && !has_hot {
            return Ok(None);
        }
        Ok(Some(JournalArchiveSummary {
            unique_entries,
            duplicate_lines,
            total_bytes: raw_bytes.saturating_add(compressed_bytes),
            raw_bytes,
            compressed_bytes,
            segment_count: segments.len().saturating_add(usize::from(has_hot)),
        }))
    }

    fn classify_journal_archive_session_read_only(
        sessions_dir: &Path,
        session_id: &str,
    ) -> JournalArchiveSessionStatus {
        let session_path = sessions_dir.join(format!("{session_id}.json"));
        let checkpoint_path = sessions_dir
            .join("checkpoints")
            .join(format!("{session_id}.json"));
        for candidate in [&session_path, &checkpoint_path] {
            match fs::symlink_metadata(candidate) {
                Ok(metadata) => {
                    if codewhale_util::path_identity::metadata_is_link_or_reparse(&metadata)
                        || !metadata.is_file()
                    {
                        return JournalArchiveSessionStatus::Active;
                    }
                    return match Self::load_session_metadata(candidate) {
                        Ok(meta) if meta.archived => JournalArchiveSessionStatus::Archived,
                        _ => JournalArchiveSessionStatus::Active,
                    };
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(_) => return JournalArchiveSessionStatus::Active,
            }
        }
        JournalArchiveSessionStatus::Orphaned
    }

    pub fn inspect_journal_archives_read_only(
        sessions_dir: &Path,
    ) -> io::Result<JournalArchiveInventory> {
        let mut inventory = JournalArchiveInventory {
            archive_dir: sessions_dir.join(JOURNAL_ARCHIVE_DIR),
            ..JournalArchiveInventory::default()
        };
        let Some(dir) = checked_existing_journal_archive_dir(sessions_dir)? else {
            return Ok(inventory);
        };
        inventory.present = true;

        #[derive(Default)]
        struct GroupedArchive {
            compressed_segments: usize,
            has_hot_tail: bool,
            raw_bytes: u64,
            compressed_bytes: u64,
            modified_at: Option<DateTime<Utc>>,
        }

        let mut grouped: BTreeMap<String, GroupedArchive> = BTreeMap::new();
        for entry in fs::read_dir(&dir)? {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => {
                    inventory.unreadable.push(error.to_string());
                    continue;
                }
            };
            let path = entry.path();
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                inventory.unreadable.push(path.display().to_string());
                continue;
            };
            if name.starts_with('.') {
                continue;
            }
            let metadata = match fs::symlink_metadata(&path) {
                Ok(metadata) => metadata,
                Err(error) => {
                    inventory
                        .unreadable
                        .push(format!("{}: {error}", path.display()));
                    continue;
                }
            };
            if codewhale_util::path_identity::metadata_is_link_or_reparse(&metadata)
                || !metadata.is_file()
            {
                inventory
                    .unreadable
                    .push(format!("{} (unexpected link or non-file)", path.display()));
                continue;
            }
            let Some((session_id, seq)) = parse_journal_archive_filename(&name) else {
                continue;
            };
            let bucket = grouped.entry(session_id).or_default();
            let len = metadata.len();
            if seq.is_some() {
                bucket.compressed_segments = bucket.compressed_segments.saturating_add(1);
                bucket.compressed_bytes = bucket.compressed_bytes.saturating_add(len);
            } else {
                bucket.has_hot_tail = true;
                bucket.raw_bytes = bucket.raw_bytes.saturating_add(len);
            }
            if let Some(modified) = metadata.modified().ok().map(DateTime::<Utc>::from) {
                bucket.modified_at = Some(match bucket.modified_at {
                    Some(prev) if prev > modified => prev,
                    _ => modified,
                });
            }
        }

        for (session_id, bucket) in grouped {
            let status =
                Self::classify_journal_archive_session_read_only(sessions_dir, &session_id);
            let total_bytes = bucket.raw_bytes.saturating_add(bucket.compressed_bytes);
            let segment_count = bucket
                .compressed_segments
                .saturating_add(usize::from(bucket.has_hot_tail));
            inventory.total_bytes = inventory.total_bytes.saturating_add(total_bytes);
            inventory.raw_bytes = inventory.raw_bytes.saturating_add(bucket.raw_bytes);
            inventory.compressed_bytes = inventory
                .compressed_bytes
                .saturating_add(bucket.compressed_bytes);
            inventory.compressed_segments = inventory
                .compressed_segments
                .saturating_add(bucket.compressed_segments);
            if status == JournalArchiveSessionStatus::Orphaned {
                inventory.orphaned_sessions = inventory.orphaned_sessions.saturating_add(1);
                inventory.orphaned_bytes = inventory.orphaned_bytes.saturating_add(total_bytes);
            }
            inventory.sessions.push(JournalArchiveRecord {
                session_id,
                status,
                segment_count,
                compressed_segments: bucket.compressed_segments,
                has_hot_tail: bucket.has_hot_tail,
                raw_bytes: bucket.raw_bytes,
                compressed_bytes: bucket.compressed_bytes,
                total_bytes,
                modified_at: bucket.modified_at,
            });
        }
        inventory.sessions.sort_by(|a, b| {
            b.total_bytes
                .cmp(&a.total_bytes)
                .then_with(|| a.session_id.cmp(&b.session_id))
        });
        Ok(inventory)
    }

    fn with_journal_archive_write_lock<T>(
        &self,
        session_id: &str,
        allow_deleted_session: bool,
        write: impl FnOnce() -> io::Result<T>,
    ) -> io::Result<Option<T>> {
        if !allow_deleted_session {
            return self.with_session_write_admission(session_id, write);
        }
        let (_, lock_path) = self.ensure_late_usage_paths(session_id)?;
        let lock_file = open_private_lock_file(&lock_path)?;
        let mut lock = fd_lock::RwLock::new(lock_file);
        let _guard = lock.write()?;
        write().map(Some)
    }

    fn resolve_archive_session_id(
        &self,
        id_or_prefix: &str,
        inventory: &JournalArchiveInventory,
    ) -> io::Result<String> {
        let trimmed = id_or_prefix.trim();
        if trimmed.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "session id must not be empty",
            ));
        }
        if inventory
            .sessions
            .iter()
            .any(|record| record.session_id == trimmed)
        {
            return Ok(trimmed.to_string());
        }
        let matches: Vec<&str> = inventory
            .sessions
            .iter()
            .filter(|record| record.session_id.starts_with(trimmed))
            .map(|record| record.session_id.as_str())
            .collect();
        match matches.len() {
            1 => Ok(matches[0].to_string()),
            n if n > 1 => Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("session id prefix '{trimmed}' matches {n} journal archives"),
            )),
            _ => self.resolve_trim_session_id(trimmed),
        }
    }

    fn compress_journal_archive_stream(
        segments: &[(u32, PathBuf)],
        hot_path: &Path,
    ) -> io::Result<(Vec<u8>, usize, usize)> {
        use std::io::Write as _;
        let mut encoder = liblzma::write::XzEncoder::new(Vec::new(), JOURNAL_ARCHIVE_XZ_LEVEL);
        let mut seen = std::collections::HashSet::new();
        let mut unique_entries = 0usize;
        let mut duplicate_lines = 0usize;
        let mut write_error: Option<io::Error> = None;

        for (_, seg_path) in segments {
            let file = open_private_read_file(seg_path)?;
            let mut reader = io::BufReader::new(liblzma::read::XzDecoder::new(file));
            stream_journal_archive_lines(&mut reader, seg_path, false, |line| {
                let entry: SessionEntry = serde_json::from_str(line)?;
                if seen.insert(entry.id) {
                    unique_entries += 1;
                    if write_error.is_none()
                        && let Err(error) = encoder
                            .write_all(line.as_bytes())
                            .and_then(|()| encoder.write_all(b"\n"))
                    {
                        write_error = Some(error);
                    }
                } else {
                    duplicate_lines += 1;
                }
                Ok(())
            })?;
            if let Some(error) = write_error.take() {
                return Err(error);
            }
        }
        match open_private_read_file(hot_path) {
            Ok(file) => {
                let mut reader = io::BufReader::new(file);
                stream_journal_archive_lines(&mut reader, hot_path, true, |line| {
                    let entry: SessionEntry = serde_json::from_str(line)?;
                    if seen.insert(entry.id) {
                        unique_entries += 1;
                        if write_error.is_none()
                            && let Err(error) = encoder
                                .write_all(line.as_bytes())
                                .and_then(|()| encoder.write_all(b"\n"))
                        {
                            write_error = Some(error);
                        }
                    } else {
                        duplicate_lines += 1;
                    }
                    Ok(())
                })?;
                if let Some(error) = write_error.take() {
                    return Err(error);
                }
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        let bytes = if unique_entries > 0 {
            encoder.finish()?
        } else {
            Vec::new()
        };
        Ok((bytes, unique_entries, duplicate_lines))
    }

    pub fn compact_journal_archives(
        &self,
        session_filter: Option<&str>,
        apply: bool,
    ) -> io::Result<JournalArchiveCompactReport> {
        let inventory = Self::inspect_journal_archives_read_only(&self.sessions_dir)?;
        let selected_id = match session_filter {
            Some(filter) => Some(self.resolve_archive_session_id(filter, &inventory)?),
            None => None,
        };
        let targets: Vec<&JournalArchiveRecord> = inventory
            .sessions
            .iter()
            .filter(|record| {
                selected_id
                    .as_deref()
                    .is_none_or(|id| record.session_id == id)
            })
            .collect();

        let mut report = JournalArchiveCompactReport {
            applied: apply,
            ..JournalArchiveCompactReport::default()
        };
        let dir = self.sessions_dir.join(JOURNAL_ARCHIVE_DIR);

        for record in targets {
            let session_id = &record.session_id;
            let hot_path = journal_archive_path(&self.sessions_dir, session_id)?;
            if !apply {
                let segments = list_journal_archive_segments(&self.sessions_dir, session_id)?;
                let has_hot = match fs::symlink_metadata(&hot_path) {
                    Ok(_) => true,
                    Err(error) if error.kind() == io::ErrorKind::NotFound => false,
                    Err(error) => return Err(error),
                };
                let (compressed, unique_entries, duplicate_lines) =
                    Self::compress_journal_archive_stream(&segments, &hot_path)?;
                let needs_work = has_hot || segments.len() > 1 || duplicate_lines > 0;
                if !needs_work && selected_id.is_none() {
                    continue;
                }
                let after_bytes = if needs_work {
                    compressed.len() as u64
                } else {
                    record.total_bytes
                };
                let after_segments = if needs_work {
                    usize::from(unique_entries > 0)
                } else {
                    record.segment_count
                };
                let entry = JournalArchiveCompactEntry {
                    session_id: session_id.clone(),
                    before_bytes: record.total_bytes,
                    after_bytes,
                    unique_entries,
                    duplicate_lines_removed: duplicate_lines,
                    before_segments: record.segment_count,
                    after_segments,
                    applied: false,
                    session_is_live: self.is_session_live_anywhere(session_id),
                };
                report.before_bytes = report.before_bytes.saturating_add(entry.before_bytes);
                report.after_bytes = report.after_bytes.saturating_add(entry.after_bytes);
                report.duplicate_lines_removed = report
                    .duplicate_lines_removed
                    .saturating_add(entry.duplicate_lines_removed);
                report.entries.push(entry);
                continue;
            }

            let allow_deleted = record.status == JournalArchiveSessionStatus::Orphaned;
            let outcome =
                match self.with_journal_archive_write_lock(session_id, allow_deleted, || {
                    let _lease = self.reserve_session_for_external_write(session_id)?;
                    let segments = list_journal_archive_segments(&self.sessions_dir, session_id)?;
                    let mut before_bytes = 0u64;
                    for (_, seg_path) in &segments {
                        before_bytes = before_bytes
                            .saturating_add(open_private_read_file(seg_path)?.metadata()?.len());
                    }
                    let has_hot = match open_private_read_file(&hot_path) {
                        Ok(file) => {
                            before_bytes = before_bytes.saturating_add(file.metadata()?.len());
                            true
                        }
                        Err(error) if error.kind() == io::ErrorKind::NotFound => false,
                        Err(error) => return Err(error),
                    };
                    let before_segments = segments.len().saturating_add(usize::from(has_hot));
                    if before_segments == 0 {
                        return Ok(None);
                    }
                    let (compressed, unique_entries, duplicate_lines) =
                        Self::compress_journal_archive_stream(&segments, &hot_path)?;
                    let needs_work = has_hot || segments.len() > 1 || duplicate_lines > 0;
                    if !needs_work {
                        if selected_id.is_none() {
                            return Ok(None);
                        }
                        return Ok(Some(JournalArchiveCompactEntry {
                            session_id: session_id.clone(),
                            before_bytes,
                            after_bytes: before_bytes,
                            unique_entries,
                            duplicate_lines_removed: 0,
                            before_segments,
                            after_segments: before_segments,
                            applied: false,
                            session_is_live: false,
                        }));
                    }
                    if unique_entries > 0 {
                        let next_seq = match segments.last() {
                            Some((seq, _)) => seq.checked_add(1).ok_or_else(|| {
                                io::Error::new(
                                    io::ErrorKind::InvalidData,
                                    "journal archive segment sequence exhausted",
                                )
                            })?,
                            None => 1,
                        };
                        let new_segment =
                            journal_archive_segment_path(&self.sessions_dir, session_id, next_seq)?;
                        write_atomic(&new_segment, &compressed)?;
                    }
                    let mut removed_any = false;
                    for (_, seg_path) in &segments {
                        match fs::remove_file(seg_path) {
                            Ok(()) => removed_any = true,
                            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                            Err(error) => return Err(error),
                        }
                    }
                    if has_hot {
                        match fs::remove_file(&hot_path) {
                            Ok(()) => removed_any = true,
                            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                            Err(error) => return Err(error),
                        }
                    }
                    if removed_any {
                        sync_directory(&dir);
                    }
                    Ok(Some(JournalArchiveCompactEntry {
                        session_id: session_id.clone(),
                        before_bytes,
                        after_bytes: compressed.len() as u64,
                        unique_entries,
                        duplicate_lines_removed: duplicate_lines,
                        before_segments,
                        after_segments: usize::from(unique_entries > 0),
                        applied: true,
                        session_is_live: false,
                    }))
                }) {
                    Ok(outcome) => outcome,
                    Err(error)
                        if error.kind() == io::ErrorKind::ResourceBusy && selected_id.is_none() =>
                    {
                        report.skipped_live_sessions.push(session_id.clone());
                        continue;
                    }
                    Err(error) => return Err(error),
                };
            if let Some(Some(entry)) = outcome {
                report.before_bytes = report.before_bytes.saturating_add(entry.before_bytes);
                report.after_bytes = report.after_bytes.saturating_add(entry.after_bytes);
                report.duplicate_lines_removed = report
                    .duplicate_lines_removed
                    .saturating_add(entry.duplicate_lines_removed);
                report.entries.push(entry);
            }
        }
        Ok(report)
    }

    fn latest_journal_archive_modified_at(
        &self,
        session_id: &str,
    ) -> io::Result<Option<DateTime<Utc>>> {
        let mut latest: Option<DateTime<Utc>> = None;
        let mut paths: Vec<PathBuf> =
            list_journal_archive_segments(&self.sessions_dir, session_id)?
                .into_iter()
                .map(|(_, path)| path)
                .collect();
        paths.push(journal_archive_path(&self.sessions_dir, session_id)?);
        for path in paths {
            let metadata = match fs::symlink_metadata(&path) {
                Ok(metadata) => metadata,
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(error) => return Err(error),
            };
            if codewhale_util::path_identity::metadata_is_link_or_reparse(&metadata)
                || !metadata.is_file()
            {
                continue;
            }
            if let Some(modified) = metadata.modified().ok().map(DateTime::<Utc>::from) {
                latest = Some(match latest {
                    Some(prev) if prev > modified => prev,
                    _ => modified,
                });
            }
        }
        Ok(latest)
    }

    pub fn prune_journal_archives(
        &self,
        options: &JournalArchivePruneOptions,
    ) -> io::Result<JournalArchivePruneReport> {
        if !options.orphans_only
            && options.session_id.is_none()
            && options.older_than_days.is_none()
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "specify --orphans-only, --session <ID>, or --older-than-days <DAYS> to select which journal archives to prune",
            ));
        }
        let inventory = Self::inspect_journal_archives_read_only(&self.sessions_dir)?;
        let selected_id = match options.session_id.as_deref() {
            Some(filter) => Some(self.resolve_archive_session_id(filter, &inventory)?),
            None => None,
        };
        let cutoff = match options.older_than_days {
            Some(days) => {
                let Some(cutoff) = days
                    .checked_mul(86_400)
                    .map(std::time::Duration::from_secs)
                    .and_then(|age| chrono::Duration::from_std(age).ok())
                    .and_then(|age| Utc::now().checked_sub_signed(age))
                else {
                    return Ok(JournalArchivePruneReport {
                        applied: options.apply,
                        orphans_only: options.orphans_only,
                        ..JournalArchivePruneReport::default()
                    });
                };
                Some(cutoff)
            }
            None => None,
        };

        let selected: Vec<&JournalArchiveRecord> = inventory
            .sessions
            .iter()
            .filter(|record| {
                if let Some(id) = selected_id.as_deref()
                    && record.session_id != id
                {
                    return false;
                }
                if options.orphans_only && record.status != JournalArchiveSessionStatus::Orphaned {
                    return false;
                }
                if let Some(cutoff) = cutoff
                    && !record.modified_at.is_some_and(|ts| ts <= cutoff)
                {
                    return false;
                }
                true
            })
            .collect();

        let mut report = JournalArchivePruneReport {
            applied: options.apply,
            orphans_only: options.orphans_only,
            ..JournalArchivePruneReport::default()
        };

        for record in selected {
            let session_id = &record.session_id;
            if !options.apply {
                report.targets.push(JournalArchivePruneTarget {
                    session_id: session_id.clone(),
                    status: record.status,
                    bytes: record.total_bytes,
                    segment_count: record.segment_count,
                    modified_at: record.modified_at,
                    session_is_live: self.is_session_live_anywhere(session_id),
                });
                continue;
            }
            let allow_deleted = record.status == JournalArchiveSessionStatus::Orphaned;
            let outcome =
                match self.with_journal_archive_write_lock(session_id, allow_deleted, || {
                    let _lease = self.reserve_session_for_external_write(session_id)?;
                    if options.orphans_only
                        && Self::classify_journal_archive_session_read_only(
                            &self.sessions_dir,
                            session_id,
                        ) != JournalArchiveSessionStatus::Orphaned
                    {
                        return Ok((0usize, 0u64));
                    }
                    if let Some(cutoff) = cutoff
                        && !self
                            .latest_journal_archive_modified_at(session_id)?
                            .is_some_and(|ts| ts <= cutoff)
                    {
                        return Ok((0usize, 0u64));
                    }
                    self.remove_journal_archive_counted(session_id)
                }) {
                    Ok(outcome) => outcome,
                    Err(error)
                        if error.kind() == io::ErrorKind::ResourceBusy && selected_id.is_none() =>
                    {
                        report.skipped_live_sessions.push(session_id.clone());
                        continue;
                    }
                    Err(error) => return Err(error),
                };
            if let Some((files, bytes)) = outcome
                && files > 0
            {
                report.removed_files = report.removed_files.saturating_add(files);
                report.removed_bytes = report.removed_bytes.saturating_add(bytes);
                report.targets.push(JournalArchivePruneTarget {
                    session_id: session_id.clone(),
                    status: record.status,
                    bytes,
                    segment_count: files,
                    modified_at: record.modified_at,
                    session_is_live: false,
                });
            }
        }
        Ok(report)
    }

    /// Bring an archived entry, and every ancestor the journal no longer
    /// holds, back into `session`'s journal so `/branch` can select it.
    /// `Ok(false)` when `entry_id` is in neither the journal nor the archive.
    pub fn restore_archived_journal_chain(
        &self,
        session: &mut SavedSession,
        entry_id: &str,
    ) -> io::Result<bool> {
        session.ensure_journal();
        let session_id = session.metadata.id.clone();
        let journal = session.journal.as_mut().expect("journal ensured");
        if journal.contains(entry_id) {
            return Ok(true);
        }
        let archive = self.load_journal_archive(&session_id)?;
        let by_id: std::collections::HashMap<&str, &SessionEntry> = archive
            .iter()
            .map(|entry| (entry.id.as_str(), entry))
            .collect();
        let mut chain = Vec::new();
        let mut cursor = Some(entry_id);
        while let Some(id) = cursor {
            if journal.contains(id) {
                break;
            }
            let Some(entry) = by_id.get(id) else {
                if chain.is_empty() {
                    return Ok(false);
                }
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("archived entry {entry_id} is missing ancestor {id}"),
                ));
            };
            if chain.len() > by_id.len() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "journal archive contains a cycle",
                ));
            }
            chain.push((*entry).clone());
            cursor = entry.parent_id.as_deref();
        }
        let restored: Vec<String> = chain.iter().map(|entry| entry.id.clone()).collect();
        journal.entries.extend(chain.into_iter().rev());
        validate_saved_journal(journal)?;
        // The live app must not later drop what was just brought back.
        if let Some(pending) = archived_journal_ids()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get_mut(&session_id)
        {
            for id in &restored {
                pending.remove(id);
            }
        }
        Ok(true)
    }

    /// Remove the session's journal archive with the session itself. A
    /// linked archive directory is not followed.
    fn remove_journal_archive(&self, id: &str) -> io::Result<()> {
        let _ = self.remove_journal_archive_counted(id)?;
        Ok(())
    }

    fn remove_journal_archive_counted(&self, id: &str) -> io::Result<(usize, u64)> {
        let dir = self.sessions_dir.join(JOURNAL_ARCHIVE_DIR);
        match fs::symlink_metadata(&dir) {
            Ok(metadata)
                if codewhale_util::path_identity::metadata_is_link_or_reparse(&metadata) =>
            {
                tracing::warn!(
                    path = %dir.display(),
                    "journal archive directory is a link; its copies were not removed"
                );
                return Ok((0, 0));
            }
            Ok(metadata) if !metadata.is_dir() => return Ok((0, 0)),
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok((0, 0)),
            Err(error) => return Err(error),
        }
        let mut paths: Vec<PathBuf> = list_journal_archive_segments(&self.sessions_dir, id)?
            .into_iter()
            .map(|(_, path)| path)
            .collect();
        paths.push(journal_archive_path(&self.sessions_dir, id)?);
        let mut removed_files = 0usize;
        let mut removed_bytes = 0u64;
        for path in paths {
            let bytes = match fs::symlink_metadata(&path) {
                Ok(metadata) => {
                    if codewhale_util::path_identity::metadata_is_link_or_reparse(&metadata)
                        || !metadata.is_file()
                    {
                        tracing::warn!(
                            path = %path.display(),
                            "journal archive entry is a link or non-file; skipping removal"
                        );
                        continue;
                    }
                    metadata.len()
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(error) => return Err(error),
            };
            match fs::remove_file(&path) {
                Ok(()) => {
                    removed_files = removed_files.saturating_add(1);
                    removed_bytes = removed_bytes.saturating_add(bytes);
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
        }
        if removed_files > 0 {
            sync_directory(&dir);
        }
        archived_journal_ids()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(id.trim());
        Ok((removed_files, removed_bytes))
    }

    /// Preserve the exact pre-import session once, before the first graph-
    /// bearing session or checkpoint write can replace it.
    fn archive_before_first_graph_write(
        &self,
        session: &SavedSession,
        source: &Path,
    ) -> std::io::Result<()> {
        let writes_graph = session
            .work_state
            .as_ref()
            .and_then(|state| state.graph.as_ref())
            .is_some_and(|graph| !graph.is_empty());
        if !writes_graph || !source.exists() {
            return Ok(());
        }
        let bytes = fs::read(source)?;
        let already_graph_backed = serde_json::from_slice::<SavedSession>(&bytes)
            .ok()
            .and_then(|saved| saved.work_state)
            .and_then(|state| state.graph)
            .is_some_and(|graph| !graph.is_empty());
        if already_graph_backed {
            return Ok(());
        }
        let archive_dir = self.sessions_dir.join(WORK_GRAPH_IMPORT_ARCHIVE_DIR);
        fs::create_dir_all(&archive_dir)?;
        let archive =
            archive_dir.join(source.file_name().ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidInput, "invalid session path")
            })?);
        if !archive.exists() {
            write_atomic(&archive, &bytes)?;
        }
        Ok(())
    }

    fn read_checkpoint_file(
        &self,
        path: &Path,
        expected_id: Option<&str>,
        admission_held: bool,
    ) -> io::Result<Option<SavedSession>> {
        use std::io::Read as _;
        let mut file = match open_private_read_file(path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        let mut content = String::new();
        file.read_to_string(&mut content)?;
        let mut session: SavedSession = serde_json::from_str(&content)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        if session.schema_version > CURRENT_SESSION_SCHEMA_VERSION {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!(
                    "Checkpoint schema v{} is newer than supported v{}",
                    session.schema_version, CURRENT_SESSION_SCHEMA_VERSION
                ),
            ));
        }
        if expected_id.is_some_and(|id| session.metadata.id != id.trim()) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "checkpoint identity mismatch",
            ));
        }
        if let Some(journal) = &session.journal {
            validate_saved_journal(journal)?;
        }
        // A crash after retirement but before checkpoint removal must not
        // offer the deleted origin for recovery. Optional accounting damage
        // still permits recovery and is projected as incomplete below.
        let retired = if admission_held {
            let (late_path, _) = self.late_usage_paths(&session.metadata.id)?;
            Self::late_usage_is_deleted(&late_path)
        } else {
            self.with_session_read_lock(&session.metadata.id, Self::late_usage_is_deleted)
        };
        if retired.unwrap_or(false) {
            return Ok(None);
        }
        session.system_prompt = strip_legacy_truncation_note(session.system_prompt);
        self.hydrate_approval_receipts(&mut session)?;
        if admission_held {
            let (late_path, _) = self.late_usage_paths(&session.metadata.id)?;
            Self::apply_late_usage_result(
                &mut session.metadata,
                Self::load_late_usage_unlocked(&late_path),
            );
        } else {
            self.apply_late_usage_to_metadata(&mut session.metadata);
        }
        if let Some(id) = expected_id {
            let mut admission_entered = false;
            let mut capture = || -> io::Result<SessionObservation> {
                admission_entered = true;
                let observation = self.observe_session_admitted(id)?;
                if observation.checkpoint_sha256.as_deref()
                    != Some(codewhale_runtime::hashing::sha256_hex(content.as_bytes()).as_str())
                {
                    return Err(io::Error::new(
                        io::ErrorKind::ResourceBusy,
                        "checkpoint changed during its admitted load",
                    ));
                }
                Ok(observation)
            };
            let observation = if admission_held {
                capture()
            } else {
                self.with_session_observation(id, capture)
                    .and_then(|observation| {
                        observation.ok_or_else(Self::retired_session_write_error)
                    })
            };
            match observation {
                Ok(observation) => {
                    session.write_receipt = Some(SessionWriteReceipt::observed(observation))
                }
                Err(error)
                    if error.kind() == io::ErrorKind::FileTooLarge
                        || (!admission_entered
                            && error.kind() != io::ErrorKind::NotFound
                            && session
                                .metadata
                                .cost
                                .unpriced_reasons
                                .contains(LATE_USAGE_UNAVAILABLE_REASON)) =>
                {
                    if !self.validate_unadmitted_read(
                        id,
                        path,
                        &codewhale_runtime::hashing::sha256_hex(content.as_bytes()),
                        admission_held,
                    )? {
                        return Ok(None);
                    }
                    session.write_receipt = None;
                    tracing::warn!(session_id = %id, %error, "checkpoint loaded without publication authority");
                }
                Err(error) => return Err(error),
            }
        }
        Ok(Some(session))
    }

    /// Load a specific session's crash-recovery checkpoint if present.
    pub fn load_session_checkpoint(&self, session_id: &str) -> io::Result<Option<SavedSession>> {
        self.load_session_checkpoint_inner(session_id, false)
    }

    fn load_session_checkpoint_inner(
        &self,
        session_id: &str,
        admission_held: bool,
    ) -> io::Result<Option<SavedSession>> {
        let path = self.validated_checkpoint_path(session_id)?;
        self.read_checkpoint_file(&path, Some(session_id), admission_held)
    }

    pub fn load_recovery_checkpoint(
        &self,
        session_id: &str,
    ) -> std::io::Result<Option<SavedSession>> {
        Ok(self
            .recovery_checkpoint_with_source(session_id, true, false)?
            .map(|(session, _)| session))
    }

    fn recovery_checkpoint_with_source(
        &self,
        session_id: &str,
        allow_damaged_current: bool,
        admission_held: bool,
    ) -> std::io::Result<Option<(SavedSession, bool)>> {
        self.validated_checkpoint_path(session_id)?;
        let current = self.load_session_checkpoint_inner(session_id, admission_held);
        let legacy = match self.legacy_checkpoint_origin() {
            Ok(Some(origin)) if origin == session_id => self
                .read_checkpoint_file(
                    &self.checkpoints_dir().join(LEGACY_CHECKPOINT_FILE),
                    None,
                    admission_held,
                )
                .unwrap_or_else(|error| {
                    tracing::warn!(%error, "legacy checkpoint could not be read; preserving it");
                    None
                })
                .filter(|session| session.metadata.id == session_id),
            Ok(_) => None,
            Err(error) => {
                tracing::warn!(%error, "legacy checkpoint could not be read; preserving it");
                None
            }
        };
        let current = match current {
            Ok(current) => current,
            Err(_) if allow_damaged_current && legacy.is_some() => None,
            Err(error) => {
                return Err(io::Error::new(
                    error.kind(),
                    format!(
                        "checkpoint {} is unreadable and has been preserved. Review the available conversation preview and preserve this recovery file before resuming: {error}",
                        self.validated_checkpoint_path(session_id)?.display()
                    ),
                ));
            }
        };
        Ok(match (current, legacy) {
            (Some(current), Some(legacy))
                if legacy.metadata.updated_at > current.metadata.updated_at =>
            {
                Some((legacy, true))
            }
            (Some(current), _) => Some((current, false)),
            (None, legacy) => legacy.map(|session| (session, true)),
        })
    }

    /// Load the legacy single-slot checkpoint (`checkpoints/latest.json`) if
    /// present. Compatibility read only — this release no longer writes it.
    pub fn load_legacy_checkpoint(&self) -> std::io::Result<Option<SavedSession>> {
        let path = self.checkpoints_dir().join(LEGACY_CHECKPOINT_FILE);
        self.read_checkpoint_file(&path, None, false)
    }

    pub fn legacy_checkpoint_origin(&self) -> io::Result<Option<String>> {
        let path = self.checkpoints_dir().join(LEGACY_CHECKPOINT_FILE);
        match Self::load_checkpoint_metadata(&path) {
            Ok(metadata) => Ok(Some(metadata.id)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// Clear one session's crash-recovery checkpoint. Scoped: this can never
    /// remove another session's checkpoint file or the legacy slot.
    #[cfg(any(test, feature = "test-support"))]
    pub fn clear_session_checkpoint(&self, session_id: &str) -> io::Result<()> {
        self.with_session_write_admission(session_id, || {
            self.clear_session_checkpoint_admitted(session_id)
        })
        .map(|_| ())
    }

    fn clear_session_checkpoint_admitted(&self, session_id: &str) -> io::Result<()> {
        match fs::remove_file(self.validated_checkpoint_path(session_id)?) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        }
    }

    /// Enumerate all crash-recovery checkpoint files (per-session files plus
    /// the legacy single slot), sorted most recently modified first. Only
    /// file metadata is read here; callers load content per candidate.
    pub fn list_checkpoints(&self) -> std::io::Result<Vec<CheckpointRef>> {
        let dir = self.checkpoints_dir();
        let mut refs = Vec::new();
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(refs),
            Err(err) => return Err(err),
        };
        for entry in entries {
            let entry = entry?;
            let path = entry.path();
            if path.extension().is_none_or(|ext| ext != "json") {
                continue;
            }
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let source = if name == LEGACY_CHECKPOINT_FILE {
                CheckpointSource::Legacy
            } else if is_offline_queue_file(name) {
                // Parked offline queues live in this directory but are not
                // crash-recovery checkpoints.
                continue;
            } else {
                let session_id = name.trim_end_matches(".json").to_string();
                if self.validated_checkpoint_path(&session_id).is_err() {
                    continue;
                }
                CheckpointSource::Session(session_id)
            };
            let modified = fs::symlink_metadata(&path)?.modified()?;
            refs.push(CheckpointRef {
                source,
                path,
                modified,
            });
        }
        refs.sort_by_key(|r| std::cmp::Reverse(r.modified));
        Ok(refs)
    }

    /// Does `session_id` still hold a crash-recovery checkpoint — the
    /// durable sign the session ended mid-turn (#5715)?
    #[must_use]
    pub fn session_has_checkpoint(&self, session_id: &str) -> bool {
        self.validated_checkpoint_path(session_id)
            .is_ok_and(|path| path.exists())
    }

    /// The most recent workspace-scoped session that still holds a
    /// crash-recovery checkpoint — durable evidence a prior session in this
    /// workspace ended mid-turn (#5715). Metadata only; the transcript is
    /// never read. `exclude` is the live session's own id: its in-flight
    /// checkpoint is current work, not prior work, and engine respawns
    /// inside one session must not report the session's own checkpoint.
    /// Sessions this process instance created are likewise excluded.
    pub fn interrupted_workspace_session(
        &self,
        workspace: &Path,
        exclude: Option<&str>,
    ) -> Option<SessionMetadata> {
        // Newest-first already; a checkpoint file only survives a session
        // that never reached a settled save.
        for checkpoint in self.list_checkpoints().ok()? {
            let CheckpointSource::Session(id) = &checkpoint.source else {
                continue;
            };
            // A checkpoint another running session is still refreshing is
            // that session's in-flight work, not a prior crash.
            if Some(id.as_str()) == exclude
                || !self.session_from_prior_instance(id)
                || self.is_session_live_anywhere(id)
            {
                continue;
            }
            // One malformed id or unreadable record must not hide a later
            // valid checkpoint — skip and keep scanning.
            let metadata = match self.load_session_metadata_by_id(id) {
                Ok(metadata) => Ok(metadata),
                Err(error) if error.kind() == io::ErrorKind::NotFound => self
                    .checkpoint_metadata(&checkpoint)
                    .and_then(|checkpoint| checkpoint.ok_or(error)),
                Err(error) => Err(error),
            };
            match metadata {
                Ok(meta) if workspace_scope_matches(&meta.workspace, workspace) => {
                    return Some(meta);
                }
                Ok(_) => {}
                Err(error) => {
                    tracing::warn!(session_id = %id, %error, "interrupted session could not be inspected; source retained")
                }
            }
        }
        None
    }

    /// Acquire before loading or editing a queue, including on in-process
    /// resume. A per-write lock is insufficient: the second editor's stale
    /// snapshot would overwrite the first as soon as its write completed.
    pub fn acquire_offline_queue_lease(
        &self,
        session_id: &str,
    ) -> io::Result<std::sync::Arc<OfflineQueueLease>> {
        let session_id = self.validated_session_id(session_id)?.to_string();
        let directory = self.checkpoints_dir();
        fs::create_dir_all(&directory)?;
        let path = directory.join(format!("{session_id}.offline_queue.lock"));
        let file = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(path)?;
        let mut lock = fd_lock::RwLock::new(file);
        let guard = lock.try_write().map_err(|error| {
            io::Error::new(
                error.kind(),
                format!("Cannot open session {session_id}: its queued input is already open in another window, or its previous writes are still finishing ({error})"),
            )
        })?;
        // fd-lock's guard borrows its owner. Retain the underlying descriptor
        // instead so this lease can travel with asynchronous writes. Forgetting
        // this non-owning guard keeps the OS lock held; the final Arc explicitly
        // unlocks in Drop. The OS also releases it when the process crashes.
        std::mem::forget(guard);
        Ok(std::sync::Arc::new(OfflineQueueLease {
            session_id,
            _file: lock.into_inner(),
        }))
    }

    /// Park this session's offline queue (queued + draft messages).
    ///
    /// Queues are keyed per session (`checkpoints/<session_id>.offline_queue.json`)
    /// for exactly the reason checkpoints are: concurrent Codewhale instances
    /// must never overwrite — or delete — each other's unsent user text.
    ///
    /// A queue with no session id has no owner to restore it to, so parking is
    /// refused rather than written to a shared file where the next boot would
    /// destroy it.
    pub fn save_offline_queue_state(
        &self,
        state: &OfflineQueueState,
        session_id: Option<&str>,
    ) -> std::io::Result<PathBuf> {
        let session_id = session_id.ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "Offline queue cannot be parked without a session id",
            )
        })?;
        let path = self.validated_offline_queue_path(session_id)?;
        fs::create_dir_all(self.checkpoints_dir())?;
        let mut owned = state.clone();
        // The stamp is redundant with the file name; it stays because the UI's
        // restore path still compares it against the live session id.
        owned.session_id = Some(self.validated_session_id(session_id)?.to_string());
        let content = serde_json::to_string_pretty(&owned)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        write_atomic(&path, content.as_bytes())?;
        Ok(path)
    }

    /// Load one session's parked offline queue if present.
    pub fn load_offline_queue_state(
        &self,
        session_id: &str,
    ) -> std::io::Result<Option<OfflineQueueState>> {
        let path = self.validated_offline_queue_path(session_id)?;
        Ok(match Self::read_offline_queue_file(&path)? {
            Some(state) => Some(state),
            None => self.adopt_legacy_offline_queue(session_id, &path)?,
        })
    }

    /// Remove one named session's parked offline queue.
    pub fn clear_offline_queue_state_for(&self, session_id: &str) -> std::io::Result<()> {
        let path = self.validated_offline_queue_path(session_id)?;
        match fs::remove_file(&path) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        Ok(())
    }

    fn validated_offline_queue_path(&self, session_id: &str) -> std::io::Result<PathBuf> {
        let trimmed = self.validated_session_id(session_id)?;
        Ok(self
            .checkpoints_dir()
            .join(format!("{trimmed}{OFFLINE_QUEUE_SUFFIX}")))
    }

    fn read_offline_queue_file(path: &Path) -> std::io::Result<Option<OfflineQueueState>> {
        let content = match fs::read_to_string(path) {
            Ok(content) => content,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        let state: OfflineQueueState = serde_json::from_str(&content)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        if state.schema_version > CURRENT_QUEUE_SCHEMA_VERSION {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!(
                    "Offline queue schema v{} is newer than supported v{}",
                    state.schema_version, CURRENT_QUEUE_SCHEMA_VERSION
                ),
            ));
        }
        Ok(Some(state))
    }

    /// Migrate the pre-per-session global queue (`checkpoints/offline_queue.json`).
    ///
    /// It holds user-authored text, so it is adopted only by the session it was
    /// stamped for, and it is removed only once this session's copy is durably
    /// written. A queue stamped for someone else — or for nobody — is left
    /// exactly where it is, still readable, for its owner to claim.
    fn adopt_legacy_offline_queue(
        &self,
        session_id: &str,
        path: &Path,
    ) -> std::io::Result<Option<OfflineQueueState>> {
        let legacy = self.checkpoints_dir().join(OFFLINE_QUEUE_FILE);
        // A corrupt or future-schema legacy file must not fail this session's
        // boot: leave it on disk untouched and start with an empty queue.
        let Ok(Some(state)) = Self::read_offline_queue_file(&legacy) else {
            return Ok(None);
        };
        if state.session_id.as_deref() != Some(self.validated_session_id(session_id)?) {
            return Ok(None);
        }
        let content = serde_json::to_string_pretty(&state)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        fs::create_dir_all(self.checkpoints_dir())?;
        write_atomic(path, content.as_bytes())?;
        match fs::remove_file(&legacy) {
            Ok(()) => {}
            // A second instance of the same session can win the adoption
            // race: both read the legacy file, both write this session's
            // per-session copy, and the twin's remove already retired the
            // legacy one. The queue is durably adopted either way, so a
            // vanished legacy file is success here, not a boot error.
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        Ok(Some(state))
    }

    /// Read a session snapshot without repairing tool call/result pairs.
    ///
    /// This is the correct API for embedding hosts that inspect or update a
    /// durable session while an engine may still be executing a tool call.
    /// A dangling `tool_use` is not proof of a crashed process in that state.
    pub fn load_session_snapshot(&self, id: &str) -> std::io::Result<SavedSession> {
        self.load_session_snapshot_with_limit(id, None, false)
    }

    /// The same protected session parser with an explicit transport byte ceiling.
    /// A file within the ceiling is read capped before allocating or parsing its
    /// document; a larger one is parsed whole and accepted only when its
    /// carried form ([`SavedSession::transport_form`]) is within the ceiling.
    pub fn load_session_snapshot_bounded(
        &self,
        id: &str,
        limit: usize,
    ) -> io::Result<SavedSession> {
        self.load_session_snapshot_with_limit(id, Some(limit), false)
    }

    pub fn inspect_session_snapshot_bounded(
        &self,
        id: &str,
        limit: usize,
    ) -> io::Result<SavedSession> {
        use std::io::Read as _;
        let path = self.validated_session_path(id)?;
        let mut content = Vec::new();
        open_private_read_file(&path)?
            .take((limit as u64).saturating_add(1))
            .read_to_end(&mut content)?;
        if content.len() > limit {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Saved session exceeds the inspection limit",
            ));
        }
        let mut session = Self::decode_inspected_session(id, &path, &content)?;
        session.ensure_journal();
        Ok(session)
    }

    fn decode_inspected_session(id: &str, path: &Path, content: &[u8]) -> io::Result<SavedSession> {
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
        }
        Ok(session)
    }

    fn load_session_snapshot_with_limit(
        &self,
        id: &str,
        limit: Option<usize>,
        admission_held: bool,
    ) -> io::Result<SavedSession> {
        use std::io::Read;
        let path = self.validated_session_path(id)?;
        let mut oversized = false;
        let content = match limit {
            None => {
                let mut content = String::new();
                open_private_read_file(&path)?.read_to_string(&mut content)?;
                content
            }
            Some(limit) => {
                let mut file = open_private_read_file(&path)?;
                if file.metadata()?.len() > limit as u64 {
                    let before = file.metadata()?.len();
                    let mib = |bytes: u64| bytes as f64 / 1_048_576.0;
                    let projected = self
                        .compact_oversized_session(id, limit as u64)
                        .map_err(|error| {
                            io::Error::new(
                                error.kind(),
                                format!(
                                    "session exceeds its full-history transport limit and compaction failed: {error}; source retained"
                                ),
                            )
                        })?;
                    if let Some((projected, pruned_operations)) = projected {
                        let compaction = if pruned_operations {
                            "archiving its off-branch history and pruning ended operations"
                        } else {
                            "archiving its off-branch history"
                        };
                        let session_id = id.trim();
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            format!(
                                "session is {:.1} MiB and the full-history transport limit is {:.1} MiB; {compaction} would still hand over {:.1} MiB, counting the conversation once, so nothing was changed. Run `codewhale sessions export -- {session_id}` to preserve a full archive. If the extracted `session.json` is at most 256 MiB, open it in the TUI with `/load <path-to-session.json>`. Alternatively, run `codewhale sessions trim --apply -- {session_id}` to archive the oldest entries and bring this session under the limit",
                                mib(before),
                                mib(limit as u64),
                                mib(projected),
                            ),
                        ));
                    }
                    file = open_private_read_file(&path)?;
                    oversized = file.metadata()?.len() > limit as u64;
                }
                let mut bytes = Vec::new();
                if oversized {
                    file.read_to_end(&mut bytes)?;
                } else {
                    file.take((limit as u64).saturating_add(1))
                        .read_to_end(&mut bytes)?;
                }
                if !oversized && bytes.len() > limit {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "session grew beyond full-history transport bound; source retained",
                    ));
                }
                String::from_utf8(bytes)
                    .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?
            }
        };
        let mut session = Self::decode_inspected_session(id, &path, content.as_bytes())?;
        session.ensure_journal();
        self.hydrate_approval_receipts(&mut session)?;
        if admission_held {
            let (late_path, _) = self.late_usage_paths(id)?;
            Self::apply_late_usage_result(
                &mut session.metadata,
                Self::load_late_usage_unlocked(&late_path),
            );
        } else {
            self.apply_late_usage_to_metadata(&mut session.metadata);
        }
        if let Some(limit) = limit.filter(|_| oversized)
            && serde_json::to_vec(&session.transport_form())
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?
                .len()
                > limit
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "session grew beyond full-history transport bound; source retained",
            ));
        }

        let mut admission_entered = false;
        let mut capture = || -> io::Result<SessionObservation> {
            admission_entered = true;
            let observation = self.observe_session_admitted(id)?;
            if observation.document_sha256.as_deref()
                != Some(codewhale_runtime::hashing::sha256_hex(content.as_bytes()).as_str())
            {
                return Err(io::Error::new(
                    io::ErrorKind::ResourceBusy,
                    "session changed during its admitted load; reopen it",
                ));
            }
            Ok(observation)
        };
        let observation = if admission_held {
            capture()
        } else {
            self.with_session_observation(id, capture)
                .and_then(|observation| observation.ok_or_else(Self::retired_session_write_error))
        };
        match observation {
            Ok(observation) => {
                session.write_receipt = Some(SessionWriteReceipt::observed(observation))
            }
            Err(error)
                if error.kind() == io::ErrorKind::FileTooLarge
                    || (!admission_entered
                        && error.kind() != io::ErrorKind::NotFound
                        && session
                            .metadata
                            .cost
                            .unpriced_reasons
                            .contains(LATE_USAGE_UNAVAILABLE_REASON)) =>
            {
                if !self.validate_unadmitted_read(
                    id,
                    &path,
                    &codewhale_runtime::hashing::sha256_hex(content.as_bytes()),
                    admission_held,
                )? {
                    return Err(Self::retired_session_write_error());
                }
                session.write_receipt = None;
                tracing::warn!(session_id = %id, %error, "history loaded without publication authority");
            }
            Err(error) => return Err(error),
        }
        Ok(session)
    }

    /// Load and repair a session after a known process or engine restart.
    ///
    /// The returned repair remains in memory until the caller persists
    /// `recovery.session`. Keeping persistence explicit lets embedding hosts
    /// serialize recovery with their own transcript mutation lock.
    pub fn recover_session_for_resume(&self, id: &str) -> io::Result<SessionRecovery> {
        self.load_session_snapshot(id)
            .map(Self::repair_resume_snapshot)
    }

    fn repair_resume_snapshot(mut session: SavedSession) -> SessionRecovery {
        let repair = repair_recovered_session(&mut session);
        SessionRecovery {
            session,
            changed: !repair.is_empty(),
            repaired_call_count: repair.repaired_call_ids.len(),
            duplicate_result_count: repair.duplicate_result_ids.len(),
            orphan_result_count: repair.orphan_result_ids.len(),
        }
    }

    /// Load, repair, and durably persist a session being resumed.
    ///
    /// Resume is where a crash-repaired history becomes durable: the repaired
    /// record replaces the interrupted one so the same repair does not re-run
    /// on every later load. A persist failure is logged and the repaired
    /// in-memory session is still returned — a failed write-back must not
    /// strand the resume.
    pub fn resume_session(&self, id: &str) -> std::io::Result<SessionRecovery> {
        let recovery = self.resume_session_inner(id, None)?;
        // A resume is where a repaired history becomes durable, so the repair
        // counts are the dated record of what the conversation lost or had put
        // back. They name counts, never message bodies.
        codewhale_runtime::audit::log_sensitive_event(
            "session.resumed",
            serde_json::json!({
                "session_id": recovery.session.metadata.id,
                "repaired": recovery.changed,
                "repaired_call_count": recovery.repaired_call_count,
                "duplicate_result_count": recovery.duplicate_result_count,
                "orphan_result_count": recovery.orphan_result_count,
                "messages": recovery.session.messages.len(),
            }),
        );
        Ok(recovery)
    }

    fn resume_session_inner(
        &self,
        id: &str,
        workspace: Option<&Path>,
    ) -> io::Result<SessionRecovery> {
        let check_workspace = |session: &SavedSession| -> io::Result<()> {
            if workspace.is_some_and(|workspace| {
                !workspace_scope_matches(&session.metadata.workspace, workspace)
            }) {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "session belongs to another workspace",
                ));
            }
            Ok(())
        };
        let mut recovered = None;
        let mut admission_entered = false;
        let publication = self.with_session_write_admission(id, || {
            admission_entered = true;
            let session = self.load_session_snapshot_with_limit(id, None, true)?;
            check_workspace(&session)?;
            let recovery = Self::repair_resume_snapshot(session);
            let candidate = recovery.changed.then(|| recovery.session.clone());
            recovered = Some(recovery);
            let Some(candidate) = candidate else {
                return Ok(None);
            };
            let persisted = self.load_session_write_metadata(id)?;
            let metadata =
                self.write_session_admitted(candidate, JournalPrune::Keep, true, &persisted)?;
            let observation = self.observe_session_admitted(id)?;
            if let Some(recovery) = recovered.as_mut() {
                recovery.session.metadata = metadata.clone();
                recovery.session.write_receipt = Some(SessionWriteReceipt::observed(observation));
            }
            Ok(Some(metadata.mode.as_deref() == Some("exec")))
        });
        match publication {
            Ok(Some(Some(exec_mode))) => {
                if let Err(error) = self.cleanup_old_sessions_for_mode(None, Some(exec_mode)) {
                    tracing::warn!(session_id = %id, %error, "repaired session was committed but retention could not be inspected");
                }
            }
            Ok(Some(None)) => {}
            Ok(None) => return Err(Self::retired_session_write_error()),
            Err(error) if recovered.is_some() => {
                tracing::warn!(session_id = %id, error_kind = ?error.kind(), %error, "repaired session history could not be persisted; the repair will re-run on the next load");
            }
            Err(error) if !admission_entered => {
                let mut recovery = self.recover_session_for_resume(id)?;
                recovery.session.write_receipt = None;
                check_workspace(&recovery.session)?;
                tracing::warn!(session_id = %id, error_kind = ?error.kind(), %error, "session write admission failed; recovered history was left in memory without publication");
                return Ok(recovery);
            }
            Err(error) => return Err(error),
        }
        recovered.ok_or_else(|| {
            io::Error::other("session recovery completed without a captured history")
        })
    }

    /// [`Self::resume_session`] for a surface that will own and autosave the
    /// session: it first reserves the session's live lease, and refuses with
    /// `ResourceBusy` when another process has it open
    /// ([`Self::reserve_session_for_attach`]). The caller commits the
    /// returned lease once the session is applied.
    ///
    /// A session that was interrupted mid-turn is attached in its interrupted
    /// state: its crash checkpoint, when newer than the saved document, is
    /// promoted first. Attaching the older document instead dropped the
    /// in-flight turn, and the next autosave then cleared the only record of
    /// it while the turn's file edits stayed on disk.
    pub fn attach_session(&self, id: &str) -> std::io::Result<(SessionRecovery, SessionLease)> {
        self.attach_session_in_workspace(id, None)
    }

    pub fn attach_session_in_workspace(
        &self,
        id: &str,
        workspace: Option<&Path>,
    ) -> std::io::Result<(SessionRecovery, SessionLease)> {
        let lease = self.reserve_session_for_attach(id)?;
        self.promote_interrupted_checkpoint(id, workspace)?;
        let recovery = self.resume_session_inner(id, workspace)?;
        Ok((recovery, lease))
    }

    /// Persist `id`'s crash checkpoint as its saved document when the
    /// checkpoint is the newer of the two (or there is no document yet), then
    /// consume it. Callers hold the session's attach lease. A stale checkpoint
    /// never replaces a newer document; an unreadable document and a failed
    /// save leave both files as they were. The saved document is verified in
    /// full before its checkpoint is consumed under the same write admission.
    pub fn promote_interrupted_checkpoint(
        &self,
        id: &str,
        workspace: Option<&Path>,
    ) -> io::Result<()> {
        let published_mode = self.with_session_write_admission(id, || {
            let Some((mut checkpoint, legacy)) = self.recovery_checkpoint_with_source(id, false, true)? else {
                return Ok(None);
            };
            let persisted = self.load_session_write_metadata(id)?;
            if workspace.is_some_and(|workspace| !workspace_scope_matches(&checkpoint.metadata.workspace, workspace)) {
                return Err(io::Error::new(io::ErrorKind::PermissionDenied, "checkpoint belongs to another workspace"));
            }
            if let (Some(workspace), Some(saved)) = (workspace, persisted.saved.as_ref())
                && !workspace_scope_matches(&saved.workspace, workspace)
            {
                return Err(io::Error::new(io::ErrorKind::PermissionDenied, "saved session belongs to another workspace"));
            }
            Self::prepare_session_write(&mut checkpoint, &persisted, true)?;
            let published = if let Some(saved) = persisted.saved.as_ref() {
                let mut saved_session = self.load_session_snapshot_with_limit(id, None, true)?;
                if saved.updated_at >= checkpoint.metadata.updated_at {
                    let previous_binding = saved_session.metadata.runtime_store.clone();
                    Self::prepare_session_write(&mut saved_session, &persisted, true)?;
                    if saved_session.metadata.runtime_store != previous_binding {
                        Some(self.write_session_admitted(saved_session, JournalPrune::Keep, true, &persisted)?)
                    } else {
                        None
                    }
                } else {
                    Some(self.write_session_admitted(checkpoint, JournalPrune::Keep, true, &persisted)?)
                }
            } else {
                let path = self.validated_session_path(id)?;
                if !matches!(fs::symlink_metadata(path), Err(error) if error.kind() == io::ErrorKind::NotFound) {
                    return Err(io::Error::new(io::ErrorKind::AlreadyExists, "session destination is not vacant"));
                }
                Some(self.write_session_admitted(checkpoint, JournalPrune::Keep, true, &persisted)?)
            };
            if !legacy {
                self.clear_session_checkpoint_admitted(id)?;
            }
            Ok(published.map(|metadata| metadata.mode.as_deref() == Some("exec")))
        })?.ok_or_else(Self::retired_session_write_error)?;
        if let Some(exec_mode) = published_mode {
            self.cleanup_old_sessions_for_mode(None, Some(exec_mode))?;
        }
        Ok(())
    }

    /// [`Self::attach_session`] with a partial-ID prefix.
    pub fn attach_session_by_prefix(
        &self,
        prefix: &str,
    ) -> std::io::Result<(SessionRecovery, SessionLease)> {
        self.attach_session(&self.resolve_recoverable_session_id_prefix(prefix)?)
    }

    /// [`Self::attach_session`] for a session file `/load` has already read.
    /// Either way the surface becomes the writer of the id the file names, so
    /// a managed record and a foreign file take the same contract: the id's
    /// live lease is reserved first and refused while another window has it
    /// open. A managed record then resumes through the manager so its repair
    /// is persisted in place; a foreign file is not ours to rewrite, so its
    /// journal projection and repair stay in memory.
    pub fn attach_session_file(
        &self,
        parsed: SavedSession,
        path: &Path,
    ) -> std::io::Result<(SavedSession, SessionLease)> {
        if self.owns_session_path(&parsed.metadata.id, path) {
            return self
                .attach_session(&parsed.metadata.id)
                .map(|(recovery, lease)| (recovery.session, lease));
        }
        let lease = self.reserve_session_for_attach(&parsed.metadata.id)?;
        match self.load_session_metadata_by_id(&parsed.metadata.id) {
            Ok(saved) if saved.updated_at > parsed.metadata.updated_at => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::AlreadyExists,
                    format!(
                        "session {} has a newer saved record than {}; continue it with `/resume {}`, or move that record aside before loading this older copy",
                        parsed.metadata.id,
                        path.display(),
                        parsed.metadata.id
                    ),
                ));
            }
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        let mut session = parsed;
        session.write_receipt = None;
        if let Some(journal) = session.journal.as_ref() {
            validate_saved_journal(journal)?;
        }
        session.ensure_journal();
        repair_recovered_session(&mut session);
        Ok((session, lease))
    }

    /// [`Self::resume_session`] with a partial-ID prefix.
    pub fn resume_session_by_prefix(&self, prefix: &str) -> std::io::Result<SessionRecovery> {
        self.resume_session(&self.resolve_session_id_prefix(prefix)?)
    }

    /// True when `path` is this store's durable record for `id`. File-based
    /// session loads use it to decide whether a repair may be written back in
    /// place or must stay in memory (a foreign file is not ours to rewrite).
    pub fn owns_session_path(&self, id: &str, path: &Path) -> bool {
        let Ok(managed) = self.validated_session_path(id) else {
            return false;
        };
        managed == path
            || managed
                .canonicalize()
                .is_ok_and(|managed| path.canonicalize().is_ok_and(|path| managed == path))
    }

    /// Load a session by ID for the standalone CodeWhale resume flow.
    ///
    /// This preserves the historical recovery behavior for existing callers.
    /// Embedding hosts performing ordinary runtime reads should use
    /// [`Self::load_session_snapshot`] instead.
    pub fn load_session(&self, id: &str) -> std::io::Result<SavedSession> {
        self.recover_session_for_resume(id)
            .map(|recovery| recovery.session)
    }

    /// Load a session by partial ID prefix
    pub fn load_session_by_prefix(&self, prefix: &str) -> std::io::Result<SavedSession> {
        self.load_session(&self.resolve_session_id_prefix(prefix)?)
    }

    /// Resolve a unique ID without applying resume-time repair to its record.
    pub fn resolve_session_id_prefix(&self, prefix: &str) -> std::io::Result<String> {
        self.resolve_session_id_prefix_inner(prefix, false)
    }

    pub fn resolve_recoverable_session_id_prefix(&self, prefix: &str) -> std::io::Result<String> {
        self.resolve_session_id_prefix_inner(prefix, true)
    }

    fn resolve_session_id_prefix_inner(
        &self,
        prefix: &str,
        include_recovery: bool,
    ) -> std::io::Result<String> {
        let mut matches: Vec<_> = self
            .list_sessions()?
            .into_iter()
            .map(|session| session.id)
            .filter(|id| id.starts_with(prefix))
            .collect();
        for checkpoint in if include_recovery {
            self.list_checkpoints()?
        } else {
            Vec::new()
        } {
            let id = match &checkpoint.source {
                CheckpointSource::Session(id) => Some(id.clone()),
                CheckpointSource::Legacy => self
                    .checkpoint_metadata(&checkpoint)?
                    .map(|metadata| metadata.id),
            };
            if let Some(id) = id.filter(|id| id.starts_with(prefix)) {
                matches.push(id);
            }
        }
        matches.sort();
        matches.dedup();

        match matches.len() {
            0 => Err(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                format!("No session found with prefix: {prefix}"),
            )),
            1 => Ok(matches[0].clone()),
            _ => Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!(
                    "Ambiguous prefix '{}' matches {} sessions",
                    prefix,
                    matches.len()
                ),
            )),
        }
    }

    /// List all saved sessions, sorted by most recently updated
    pub fn list_sessions(&self) -> std::io::Result<Vec<SessionMetadata>> {
        Ok(self
            .list_session_records()?
            .into_iter()
            .map(|(_, mut metadata)| {
                self.apply_late_usage_to_metadata(&mut metadata);
                metadata
            })
            .collect())
    }

    pub fn list_sessions_lenient(&self) -> Vec<SessionMetadata> {
        let catalog = match self.scan_session_records() {
            Ok(catalog) => catalog,
            Err(error) => {
                tracing::warn!(%error, "session listing failed; showing no sessions");
                return Vec::new();
            }
        };
        if let Some(warning) = catalog.warning() {
            tracing::warn!(%warning, "session listing is incomplete; showing the readable ones");
        }
        let mut sessions: Vec<_> = catalog
            .records
            .into_iter()
            .map(|(_, mut metadata)| {
                self.apply_late_usage_to_metadata(&mut metadata);
                metadata
            })
            .collect();
        sessions.sort_by_key(|session| std::cmp::Reverse(session.updated_at));
        sessions
    }

    pub fn list_sessions_with_recovery(
        &self,
    ) -> std::io::Result<(
        Vec<SessionMetadata>,
        std::collections::HashSet<String>,
        Option<String>,
    )> {
        let catalog = self.scan_session_records()?;
        let mut warning = catalog.warning();
        let mut sessions: Vec<_> = catalog
            .records
            .into_iter()
            .map(|(_, mut metadata)| {
                self.apply_late_usage_to_metadata(&mut metadata);
                metadata
            })
            .collect();
        let mut positions: std::collections::HashMap<String, usize> = sessions
            .iter()
            .enumerate()
            .map(|(index, session)| (session.id.clone(), index))
            .collect();
        let saved: std::collections::HashSet<String> = positions.keys().cloned().collect();
        let mut recovery = std::collections::HashSet::new();
        let checkpoints = match self.list_checkpoints() {
            Ok(checkpoints) => checkpoints,
            Err(error) => {
                warning.get_or_insert_with(|| error.to_string());
                Vec::new()
            }
        };
        for checkpoint in checkpoints {
            if let CheckpointSource::Session(id) = &checkpoint.source
                && self.is_session_live_anywhere(id)
            {
                continue;
            }
            let metadata = match self.checkpoint_metadata(&checkpoint) {
                Ok(Some(metadata)) => metadata,
                Ok(None) => continue,
                Err(error) => {
                    warning.get_or_insert_with(|| error.to_string());
                    continue;
                }
            };
            let id = &metadata.id;
            if self.is_session_live_anywhere(id) {
                continue;
            }
            if let Some(index) = positions.get(id).copied() {
                let existing = &mut sessions[index];
                if saved.contains(id) && metadata.updated_at > existing.updated_at {
                    if !workspace_scope_matches(&metadata.workspace, &existing.workspace) {
                        warning.get_or_insert_with(|| "recovery checkpoint and saved session belong to different workspaces".to_string());
                        continue;
                    }
                    recovery.insert(id.clone());
                    let mut metadata = metadata;
                    metadata.title = existing.title.clone();
                    metadata.title_is_custom = existing.title_is_custom;
                    metadata.archived = existing.archived;
                    metadata.created_at = existing.created_at;
                    metadata.parent_session_id = existing.parent_session_id.clone();
                    metadata.forked_from_message_count = existing.forked_from_message_count;
                    metadata.runtime_store = existing.runtime_store.clone();
                    *existing = metadata;
                } else if recovery.contains(id)
                    && !saved.contains(id)
                    && metadata.updated_at > existing.updated_at
                {
                    *existing = metadata;
                }
                continue;
            }
            let Ok(path) = self.validated_session_path(id) else {
                continue;
            };
            if !matches!(fs::symlink_metadata(path), Err(error) if error.kind() == io::ErrorKind::NotFound)
            {
                continue;
            }
            recovery.insert(id.clone());
            positions.insert(id.clone(), sessions.len());
            sessions.push(metadata);
        }
        sessions.sort_by_key(|session| std::cmp::Reverse(session.updated_at));
        Ok((sessions, recovery, warning))
    }

    pub fn checkpoint_metadata(
        &self,
        checkpoint: &CheckpointRef,
    ) -> io::Result<Option<SessionMetadata>> {
        let metadata = Self::load_checkpoint_metadata(&checkpoint.path)?;
        let id = &metadata.id;
        self.validated_checkpoint_path(id)?;
        if matches!(&checkpoint.source, CheckpointSource::Session(name) if name != id) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "checkpoint identity mismatch",
            ));
        }
        if self.with_session_read_lock(id, Self::late_usage_is_deleted)? {
            return Ok(None);
        }
        Ok(Some(metadata))
    }

    fn load_checkpoint_metadata(path: &Path) -> io::Result<SessionMetadata> {
        Self::load_session_metadata(path)
    }

    /// [`Self::list_sessions`] without the late-usage cost overlay, keeping
    /// the file each record was read from.
    /// A record's file is not always `<id>.json`: early builds wrote
    /// `session_<timestamp>.json`, and retention must address those by path.
    fn list_session_records(&self) -> io::Result<Vec<(PathBuf, SessionMetadata)>> {
        self.scan_session_records()?.into_complete()
    }

    fn is_session_document(path: &Path) -> bool {
        path.extension().is_some_and(|ext| ext == "json")
            && path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .is_some_and(|stem| {
                    stem != SESSION_BOOT_OWNERS_STEM
                        && codewhale_runtime::artifacts::is_valid_session_id(stem)
                })
    }

    pub fn saved_session_count(&self) -> io::Result<usize> {
        let mut count = 0;
        for entry in fs::read_dir(&self.sessions_dir)? {
            let path = entry?.path();
            if !Self::is_session_document(&path) {
                continue;
            }
            if let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) {
                match self.with_session_read_lock(stem, Self::late_usage_is_deleted) {
                    Ok(true) => continue,
                    Ok(false) => {}
                    Err(error) => {
                        tracing::warn!(session_id = %stem, %error, "late usage deletion check failed during session count");
                    }
                }
            }
            count += 1;
        }
        Ok(count)
    }

    fn scan_session_records(&self) -> io::Result<SessionCatalog> {
        let mut catalog = SessionCatalog::default();
        for entry in fs::read_dir(&self.sessions_dir)? {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => {
                    catalog.failures.push((self.sessions_dir.clone(), error));
                    continue;
                }
            };
            let path = entry.path();
            if !Self::is_session_document(&path) {
                continue;
            }
            match Self::load_session_metadata(&path) {
                Ok(metadata) => {
                    match self.with_session_read_lock(&metadata.id, Self::late_usage_is_deleted) {
                        Ok(true) => continue,
                        Ok(false) => catalog.records.push((path, metadata)),
                        Err(error) => {
                            tracing::warn!(session_id = %metadata.id, %error, "late usage deletion check failed during catalog scan");
                            catalog.records.push((path, metadata));
                        }
                    }
                }
                Err(error) => catalog.failures.push((path, error)),
            }
        }
        catalog
            .records
            .sort_by_key(|(_, metadata)| std::cmp::Reverse(metadata.updated_at));
        Ok(catalog)
    }

    /// Set the durable archive flag on a saved session and return the
    /// resulting metadata.
    ///
    /// This is the single writer for the flag: the picker, the `/sessions`
    /// command, and `PATCH /v1/sessions/{id}` all route through it so the TUI
    /// and the web dashboard cannot drift into two archive notions. A no-op
    /// call (already in the requested state) still returns the metadata and
    /// does not rewrite the file.
    pub fn set_session_archived(
        &self,
        id: &str,
        archived: bool,
        mutator: SessionMutator,
    ) -> std::io::Result<SessionMetadata> {
        self.mutate_session_lifecycle(id, mutator, |metadata| {
            if metadata.archived == archived {
                return false;
            }
            metadata.archived = archived;
            true
        })
    }

    /// Rename a saved session and return the resulting metadata.
    ///
    /// Titles are trimmed and bounded to [`MAX_SESSION_TITLE_CHARS`]
    /// characters (counted in `char`s, not bytes, so a CJK or emoji title is
    /// not truncated mid-scalar). Created-at and fork lineage are untouched.
    pub fn rename_session(
        &self,
        id: &str,
        title: &str,
        mutator: SessionMutator,
    ) -> std::io::Result<SessionMetadata> {
        let title = normalize_session_title(title)?;
        self.mutate_session_lifecycle(id, mutator, |metadata| {
            if metadata.title == title && metadata.title_is_custom {
                return false;
            }
            metadata.title = title;
            metadata.title_is_custom = true;
            true
        })
    }

    /// Load only the metadata from a session file within a bounded prefix.
    pub fn load_session_metadata(path: &Path) -> io::Result<SessionMetadata> {
        use std::io::Read as _;

        const PREFIX_BYTES: usize = 64 * 1024;
        let mut file = open_private_read_file(path)?;
        let mut bytes = Vec::with_capacity(PREFIX_BYTES);
        let mut target = PREFIX_BYTES;
        loop {
            let requested = target - bytes.len();
            let count = file
                .by_ref()
                .take(requested as u64)
                .read_to_end(&mut bytes)?;
            let text = utf8_prefix(&bytes);
            const SCHEMA_KEY: &[u8] = b"\"schema_version\"";
            if let Some(offset) = find_json_key(text.as_bytes(), SCHEMA_KEY)
                && let Some(value) = text[offset + SCHEMA_KEY.len()..]
                    .trim_start()
                    .strip_prefix(':')
                && let Some(Ok(version)) = serde_json::Deserializer::from_str(value)
                    .into_iter::<u64>()
                    .next()
                && version > u64::from(CURRENT_SESSION_SCHEMA_VERSION)
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!(
                        "Session schema v{version} is newer than supported v{CURRENT_SESSION_SCHEMA_VERSION}; source retained"
                    ),
                ));
            }
            if let Some(mut metadata) = extract_top_level_metadata(&bytes) {
                apply_legacy_title_recovery(&mut metadata, &bytes);
                return Ok(metadata);
            }
            if count < requested {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "session file missing parseable `metadata` block",
                ));
            }
            if target == SESSION_METADATA_READ_LIMIT {
                return Err(io::Error::new(
                    io::ErrorKind::FileTooLarge,
                    "session metadata could not be read within the 16 MiB inspection limit; the file was left unchanged",
                ));
            }
            target = (target * 2).min(SESSION_METADATA_READ_LIMIT);
        }
    }

    /// Whether `remove_session` has anything of `id`'s to act on: its
    /// document, a recovery checkpoint (its own, or the legacy slot it
    /// originated), or a deletion marker whose cleanup a retry finishes. The
    /// same test `remove_session` repeats under the session's lock, made
    /// before any lease or lock file is created for the id.
    fn session_may_have_records(&self, id: &str, path: &Path) -> io::Result<bool> {
        match fs::symlink_metadata(path) {
            Ok(_) => return Ok(true),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        if let Ok(checkpoint) = self.validated_checkpoint_path(id)
            && checkpoint.try_exists()?
        {
            return Ok(true);
        }
        if matches!(self.legacy_checkpoint_origin(), Ok(Some(origin)) if origin == id.trim()) {
            return Ok(true);
        }
        let (late_path, _) = self.late_usage_paths(id)?;
        Self::late_usage_is_deleted(&late_path)
    }

    /// Delete a session and its recovery checkpoints, retiring its origin.
    pub fn delete_session(&self, id: &str) -> std::io::Result<()> {
        self.remove_session(id, SessionRemoval::Explicit)
    }

    /// Remove the pre-import copy of `session_path` that the first
    /// graph-bearing write kept (see `archive_before_first_graph_write`): it is
    /// the same transcript, so a deleted session must not survive in it.
    ///
    /// A linked archive directory is not followed, as the late-usage store
    /// refuses one: deletion must not reach a same-named file elsewhere.
    fn remove_import_archive_copy(&self, session_path: &Path) -> io::Result<()> {
        let Some(name) = session_path.file_name() else {
            return Ok(());
        };
        let dir = self.sessions_dir.join(WORK_GRAPH_IMPORT_ARCHIVE_DIR);
        match fs::symlink_metadata(&dir) {
            Ok(metadata)
                if codewhale_util::path_identity::metadata_is_link_or_reparse(&metadata) =>
            {
                tracing::warn!(
                    path = %dir.display(),
                    "work-graph import archive is a link; its copies were not removed"
                );
                return Ok(());
            }
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error),
        }
        match fs::remove_file(dir.join(name)) {
            Ok(()) => {
                sync_directory(&dir);
                Ok(())
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        }
    }

    fn remove_session(&self, id: &str, removal: SessionRemoval) -> std::io::Result<()> {
        let path = self.validated_session_path(id)?;
        // Reserving the lease creates `.late-usage/<id>.live`; an id with
        // nothing to remove must not leave one behind. The authoritative
        // check below repeats this under the session's lock.
        if !self.session_may_have_records(id, &path)? {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("Session '{}' not found", id.trim()),
            ));
        }
        let _lease = self.reserve_session_for_external_write(id)?;
        // Older ordinary snapshots may use a name reserved by the checkpoint
        // directory. Such a name must never address its shared legacy files.
        let checkpoint = self.validated_checkpoint_path(id).ok();
        let (late_path, lock_path) = self.ensure_late_usage_paths(id)?;
        let lock_file = open_private_lock_file(&lock_path)?;
        let mut lock = fd_lock::RwLock::new(lock_file);
        let _guard = lock.write()?;
        let already_deleted = Self::late_usage_is_deleted(&late_path)?;
        let legacy_origin = self.legacy_checkpoint_origin();
        if matches!(removal, SessionRemoval::Explicit)
            && let Err(error) = &legacy_origin
        {
            return Err(io::Error::new(
                error.kind(),
                format!(
                    "cannot verify the shared legacy checkpoint before deleting this session: {error}"
                ),
            ));
        }
        let owns_legacy_checkpoint =
            matches!(&legacy_origin, Ok(Some(origin)) if origin == id.trim());
        if matches!(removal, SessionRemoval::Explicit) && owns_legacy_checkpoint && !already_deleted
        {
            return Err(io::Error::other(
                "this session has a shared legacy checkpoint; remove that checkpoint separately before deleting the session",
            ));
        }
        let has_recovery = match checkpoint.as_ref() {
            Some(path) => path.try_exists()?,
            None => false,
        } || owns_legacy_checkpoint;
        if !already_deleted {
            // An unknown id must not acquire a deletion marker. A prior
            // tombstone, however, lets a retry finish interrupted cleanup.
            match fs::symlink_metadata(&path) {
                Ok(_) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound && has_recovery => {}
                Err(error) => return Err(error),
            }
        }
        if matches!(removal, SessionRemoval::Retention) && !already_deleted {
            // Retention never acts on an uncertain origin. An unreadable
            // legacy checkpoint may be this id's crash recovery, and a
            // damaged recovery leaves the ordinary snapshot as the only
            // readable copy of the conversation. Fail closed: keep every byte
            // and let the caller skip this record.
            if let Err(error) = &legacy_origin {
                return Err(io::Error::new(
                    error.kind(),
                    format!(
                        "retention left session '{}' untouched: the legacy checkpoint's origin is unreadable ({error})",
                        id.trim()
                    ),
                ));
            }
        }
        if matches!(removal, SessionRemoval::Retention) && has_recovery && !already_deleted {
            // Retention owns the ordinary snapshot, not crash recovery. Keep
            // the origin and its accounting/evidence writable for resume.
            match fs::remove_file(&path) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
            // The pre-import copy is an older ordinary snapshot, not recovery.
            let result = self.remove_import_archive_copy(&path);
            sync_directory(&self.sessions_dir);
            return result;
        }
        // The store this document is bound to is named by its binding, not by
        // its id: a host store usually sits under another conversation's
        // directory. Read it before the document is gone (#6144 P2).
        let bound_store = match self.load_session_metadata_by_id_raw(id) {
            Ok(metadata) => metadata.runtime_store,
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(error),
        };
        self.save_session_goal(id, None)?;
        // Publish the tombstone before removing data. A crash or a delayed
        // callback can no longer re-create this session's accounting. The
        // stable lock inode must never be removed or atomically replaced.
        if !already_deleted {
            write_atomic(&late_path.with_extension("deleted"), LATE_USAGE_DELETED)?;
        }
        match fs::remove_file(&path) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        match fs::remove_file(&late_path) {
            Ok(()) => {
                if let Some(parent) = late_path.parent()
                    && parent != self.sessions_dir.as_path()
                {
                    sync_directory(parent);
                }
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        if let Some(checkpoint) = checkpoint {
            match fs::remove_file(&checkpoint) {
                Ok(()) => {
                    if let Some(parent) = checkpoint.parent()
                        && parent != self.sessions_dir.as_path()
                    {
                        sync_directory(parent);
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
        }
        self.remove_import_archive_copy(&path)?;
        self.remove_journal_archive(id)?;
        self.clear_session_boot_owner(id);
        let session_dir = self.sessions_dir.join(id.trim());
        let mut removed_in_session_dir = false;
        if session_dir.exists() {
            if codewhale_util::path_identity::metadata_is_link_or_reparse(&fs::symlink_metadata(
                &session_dir,
            )?) {
                // Preserve remove_dir_all's existing no-follow behavior.
                fs::remove_dir_all(&session_dir)?;
                sync_directory(&self.sessions_dir);
                return Ok(());
            }
            // Other conversations and automations can share this host's Runtime
            // authority. Deleting a transcript must never delete that store —
            // including a `runtime-recovered-*` sibling, which another
            // document may be bound to.
            for entry in fs::read_dir(&session_dir)? {
                let entry = entry?;
                if is_runtime_store_dir_name(&entry.file_name()) {
                    continue;
                }
                if entry.file_type()?.is_dir() {
                    fs::remove_dir_all(entry.path())?;
                } else {
                    fs::remove_file(entry.path())?;
                }
                removed_in_session_dir = true;
            }
        }
        self.retire_released_stores(id, bound_store);
        if session_dir.is_dir() && fs::read_dir(&session_dir)?.next().is_none() {
            fs::remove_dir(&session_dir)?;
        } else if removed_in_session_dir && session_dir.is_dir() {
            sync_directory(&session_dir);
        }
        sync_directory(&self.sessions_dir);
        Ok(())
    }

    /// Set aside the stores a deleted document released — the one its
    /// binding names, and any left under its own directory — when nothing
    /// else binds them and they hold no work. Never unlinks; a store in use,
    /// holding work, or bound elsewhere stays exactly where it is (#6144 P2).
    fn retire_released_stores(
        &self,
        id: &str,
        bound_store: Option<crate::runtime_threads::RuntimeStoreBinding>,
    ) {
        let mut candidates: Vec<PathBuf> = bound_store
            .map(|binding| binding.data_dir)
            .into_iter()
            .collect();
        if let Ok(entries) = fs::read_dir(self.sessions_dir.join(id.trim())) {
            candidates.extend(
                entries
                    .flatten()
                    .filter(|entry| is_runtime_store_dir_name(&entry.file_name()))
                    .map(|entry| entry.path()),
            );
        }
        for store in candidates {
            crate::session_reconcile::retire_unbound_store(self, &store, "session deleted");
        }
    }

    /// Clean up old sessions to stay within each mode's active cap.
    #[cfg(any(test, feature = "test-support"))]
    pub fn cleanup_old_sessions(&self) -> std::io::Result<()> {
        self.cleanup_old_sessions_keeping(None)
    }

    /// As `Self::cleanup_old_sessions`, but never touches `keep` — the
    /// session being resumed at boot. Without this, a background cleanup that
    /// races session restore can retire the just-resumed session when 50+
    /// newer records exist (its `updated_at` is not bumped until first save).
    ///
    /// The cap counts *active* transcripts separately for exec and interactive
    /// modes: archived records sit outside it until the user prunes them, and
    /// empty auto-created stubs get their own small cap per mode so they can
    /// never push a real transcript out (#6136, #6137).
    /// A transcript past the cap is archived, never unlinked; the store's
    /// destructive paths stay the explicit user actions.
    pub fn cleanup_old_sessions_keeping(&self, keep: Option<&str>) -> std::io::Result<()> {
        self.cleanup_old_sessions_for_mode(keep, None)
    }

    fn cleanup_old_sessions_for_mode(
        &self,
        keep: Option<&str>,
        exec_mode: Option<bool>,
    ) -> std::io::Result<()> {
        // Archiving saves the record, and every save runs retention again.
        // Drain a backlog in one pass here instead of nesting one cleanup per
        // archived transcript.
        if self
            .retention_in_progress
            .swap(true, std::sync::atomic::Ordering::SeqCst)
        {
            return Ok(());
        }
        let result = self.cleanup_old_sessions_inner(keep, exec_mode);
        self.retention_in_progress
            .store(false, std::sync::atomic::Ordering::SeqCst);
        result
    }

    fn cleanup_old_sessions_inner(
        &self,
        keep: Option<&str>,
        exec_mode: Option<bool>,
    ) -> std::io::Result<()> {
        let catalog = self.scan_session_records()?;
        if let Some(warning) = catalog.warning() {
            tracing::warn!(target: "session", %warning, "retention left sessions untouched because the catalog is incomplete");
            return Ok(());
        }
        let records = catalog.records;

        // What retention owes each class (#6136/#6137): archived records are
        // already outside the cap; empty auto-created stubs are junk the
        // product writes on every boot and are capped apart so they can never
        // occupy a transcript's slot; exec and interactive sessions carry
        // independent MAX_SESSIONS windows.
        let mut active: [Vec<&SessionMetadata>; 2] = Default::default();
        let mut stubs: [Vec<(&Path, &SessionMetadata)>; 2] = Default::default();
        for (path, session) in &records {
            let is_exec = session.mode.as_deref() == Some("exec");
            if session.archived || exec_mode.is_some_and(|expected| expected != is_exec) {
                continue;
            }
            let mode = usize::from(is_exec);
            if is_empty_auto_created_session(session) {
                stubs[mode].push((path, session));
            } else {
                active[mode].push(session);
            }
        }

        for session in active
            .iter()
            .flat_map(|sessions| sessions.iter().skip(MAX_SESSIONS))
        {
            if keep.is_some_and(|id| id == session.id) {
                continue;
            }
            // `External` keeps the live-session guard honest: a record
            // another process is driving is not ours to retire.
            if let Err(err) = self.set_session_archived(&session.id, true, SessionMutator::External)
            {
                tracing::warn!(
                    target: "session",
                    session = session.id,
                    ?err,
                    "retention could not archive a transcript past the cap; it stays active"
                );
            }
        }

        for (listed_path, session) in stubs
            .iter()
            .flat_map(|sessions| sessions.iter().skip(MAX_EMPTY_SESSION_STUBS))
        {
            if keep.is_some_and(|id| id == session.id) {
                continue;
            }
            if let Err(err) = self.retire_empty_stub(listed_path, &session.id) {
                tracing::warn!(
                    target: "session",
                    session = session.id,
                    ?err,
                    "retention could not remove an empty session stub"
                );
            }
        }

        // A directory without a top-level session snapshot is not proof of an
        // orphan: runtime threads and automations own independent durable stores,
        // including in other processes and before their first snapshot. Retention
        // only retires records it listed above; never infer authority to delete
        // other directories from an absent transcript or process-local claim.

        Ok(())
    }

    /// Retire one empty auto-created stub that retention listed at
    /// `listed_path`.
    ///
    /// Early builds wrote records as `session_<timestamp>.json`, so the file
    /// retention listed is not always `<id>.json`. Removing such a stub by id
    /// could never find it: it was listed again, failed with `NotFound`, and
    /// warned on every launch forever. That record has no id-addressed
    /// accounting, checkpoint, or directory (nothing could reach it by id), so
    /// retiring it is removing exactly the file that was listed. A stub that
    /// is already gone when removal runs (another process's retention got
    /// there first) is already removed, not an error.
    fn retire_empty_stub(&self, listed_path: &Path, id: &str) -> std::io::Result<()> {
        let canonical = self.validated_session_path(id)?;
        let result = if listed_path == canonical {
            self.remove_session(id, SessionRemoval::Retention)
        } else {
            let _lease = self.reserve_session_for_external_write(id)?;
            fs::remove_file(listed_path)
        };
        match result {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            other => other,
        }
    }

    /// Remove session files whose `updated_at` is older than `max_age`
    /// from the persisted-sessions directory. Returns the number of
    /// records pruned. Building block for #406's phase-2 auto-archive
    /// on boot; today the user-facing entry point is the
    /// `/sessions prune <days>` slash command.
    ///
    /// Crash-recovery safety: skips the per-session checkpoint files
    /// (`checkpoints/<session_id>.json`), the legacy single-slot
    /// checkpoint (`checkpoints/latest.json`), and any file under `checkpoints/`
    /// — those are owned by the checkpoint subsystem and live with
    /// stricter durability rules. Only top-level `<session_id>.json`
    /// files are candidates.
    ///
    /// `max_age` is checked against the metadata's `updated_at`
    /// timestamp embedded in the JSON, not the filesystem mtime — the
    /// user may have rsynced their `~/.deepseek` between machines and
    /// fs mtimes can lie.
    pub fn prune_sessions_older_than(
        &self,
        max_age: std::time::Duration,
    ) -> std::io::Result<usize> {
        self.prune_sessions_older_than_keeping(max_age, None)
    }

    /// As [`Self::prune_sessions_older_than`], but never deletes `keep` — the
    /// active session. A just-resumed session's `updated_at` is stale until
    /// its first post-resume save, so an age prune could otherwise delete the
    /// live session out from under the TUI.
    pub fn prune_sessions_older_than_keeping(
        &self,
        max_age: std::time::Duration,
        keep: Option<&str>,
    ) -> std::io::Result<usize> {
        // A max_age too large to represent (or to subtract from now) means
        // nothing can be old enough to prune — keep everything instead of
        // panicking on DateTime underflow or inventing a fallback horizon.
        let Some(cutoff) = chrono::Duration::from_std(max_age)
            .ok()
            .and_then(|age| Utc::now().checked_sub_signed(age))
        else {
            return Ok(0);
        };
        let sessions = self.list_sessions()?;
        let mut pruned = 0usize;
        for session in sessions {
            if keep.is_some_and(|id| id == session.id) {
                continue;
            }
            if session.updated_at < cutoff {
                if let Err(err) = self.remove_session(&session.id, SessionRemoval::Retention) {
                    tracing::warn!(
                        target: "session",
                        session = session.id,
                        ?err,
                        "session prune skipped a record",
                    );
                    continue;
                }
                pruned += 1;
            }
        }
        Ok(pruned)
    }

    /// Get the most recent session scoped to the current workspace.
    ///
    /// Archived sessions are skipped: archiving is the user saying "not this
    /// one", and `--continue` / auto-resume must honour that rather than
    /// dragging a put-away session back.
    pub fn get_latest_session_for_workspace(
        &self,
        workspace: &Path,
    ) -> std::io::Result<Option<SessionMetadata>> {
        let sessions = self.list_sessions()?;
        Ok(sessions.into_iter().find(|session| {
            !session.archived
                && workspace_scope_matches(&session.workspace, workspace)
                && !is_empty_auto_created_session(session)
        }))
    }

    /// Search sessions by title
    pub fn search_sessions(&self, query: &str) -> std::io::Result<Vec<SessionMetadata>> {
        let query_lower = query.to_lowercase();
        let sessions = self.list_sessions()?;

        Ok(sessions
            .into_iter()
            .filter(|s| s.title.to_lowercase().contains(&query_lower))
            .collect())
    }

    pub fn missing_workspace_session_hint(&self, current_workspace: &Path) -> Option<PathBuf> {
        let catalog = self.scan_session_records().ok()?;
        let current_abs = make_absolute_lexical(current_workspace).ok();
        let current_parent = current_abs
            .as_deref()
            .and_then(Path::parent)
            .or_else(|| current_workspace.parent())
            .map(canonicalize_existing_prefix);
        let current_name = current_workspace.file_name();
        catalog.records.into_iter().find_map(|(_, session)| {
            if session.archived
                || is_empty_auto_created_session(&session)
                || workspace_scope_matches(&session.workspace, current_workspace)
                || session.workspace.exists()
            {
                return None;
            }
            let same_parent = session
                .workspace
                .parent()
                .map(canonicalize_existing_prefix)
                .zip(current_parent.as_ref())
                .is_some_and(|(lhs, rhs)| lhs == *rhs);
            let same_leaf = session
                .workspace
                .file_name()
                .zip(current_name)
                .is_some_and(|(lhs, rhs)| lhs == rhs);
            (same_parent || same_leaf).then_some(session.workspace)
        })
    }

    pub fn migrate_workspace(
        &self,
        options: &WorkspaceMigrationOptions,
    ) -> std::io::Result<WorkspaceMigrationReport> {
        struct MigrationCheckpointEntry {
            path: PathBuf,
            legacy: bool,
            metadata: Option<SessionMetadata>,
            error: Option<String>,
        }

        let old_abs = make_absolute_lexical(&options.old_path)?;
        let new_abs = make_absolute_lexical(&options.new_path)?;
        let old_is_symlink =
            fs::symlink_metadata(&old_abs).is_ok_and(|meta| meta.file_type().is_symlink());
        let resolved_old = if old_is_symlink {
            old_abs
                .parent()
                .zip(old_abs.file_name())
                .map(|(parent, name)| canonicalize_existing_prefix(parent).join(name))
                .unwrap_or_else(|| old_abs.clone())
        } else {
            canonicalize_existing_prefix(&old_abs)
        };
        let resolved_new = if new_abs.exists() {
            if !new_abs.is_dir() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!(
                        "New workspace path {} is not a directory",
                        options.new_path.display()
                    ),
                ));
            }
            fs::canonicalize(&new_abs)?
        } else if options.dry_run {
            canonicalize_existing_prefix(&new_abs)
        } else {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!(
                    "New workspace directory {} does not exist",
                    options.new_path.display()
                ),
            ));
        };
        let old_norm = normalize_workspace_path_for_compare(&old_abs);
        let new_norm = normalize_workspace_path_for_compare(&resolved_new);
        if old_norm == new_norm {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Old and new workspace paths are identical",
            ));
        }
        let resolved_old_cmp = normalize_workspace_path_for_compare(&resolved_old);
        if resolved_old_cmp == new_norm
            || strip_workspace_prefix(&old_abs, &new_abs).is_some()
            || strip_workspace_prefix(&new_abs, &old_abs).is_some()
            || strip_workspace_prefix(&old_abs, &resolved_new).is_some()
            || strip_workspace_prefix(&resolved_new, &old_abs).is_some()
            || strip_workspace_prefix(&resolved_old, &resolved_new).is_some()
            || strip_workspace_prefix(&resolved_new, &resolved_old).is_some()
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Old and new workspace paths cannot overlap",
            ));
        }

        let remap = |workspace: &Path| {
            let mapped =
                remap_workspace_path(workspace, &old_abs, &resolved_new).or_else(|| {
                    (!old_is_symlink
                        && normalize_workspace_path_for_compare(&resolved_old)
                            != normalize_workspace_path_for_compare(&resolved_new))
                    .then(|| remap_workspace_path(workspace, &resolved_old, &resolved_new))
                    .flatten()
                })?;
            (normalize_workspace_path_for_compare(workspace)
                != normalize_workspace_path_for_compare(&mapped))
            .then_some(mapped)
        };
        let matches_old = |workspace: &Path| remap(workspace).is_some();
        let is_under_new = |workspace: &Path| {
            let abs =
                make_absolute_lexical(workspace).unwrap_or_else(|_| clean_lexical_path(workspace));
            let canonical_abs = canonicalize_existing_prefix(&abs);
            paths_equivalent(workspace, &resolved_new)
                || strip_workspace_prefix(&abs, &new_abs).is_some()
                || strip_workspace_prefix(&abs, &resolved_new).is_some()
                || strip_workspace_prefix(&canonical_abs, &resolved_new).is_some()
        };

        let mut report = WorkspaceMigrationReport {
            old_path: old_abs.clone(),
            new_path: resolved_new.clone(),
            ..Default::default()
        };

        let catalog = self.scan_session_records()?;
        if let Some(warning) = catalog.warning() {
            report.unreadable.push(warning);
        }
        let mut docs_by_id: BTreeMap<String, SessionMetadata> = BTreeMap::new();
        for (path, metadata) in catalog.records {
            if path.file_stem().and_then(|s| s.to_str()) != Some(metadata.id.as_str()) {
                report.unreadable.push(format!(
                    "{}: session id {} does not match filename",
                    path.display(),
                    metadata.id
                ));
                continue;
            }
            docs_by_id.insert(metadata.id.clone(), metadata);
        }
        let mut ckpts_by_id: BTreeMap<String, Vec<MigrationCheckpointEntry>> = BTreeMap::new();
        match self.list_checkpoints() {
            Ok(checkpoints) => {
                for checkpoint in checkpoints {
                    let is_legacy = matches!(checkpoint.source, CheckpointSource::Legacy);
                    match self.checkpoint_metadata(&checkpoint) {
                        Ok(Some(metadata)) => {
                            let id = metadata.id.clone();
                            ckpts_by_id
                                .entry(id)
                                .or_default()
                                .push(MigrationCheckpointEntry {
                                    path: checkpoint.path,
                                    legacy: is_legacy,
                                    metadata: Some(metadata),
                                    error: None,
                                });
                        }
                        Ok(None) => {}
                        Err(error) => {
                            if let CheckpointSource::Session(ref id) = checkpoint.source {
                                ckpts_by_id.entry(id.clone()).or_default().push(
                                    MigrationCheckpointEntry {
                                        path: checkpoint.path.clone(),
                                        legacy: false,
                                        metadata: None,
                                        error: Some(format!(
                                            "{}: {error}",
                                            checkpoint.path.display()
                                        )),
                                    },
                                );
                            } else {
                                report
                                    .unreadable
                                    .push(format!("{}: {error}", checkpoint.path.display()));
                            }
                        }
                    }
                }
            }
            Err(error) => {
                report
                    .unreadable
                    .push(format!("checkpoints listing: {error}"));
            }
        }

        let mut all_ids: std::collections::BTreeSet<String> = docs_by_id.keys().cloned().collect();
        all_ids.extend(ckpts_by_id.keys().cloned());

        let target_ids: Vec<String> = if let Some(selector) = options.session_id.as_deref() {
            let resolved_id = match self.resolve_recoverable_session_id_prefix(selector) {
                Ok(id) => id,
                Err(_err) if all_ids.contains(selector) => selector.to_string(),
                Err(err) => return Err(err),
            };
            vec![resolved_id]
        } else {
            all_ids.into_iter().collect()
        };

        let tasks_runtime_dir = (self.sessions_dir.file_name().and_then(|n| n.to_str())
            == Some("sessions"))
        .then(|| {
            self.sessions_dir
                .parent()
                .map(|root| root.join("tasks").join("runtime"))
        })
        .flatten()
        .filter(|dir| dir.join("threads").is_dir())
        .or_else(|| {
            let dir = crate::task_manager::default_tasks_dir().join("runtime");
            dir.join("threads").is_dir().then_some(dir)
        });

        for id in target_ids {
            let doc_meta = docs_by_id.get(&id);
            let ckpt_entries = ckpts_by_id.get(&id).map(Vec::as_slice).unwrap_or(&[]);
            let doc_matches_old = doc_meta.is_some_and(|meta| matches_old(&meta.workspace));
            let ckpt_matches_old = ckpt_entries.iter().any(|entry| {
                entry
                    .metadata
                    .as_ref()
                    .is_some_and(|meta| matches_old(&meta.workspace))
            });
            let doc_already_new = doc_meta.is_some_and(|meta| is_under_new(&meta.workspace));
            let ckpt_already_new = ckpt_entries.iter().any(|entry| {
                entry
                    .metadata
                    .as_ref()
                    .is_some_and(|meta| is_under_new(&meta.workspace))
            });

            if options.session_id.is_some()
                && !doc_matches_old
                && !ckpt_matches_old
                && !doc_already_new
                && !ckpt_already_new
            {
                let actual = doc_meta
                    .or_else(|| {
                        ckpt_entries
                            .iter()
                            .find_map(|entry| entry.metadata.as_ref())
                    })
                    .map(|m| m.workspace.display().to_string())
                    .unwrap_or_else(|| "unknown".to_string());
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!(
                        "Session {id} belongs to workspace {actual}, not {}",
                        old_abs.display()
                    ),
                ));
            }
            if !doc_matches_old && !ckpt_matches_old && !doc_already_new && !ckpt_already_new {
                if doc_meta.is_none() && ckpt_entries.iter().all(|entry| entry.metadata.is_none()) {
                    report
                        .unreadable
                        .extend(ckpt_entries.iter().filter_map(|entry| entry.error.clone()));
                }
                continue;
            }

            let mut candidate_bindings = Vec::new();
            let mut seen_store_dirs = std::collections::HashSet::new();
            let mut push_binding = |binding: crate::runtime_threads::RuntimeStoreBinding| {
                if seen_store_dirs.insert(binding.data_dir.clone()) {
                    candidate_bindings.push(binding);
                }
            };
            if let Some(binding) = doc_meta.and_then(|meta| meta.runtime_store.clone()) {
                push_binding(binding);
            }
            for entry in ckpt_entries {
                if let Some(binding) = entry
                    .metadata
                    .as_ref()
                    .and_then(|meta| meta.runtime_store.clone())
                {
                    push_binding(binding);
                }
            }
            let session_dir = self.sessions_dir.join(&id);
            if fs::symlink_metadata(&session_dir).is_ok_and(|meta| meta.file_type().is_symlink()) {
                push_binding(crate::runtime_threads::RuntimeStoreBinding {
                    data_dir: session_dir.join("runtime"),
                    execution_scope: String::new(),
                });
            } else if let Ok(entries) = fs::read_dir(&session_dir) {
                for entry in entries.flatten() {
                    if !is_runtime_store_dir_name(&entry.file_name()) {
                        continue;
                    }
                    let path = entry.path();
                    if fs::symlink_metadata(&path).is_ok_and(|meta| meta.file_type().is_symlink()) {
                        push_binding(crate::runtime_threads::RuntimeStoreBinding {
                            data_dir: path,
                            execution_scope: String::new(),
                        });
                    } else if path.is_dir()
                        && let Ok(binding) =
                            crate::runtime_threads::RuntimeStoreBinding::for_store_dir(&path)
                    {
                        push_binding(binding);
                    }
                }
            }
            drop(push_binding);
            if candidate_bindings.is_empty()
                && let Some(tasks_dir) = tasks_runtime_dir.as_ref()
            {
                let tasks_has_symlink = tasks_dir
                    .parent()
                    .into_iter()
                    .chain(std::iter::once(tasks_dir.as_path()))
                    .any(|p| {
                        fs::symlink_metadata(p).is_ok_and(|meta| meta.file_type().is_symlink())
                    });
                if tasks_has_symlink {
                    candidate_bindings.push(crate::runtime_threads::RuntimeStoreBinding {
                        data_dir: tasks_dir.clone(),
                        execution_scope: String::new(),
                    });
                } else if let Ok(binding) =
                    crate::runtime_threads::RuntimeStoreBinding::for_store_dir(tasks_dir)
                {
                    candidate_bindings.push(binding);
                }
            }

            if options.dry_run {
                if self.is_session_live_anywhere(&id) {
                    report.busy_sessions.push(id);
                    continue;
                }
                let mut thread_ids = Vec::new();
                let mut hold_failed = false;
                let mut store_busy = false;
                let mut session_filter = std::collections::HashSet::new();
                session_filter.insert(id.clone());
                for binding in &candidate_bindings {
                    if !binding.data_dir.is_dir() {
                        continue;
                    }
                    match binding.preview_migrate_session_workspace(
                        &self.sessions_dir,
                        Some(&session_filter),
                        &old_abs,
                        &resolved_new,
                    ) {
                        Ok(Some((mut found, skipped))) => {
                            if found.is_empty()
                                && !old_is_symlink
                                && resolved_old != old_abs
                                && let Ok(Some((alt_found, _))) = binding
                                    .preview_migrate_session_workspace(
                                        &self.sessions_dir,
                                        Some(&session_filter),
                                        &resolved_old,
                                        &resolved_new,
                                    )
                            {
                                found = alt_found;
                            }
                            thread_ids.extend(found);
                            report.unreadable.extend(skipped);
                        }
                        Ok(None) => {
                            store_busy = true;
                            break;
                        }
                        Err(error) => {
                            report
                                .unreadable
                                .push(format!("{id} runtime store: {error}"));
                            hold_failed = true;
                            break;
                        }
                    }
                }
                if store_busy {
                    report.busy_sessions.push(id);
                    continue;
                }
                if hold_failed || (!doc_matches_old && !ckpt_matches_old && thread_ids.is_empty()) {
                    continue;
                }
                if resolved_new.is_dir() {
                    let missing_target = doc_meta
                        .filter(|_| doc_matches_old)
                        .into_iter()
                        .chain(
                            ckpt_entries
                                .iter()
                                .filter_map(|entry| entry.metadata.as_ref()),
                        )
                        .filter_map(|meta| remap(&meta.workspace))
                        .find(|next_ws| !next_ws.is_dir());
                    if let Some(next_ws) = missing_target {
                        report.unreadable.push(format!(
                            "{id}: target workspace directory {} does not exist",
                            next_ws.display()
                        ));
                        continue;
                    }
                }
                for entry in ckpt_entries {
                    if let Some(error) = entry.error.as_ref() {
                        report.unreadable.push(error.clone());
                    }
                }
                if doc_matches_old {
                    report.migrated_sessions.push(id.clone());
                }
                if ckpt_matches_old {
                    report.migrated_checkpoints.push(id.clone());
                }
                report.migrated_threads.extend(thread_ids);
                continue;
            }

            let _lease = match self.reserve_session_for_external_write(&id) {
                Ok(lease) => lease,
                Err(error) if error.kind() == io::ErrorKind::ResourceBusy => {
                    report.busy_sessions.push(id);
                    continue;
                }
                Err(error) => {
                    report.unreadable.push(format!("{id}: {error}"));
                    continue;
                }
            };

            let mut held_stores = Vec::new();
            let mut hold_failed = false;
            let mut store_busy = false;
            for binding in candidate_bindings {
                if !binding.data_dir.is_dir() {
                    continue;
                }
                match binding.try_hold_for_sessions_dir(&self.sessions_dir) {
                    Ok(Some(held)) => held_stores.push(held),
                    Ok(None) => {
                        store_busy = true;
                        break;
                    }
                    Err(error) => {
                        report
                            .unreadable
                            .push(format!("{id} runtime store: {error}"));
                        hold_failed = true;
                        break;
                    }
                }
            }
            if store_busy {
                report.busy_sessions.push(id);
                continue;
            }
            if hold_failed {
                continue;
            }

            let mut session_filter = std::collections::HashSet::new();
            session_filter.insert(id.clone());
            let mut thread_ids = Vec::new();
            let mut thread_probe_failed = false;
            for held in &held_stores {
                match held.migrate_session_workspace(
                    Some(&session_filter),
                    &old_abs,
                    &resolved_new,
                    true,
                    None,
                ) {
                    Ok((mut found, skipped)) => {
                        if found.is_empty()
                            && !old_is_symlink
                            && resolved_old != old_abs
                            && let Ok((alt_found, _)) = held.migrate_session_workspace(
                                Some(&session_filter),
                                &resolved_old,
                                &resolved_new,
                                true,
                                None,
                            )
                        {
                            found = alt_found;
                        }
                        thread_ids.extend(found);
                        report.unreadable.extend(skipped);
                    }
                    Err(error) => {
                        report.unreadable.push(format!("{id} threads: {error}"));
                        thread_probe_failed = true;
                        break;
                    }
                }
            }
            if thread_probe_failed {
                continue;
            }

            if !doc_matches_old && !ckpt_matches_old && thread_ids.is_empty() {
                continue;
            }

            let doc_target_ws = doc_matches_old
                .then(|| doc_meta.and_then(|meta| remap(&meta.workspace)))
                .flatten();
            let mut ckpt_targets = Vec::new();
            for entry in ckpt_entries {
                if let Some(ref error) = entry.error {
                    if !options.dry_run {
                        report.unreadable.push(error.clone());
                    }
                    continue;
                }
                if let Some(ref meta) = entry.metadata
                    && let Some(next_ws) = remap(&meta.workspace)
                {
                    ckpt_targets.push((entry.path.clone(), entry.legacy, next_ws));
                }
            }

            let mut target_missing = false;
            if let Some(ref next_ws) = doc_target_ws
                && !next_ws.is_dir()
            {
                report.unreadable.push(format!(
                    "{id}: target workspace directory {} does not exist",
                    next_ws.display()
                ));
                target_missing = true;
            }
            for (_, _, next_ws) in &ckpt_targets {
                if !next_ws.is_dir() {
                    report.unreadable.push(format!(
                        "{id}: target workspace directory {} does not exist",
                        next_ws.display()
                    ));
                    target_missing = true;
                }
            }
            if target_missing {
                continue;
            }

            let pre_observation = if doc_meta.is_some()
                && (doc_target_ws.is_some() || !ckpt_targets.is_empty() || !thread_ids.is_empty())
            {
                self.with_session_write_admission(&id, || self.observe_session_admitted(&id))
                    .ok()
                    .flatten()
            } else {
                None
            };

            if doc_target_ws.is_some() {
                let doc_write = self.with_session_write_admission(&id, || {
                    let persisted = self.load_session_write_metadata(&id)?;
                    let mut session = self.load_session_snapshot_with_limit(&id, None, true)?;
                    repair_recovered_session(&mut session);
                    if let Some(next_ws) = remap(&session.metadata.workspace) {
                        session.metadata.workspace = next_ws;
                        self.write_session_admitted(
                            session,
                            JournalPrune::Keep,
                            false,
                            &persisted,
                        )?;
                        Ok(true)
                    } else {
                        Ok(false)
                    }
                });
                match doc_write {
                    Ok(Some(true)) => report.migrated_sessions.push(id.clone()),
                    Ok(Some(false)) => {}
                    Ok(None) => {
                        report.unreadable.push(format!("{id}: session retired"));
                        continue;
                    }
                    Err(error) => {
                        report.unreadable.push(format!("{id}: {error}"));
                        continue;
                    }
                }
            }

            let mut migrated_any_ckpt = false;
            for (ckpt_path, legacy, _next_ws) in ckpt_targets {
                let expected_id = (!legacy).then_some(id.as_str());
                let ckpt_result = self.with_session_write_admission(&id, || {
                    let Some(mut checkpoint) =
                        self.read_checkpoint_file(&ckpt_path, expected_id, true)?
                    else {
                        return Ok(false);
                    };
                    if checkpoint.metadata.id != id {
                        return Ok(false);
                    }
                    let Some(next_ws) = remap(&checkpoint.metadata.workspace) else {
                        return Ok(false);
                    };
                    let persisted = self.load_session_write_metadata(&id)?;
                    Self::prepare_session_write(&mut checkpoint, &persisted, true)?;
                    checkpoint.metadata.workspace = next_ws;
                    self.hydrate_approval_receipts(&mut checkpoint)?;
                    checkpoint.make_storage_compatible();
                    checkpoint.metadata.publication_id = Some(Uuid::new_v4().to_string());
                    let content = serialize_saved_session(checkpoint)?;
                    write_atomic(&ckpt_path, content.as_bytes())?;
                    Ok(true)
                });
                match ckpt_result {
                    Ok(Some(true)) => migrated_any_ckpt = true,
                    Ok(Some(false)) => {}
                    Ok(None) => {
                        report
                            .unreadable
                            .push(format!("{}: session retired", ckpt_path.display()));
                    }
                    Err(error) => {
                        report
                            .unreadable
                            .push(format!("{}: {error}", ckpt_path.display()));
                    }
                }
            }
            if migrated_any_ckpt {
                report.migrated_checkpoints.push(id.clone());
            }

            let post_observation = if doc_meta.is_some() {
                self.with_session_write_admission(&id, || self.observe_session_admitted(&id))
                    .ok()
                    .flatten()
            } else {
                None
            };

            if !held_stores.is_empty() && (!thread_ids.is_empty() || post_observation.is_some()) {
                let publication_update = post_observation
                    .as_ref()
                    .map(|post| (id.as_str(), pre_observation.as_ref(), post));
                for held in &held_stores {
                    match held.migrate_session_workspace(
                        Some(&session_filter),
                        &old_abs,
                        &resolved_new,
                        false,
                        publication_update,
                    ) {
                        Ok((mut updated, skipped)) => {
                            if updated.is_empty()
                                && !old_is_symlink
                                && resolved_old != old_abs
                                && let Ok((alt_updated, _)) = held.migrate_session_workspace(
                                    Some(&session_filter),
                                    &resolved_old,
                                    &resolved_new,
                                    false,
                                    publication_update,
                                )
                            {
                                updated = alt_updated;
                            }
                            report.migrated_threads.extend(updated);
                            report.unreadable.extend(skipped);
                        }
                        Err(error) => {
                            report
                                .unreadable
                                .push(format!("{id} thread update: {error}"));
                        }
                    }
                }
            }
        }

        Ok(report)
    }
}

#[derive(Debug, Clone)]
pub struct WorkspaceMigrationOptions {
    pub old_path: PathBuf,
    pub new_path: PathBuf,
    pub session_id: Option<String>,
    pub dry_run: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorkspaceMigrationReport {
    pub old_path: PathBuf,
    pub new_path: PathBuf,
    pub migrated_sessions: Vec<String>,
    pub migrated_checkpoints: Vec<String>,
    pub migrated_threads: Vec<String>,
    pub busy_sessions: Vec<String>,
    pub unreadable: Vec<String>,
}

/// A Runtime store directory inside a session directory: `runtime`, or a
/// `runtime-recovered-*` sibling opened for a conversation whose store was
/// missing.
pub fn is_runtime_store_dir_name(name: &std::ffi::OsStr) -> bool {
    name.to_str()
        .is_some_and(|name| name == "runtime" || name.starts_with("runtime-recovered-"))
}

/// Unicode format characters that never belong in a session title: bidi
/// embeddings/overrides/isolates and marks, zero-width joiners/spaces, the
/// soft hyphen, BOM, and line/paragraph separators. Together with
/// `char::is_control` (C0, DEL, C1 — so ESC, BEL, ST, and OSC introducers)
/// this is the one character policy for the persisted title, the terminal
/// tab title, and every plain-text listing that echoes a title.
pub fn is_title_format_char(ch: char) -> bool {
    matches!(
        ch,
        '\u{00ad}'
            | '\u{061c}'
            | '\u{200b}'..='\u{200f}'
            | '\u{2028}'..='\u{202e}'
            | '\u{2060}'..='\u{2064}'
            | '\u{2066}'..='\u{2069}'
            | '\u{feff}'
    )
}

/// One-line notice that a prior session in `workspace` ended mid-turn
/// (#5715), for the session-pinned prompt prefix. `current_session_id` is
/// excluded: an in-flight checkpoint of the live session is current work,
/// not prior work. Returns `None` when no interrupted session exists.
pub fn session_recovery_hint(workspace: &Path, current_session_id: Option<&str>) -> Option<String> {
    let manager = SessionManager::default_location().ok()?;
    let meta = manager.interrupted_workspace_session(workspace, current_session_id)?;
    Some(format!(
        "A previous Codewhale session in this workspace (\"{}\", id {}, last active {}) has a recovery checkpoint — it likely ended mid-task. To inspect it, call session_search with session_id \"{}\", then offer to summarize or continue the work; resuming is the user's decision (e.g. /resume).",
        meta.title,
        truncate_id(&meta.id),
        meta.updated_at.format("%Y-%m-%d %H:%M UTC"),
        meta.id,
    ))
}

/// Drop control and bidi/zero-width format characters from a title.
///
/// A session title is user- or content-derived text that later reaches an
/// OSC 0 terminal title, `codewhale sessions` stdout, and the picker, so the
/// persisted value must not be able to carry a raw escape sequence. Ordinary
/// text, punctuation, CJK, and emoji pass through untouched.
pub fn sanitize_session_title(raw: &str) -> String {
    raw.chars()
        .filter(|ch| !ch.is_control() && !is_title_format_char(*ch))
        .collect()
}

/// Sanitize, trim, and bound a user-supplied session title.
///
/// Returns `InvalidInput` for an empty title or one longer than
/// [`MAX_SESSION_TITLE_CHARS`] so every rename surface (picker, `/rename`,
/// `PATCH /v1/sessions/{id}`) rejects the same inputs with the same reason.
pub fn normalize_session_title(title: &str) -> std::io::Result<String> {
    let sanitized = sanitize_session_title(title);
    let trimmed = sanitized.trim();
    if trimmed.is_empty() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "Session title cannot be empty",
        ));
    }
    if trimmed.chars().count() > MAX_SESSION_TITLE_CHARS {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("Session title cannot exceed {MAX_SESSION_TITLE_CHARS} characters"),
        ));
    }
    Ok(trimmed.to_string())
}

pub fn workspace_scope_matches(saved_workspace: &Path, current_workspace: &Path) -> bool {
    if paths_equivalent(saved_workspace, current_workspace) {
        return true;
    }

    // Repository identity comes from the containing checkout itself (Git
    // dir/worktree traversal shared with project-context scope resolution),
    // never from branch names or paths mentioned in conversation.
    let canonical = |path: &Path| fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    match (
        find_git_root(&canonical(saved_workspace)),
        find_git_root(&canonical(current_workspace)),
    ) {
        (Some(saved_root), Some(current_root)) => paths_equivalent(&saved_root, &current_root),
        _ => false,
    }
}

pub fn is_empty_auto_created_session(session: &SessionMetadata) -> bool {
    !session.title_is_custom
        && session.message_count == 0
        && session
            .title
            .trim()
            .eq_ignore_ascii_case(DEFAULT_SESSION_TITLE)
}

pub fn paths_equivalent(lhs: &Path, rhs: &Path) -> bool {
    let lhs_canonical = fs::canonicalize(lhs).ok();
    let rhs_canonical = fs::canonicalize(rhs).ok();
    match (lhs_canonical, rhs_canonical) {
        (Some(lhs), Some(rhs)) => {
            normalize_workspace_path_for_compare(&lhs) == normalize_workspace_path_for_compare(&rhs)
        }
        _ => {
            normalize_workspace_path_for_compare(&canonicalize_existing_prefix(lhs))
                == normalize_workspace_path_for_compare(&canonicalize_existing_prefix(rhs))
        }
    }
}

fn make_absolute_lexical(path: &Path) -> std::io::Result<PathBuf> {
    let joined = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()?.join(path)
    };
    Ok(clean_lexical_path(&joined))
}

fn clean_lexical_path(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => match out.components().next_back() {
                Some(Component::Normal(_)) => {
                    out.pop();
                }
                None | Some(Component::ParentDir) => {
                    out.push(Component::ParentDir);
                }
                Some(Component::RootDir | Component::Prefix(_)) => {}
                Some(Component::CurDir) => unreachable!(),
            },
            other => out.push(other.as_os_str()),
        }
    }
    if out.as_os_str().is_empty() {
        PathBuf::from(".")
    } else {
        out
    }
}

fn canonicalize_existing_prefix(path: &Path) -> PathBuf {
    let joined = if path.is_absolute() {
        path.to_path_buf()
    } else if let Ok(cwd) = std::env::current_dir() {
        cwd.join(path)
    } else {
        return clean_lexical_path(path);
    };
    let mut resolved = PathBuf::new();
    let mut missing = Vec::<std::ffi::OsString>::new();
    let mut prefix_open = true;

    for component in joined.components() {
        match component {
            Component::Prefix(prefix) => resolved.push(prefix.as_os_str()),
            Component::RootDir => resolved.push(component.as_os_str()),
            Component::CurDir => {}
            Component::Normal(part) => {
                if prefix_open {
                    let next = resolved.join(part);
                    match fs::canonicalize(&next) {
                        Ok(canon) => {
                            resolved = canon;
                        }
                        Err(_) => {
                            prefix_open = false;
                            missing.push(part.to_os_string());
                        }
                    }
                } else {
                    missing.push(part.to_os_string());
                }
            }
            Component::ParentDir => {
                if missing.pop().is_some() {
                    prefix_open = missing.is_empty();
                } else if let Some(parent) = resolved.parent() {
                    resolved = parent.to_path_buf();
                }
            }
        }
    }

    for part in missing {
        resolved.push(part);
    }
    if resolved.as_os_str().is_empty() {
        clean_lexical_path(&joined)
    } else {
        resolved
    }
}

#[cfg(windows)]
fn normalize_workspace_path_for_compare(path: &Path) -> String {
    let mut normalized = clean_lexical_path(path)
        .to_string_lossy()
        .replace('/', "\\");
    if let Some(rest) = normalized.strip_prefix(r"\\?\UNC\") {
        normalized = format!("\\\\{rest}");
    } else if let Some(rest) = normalized.strip_prefix(r"\\?\") {
        normalized = rest.to_string();
    }
    while normalized.len() > 3 && normalized.ends_with('\\') {
        normalized.pop();
    }
    normalized.to_ascii_lowercase()
}

#[cfg(not(windows))]
fn normalize_workspace_path_for_compare(path: &Path) -> PathBuf {
    clean_lexical_path(path)
}

pub fn shell_quote_path(path: &Path) -> String {
    let raw = path.display().to_string();
    if !raw.is_empty()
        && raw.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b'\\' | b'.' | b'_' | b'-' | b':')
        })
    {
        return raw;
    }
    let escaped = raw.replace('\'', "'\\''");
    format!("'{escaped}'")
}

pub fn remap_workspace_path(stored: &Path, old_base: &Path, new_base: &Path) -> Option<PathBuf> {
    let stored_clean = canonicalize_existing_prefix(stored);
    let stored_raw = clean_lexical_path(stored);
    let old_clean = canonicalize_existing_prefix(old_base);
    let old_raw = clean_lexical_path(old_base);

    for (candidate_stored, candidate_old) in [(&stored_raw, &old_raw), (&stored_clean, &old_clean)]
    {
        if let Some(suffix) = strip_workspace_prefix(candidate_stored, candidate_old) {
            let mapped = if suffix.as_os_str().is_empty() {
                new_base.to_path_buf()
            } else {
                new_base.join(suffix)
            };
            let mapped = clean_lexical_path(&mapped);
            if normalize_workspace_path_for_compare(stored)
                != normalize_workspace_path_for_compare(&mapped)
            {
                return Some(mapped);
            }
        }
    }
    None
}

fn strip_workspace_prefix(path: &Path, base: &Path) -> Option<PathBuf> {
    #[cfg(windows)]
    {
        let norm_path = normalize_workspace_path_for_compare(path);
        let norm_base = normalize_workspace_path_for_compare(base);
        if norm_path == norm_base {
            return Some(PathBuf::new());
        }
        let prefix = if norm_base.ends_with('\\') {
            norm_base
        } else {
            format!("{norm_base}\\")
        };
        if norm_path.starts_with(&prefix) {
            let base_count = clean_lexical_path(base).components().count();
            let suffix: PathBuf = clean_lexical_path(path)
                .components()
                .skip(base_count)
                .collect();
            return Some(suffix);
        }
        None
    }
    #[cfg(not(windows))]
    {
        path.strip_prefix(base).ok().map(Path::to_path_buf)
    }
}

/// Resolve the default session directory path.
///
/// v0.8.44: prefers `~/.codewhale/sessions`, falls back to
/// `~/.deepseek/sessions` for existing installs. Uses the write-path resolver
/// so the first access relocates any legacy `~/.deepseek/sessions` into
/// `~/.codewhale/sessions` when the primary directory is missing (#3240).
/// If an older build already created an empty primary sessions directory, copy
/// missing legacy entries into it without overwriting newer CodeWhale data.
pub fn default_sessions_dir() -> std::io::Result<PathBuf> {
    if let Some(dir) = unsealed_sessions_dir() {
        return Ok(dir);
    }
    let dir = codewhale_config::ensure_state_dir("sessions")
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::NotFound, e.to_string()))?;
    match merge_missing_legacy_session_entries(&dir) {
        Ok(0) => {}
        Ok(count) => {
            tracing::info!(
                target: "session::migration",
                "Copied {count} missing legacy session entries into {}",
                dir.display()
            );
        }
        Err(err) => {
            tracing::warn!(
                target: "session::migration",
                "Could not copy legacy sessions into {}: {err}",
                dir.display()
            );
        }
    }
    Ok(dir)
}

/// `App::new` lists recent sessions, so merely building a fixture reaches the
/// sessions directory — including the legacy relocation `ensure_state_dir`
/// performs, which would move a developer's real `~/.deepseek/sessions`.
/// An unsealed test gets a private directory (and no migration); a sealed one
/// follows its own environment.
#[cfg(any(test, feature = "test-support"))]
fn unsealed_sessions_dir() -> Option<PathBuf> {
    crate::test_support::unsealed_state_dir("sessions")
}

#[cfg(not(any(test, feature = "test-support")))]
fn unsealed_sessions_dir() -> Option<PathBuf> {
    None
}

fn merge_missing_legacy_session_entries(primary: &Path) -> io::Result<usize> {
    if codewhale_paths::codewhale_home_is_explicit() {
        return Ok(0);
    }

    let legacy = codewhale_config::legacy_deepseek_home()
        .map_err(|e| io::Error::new(io::ErrorKind::NotFound, e.to_string()))?
        .join("sessions");
    if !legacy.is_dir() || paths_equivalent(primary, &legacy) {
        return Ok(0);
    }

    copy_missing_dir_entries(&legacy, primary)
}

fn copy_missing_dir_entries(src: &Path, dst: &Path) -> io::Result<usize> {
    fs::create_dir_all(dst)?;
    let mut copied = 0;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let source = entry.path();
        let target = dst.join(entry.file_name());

        let file_type = entry.file_type()?;
        if file_type.is_dir() {
            if entry.file_name() == std::ffi::OsStr::new("checkpoints") || target.exists() {
                continue;
            }
            copied += copy_missing_dir_entries(&source, &target)?;
        } else if file_type.is_file() {
            copied += usize::from(copy_file_create_new(&source, &target)?);
        }
    }
    Ok(copied)
}

fn copy_file_create_new(src: &Path, dst: &Path) -> io::Result<bool> {
    let mut source = fs::File::open(src)?;
    let mut target = match fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(dst)
    {
        Ok(file) => file,
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => return Ok(false),
        Err(err) => return Err(err),
    };
    if let Err(err) = io::copy(&mut source, &mut target) {
        let _ = fs::remove_file(dst);
        return Err(err);
    }
    Ok(true)
}

/// Prune snapshots older than `max_age` for `workspace`.
///
/// Always non-fatal. Returns silently — callers don't need the count
/// (the underlying repo logs at WARN if anything blew up).
pub fn prune_workspace_snapshots(workspace: &Path, max_age: std::time::Duration) {
    match codewhale_snapshot::prune_older_than(workspace, max_age) {
        Ok(0) => {}
        Ok(n) => {
            tracing::debug!(target: "snapshot", "boot prune removed {n} snapshot(s)");
        }
        Err(e) => {
            tracing::warn!(target: "snapshot", "boot prune failed: {e}");
        }
    }
}

/// Create a new `SavedSession` from conversation state
#[cfg(any(test, feature = "test-support"))]
pub fn create_saved_session(
    messages: &[Message],
    model: &str,
    workspace: &Path,
    total_tokens: u64,
    system_prompt: Option<&SystemPrompt>,
) -> SavedSession {
    create_saved_session_with_mode(
        messages,
        model,
        workspace,
        total_tokens,
        system_prompt,
        None,
    )
}

/// Placeholder title used for a session that has no first user message yet.
/// `build_session_snapshot` (tui/ui/frame.rs) treats a title equal to this
/// constant as an auto-generated placeholder and lets the conversation-derived
/// title win once a user message exists. Keep this string stable on purpose.
pub const DEFAULT_SESSION_TITLE: &str = "New Session";

/// Create a new `SavedSession` from conversation state with optional mode label
pub fn create_saved_session_with_mode(
    messages: &[Message],
    model: &str,
    workspace: &Path,
    total_tokens: u64,
    system_prompt: Option<&SystemPrompt>,
    mode: Option<&str>,
) -> SavedSession {
    create_saved_session_with_id_and_mode(
        Uuid::new_v4().to_string(),
        messages,
        model,
        workspace,
        total_tokens,
        system_prompt,
        mode,
    )
}

/// Create a new `SavedSession` using a caller-owned session id.
pub fn create_saved_session_with_id_and_mode(
    id: String,
    messages: &[Message],
    model: &str,
    workspace: &Path,
    total_tokens: u64,
    system_prompt: Option<&SystemPrompt>,
    mode: Option<&str>,
) -> SavedSession {
    create_saved_session_with_id_mode_and_stamps(
        id,
        messages,
        &[],
        model,
        workspace,
        total_tokens,
        system_prompt,
        mode,
    )
}

/// Create a new `SavedSession` whose journal entries keep the time each
/// message actually landed. `message_stamps[i]` is the append time of
/// `messages[i]`; a missing stamp falls back to now. Callers without a
/// live stamp log pass `&[]` and get the historical save-time behavior.
pub fn create_saved_session_with_id_mode_and_stamps(
    id: String,
    messages: &[Message],
    message_stamps: &[DateTime<Utc>],
    model: &str,
    workspace: &Path,
    total_tokens: u64,
    system_prompt: Option<&SystemPrompt>,
    mode: Option<&str>,
) -> SavedSession {
    create_saved_session_inner(
        id,
        messages,
        SessionJournal::from_messages_stamped(messages.to_vec(), message_stamps, 0),
        model,
        workspace,
        total_tokens,
        system_prompt,
        mode,
        true,
    )
}

/// Create a snapshot whose `messages` projection is left empty (#6214 T3).
///
/// The journal still carries every message, and every serialization path
/// rehydrates the projection (`serialize_saved_session` runs
/// `make_storage_compatible`), so the on-disk bytes are identical to the
/// filled form. The persistence queue drops the projection anyway
/// (`compact_for_persistence_queue`), so building it first is one full
/// history copy per debounced flush for nothing. Callers that serialize a
/// journal-only snapshot directly must run `make_storage_compatible` first.
pub fn create_saved_session_journal_only(
    id: String,
    messages: &[Message],
    journal: SessionJournal,
    model: &str,
    workspace: &Path,
    total_tokens: u64,
    system_prompt: Option<&SystemPrompt>,
    mode: Option<&str>,
) -> SavedSession {
    create_saved_session_inner(
        id,
        messages,
        journal,
        model,
        workspace,
        total_tokens,
        system_prompt,
        mode,
        false,
    )
}

fn create_saved_session_inner(
    id: String,
    messages: &[Message],
    journal: SessionJournal,
    model: &str,
    workspace: &Path,
    total_tokens: u64,
    system_prompt: Option<&SystemPrompt>,
    mode: Option<&str>,
    fill_messages: bool,
) -> SavedSession {
    let now = Utc::now();

    // Generate title from the first real user message (runtime-owned control
    // traffic is skipped by `conversation_derived_title`). Fall back to the
    // placeholder when no user-authored prompt exists yet.
    let title =
        conversation_derived_title(messages).unwrap_or_else(|| DEFAULT_SESSION_TITLE.to_string());

    let leaf_id = journal.leaf_id.clone();
    SavedSession {
        write_receipt: None,

        schema_version: CURRENT_SESSION_SCHEMA_VERSION,
        metadata: SessionMetadata {
            publication_id: None,
            native_mutation_observation: None,

            id,
            title,
            title_is_custom: false,
            created_at: now,
            updated_at: now,
            message_count: messages.len(),
            total_tokens,
            model: model.to_string(),
            model_provider: default_model_provider(),
            model_provider_id: None,
            exec_route_binding: None,
            workspace: workspace.to_path_buf(),
            mode: mode.map(str::to_string),
            cost: SessionCostSnapshot::default(),
            parent_session_id: None,
            forked_from_message_count: None,
            runtime_store: None,
            cumulative_turn_secs: 0,
            archived: false,
            spawn_depth: journal.spawn_depth,
        },
        messages: if fill_messages {
            messages.to_vec()
        } else {
            Vec::new()
        },
        journal: Some(journal),
        leaf_id,
        system_prompt: system_prompt_to_string(system_prompt),
        context_references: Vec::new(),
        artifacts: Vec::new(),
        approval_receipts: Vec::new(),
        work_state: None,
        window_title: None,
        composer_color: None,
        fleet_coordination_mode: false,
        last_auto_route: None,
        turn_outcomes: Vec::new(),
        delegated_writes: std::collections::BTreeMap::new(),
        agent_preset: None,
        session_role: None,
    }
}

/// Update an existing session with new messages
pub fn update_session(
    mut session: SavedSession,
    messages: &[Message],
    total_tokens: u64,
    system_prompt: Option<&SystemPrompt>,
) -> SavedSession {
    session.schema_version = CURRENT_SESSION_SCHEMA_VERSION;
    session.ensure_journal();
    let old_len = session.messages.len();
    let new_len = messages.len();
    let common = messages
        .iter()
        .zip(session.messages.iter())
        .take_while(|(a, b)| same_recorded_turn(a, b))
        .count();
    let mut kept_recorded_metadata = false;
    if new_len >= old_len && messages[..old_len] == session.messages[..] {
        if let Some(journal) = session.journal.as_mut() {
            for msg in &messages[old_len..] {
                journal.append_message(msg.clone());
            }
            session.leaf_id = journal.leaf_id.clone();
        }
    } else if (new_len != old_len || messages != session.messages.as_slice())
        && let Some(journal) = session.journal.as_mut()
    {
        kept_recorded_metadata = journal
            .rebranch_active_messages(messages)
            .kept_recorded_metadata;
        session.leaf_id = journal.leaf_id.clone();
    }
    if kept_recorded_metadata && let Some(journal) = &session.journal {
        session.messages = journal.to_messages();
    } else {
        session.messages.clear();
        session.messages.extend_from_slice(messages);
    }
    session
        .turn_outcomes
        .retain(|outcome| outcome.after_message_count <= common);
    session.metadata.updated_at = Utc::now();
    session.metadata.message_count = messages.len();
    session.metadata.total_tokens = total_tokens;
    session.system_prompt = system_prompt_to_string(system_prompt);
    session
}

/// Strip a stale `[Session note]` block that was written by the old
/// 500-message cap. Only removes notes that contain the specific
/// "older messages were dropped" phrase — ordinary user-added
/// `[Session note]` prompts are left untouched.
fn strip_legacy_truncation_note(system_prompt: Option<String>) -> Option<String> {
    let sp = system_prompt?;
    let Some(trimmed) = sp.strip_prefix("[Session note]\n") else {
        return Some(sp);
    };
    // Only strip if this is the known cap_messages note.
    if !trimmed.contains("older messages were dropped") {
        return Some(sp);
    }
    // The note block ends with "\n\n---\n\n" (7 chars) followed by the real prompt.
    trimmed
        .find("\n\n---\n\n")
        .map(|pos| trimmed[pos + 7..].to_string())
}

/// Byte offset of `key` (a quoted JSON key such as `"metadata"`) outside any
/// string literal. Brace/string-aware so a key name quoted inside an earlier
/// message body is never matched.
fn find_json_key(bytes: &[u8], key: &[u8]) -> Option<usize> {
    if bytes
        .iter()
        .copied()
        .find(|byte| !byte.is_ascii_whitespace())
        != Some(b'{')
    {
        return None;
    }
    let mut idx = 0usize;
    let mut depth = 0usize;
    let mut in_string = false;
    let mut escape = false;
    while idx < bytes.len() {
        let c = bytes[idx];
        if in_string {
            if escape {
                escape = false;
            } else if c == b'\\' {
                escape = true;
            } else if c == b'"' {
                in_string = false;
            }
        } else {
            match c {
                b'{' | b'[' => depth += 1,
                b'}' | b']' => {
                    depth = depth.checked_sub(1)?;
                    if depth == 0 {
                        return None;
                    }
                }
                b'"' => {
                    if depth == 1 && bytes[idx..].starts_with(key) {
                        let mut after = idx + key.len();
                        while after < bytes.len() && bytes[after].is_ascii_whitespace() {
                            after += 1;
                        }
                        if bytes.get(after) == Some(&b':') {
                            return Some(idx);
                        }
                    }
                    in_string = true;
                }
                _ => {}
            }
        }
        idx += 1;
    }
    None
}

/// Offset of the value opening with `open` that follows the key at
/// `key_offset`.
fn json_value_start(bytes: &[u8], key_offset: usize, key_len: usize, open: u8) -> Option<usize> {
    let mut idx = key_offset + key_len;
    while idx < bytes.len() && (bytes[idx] as char).is_whitespace() {
        idx += 1;
    }
    if idx >= bytes.len() || bytes[idx] != b':' {
        return None;
    }
    idx += 1;
    while idx < bytes.len() && (bytes[idx] as char).is_whitespace() {
        idx += 1;
    }
    (idx < bytes.len() && bytes[idx] == open).then_some(idx)
}

/// Exclusive end of the balanced `{...}` starting at `start`, or `None` when
/// the buffer is truncated before it closes.
fn json_object_end(bytes: &[u8], start: usize) -> Option<usize> {
    let mut depth = 0i32;
    let mut in_string = false;
    let mut escape = false;
    for (offset, &c) in bytes[start..].iter().enumerate() {
        if escape {
            escape = false;
            continue;
        }
        match c {
            b'\\' => escape = true,
            b'"' => in_string = !in_string,
            b'{' if !in_string => depth += 1,
            b'}' if !in_string => {
                depth -= 1;
                if depth == 0 {
                    return Some(start + offset + 1);
                }
            }
            _ => {}
        }
    }
    None
}

/// The longest valid UTF-8 prefix of `buf`. A fixed-size read prefix can end
/// inside a multi-byte character (routine for CJK or emoji transcripts, which
/// serde writes unescaped); rejecting the whole buffer then forced a full-file
/// read of every such session on each listing.
///
/// Only a character cut at the very end is trimmed. An invalid byte anywhere
/// else means a damaged file, and an empty prefix sends it down the full read,
/// which reports it.
fn utf8_prefix(buf: &[u8]) -> &str {
    match std::str::from_utf8(buf) {
        Ok(s) => s,
        // `valid_up_to` marks a char boundary, so this slice is valid.
        Err(error) if error.error_len().is_none() => {
            std::str::from_utf8(&buf[..error.valid_up_to()]).unwrap_or_default()
        }
        Err(_) => "",
    }
}

/// String-scan a JSON byte buffer for the top-level `"metadata":{...}`
/// block and return it parsed. Returns `None` if no balanced metadata
/// object is present in the buffer.
///
/// Supports the optimisation in `SessionManager::load_session_metadata`
/// (#337). The scanner is brace-balanced and string-aware so a `{` or
/// `}` appearing inside a string literal doesn't perturb the depth
/// count.
fn extract_top_level_metadata(buf: &[u8]) -> Option<SessionMetadata> {
    let s = utf8_prefix(buf);
    let bytes = s.as_bytes();
    const KEY: &[u8] = b"\"metadata\"";
    let start = json_value_start(bytes, find_json_key(bytes, KEY)?, KEY.len(), b'{')?;
    let end = json_object_end(bytes, start)?;
    serde_json::from_str::<SessionMetadata>(&s[start..end]).ok()
}

/// Complete message objects from the front of the `messages` array, plus
/// whether the array was seen to end. A message the prefix cut in half is
/// simply absent; nothing is reconstructed.
fn extract_leading_messages(buf: &[u8], max: usize) -> (Vec<Message>, bool) {
    let s = utf8_prefix(buf);
    let bytes = s.as_bytes();
    const KEY: &[u8] = b"\"messages\"";
    let Some(key_offset) = find_json_key(bytes, KEY) else {
        return (Vec::new(), false);
    };
    let Some(array_start) = json_value_start(bytes, key_offset, KEY.len(), b'[') else {
        return (Vec::new(), false);
    };
    let mut cursor = array_start + 1;
    let mut out = Vec::new();
    loop {
        while cursor < bytes.len() && matches!(bytes[cursor], b' ' | b'\t' | b'\r' | b'\n' | b',') {
            cursor += 1;
        }
        if cursor < bytes.len() && bytes[cursor] == b']' {
            return (out, true);
        }
        if out.len() >= max || cursor >= bytes.len() || bytes[cursor] != b'{' {
            return (out, false);
        }
        let Some(end) = json_object_end(bytes, cursor) else {
            return (out, false);
        };
        let Ok(message) = serde_json::from_str::<Message>(&s[cursor..end]) else {
            return (out, false);
        };
        out.push(message);
        cursor = end;
    }
}

/// How many leading messages the legacy-title recovery will parse. The
/// enclosing read is already bounded to a 64 KB prefix (#337); this bounds
/// the parse inside it.
const LEGACY_TITLE_SCAN_MESSAGES: usize = 24;

/// Recover a title that a superseded derivation took from runtime control
/// traffic, using the session's own first real user prompt.
///
/// Provenance is proven, never guessed: the stored title has to be exactly
/// what the old rule produced — [`truncate_title`] of a message the current
/// classifier rejects as not a user turn. A renamed session, and a person who
/// literally typed an envelope as their first message, never match, so their
/// text is kept. Returns `None` when there is nothing proven to recover.
fn recovered_legacy_title(
    stored: &str,
    messages: &[Message],
    array_complete: bool,
) -> Option<String> {
    let stale = messages.iter().any(|message| {
        codewhale_models::turn_classify::classify_user_turn_prompt(message)
            == codewhale_models::turn_classify::UserTurnPromptKind::NotPrompt
            && message.content.iter().any(|block| match block {
                ContentBlock::Text { text, .. } => {
                    truncate_title(text, 50) == stored
                        || truncate_title(extract_user_prompt(text), 50) == stored
                }
                _ => false,
            })
    });
    if !stale {
        return None;
    }
    match conversation_derived_title(messages) {
        Some(title) => Some(title),
        // No user turn in what we read. Only claim the conversation has none
        // when the array actually ended inside the prefix; a truncated read
        // keeps the stored title rather than inventing a neutral one.
        None if array_complete => Some(DEFAULT_SESSION_TITLE.to_string()),
        None => None,
    }
}

/// Apply [`recovered_legacy_title`] to freshly loaded metadata. In memory
/// only — the session file is never rewritten, so the stored title (and any
/// rename) survives on disk.
fn apply_legacy_title_recovery(metadata: &mut SessionMetadata, buf: &[u8]) {
    // Cost gate, never the rename decision: an envelope title always opens
    // with `<`, so this keeps #337's bounded-parse win for ordinary titles.
    // Whether to rewrite is `recovered_legacy_title`'s proven provenance.
    if metadata.title_is_custom || !metadata.title.starts_with('<') {
        return;
    }
    let (messages, complete) = extract_leading_messages(buf, LEGACY_TITLE_SCAN_MESSAGES);
    if messages.is_empty() {
        return;
    }
    if let Some(title) = recovered_legacy_title(&metadata.title, &messages, complete) {
        metadata.title = title;
    }
}

fn system_prompt_to_string(system_prompt: Option<&SystemPrompt>) -> Option<String> {
    match system_prompt {
        Some(SystemPrompt::Text(text)) => Some(text.clone()),
        Some(SystemPrompt::Blocks(blocks)) => Some(
            blocks
                .iter()
                .map(|b| b.text.clone())
                .collect::<Vec<_>>()
                .join("\n\n---\n\n"),
        ),
        None => None,
    }
}

/// Truncate a session ID to 8 characters for compact display.
/// Returns a `&str` borrowing from the input — no allocation.
pub fn truncate_id(id: &str) -> &str {
    id.get(..8).unwrap_or(id)
}

/// Strip a leading `<turn_meta>...</turn_meta>` block from saved user text.
///
/// Older sessions can have turn metadata prefixed to the first user message.
/// The session picker and generated session titles should show the user's
/// prompt, not the cache/debug envelope.
pub fn extract_user_prompt(raw: &str) -> &str {
    let trimmed = raw.trim_start();
    let Some(after_open) = trimmed.strip_prefix("<turn_meta>") else {
        return trimmed;
    };
    if let Some(close_pos) = after_open.find("</turn_meta>") {
        return after_open[close_pos + "</turn_meta>".len()..].trim_start();
    }
    after_open.trim_start()
}

/// Clean a stored title for display, falling back to a neutral label.
pub fn extract_title(raw: &str) -> &str {
    let title = extract_user_prompt(raw);
    if title.is_empty() { "Session" } else { title }
}

/// Strip common inline thinking/reasoning XML sections from saved assistant
/// text before it is shown in session previews.
pub fn strip_thinking_tags(text: &str) -> String {
    let tags = ["think", "thinking", "reasoning", "analysis"];
    let mut result = text.to_string();
    for tag in tags {
        let open = format!("<{tag}>");
        let close = format!("</{tag}>");
        loop {
            let lower = result.to_ascii_lowercase();
            match (lower.find(&open), lower.find(&close)) {
                (Some(start), Some(end)) if start < end => {
                    result.replace_range(start..end + close.len(), "");
                }
                (_, Some(end)) => {
                    result.replace_range(..end + close.len(), "");
                }
                (Some(start), None) => {
                    result.truncate(start);
                    break;
                }
                (None, None) => break,
            }
        }
    }
    result
}

/// Truncate a string to create a title (character-safe for UTF-8)
pub(crate) fn truncate_title(s: &str, max_len: usize) -> String {
    let s = s.trim();
    // Older sessions may carry a title saved before sanitization existed;
    // never echo raw controls into stdout or the picker. Take the first
    // line before sanitizing so a legacy multi-line title still shows only
    // its first line.
    let first_line = sanitize_session_title(s.lines().next().unwrap_or(s));
    let first_line = first_line.trim();

    let char_count = first_line.chars().count();
    if char_count <= max_len {
        first_line.to_string()
    } else {
        let truncated: String = first_line.chars().take(max_len - 3).collect();
        format!("{truncated}...")
    }
}

/// Derive the auto-title from the first real user message of a conversation.
///
/// Returns `None` when no user-authored message exists to name the session
/// after (an empty transcript, or one holding only runtime-owned control
/// traffic); callers fall back to [`DEFAULT_SESSION_TITLE`].
///
/// Chat-template compatibility forces runtime-owned control traffic
/// (sub-agent handoffs, the Operate contract, restore checkpoints) through
/// `role = "user"`, but an internal envelope is not what the person typed.
/// Prompt eligibility comes from the existing user-turn classifier; the live
/// title fallback shares the same selection through `conversation_title_prompt`.
fn conversation_derived_title(messages: &[Message]) -> Option<String> {
    conversation_title_prompt(messages).map(|prompt| truncate_title(prompt, 50))
}

/// Select the first real user turn's text for persisted and live titles.
/// Keep an image-only turn as the first user boundary, and strip historical
/// leading turn metadata without introducing another provenance classifier.
pub fn conversation_title_prompt(messages: &[Message]) -> Option<&str> {
    messages
        .iter()
        .find(|message| {
            codewhale_models::turn_classify::classify_user_turn_prompt(message)
                != codewhale_models::turn_classify::UserTurnPromptKind::NotPrompt
        })
        .and_then(|m| {
            m.content.iter().find_map(|block| match block {
                ContentBlock::Text { text, .. } => {
                    let prompt = extract_user_prompt(text);
                    if prompt.is_empty() {
                        None
                    } else {
                        Some(prompt)
                    }
                }
                _ => None,
            })
        })
}

/// Format a session for display in a picker
pub fn format_session_line(meta: &SessionMetadata) -> String {
    let age = format_age(&meta.updated_at);
    let updated = format_session_updated_at(&meta.updated_at, &age);
    let truncated_title = truncate_title(extract_title(&meta.title), 40);
    let fork_label = if meta.parent_session_id.is_some() {
        " | fork"
    } else {
        ""
    };

    format!(
        "{} | {} | {} msgs{} | {}",
        truncate_id(&meta.id),
        truncated_title,
        meta.message_count,
        fork_label,
        updated
    )
}

pub fn format_session_updated_at(dt: &DateTime<Utc>, age: &str) -> String {
    format!("{} ({age})", dt.format("%Y-%m-%d %H:%M UTC"))
}

/// Format a datetime as relative age
fn format_age(dt: &DateTime<Utc>) -> String {
    let now = Utc::now();
    let duration = now.signed_duration_since(*dt);

    if duration.num_minutes() < 1 {
        "just now".to_string()
    } else if duration.num_hours() < 1 {
        format!("{}m ago", duration.num_minutes())
    } else if duration.num_days() < 1 {
        format!("{}h ago", duration.num_hours())
    } else if duration.num_weeks() < 1 {
        format!("{}d ago", duration.num_days())
    } else {
        format!("{}w ago", duration.num_weeks())
    }
}

// === Unit Tests ===

#[cfg(test)]
mod tests {
    include!("session_manager/test_cases_01.rs");

    include!("session_manager/test_cases_02.rs");

    include!("session_manager/test_cases_03.rs");

    include!("session_manager/test_cases_04.rs");
}

#[cfg(test)]
mod storage_compatible_tests {
    use super::*;

    fn user(text: &str) -> Message {
        Message {
            role: codewhale_models::Role::from("user"),
            content: vec![codewhale_models::ContentBlock::Text {
                text: text.to_string(),
                cache_control: None,
            }],
        }
    }

    /// Journal-only snapshots (#6214 T3) skip building the `messages`
    /// projection, but a save still lands full history: serialization
    /// rehydrates the projection from the journal, so a reload is whole.
    #[test]
    fn journal_only_snapshot_saves_and_reloads_full_history() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let messages = vec![user("first"), user("answer")];
        let sparse = create_saved_session_journal_only(
            "roundtrip".to_string(),
            &messages,
            SessionJournal::from_messages(messages.clone(), 0),
            "test-model",
            tmp.path(),
            7,
            None,
            None,
        );
        assert!(
            sparse.messages.is_empty(),
            "journal-only snapshots carry no messages projection"
        );
        assert_eq!(
            sparse.journal.as_ref().expect("journal").to_messages(),
            messages,
            "the journal still carries every message"
        );
        let manager = SessionManager::new(tmp.path().join("sessions")).expect("manager");
        manager.save_session_owned(sparse).expect("save sparse");
        let reloaded = manager.load_session("roundtrip").expect("reload");
        assert_eq!(reloaded.messages, messages);
    }

    /// The no-op cases must stay no-ops, byte for byte.
    ///
    /// `make_storage_compatible` replaced a clone-and-return-`Option` helper
    /// (#6214 T3). Two of that helper's paths returned `None`, and the caller
    /// then serialized the *original* — so a `metadata.message_count` that
    /// disagrees with `messages.len()` survived untouched. Rewriting it in
    /// place would silently edit live data on every save, and nothing else in
    /// the suite catches that.
    #[test]
    fn make_storage_compatible_leaves_the_no_op_cases_byte_identical() {
        let workspace = std::env::temp_dir();
        let messages = vec![user("one"), user("two")];

        // 1. No journal at all (legacy, pre-journal files): untouched.
        let mut legacy = create_saved_session(&messages, "test-model", &workspace, 0, None);
        legacy.journal = None;
        legacy.metadata.message_count = 99; // deliberately disagrees
        let before = serde_json::to_string_pretty(&legacy).expect("legacy json");
        let mut after_session = legacy.clone();
        after_session.make_storage_compatible();
        assert_eq!(
            serde_json::to_string_pretty(&after_session).expect("legacy json"),
            before,
            "a session with no journal must serialize exactly as it arrived"
        );
        assert_eq!(after_session.metadata.message_count, 99);

        // 2. Journal present and `messages` already equals its active branch:
        //    still untouched, including the disagreeing count.
        let mut settled = create_saved_session(&messages, "test-model", &workspace, 0, None);
        assert!(settled.journal.is_some(), "fixture must carry a journal");
        settled.messages = settled
            .journal
            .as_ref()
            .expect("journal present")
            .to_messages();
        settled.metadata.message_count = 99;
        let before = serde_json::to_string_pretty(&settled).expect("settled json");
        let mut after_session = settled.clone();
        after_session.make_storage_compatible();
        assert_eq!(
            serde_json::to_string_pretty(&after_session).expect("settled json"),
            before,
            "an already-consistent session must not be rewritten"
        );
        assert_eq!(
            after_session.metadata.message_count, 99,
            "the early return must happen before message_count is recomputed"
        );
    }

    /// The queued (journal-only) path is what the debounced flush actually
    /// writes: `compact_for_persistence_queue` empties `messages` first.
    #[test]
    fn make_storage_compatible_rehydrates_a_compacted_queue_snapshot() {
        let workspace = std::env::temp_dir();
        let messages = vec![user("one"), user("two"), user("three")];
        let mut session = create_saved_session(&messages, "test-model", &workspace, 0, None);
        let expected = session
            .journal
            .as_ref()
            .expect("journal present")
            .to_messages();

        session.compact_for_persistence_queue();
        assert!(
            session.messages.is_empty(),
            "the queued snapshot is journal-only"
        );

        session.make_storage_compatible();
        assert_eq!(
            session.messages, expected,
            "the compat projection is rebuilt from the journal"
        );
        assert_eq!(session.metadata.message_count, expected.len());
    }
}

#[cfg(test)]
mod canonical_journal_admission_tests {
    use super::*;
    #[test]
    fn corrupted_saved_branch_refuses_read_and_write_without_truncating_source() {
        let tmp = tempfile::tempdir().unwrap();
        let manager = SessionManager::new(tmp.path().join("sessions")).unwrap();
        let message = Message {
            role: codewhale_models::Role::User,
            content: vec![ContentBlock::Text {
                text: "retained".into(),
                cache_control: None,
            }],
        };
        let mut session = create_saved_session_with_id_and_mode(
            "corrupt-graph".into(),
            &[message],
            "test-model",
            tmp.path(),
            0,
            None,
            None,
        );
        let mut empty_root = session.clone();
        empty_root.metadata.id = "empty-root-graph".into();
        let mut alternative = session.messages.clone();
        alternative[0].role = codewhale_models::Role::Assistant;
        let graph = empty_root.journal.as_mut().unwrap();
        graph.rebranch_active_messages(&alternative);
        let retained_entries = graph.entries.clone();
        assert_eq!(retained_entries.len(), 2);
        graph.rebranch_active_messages(&[]);
        empty_root.leaf_id = None;
        empty_root.messages.clear();
        empty_root.metadata.message_count = 0;
        manager.save_session(&empty_root).unwrap();
        let observed = manager
            .load_session_snapshot_bounded(
                "empty-root-graph",
                codewhale_protocol::MAX_CANONICAL_HISTORY_BYTES,
            )
            .unwrap();
        assert!(observed.messages.is_empty());
        assert_eq!(observed.leaf_id, None);
        assert_eq!(observed.journal.as_ref().unwrap().leaf_id, None);
        assert_eq!(observed.journal.as_ref().unwrap().entries, retained_entries);
        let graph = session.journal.as_mut().unwrap();
        graph.entries[0].parent_id = Some(graph.entries[0].id.clone());
        let bytes = serde_json::to_vec(&session).unwrap();
        let path = manager.validated_session_path("corrupt-graph").unwrap();
        fs::write(&path, &bytes).unwrap();
        assert_eq!(
            manager
                .load_session_snapshot("corrupt-graph")
                .unwrap_err()
                .kind(),
            io::ErrorKind::InvalidData
        );
        assert!(manager.save_session(&session).is_err());
        assert_eq!(fs::read(&path).unwrap(), bytes);
        assert!(
            SavedSession::import_foreign(
                session.export_container("fixture"),
                tmp.path().into(),
                "test-model".into()
            )
            .is_err()
        );
    }
}

#[cfg(test)]
mod journal_bound_tests {
    //! #6842: bounded autosaves archive superseded journal entries before
    //! dropping them from the session document.
    use super::*;
    use std::collections::HashSet;

    fn text(text: &str) -> Message {
        Message {
            role: codewhale_models::Role::User,
            content: vec![ContentBlock::Text {
                text: text.into(),
                cache_control: None,
            }],
        }
    }

    /// A session whose journal holds `rounds` superseded copies of a
    /// 10-message tail, as repeated compaction leaves it.
    fn compacted_session(id: &str, workspace: &Path, rounds: usize) -> SavedSession {
        let mut session = create_saved_session_with_id_and_mode(
            id.into(),
            &[text("start")],
            "test-model",
            workspace,
            0,
            None,
            None,
        );
        let journal = session.journal.as_mut().unwrap();
        for round in 0..rounds {
            let tail: Vec<Message> = (0..10)
                .map(|i| text(&format!("round {round} message {i}")))
                .collect();
            journal.rebranch_active_messages(&tail);
        }
        session.leaf_id = journal.leaf_id.clone();
        session.messages = journal.to_messages();
        session.metadata.message_count = session.messages.len();
        session
    }

    fn all_ids(entries: &[SessionEntry]) -> HashSet<String> {
        entries.iter().map(|e| e.id.clone()).collect()
    }

    #[test]
    fn bounded_save_archives_then_prunes_and_live_journal_follows() {
        let tmp = tempfile::tempdir().unwrap();
        let manager = SessionManager::new(tmp.path().join("sessions")).unwrap();
        let session = compacted_session("bounded-a", tmp.path(), 460);
        let original = session.journal.clone().unwrap();
        let active = original.to_messages();

        manager.save_session_bounded(session).unwrap();

        let saved = manager.load_session("bounded-a").unwrap();
        let journal = saved.journal.as_ref().unwrap();
        assert!(
            journal.len() <= 10 + JOURNAL_RETAINED_DEAD_ENTRIES,
            "{}",
            journal.len()
        );
        assert_eq!(journal.to_messages(), active);
        assert_eq!(saved.leaf_id, original.leaf_id);
        let archive = manager.load_journal_archive("bounded-a").unwrap();
        // Nothing lost: document + archive is exactly the original journal.
        let mut union = all_ids(&journal.entries);
        union.extend(all_ids(&archive));
        assert_eq!(union, all_ids(&original.entries));
        assert_eq!(archive.len() + journal.len(), original.len());

        // The live journal drops exactly what the save archived.
        let mut live = original.clone();
        let archived = take_archived_journal_ids("bounded-a");
        assert_eq!(archived, all_ids(&archive));
        live.remove_entries(&archived).unwrap();
        assert_eq!(all_ids(&live.entries), all_ids(&journal.entries));
        assert!(take_archived_journal_ids("bounded-a").is_empty());

        // A plain save never prunes.
        let small = compacted_session("bounded-plain", tmp.path(), 460);
        let len = small.journal.as_ref().unwrap().len();
        manager.save_session(&small).unwrap();
        let reloaded = manager.load_session("bounded-plain").unwrap();
        assert_eq!(reloaded.journal.unwrap().len(), len);
    }

    #[test]
    fn archive_failure_prunes_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let sessions = tmp.path().join("sessions");
        let manager = SessionManager::new(sessions.clone()).unwrap();
        // A regular file where the archive directory belongs.
        fs::write(sessions.join(JOURNAL_ARCHIVE_DIR), b"not a dir").unwrap();
        let session = compacted_session("bounded-b", tmp.path(), 460);
        let len = session.journal.as_ref().unwrap().len();
        manager.save_session_bounded(session).unwrap();
        let saved = manager.load_session("bounded-b").unwrap();
        assert_eq!(saved.journal.unwrap().len(), len);
        assert!(take_archived_journal_ids("bounded-b").is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn archive_written_then_document_write_fails_loses_nothing() {
        use std::os::unix::fs::PermissionsExt as _;
        let tmp = tempfile::tempdir().unwrap();
        let sessions = tmp.path().join("sessions");
        let manager = SessionManager::new(sessions.clone()).unwrap();
        let session = compacted_session("bounded-c", tmp.path(), 460);
        let original = session.journal.clone().unwrap();
        manager.save_session(&session).unwrap();
        fs::create_dir_all(sessions.join(JOURNAL_ARCHIVE_DIR)).unwrap();
        // The archive can be appended, but the document's temp file cannot
        // be created: the crash window between the two writes.
        fs::set_permissions(&sessions, fs::Permissions::from_mode(0o500)).unwrap();
        let failed = manager.save_session_bounded(session.clone());
        fs::set_permissions(&sessions, fs::Permissions::from_mode(0o700)).unwrap();
        assert!(failed.is_err(), "document write must fail in this setup");
        let on_disk = manager.load_session("bounded-c").unwrap();
        assert_eq!(on_disk.journal.as_ref().unwrap(), &original);
        assert!(
            !manager
                .load_journal_archive("bounded-c")
                .unwrap()
                .is_empty()
        );
        assert!(take_archived_journal_ids("bounded-c").is_empty());

        // Retrying archives the same entries again; the reader dedupes and
        // the union is still the whole journal.
        manager.save_session_bounded(session).unwrap();
        let saved = manager.load_session("bounded-c").unwrap();
        let archive = manager.load_journal_archive("bounded-c").unwrap();
        let mut union = all_ids(&saved.journal.unwrap().entries);
        union.extend(all_ids(&archive));
        assert_eq!(union, all_ids(&original.entries));
        let _ = take_archived_journal_ids("bounded-c");
    }

    #[test]
    fn branch_to_an_archived_entry_restores_its_chain() {
        let tmp = tempfile::tempdir().unwrap();
        let manager = SessionManager::new(tmp.path().join("sessions")).unwrap();
        let session = compacted_session("bounded-d", tmp.path(), 460);
        let original = session.journal.clone().unwrap();
        manager.save_session_bounded(session).unwrap();
        let archived = take_archived_journal_ids("bounded-d");
        // The deepest archived entry of the oldest round.
        let target = original
            .entries
            .iter()
            .filter(|e| archived.contains(&e.id))
            .find(|e| {
                e.kind
                    .as_message()
                    .is_some_and(|m| m.content == text("round 0 message 9").content)
            })
            .unwrap()
            .id
            .clone();

        let mut session = manager.load_session("bounded-d").unwrap();
        assert!(session.journal_branch_to(&target).is_err());
        assert!(
            manager
                .restore_archived_journal_chain(&mut session, &target)
                .unwrap()
        );
        session.journal_branch_to(&target).unwrap();
        manager.save_session(&session).unwrap();
        let reloaded = manager.load_session("bounded-d").unwrap();
        assert_eq!(reloaded.leaf_id.as_deref(), Some(target.as_str()));
        // Each round replaced the whole tail, so round 0 is its own root chain.
        let expected: Vec<Message> = (0..10)
            .map(|i| text(&format!("round 0 message {i}")))
            .collect();
        assert_eq!(reloaded.messages, expected);

        let mut missing = manager.load_session("bounded-d").unwrap();
        assert!(
            !manager
                .restore_archived_journal_chain(&mut missing, "no-such-entry")
                .unwrap()
        );
    }

    #[test]
    fn deleting_a_session_removes_its_journal_archive() {
        let tmp = tempfile::tempdir().unwrap();
        let sessions = tmp.path().join("sessions");
        let manager = SessionManager::new(sessions.clone()).unwrap();
        manager
            .save_session_bounded(compacted_session("bounded-e", tmp.path(), 460))
            .unwrap();
        let _ = take_archived_journal_ids("bounded-e");
        let path = journal_archive_path(&sessions, "bounded-e").unwrap();
        assert!(path.exists());
        manager.delete_session("bounded-e").unwrap();
        assert!(!path.exists());
    }

    #[test]
    fn metadata_larger_than_the_prefix_is_read_without_the_transcript() {
        let tmp = tempfile::tempdir().unwrap();
        let manager = SessionManager::new(tmp.path().join("sessions")).unwrap();
        let mut session = compacted_session("bounded-f", tmp.path(), 10);
        for i in 0..9_000 {
            session.metadata.cost.usage_source_fingerprints.insert(
                crate::cost_status::usage_source_fingerprint(&format!("call-{i}")),
            );
        }
        let path = manager.save_session(&session).unwrap();
        // Replace the transcript with 1 MB of non-JSON: listing must still
        // find the >64 KB metadata block (the grown read stops once it
        // closes; this checks correctness, not how many bytes were read).
        let bytes = fs::read(&path).unwrap();
        let start = find_json_key(&bytes, b"\"metadata\"").unwrap();
        let open = json_value_start(&bytes, start, 10, b'{').unwrap();
        let end = json_object_end(&bytes, open).unwrap();
        assert!(
            end > 64 * 1024,
            "metadata must exceed the old prefix: {end}"
        );
        let mut damaged = bytes[..end].to_vec();
        damaged.extend(std::iter::repeat_n(b'x', 1 << 20));
        fs::write(&path, &damaged).unwrap();
        let metadata = SessionManager::load_session_metadata(&path).unwrap();
        assert_eq!(metadata.id, "bounded-f");
        assert_eq!(
            metadata.cost.usage_source_fingerprints.len(),
            crate::cost_status::MAX_USAGE_SOURCE_FINGERPRINTS
        );
        assert!(
            !metadata
                .cost
                .usage_source_fingerprints
                .contains(&crate::cost_status::usage_source_fingerprint("call-0"))
        );
        assert!(
            metadata
                .cost
                .usage_source_fingerprints
                .contains(&crate::cost_status::usage_source_fingerprint("call-8999"))
        );
    }

    #[test]
    fn oversized_linear_session_refusal_names_export_and_trim_and_trim_recovers_it() {
        let tmp = tempfile::tempdir().unwrap();
        let manager = SessionManager::new(tmp.path().join("sessions")).unwrap();
        let payload = "a".repeat(220 * 1024);
        let mut messages = Vec::new();
        for turn in 0..42 {
            messages.push(Message {
                role: codewhale_models::Role::User,
                content: vec![ContentBlock::Text {
                    text: format!("turn-{turn}-user-{payload}"),
                    cache_control: None,
                }],
            });
            messages.push(Message {
                role: codewhale_models::Role::Assistant,
                content: vec![ContentBlock::Text {
                    text: format!("turn-{turn}-assistant"),
                    cache_control: None,
                }],
            });
        }
        let session = create_saved_session_with_id_and_mode(
            "linear-oversized".into(),
            &messages,
            "test-model",
            tmp.path(),
            0,
            None,
            None,
        );
        let original_entries = session.journal.as_ref().unwrap().entries.clone();
        let original_leaf = session.leaf_id.clone();
        let path = manager.save_session(&session).unwrap();
        let before_bytes = fs::read(&path).unwrap();

        let err = manager
            .load_session_snapshot_bounded(
                "linear-oversized",
                codewhale_protocol::MAX_CANONICAL_HISTORY_BYTES,
            )
            .expect_err("oversized linear trunk must refuse");
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        let msg = err.to_string();
        assert!(
            msg.contains("codewhale sessions export -- linear-oversized"),
            "{msg}"
        );
        assert!(
            msg.contains("codewhale sessions trim --apply -- linear-oversized"),
            "{msg}"
        );
        assert_eq!(fs::read(&path).unwrap(), before_bytes);

        let dry = manager
            .trim_session_for_transport("linear-overs", DEFAULT_SESSION_TRIM_TARGET_BYTES, false)
            .unwrap();
        assert_eq!(dry.session_id, "linear-oversized");
        assert!(!dry.applied);
        assert!(dry.archived_active_entries > 0);
        assert!(dry.after_carried_bytes <= DEFAULT_SESSION_TRIM_TARGET_BYTES);
        assert!(dry.archive_path.is_none());
        assert_eq!(fs::read(&path).unwrap(), before_bytes);
        assert!(
            manager
                .load_journal_archive("linear-oversized")
                .unwrap()
                .is_empty()
        );

        let applied = manager
            .trim_session_for_transport("linear-overs", DEFAULT_SESSION_TRIM_TARGET_BYTES, true)
            .unwrap();
        assert!(applied.applied);
        assert_eq!(applied.archived_active_entries, dry.archived_active_entries);
        assert!(applied.after_carried_bytes <= DEFAULT_SESSION_TRIM_TARGET_BYTES);
        assert!(applied.archive_path.is_some());

        let reopened = manager
            .load_session_snapshot_bounded(
                "linear-oversized",
                codewhale_protocol::MAX_CANONICAL_HISTORY_BYTES,
            )
            .unwrap();
        let kept_journal = reopened.journal.as_ref().unwrap();
        assert_eq!(reopened.leaf_id, original_leaf);
        assert_eq!(reopened.messages.len(), reopened.metadata.message_count);
        assert!(kept_journal.root_to_leaf()[0].parent_id.is_none());
        let archived = manager.load_journal_archive("linear-oversized").unwrap();
        let mut union = all_ids(&kept_journal.entries);
        union.extend(all_ids(&archived));
        assert_eq!(union, all_ids(&original_entries));
        assert_eq!(
            kept_journal.entries.len() + archived.len(),
            original_entries.len()
        );

        let second = manager
            .trim_session_for_transport("linear-oversized", DEFAULT_SESSION_TRIM_TARGET_BYTES, true)
            .unwrap();
        assert!(!second.applied);
        assert_eq!(second.archived_active_entries, 0);
    }

    #[test]
    fn trim_aligns_away_from_orphaned_tool_result_and_refuses_live_session() {
        let tmp = tempfile::tempdir().unwrap();
        let manager = SessionManager::new(tmp.path().join("sessions")).unwrap();
        let big_output = "x".repeat(90 * 1024);
        let mut messages = Vec::new();
        for turn in 0..9 {
            messages.push(Message {
                role: codewhale_models::Role::User,
                content: vec![ContentBlock::Text {
                    text: format!("prompt-{turn}"),
                    cache_control: None,
                }],
            });
            messages.push(Message {
                role: codewhale_models::Role::Assistant,
                content: vec![ContentBlock::ToolUse {
                    id: format!("call-{turn}"),
                    name: "read_file".into(),
                    input: serde_json::json!({ "path": format!("file-{turn}.rs") }),
                    execution_id: None,
                    caller: None,
                    thought_signature: None,
                }],
            });
            messages.push(Message {
                role: codewhale_models::Role::User,
                content: vec![ContentBlock::ToolResult {
                    execution: None,
                    tool_use_id: format!("call-{turn}"),
                    content: format!("result-{turn}-{big_output}"),
                    execution_id: None,
                    is_error: Some(false),
                    content_blocks: None,
                }],
            });
        }
        let session = create_saved_session_with_id_and_mode(
            "tool-boundary-trim".into(),
            &messages,
            "test-model",
            tmp.path(),
            0,
            None,
            None,
        );
        let original_entries = session.journal.as_ref().unwrap().entries.clone();
        manager.save_session(&session).unwrap();

        let lease = manager
            .reserve_session_for_external_write("tool-boundary-trim")
            .unwrap();
        let dry_live = manager
            .trim_session_for_transport("tool-boundary-trim", MIN_SESSION_TRIM_TARGET_BYTES, false)
            .unwrap();
        assert!(dry_live.session_is_live);
        let busy = manager
            .trim_session_for_transport("tool-boundary-trim", MIN_SESSION_TRIM_TARGET_BYTES, true)
            .expect_err("live session must refuse trim apply");
        assert_eq!(busy.kind(), io::ErrorKind::ResourceBusy);
        drop(lease);

        let report = manager
            .trim_session_for_transport("tool-boundary-trim", MIN_SESSION_TRIM_TARGET_BYTES, true)
            .unwrap();
        assert!(report.applied);
        assert!(report.after_carried_bytes <= MIN_SESSION_TRIM_TARGET_BYTES);
        let mut reloaded = manager.load_session_snapshot("tool-boundary-trim").unwrap();
        let first = &reloaded.messages[0];
        assert_eq!(first.role, codewhale_models::Role::User);
        assert!(
            !first
                .content
                .iter()
                .any(|block| matches!(block, ContentBlock::ToolResult { .. })),
            "trimmed session must not start with an orphaned ToolResult"
        );
        let repair = repair_recovered_session(&mut reloaded);
        assert!(repair.is_empty(), "trimmed tail must need zero tool repair");
        let archived = manager.load_journal_archive("tool-boundary-trim").unwrap();
        let mut union = all_ids(&reloaded.journal.as_ref().unwrap().entries);
        union.extend(all_ids(&archived));
        assert_eq!(union, all_ids(&original_entries));
    }

    #[test]
    fn journal_archive_rotates_to_xz_segment_losslessly_and_deduplicates_without_losing_branch_or_export()
     {
        use std::io::Read as _;

        let tmp = tempfile::tempdir().unwrap();
        let sessions = tmp.path().join("sessions");
        let manager = SessionManager::new(sessions.clone()).unwrap();
        let session = compacted_session("rotate-xz", tmp.path(), 460);
        let original = session.journal.clone().unwrap();
        manager.save_session_bounded(session).unwrap();
        let archived_ids = take_archived_journal_ids("rotate-xz");
        assert!(!archived_ids.is_empty());

        let hot_path = journal_archive_path(&sessions, "rotate-xz").unwrap();
        assert!(hot_path.exists());
        let first_pass = manager.load_journal_archive("rotate-xz").unwrap();
        let duplicate_refs: Vec<&SessionEntry> = first_pass.iter().take(5).collect();
        manager
            .append_journal_archive("rotate-xz", &duplicate_refs)
            .unwrap();
        assert!(
            manager
                .rotate_journal_archive_at_threshold("rotate-xz", 1)
                .unwrap()
        );
        let seg_path = journal_archive_segment_path(&sessions, "rotate-xz", 1).unwrap();
        assert!(seg_path.exists());
        assert!(!hot_path.exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = fs::metadata(&seg_path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        let after_rotate = manager.load_journal_archive("rotate-xz").unwrap();
        assert_eq!(after_rotate.len(), first_pass.len());
        assert_eq!(
            after_rotate
                .iter()
                .map(|entry| entry.id.as_str())
                .collect::<Vec<_>>(),
            first_pass
                .iter()
                .map(|entry| entry.id.as_str())
                .collect::<Vec<_>>()
        );

        let target = original
            .entries
            .iter()
            .filter(|entry| archived_ids.contains(&entry.id))
            .find(|entry| {
                entry
                    .kind
                    .as_message()
                    .is_some_and(|msg| msg.content == text("round 0 message 9").content)
            })
            .unwrap()
            .id
            .clone();
        let mut restored_session = manager.load_session("rotate-xz").unwrap();
        assert!(
            manager
                .restore_archived_journal_chain(&mut restored_session, &target)
                .unwrap()
        );
        restored_session.journal_branch_to(&target).unwrap();

        let snapshot = manager.load_session_snapshot("rotate-xz").unwrap();
        let export_path = tmp.path().join("rotate-xz.tar.xz");
        crate::session_export::write_session_archive(
            &snapshot,
            Some(&sessions),
            &export_path,
            crate::session_export::SessionArchiveOptions {
                include_artifacts: false,
                compression_level: 0,
                overwrite: true,
            },
        )
        .unwrap();
        let mut tar = tar::Archive::new(liblzma::read::XzDecoder::new(
            fs::File::open(&export_path).unwrap(),
        ));
        let mut container_raw = String::new();
        for entry in tar.entries().unwrap() {
            let mut entry = entry.unwrap();
            if entry.path().unwrap() == Path::new("container.json") {
                entry.read_to_string(&mut container_raw).unwrap();
            }
        }
        let container: SessionImportContainer = serde_json::from_str(&container_raw).unwrap();
        assert!(container.entries.iter().any(|entry| entry.id == target));
        assert_eq!(all_ids(&container.entries), all_ids(&original.entries));

        manager.delete_session("rotate-xz").unwrap();
        assert!(!seg_path.exists());
        assert!(!hot_path.exists());
    }

    #[test]
    fn journal_archive_summary_and_id_scan_stream_without_loading_full_entries() {
        use std::io::Write as _;

        let tmp = tempfile::tempdir().unwrap();
        let sessions = tmp.path().join("sessions");
        let manager = SessionManager::new(sessions.clone()).unwrap();
        let session = compacted_session("stream-summary", tmp.path(), 460);
        manager.save_session_bounded(session).unwrap();
        let _ = take_archived_journal_ids("stream-summary");

        let original = manager.load_journal_archive("stream-summary").unwrap();
        assert!(original.len() >= 3);
        let split = original.len() / 2;
        let first_half: Vec<&SessionEntry> = original[..split].iter().collect();
        let second_half: Vec<&SessionEntry> = original[split..].iter().collect();
        manager.remove_journal_archive("stream-summary").unwrap();

        manager
            .append_journal_archive("stream-summary", &first_half)
            .unwrap();
        assert!(
            manager
                .rotate_journal_archive_at_threshold("stream-summary", 1)
                .unwrap()
        );
        let mut hot_batch = vec![first_half[0]];
        hot_batch.extend(second_half);
        manager
            .append_journal_archive("stream-summary", &hot_batch)
            .unwrap();

        let hot_path = journal_archive_path(&sessions, "stream-summary").unwrap();
        let mut hot_file = OpenOptions::new().append(true).open(&hot_path).unwrap();
        hot_file.write_all(b"{\"id\":\"torn-entry\"").unwrap();
        hot_file.sync_all().unwrap();
        drop(hot_file);

        let summary = manager
            .journal_archive_summary("stream-summary")
            .unwrap()
            .expect("summary present");
        assert_eq!(summary.unique_entries, original.len());
        assert_eq!(summary.duplicate_lines, 1);
        assert_eq!(summary.segment_count, 2);
        assert!(summary.raw_bytes > 0);
        assert!(summary.compressed_bytes > 0);
        assert_eq!(
            summary.total_bytes,
            summary.raw_bytes + summary.compressed_bytes
        );

        let scanned_ids = manager.load_journal_archive_ids("stream-summary").unwrap();
        let loaded = manager.load_journal_archive("stream-summary").unwrap();
        assert_eq!(scanned_ids, all_ids(&loaded));
        assert_eq!(loaded.len(), original.len());
    }

    #[test]
    fn sessions_archive_inspect_compact_and_prune_respect_dry_run_orphans_and_live_lease() {
        let tmp = tempfile::tempdir().unwrap();
        let sessions = tmp.path().join("sessions");
        let manager = SessionManager::new(sessions.clone()).unwrap();

        let empty_dir = tmp.path().join("fresh-sessions");
        let empty_inv = SessionManager::inspect_journal_archives_read_only(&empty_dir).unwrap();
        assert!(!empty_inv.present);
        assert!(empty_inv.sessions.is_empty());
        assert!(!empty_dir.exists());

        let active = compacted_session("active-arch", tmp.path(), 460);
        manager.save_session_bounded(active).unwrap();
        let _ = take_archived_journal_ids("active-arch");
        let active_entries = manager.load_journal_archive("active-arch").unwrap();
        let dup_slice: Vec<&SessionEntry> = active_entries.iter().take(4).collect();
        manager
            .append_journal_archive("active-arch", &dup_slice)
            .unwrap();

        let mut archived = compacted_session("archived-arch", tmp.path(), 460);
        archived.metadata.archived = true;
        manager.save_session_bounded(archived).unwrap();
        let _ = take_archived_journal_ids("archived-arch");

        let orphan_source = compacted_session("orphan-arch", tmp.path(), 460);
        manager.save_session_bounded(orphan_source).unwrap();
        let _ = take_archived_journal_ids("orphan-arch");
        fs::remove_file(sessions.join("orphan-arch.json")).unwrap();

        let inventory = SessionManager::inspect_journal_archives_read_only(&sessions).unwrap();
        assert!(inventory.present);
        assert_eq!(inventory.sessions.len(), 3);
        assert_eq!(inventory.orphaned_sessions, 1);
        assert!(inventory.orphaned_bytes > 0);
        let status_for = |id: &str| {
            inventory
                .sessions
                .iter()
                .find(|record| record.session_id == id)
                .map(|record| record.status)
        };
        assert_eq!(
            status_for("active-arch"),
            Some(JournalArchiveSessionStatus::Active)
        );
        assert_eq!(
            status_for("archived-arch"),
            Some(JournalArchiveSessionStatus::Archived)
        );
        assert_eq!(
            status_for("orphan-arch"),
            Some(JournalArchiveSessionStatus::Orphaned)
        );

        let active_hot = journal_archive_path(&sessions, "active-arch").unwrap();
        let active_before_bytes = fs::read(&active_hot).unwrap();
        let dry_compact = manager
            .compact_journal_archives(Some("active-arch"), false)
            .unwrap();
        assert!(!dry_compact.applied);
        assert_eq!(dry_compact.entries.len(), 1);
        assert_eq!(dry_compact.duplicate_lines_removed, 4);
        assert_eq!(fs::read(&active_hot).unwrap(), active_before_bytes);

        let lease = manager
            .reserve_session_for_external_write("active-arch")
            .unwrap();
        let busy_compact = manager
            .compact_journal_archives(Some("active-arch"), true)
            .expect_err("live session must refuse compact --apply");
        assert_eq!(busy_compact.kind(), io::ErrorKind::ResourceBusy);
        let busy_prune = manager
            .prune_journal_archives(&JournalArchivePruneOptions {
                session_id: Some("active-arch".to_string()),
                apply: true,
                ..JournalArchivePruneOptions::default()
            })
            .expect_err("live session must refuse prune --apply");
        assert_eq!(busy_prune.kind(), io::ErrorKind::ResourceBusy);
        drop(lease);

        let applied_compact = manager
            .compact_journal_archives(Some("active-arch"), true)
            .unwrap();
        assert!(applied_compact.applied);
        assert_eq!(applied_compact.entries.len(), 1);
        assert_eq!(applied_compact.entries[0].duplicate_lines_removed, 4);
        assert!(applied_compact.after_bytes < applied_compact.before_bytes);
        assert!(!active_hot.exists());
        assert_eq!(
            manager.load_journal_archive("active-arch").unwrap().len(),
            active_entries.len()
        );

        let selector_err = manager
            .prune_journal_archives(&JournalArchivePruneOptions {
                apply: true,
                ..JournalArchivePruneOptions::default()
            })
            .expect_err("prune without selector must fail closed");
        assert_eq!(selector_err.kind(), io::ErrorKind::InvalidInput);

        let dry_orphans = manager
            .prune_journal_archives(&JournalArchivePruneOptions {
                orphans_only: true,
                apply: false,
                ..JournalArchivePruneOptions::default()
            })
            .unwrap();
        assert!(!dry_orphans.applied);
        assert_eq!(dry_orphans.targets.len(), 1);
        assert_eq!(dry_orphans.targets[0].session_id, "orphan-arch");
        assert!(
            journal_archive_path(&sessions, "orphan-arch")
                .unwrap()
                .exists()
        );

        let applied_orphans = manager
            .prune_journal_archives(&JournalArchivePruneOptions {
                orphans_only: true,
                apply: true,
                ..JournalArchivePruneOptions::default()
            })
            .unwrap();
        assert!(applied_orphans.applied);
        assert_eq!(applied_orphans.removed_files, 1);
        assert!(
            !journal_archive_path(&sessions, "orphan-arch")
                .unwrap()
                .exists()
        );
        assert!(
            !manager
                .load_journal_archive("active-arch")
                .unwrap()
                .is_empty()
        );
        assert!(
            !manager
                .load_journal_archive("archived-arch")
                .unwrap()
                .is_empty()
        );

        let applied_session_prune = manager
            .prune_journal_archives(&JournalArchivePruneOptions {
                session_id: Some("archived-arch".to_string()),
                apply: true,
                ..JournalArchivePruneOptions::default()
            })
            .unwrap();
        assert!(applied_session_prune.applied);
        assert_eq!(applied_session_prune.removed_files, 1);
        assert!(
            manager
                .load_journal_archive("archived-arch")
                .unwrap()
                .is_empty()
        );
        let intact = manager.load_session("archived-arch").unwrap();
        assert_eq!(intact.metadata.id, "archived-arch");

        #[cfg(unix)]
        {
            let link_root = tmp.path().join("linked-sessions");
            let outside = tmp.path().join("outside-archive");
            fs::create_dir_all(&link_root).unwrap();
            fs::create_dir_all(&outside).unwrap();
            std::os::unix::fs::symlink(&outside, link_root.join(JOURNAL_ARCHIVE_DIR)).unwrap();
            let err = SessionManager::inspect_journal_archives_read_only(&link_root)
                .expect_err("symlinked .journal-archive must be rejected");
            assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
        }
    }

    #[test]
    fn sessions_archive_prune_older_than_days_and_multi_session_skip_live() {
        let tmp = tempfile::tempdir().unwrap();
        let sessions = tmp.path().join("sessions");
        let manager = SessionManager::new(sessions.clone()).unwrap();

        let aged = compacted_session("aged-arch", tmp.path(), 460);
        manager.save_session_bounded(aged).unwrap();
        let _ = take_archived_journal_ids("aged-arch");

        let fresh = compacted_session("fresh-arch", tmp.path(), 460);
        manager.save_session_bounded(fresh).unwrap();
        let _ = take_archived_journal_ids("fresh-arch");

        let dry_fresh_only = manager
            .prune_journal_archives(&JournalArchivePruneOptions {
                older_than_days: Some(30),
                apply: false,
                ..JournalArchivePruneOptions::default()
            })
            .unwrap();
        assert!(dry_fresh_only.targets.is_empty());

        let aged_hot = journal_archive_path(&sessions, "aged-arch").unwrap();
        let old_time = std::time::SystemTime::now() - std::time::Duration::from_secs(45 * 86_400);
        fs::File::options()
            .write(true)
            .open(&aged_hot)
            .unwrap()
            .set_times(fs::FileTimes::new().set_modified(old_time))
            .unwrap();

        let dry_30d = manager
            .prune_journal_archives(&JournalArchivePruneOptions {
                older_than_days: Some(30),
                apply: false,
                ..JournalArchivePruneOptions::default()
            })
            .unwrap();
        assert_eq!(dry_30d.targets.len(), 1);
        assert_eq!(dry_30d.targets[0].session_id, "aged-arch");

        let dry_0d = manager
            .prune_journal_archives(&JournalArchivePruneOptions {
                older_than_days: Some(0),
                apply: false,
                ..JournalArchivePruneOptions::default()
            })
            .unwrap();
        assert_eq!(dry_0d.targets.len(), 2);

        let (_, lock_path) = manager.ensure_late_usage_paths("aged-arch").unwrap();
        let (locked_tx, locked_rx) = std::sync::mpsc::channel();
        let aged_hot_for_touch = aged_hot.clone();
        let holder = std::thread::spawn(move || {
            let lock_file = open_private_lock_file(&lock_path).unwrap();
            let mut lock = fd_lock::RwLock::new(lock_file);
            let _guard = lock.write().unwrap();
            locked_tx.send(()).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(50));
            fs::File::options()
                .write(true)
                .open(&aged_hot_for_touch)
                .unwrap()
                .set_times(fs::FileTimes::new().set_modified(std::time::SystemTime::now()))
                .unwrap();
        });
        locked_rx.recv().unwrap();
        let raced_prune = manager
            .prune_journal_archives(&JournalArchivePruneOptions {
                older_than_days: Some(30),
                apply: true,
                ..JournalArchivePruneOptions::default()
            })
            .unwrap();
        holder.join().unwrap();
        assert_eq!(raced_prune.removed_files, 0);
        assert!(raced_prune.targets.is_empty());
        assert!(aged_hot.exists());
        let latest = manager
            .latest_journal_archive_modified_at("aged-arch")
            .unwrap()
            .expect("modified timestamp");
        assert!(latest > Utc::now() - chrono::Duration::days(1));

        let lease = manager
            .reserve_session_for_external_write("fresh-arch")
            .unwrap();
        let compact_all = manager.compact_journal_archives(None, true).unwrap();
        assert!(compact_all.applied);
        assert_eq!(compact_all.entries.len(), 1);
        assert_eq!(compact_all.entries[0].session_id, "aged-arch");
        assert_eq!(compact_all.skipped_live_sessions, vec!["fresh-arch"]);
        assert!(
            journal_archive_path(&sessions, "fresh-arch")
                .unwrap()
                .exists()
        );
        assert_eq!(
            manager
                .compact_journal_archives(Some("fresh-arch"), true)
                .unwrap_err()
                .kind(),
            io::ErrorKind::ResourceBusy
        );

        let prune_all = manager
            .prune_journal_archives(&JournalArchivePruneOptions {
                older_than_days: Some(0),
                apply: true,
                ..JournalArchivePruneOptions::default()
            })
            .unwrap();
        assert!(prune_all.applied);
        assert_eq!(prune_all.targets.len(), 1);
        assert_eq!(prune_all.targets[0].session_id, "aged-arch");
        assert_eq!(prune_all.skipped_live_sessions, vec!["fresh-arch"]);
        assert!(
            journal_archive_path(&sessions, "fresh-arch")
                .unwrap()
                .exists()
        );
        assert!(
            manager
                .load_journal_archive("aged-arch")
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            manager
                .prune_journal_archives(&JournalArchivePruneOptions {
                    session_id: Some("fresh-arch".to_string()),
                    apply: true,
                    ..JournalArchivePruneOptions::default()
                })
                .unwrap_err()
                .kind(),
            io::ErrorKind::ResourceBusy
        );
        drop(lease);
    }
}
