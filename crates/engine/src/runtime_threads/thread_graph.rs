use std::collections::{BTreeMap, BTreeSet, VecDeque};

use serde::{Deserialize, Serialize};

use super::{ThreadEdgeKind, ThreadOrigin, ThreadRecord};

pub const MAX_THREAD_GRAPH_NODES: usize = 256;

/// The session document a Runtime thread writes under when nothing bound it
/// to one yet (#6144).
///
/// A Runtime thread's engine used to mint a random conversation id every time
/// it was loaded, so everything it kept under its session directory —
/// compaction transfers, background-shell evidence, truncation spills — went
/// to a directory no document would ever name, and even the thread lost it at
/// the next load. Exporting the thread (`POST /v1/sessions`) minted yet
/// another id. Deriving the id from the thread makes all three agree, and
/// makes the export idempotent: a retry after a crash between "save the
/// document" and "bind the checkpoint" finds the document it already wrote.
pub fn thread_session_id(thread_id: &str) -> String {
    // The thread's own id: the same id its engine runs under (see
    // `ensure_engine_loaded`, #6621), so the export, the engine's session
    // directory and the thread all name one conversation, and the export
    // stays idempotent because the id is fixed by the thread.
    thread_id.to_string()
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ThreadGraphNodeKind {
    Conversation,
    Fork,
    FleetCoordinator,
    FleetWorker,
    Subagent,
    Unknown,
}

impl ThreadGraphNodeKind {
    #[must_use]
    pub fn from_thread(thread: &ThreadRecord) -> Self {
        match thread.origin {
            Some(ThreadOrigin::Conversation | ThreadOrigin::Automation) => Self::Conversation,
            Some(ThreadOrigin::Fork) => Self::Fork,
            Some(ThreadOrigin::FleetCoordinator) => Self::FleetCoordinator,
            Some(ThreadOrigin::FleetWorker) => Self::FleetWorker,
            Some(ThreadOrigin::Subagent) => Self::Subagent,
            None if thread.parent_edge_kind == Some(ThreadEdgeKind::Fork) => Self::Fork,
            None => Self::Unknown,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ThreadGraphEdgeKind {
    Fork,
    Spawned,
    Coordinates,
    ResumedFrom,
    Unknown,
}

impl From<ThreadEdgeKind> for ThreadGraphEdgeKind {
    fn from(kind: ThreadEdgeKind) -> Self {
        match kind {
            ThreadEdgeKind::Fork => Self::Fork,
            ThreadEdgeKind::Spawned => Self::Spawned,
            ThreadEdgeKind::Coordinates => Self::Coordinates,
            ThreadEdgeKind::ResumedFrom => Self::ResumedFrom,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ThreadGraphNode {
    pub thread_id: String,
    pub kind: ThreadGraphNodeKind,
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    pub archived: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ThreadGraphEdge {
    pub from: String,
    pub to: String,
    pub kind: ThreadGraphEdgeKind,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ThreadGraphResponse {
    pub root_thread_id: String,
    pub nodes: Vec<ThreadGraphNode>,
    pub edges: Vec<ThreadGraphEdge>,
    pub truncated: bool,
}

#[must_use]
pub fn build_children_index(threads: &[ThreadRecord]) -> BTreeMap<String, Vec<String>> {
    let mut index: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for thread in threads {
        if let Some(parent) = thread.parent_thread_id.as_deref()
            && parent != thread.id
        {
            index
                .entry(parent.to_string())
                .or_default()
                .push(thread.id.clone());
        }
    }
    for children in index.values_mut() {
        children.sort();
        children.dedup();
    }
    index
}

#[must_use]
pub fn build_thread_graph(
    root_id: &str,
    threads: &[ThreadRecord],
    status_for: impl Fn(&ThreadRecord) -> String,
    max_nodes: usize,
) -> Option<ThreadGraphResponse> {
    let by_id: BTreeMap<&str, &ThreadRecord> = threads.iter().map(|t| (t.id.as_str(), t)).collect();
    let root = *by_id.get(root_id)?;
    let children_index = build_children_index(threads);
    let cap = max_nodes.clamp(1, MAX_THREAD_GRAPH_NODES);

    let mut visited = BTreeSet::new();
    let mut queue = VecDeque::new();
    let mut nodes = Vec::new();
    let mut edges = Vec::new();
    let mut truncated = false;

    visited.insert(root.id.clone());
    queue.push_back(root);

    while let Some(thread) = queue.pop_front() {
        nodes.push(ThreadGraphNode {
            thread_id: thread.id.clone(),
            kind: ThreadGraphNodeKind::from_thread(thread),
            status: status_for(thread),
            run_id: thread.run_id.clone(),
            task_id: thread.task_id.clone(),
            archived: thread.archived,
        });
        if let Some(children) = children_index.get(&thread.id) {
            for child_id in children {
                let Some(&child) = by_id.get(child_id.as_str()) else {
                    continue;
                };
                if visited.contains(&child.id) {
                    continue;
                }
                if visited.len() >= cap {
                    truncated = true;
                    continue;
                }
                visited.insert(child.id.clone());
                edges.push(ThreadGraphEdge {
                    from: thread.id.clone(),
                    to: child.id.clone(),
                    kind: child
                        .parent_edge_kind
                        .map(Into::into)
                        .unwrap_or(ThreadGraphEdgeKind::Unknown),
                });
                queue.push_back(child);
            }
        }
    }

    Some(ThreadGraphResponse {
        root_thread_id: root.id.clone(),
        nodes,
        edges,
        truncated,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;
    use std::path::PathBuf;

    fn thread(
        id: &str,
        parent: Option<&str>,
        origin: Option<ThreadOrigin>,
        edge: Option<ThreadEdgeKind>,
    ) -> ThreadRecord {
        let now = Utc::now();
        ThreadRecord {
            schema_version: 2,
            id: id.to_string(),
            whale_id: None,
            child_posture: None,
            origin,
            created_at: now,
            updated_at: now,
            model: "test-model".to_string(),
            model_provider: None,
            model_provider_id: None,
            reasoning_effort: None,
            allowed_tools: None,
            disallowed_tools: Vec::new(),
            add_dirs: Vec::new(),
            workspace: PathBuf::from("."),
            mode: "agent".to_string(),
            permission_posture: None,
            allow_shell: false,
            trust_mode: false,
            auto_approve: false,
            latest_turn_id: None,
            latest_response_bookmark: None,
            archived: false,
            system_prompt: None,
            task_id: None,
            parent_thread_id: parent.map(str::to_string),
            parent_edge_kind: edge,
            run_id: None,
            title: None,
            session_id: None,
            saved_session_checkpoint: None,
            last_read: None,
            executor: None,
            environment: None,
            agent_preset: None,
            pull_request: None,
            session_role: None,
            automatic_turns_ask: false,
        }
    }

    #[test]
    fn thread_graph_builds_fork_coordinator_worker_subagent_and_legacy_unknown_edges() {
        let root = thread("root", None, Some(ThreadOrigin::Conversation), None);
        let fork = thread(
            "fork-1",
            Some("root"),
            Some(ThreadOrigin::Fork),
            Some(ThreadEdgeKind::Fork),
        );
        let mut coord = thread(
            "coord-1",
            Some("root"),
            Some(ThreadOrigin::FleetCoordinator),
            Some(ThreadEdgeKind::Coordinates),
        );
        coord.run_id = Some("run-1".to_string());
        let mut worker = thread(
            "worker-1",
            Some("coord-1"),
            Some(ThreadOrigin::FleetWorker),
            Some(ThreadEdgeKind::Coordinates),
        );
        worker.run_id = Some("run-1".to_string());
        worker.task_id = Some("task-1".to_string());
        let mut subagent = thread(
            "sub-1",
            Some("worker-1"),
            Some(ThreadOrigin::Subagent),
            Some(ThreadEdgeKind::Spawned),
        );
        subagent.archived = true;
        let legacy = thread("legacy-1", Some("root"), None, None);

        let threads = vec![root, fork, coord, worker, subagent, legacy];
        let index = build_children_index(&threads);
        assert_eq!(index["root"], vec!["coord-1", "fork-1", "legacy-1"]);

        let graph = build_thread_graph("root", &threads, |_| "idle".to_string(), 64)
            .expect("graph should exist");
        assert!(!graph.truncated);
        assert_eq!(graph.nodes.len(), 6);
        assert_eq!(graph.edges.len(), 5);

        let legacy_node = graph
            .nodes
            .iter()
            .find(|n| n.thread_id == "legacy-1")
            .unwrap();
        assert_eq!(legacy_node.kind, ThreadGraphNodeKind::Unknown);
        let legacy_edge = graph.edges.iter().find(|e| e.to == "legacy-1").unwrap();
        assert_eq!(legacy_edge.kind, ThreadGraphEdgeKind::Unknown);

        let sub_node = graph.nodes.iter().find(|n| n.thread_id == "sub-1").unwrap();
        assert_eq!(sub_node.kind, ThreadGraphNodeKind::Subagent);
        assert!(sub_node.archived);

        let bounded =
            build_thread_graph("root", &threads, |_| "idle".to_string(), 2).expect("bounded graph");
        assert!(bounded.truncated);
        assert_eq!(bounded.nodes.len(), 2);
    }
}
