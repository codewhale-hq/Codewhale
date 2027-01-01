use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};

use codewhale_localization::MessageId;
use serde::{Deserialize, Serialize};

use crate::tui::agent_board::{BoardItem, BoardItemTarget, BoardState};

pub(crate) const RECENT_WINDOW_SECS: i64 = 24 * 60 * 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum ConversationGroup {
    Pinned,
    NeedsYou,
    Working,
    Unread,
    Recent,
    Older,
}

impl ConversationGroup {
    pub(crate) const fn label_id(self) -> MessageId {
        match self {
            Self::Pinned => MessageId::AgentViewGroupPinned,
            Self::NeedsYou => MessageId::AgentViewGroupNeedsYou,
            Self::Working => MessageId::AgentViewGroupWorking,
            Self::Unread => MessageId::AgentViewGroupUnread,
            Self::Recent => MessageId::AgentViewGroupRecent,
            Self::Older => MessageId::AgentViewGroupOlder,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ConversationKind {
    Session,
    SubAgent,
    FleetWorker,
    FleetRun,
    Workflow,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PendingDecision {
    pub(crate) id: String,
    pub(crate) tool_name: String,
    pub(crate) summary: String,
    pub(crate) approval_key: String,
    pub(crate) approval_grouping_key: String,
}

#[derive(Debug, Clone)]
pub(crate) struct ConversationRow {
    pub(crate) item: BoardItem,
    pub(crate) kind: ConversationKind,
    pub(crate) role: Option<String>,
    pub(crate) parent_run: Option<String>,
    pub(crate) updated_ts: i64,
    pub(crate) is_current: bool,
    pub(crate) decisions: Vec<PendingDecision>,
}

impl ConversationRow {
    pub(crate) fn id(&self) -> &str {
        &self.item.id
    }

    pub(crate) fn needs_you(&self) -> bool {
        self.item.state == BoardState::NeedsYou || !self.decisions.is_empty()
    }

    pub(crate) fn effective_state(&self) -> BoardState {
        if self.needs_you() {
            BoardState::NeedsYou
        } else {
            self.item.state
        }
    }

    pub(crate) fn session_id(&self) -> Option<&str> {
        match &self.item.target {
            BoardItemTarget::Session { session_id, .. } => Some(session_id.as_str()),
            _ => None,
        }
    }

    pub(crate) fn agent_id(&self) -> Option<&str> {
        match &self.item.target {
            BoardItemTarget::SubAgent { agent_id } => Some(agent_id.as_str()),
            _ => None,
        }
    }

    pub(crate) fn cluster_id(&self) -> String {
        match (&self.parent_run, &self.item.target) {
            (Some(run), _) => format!("fleet:{run}"),
            _ => self.item.id.clone(),
        }
    }

    pub(crate) fn digest(&self) -> String {
        if let Some(decision) = self.decisions.first() {
            let more = self.decisions.len().saturating_sub(1);
            let base = if decision.summary.trim().is_empty() {
                crate::tui::widgets::tool_card::tool_display_label(&decision.tool_name).into_owned()
            } else {
                decision.summary.clone()
            };
            return if more > 0 {
                format!("{base} (+{more})")
            } else {
                base
            };
        }
        let mut parts: Vec<String> = Vec::new();
        if let Some(role) = self.role.as_deref().filter(|role| !role.is_empty()) {
            parts.push(role.to_string());
        }
        let summary = first_line(&self.item.detail_summary);
        if !summary.is_empty() {
            parts.push(summary);
        }
        if parts.is_empty() {
            parts.push(self.item.subtitle.clone());
        }
        parts.join(" · ")
    }
}

fn first_line(text: &str) -> String {
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_default()
        .to_string()
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct AgentViewMarks {
    #[serde(default)]
    pub(crate) seen: BTreeMap<String, i64>,
    #[serde(default)]
    pub(crate) unread: BTreeSet<String>,
}

impl AgentViewMarks {
    pub(crate) fn default_path() -> Option<PathBuf> {
        codewhale_paths::codewhale_home()
            .ok()
            .flatten()
            .map(|home| home.join("agent_view_marks.json"))
    }

    pub(crate) fn load(path: &Path) -> Self {
        let path = path.to_path_buf();
        std::thread::spawn(move || {
            std::fs::read_to_string(&path)
                .ok()
                .and_then(|raw| serde_json::from_str::<Self>(&raw).ok())
                .unwrap_or_default()
        })
        .join()
        .unwrap_or_default()
    }

    pub(crate) fn save(&self, path: &Path) {
        let Ok(json) = serde_json::to_string_pretty(self) else {
            return;
        };
        let path = path.to_path_buf();
        let _ = std::thread::spawn(move || {
            if let Some(parent) = path.parent()
                && let Err(error) = std::fs::create_dir_all(parent)
            {
                tracing::warn!(
                    path = %parent.display(),
                    %error,
                    "failed to create Agent View marks directory"
                );
                return;
            }
            if let Err(error) = codewhale_util::utils::write_atomic(&path, json.as_bytes()) {
                tracing::warn!(
                    path = %path.display(),
                    %error,
                    "failed to save Agent View marks"
                );
            }
        })
        .join();
    }

    pub(crate) fn is_unread(&self, row: &ConversationRow) -> bool {
        if row.is_current {
            return false;
        }
        self.is_session_unread(row.id(), row.updated_ts)
            || (!self.seen.contains_key(row.id())
                && matches!(
                    row.kind,
                    ConversationKind::SubAgent | ConversationKind::FleetWorker
                )
                && matches!(row.item.state, BoardState::Completed | BoardState::Failed))
    }

    pub(crate) fn is_session_unread(&self, id: &str, updated_ts: i64) -> bool {
        self.unread.contains(id) || self.seen.get(id).is_some_and(|seen| updated_ts > *seen)
    }

    pub(crate) fn mark_id_seen(&mut self, id: &str, updated_ts: i64) {
        self.unread.remove(id);
        let seen = self.seen.entry(id.to_string()).or_insert(updated_ts);
        *seen = (*seen).max(updated_ts);
    }

    pub(crate) fn mark_seen(&mut self, row: &ConversationRow) -> bool {
        let removed = self.unread.remove(row.id());
        let previous = self.seen.insert(row.id().to_string(), row.updated_ts);
        removed || previous != Some(row.updated_ts)
    }

    pub(crate) fn toggle_unread(&mut self, row: &ConversationRow) -> bool {
        if self.is_unread(row) {
            self.unread.remove(row.id());
            self.seen.insert(row.id().to_string(), row.updated_ts);
            false
        } else {
            self.unread.insert(row.id().to_string());
            true
        }
    }

    pub(crate) fn retain_known(&mut self, known: &HashSet<String>) {
        if known.is_empty() {
            return;
        }
        self.seen.retain(|id, _| known.contains(id));
        self.unread.retain(|id| known.contains(id));
    }
}

pub(crate) fn group_for(
    row: &ConversationRow,
    pinned: &HashSet<String>,
    marks: &AgentViewMarks,
    now_ts: i64,
) -> ConversationGroup {
    if pinned.contains(row.id()) {
        return ConversationGroup::Pinned;
    }
    if row.needs_you() {
        return ConversationGroup::NeedsYou;
    }
    if row.item.state == BoardState::Working {
        return ConversationGroup::Working;
    }
    if marks.is_unread(row) {
        return ConversationGroup::Unread;
    }
    if row.is_current || now_ts.saturating_sub(row.updated_ts) < RECENT_WINDOW_SECS {
        return ConversationGroup::Recent;
    }
    ConversationGroup::Older
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GroupedRow {
    pub(crate) group: ConversationGroup,
    pub(crate) row_index: usize,
    pub(crate) nested: bool,
}

pub(crate) fn order_rows(
    rows: &[ConversationRow],
    visible: &[usize],
    pinned: &HashSet<String>,
    marks: &AgentViewMarks,
    now_ts: i64,
) -> Vec<GroupedRow> {
    let mut keyed: Vec<(ConversationGroup, i64, String, bool, i64, usize)> = visible
        .iter()
        .map(|&idx| {
            let row = &rows[idx];
            let group = group_for(row, pinned, marks, now_ts);
            (
                group,
                0,
                row.cluster_id(),
                row.parent_run.is_some(),
                row.updated_ts,
                idx,
            )
        })
        .collect();
    let mut cluster_ts: BTreeMap<(ConversationGroup, String), i64> = BTreeMap::new();
    for (group, _, cluster, _, ts, _) in &keyed {
        let entry = cluster_ts.entry((*group, cluster.clone())).or_insert(*ts);
        *entry = (*entry).max(*ts);
    }
    for entry in &mut keyed {
        entry.1 = cluster_ts
            .get(&(entry.0, entry.2.clone()))
            .copied()
            .unwrap_or(entry.4);
    }
    keyed.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| b.1.cmp(&a.1))
            .then_with(|| a.2.cmp(&b.2))
            .then_with(|| a.3.cmp(&b.3))
            .then_with(|| b.4.cmp(&a.4))
            .then_with(|| rows[a.5].item.title.cmp(&rows[b.5].item.title))
    });
    let mut out = Vec::with_capacity(keyed.len());
    let mut previous: Option<(ConversationGroup, String)> = None;
    for (group, _, cluster, is_worker, _, idx) in keyed {
        let nested = is_worker
            && previous.as_ref().is_some_and(|(prev_group, prev_cluster)| {
                *prev_group == group && *prev_cluster == cluster
            });
        previous = Some((group, cluster));
        out.push(GroupedRow {
            group,
            row_index: idx,
            nested,
        });
    }
    out
}

pub(crate) fn matches_query(row: &ConversationRow, query: &str) -> bool {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return true;
    }
    let item = &row.item;
    [
        Some(item.title.as_str()),
        Some(item.subtitle.as_str()),
        Some(item.detail_summary.as_str()),
        item.model.as_deref(),
        item.branch.as_deref(),
        row.role.as_deref(),
    ]
    .into_iter()
    .flatten()
    .any(|field| field.to_lowercase().contains(&needle))
        || row
            .decisions
            .iter()
            .any(|decision| decision.summary.to_lowercase().contains(&needle))
}

pub(crate) fn needs_you_total(rows: &[ConversationRow]) -> usize {
    rows.iter()
        .map(|row| {
            if row.decisions.is_empty() {
                usize::from(row.item.state == BoardState::NeedsYou)
            } else {
                row.decisions.len()
            }
        })
        .sum()
}
