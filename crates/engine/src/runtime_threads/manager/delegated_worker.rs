use anyhow::{Context as _, Result};
use codewhale_config::AppMode;

use super::{
    ApprovalMode, CreateThreadRequest, RuntimePolicyProjection, RuntimeThreadManager,
    StartTurnRequest, ThreadOrigin, ThreadRecord,
};

const MAX_DELEGATION_DEPTH: usize = 8;

pub(super) fn is_delegated(origin: Option<ThreadOrigin>) -> bool {
    matches!(
        origin,
        Some(ThreadOrigin::FleetWorker | ThreadOrigin::Subagent)
    )
}

pub(super) fn engine_disallowed_tools(thread: &ThreadRecord) -> Option<Vec<String>> {
    disallowed_tools(
        thread.origin,
        thread.allowed_tools.as_deref(),
        &thread.disallowed_tools,
    )
}

fn disallowed_tools(
    origin: Option<ThreadOrigin>,
    allowed_tools: Option<&[String]>,
    disallowed_tools: &[String],
) -> Option<Vec<String>> {
    let mut denied = disallowed_tools.to_vec();
    if is_delegated(origin) {
        for name in codewhale_tools::names::ungranted_interactive_tools(allowed_tools) {
            if !denied.iter().any(|rule| rule.eq_ignore_ascii_case(&name)) {
                denied.push(name);
            }
        }
    }
    (!denied.is_empty()).then_some(denied)
}

pub(super) fn keep_worker_route(req: &mut StartTurnRequest, thread: &ThreadRecord) {
    keep_route(req, thread.origin, thread.allowed_tools.as_deref());
}

fn keep_route(
    req: &mut StartTurnRequest,
    origin: Option<ThreadOrigin>,
    allowed_tools: Option<&[String]>,
) {
    if !is_delegated(origin) {
        return;
    }
    req.model = None;
    req.model_provider = None;
    req.model_provider_id = None;
    req.reasoning_effort = None;
    if let (Some(requested), Some(granted)) = (req.allowed_tools.as_mut(), allowed_tools) {
        requested.retain(|tool| {
            granted
                .iter()
                .any(|allowed| allowed.eq_ignore_ascii_case(tool))
        });
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Ceiling {
    pub(super) policy: RuntimePolicyProjection,
    pub(super) allow_shell: bool,
    pub(super) trust_mode: bool,
}

impl Ceiling {
    const UNKNOWN_PARENT: Self = Self {
        policy: RuntimePolicyProjection {
            mode: AppMode::Agent,
            permission: ApprovalMode::Suggest,
        },
        allow_shell: true,
        trust_mode: false,
    };

    fn of(parent: &ThreadRecord) -> Self {
        let policy = RuntimePolicyProjection::from_persisted(
            &parent.mode,
            parent.permission_posture.as_deref(),
            parent.auto_approve,
        );
        let permission = parent
            .child_posture
            .as_deref()
            .and_then(ApprovalMode::from_config_value)
            .map_or(policy.permission, |child| {
                child.capped_at(policy.permission)
            });
        let policy = RuntimePolicyProjection {
            mode: policy.mode,
            permission,
        };
        if parent.origin == Some(ThreadOrigin::FleetCoordinator) {
            return Self {
                policy: Self::UNKNOWN_PARENT.cap(policy),
                ..Self::UNKNOWN_PARENT
            };
        }
        Self {
            policy,
            allow_shell: parent.allow_shell,
            trust_mode: parent.trust_mode,
        }
    }

    fn limit(self, thread: &mut ThreadRecord) {
        let policy = self.cap(RuntimePolicyProjection::from_persisted(
            &thread.mode,
            thread.permission_posture.as_deref(),
            thread.auto_approve,
        ));
        thread.mode = policy.mode_setting().to_string();
        thread.permission_posture = Some(policy.permission_wire().to_string());
        thread.auto_approve = policy.auto_approve();
        thread.allow_shell &= self.allow_shell;
        thread.trust_mode &= self.trust_mode;
        if let Some(child) = thread
            .child_posture
            .as_deref()
            .and_then(ApprovalMode::from_config_value)
        {
            thread.child_posture = Some(
                RuntimePolicyProjection {
                    mode: policy.mode,
                    permission: child.capped_at(policy.permission),
                }
                .permission_wire()
                .to_string(),
            );
        }
    }

    pub(super) fn cap(self, requested: RuntimePolicyProjection) -> RuntimePolicyProjection {
        RuntimePolicyProjection {
            mode: if self.policy.mode == AppMode::Plan {
                AppMode::Plan
            } else {
                requested.mode
            },
            permission: requested.permission.capped_at(self.policy.permission),
        }
    }

    fn within(self, outer: Self) -> Self {
        Self {
            policy: outer.cap(self.policy),
            allow_shell: self.allow_shell && outer.allow_shell,
            trust_mode: self.trust_mode && outer.trust_mode,
        }
    }
}

pub(super) struct RuntimeThreadSubagentHost {
    pub(super) manager: std::sync::Weak<RuntimeThreadManager>,
}

impl crate::tools::subagent::SubAgentThreadHost for RuntimeThreadSubagentHost {
    fn ensure_subagent_thread(
        &self,
        reg: crate::tools::subagent::SubAgentThreadRegistration,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<String>> + Send>> {
        let manager = self.manager.upgrade();
        Box::pin(async move {
            let manager = manager.context("RuntimeThreadManager was dropped")?;
            let thread_id = crate::fleet::manager::FleetManager::reserved_subagent_thread_id(
                &reg.workspace,
                &reg.agent_id,
            );
            if let Ok(existing) = manager.load_thread_record(&thread_id)
                && !existing.archived
            {
                return Ok(existing.id);
            }
            let parent_thread_id = reg
                .parent_thread_id
                .filter(|parent| manager.load_thread_record(parent).is_ok());
            let model = reg
                .model
                .filter(|model| !model.trim().is_empty() && !model.eq_ignore_ascii_case("auto"));
            let thread = manager
                .create_thread_with_reserved_id(
                    manager.capped_to_parent(CreateThreadRequest {
                        operation_key: Some(format!("subagent-{thread_id}")),
                        workspace: Some(reg.workspace),
                        allow_shell: Some(reg.allow_shell),
                        parent_thread_id,
                        parent_edge_kind: Some(crate::runtime_threads::ThreadEdgeKind::Spawned),
                        origin: Some(ThreadOrigin::Subagent),
                        task_id: Some(reg.agent_id),
                        model,
                        allowed_tools: reg.allowed_tools,
                        disallowed_tools: reg.disallowed_tools,
                        ..Default::default()
                    }),
                    None,
                    None,
                    Some(thread_id),
                )
                .await?;
            Ok(thread.id)
        })
    }

    fn reports_child_outcomes(&self, parent_thread_id: &str) -> Result<bool> {
        self.manager
            .upgrade()
            .context("RuntimeThreadManager was dropped")?
            .thread_reports_child_outcomes(parent_thread_id)
    }
}

impl RuntimeThreadManager {
    pub(super) fn detach_fork(&self, forked: &mut ThreadRecord, source: &ThreadRecord) {
        self.limit_delegated_copy(forked, source);
        forked.origin = None;
    }

    pub fn limit_delegated_copy(&self, copy: &mut ThreadRecord, source: &ThreadRecord) {
        if is_delegated(source.origin) {
            self.delegated_ceiling(source.parent_thread_id.as_deref())
                .limit(copy);
        }
    }

    pub(super) fn cap_delegated_update(
        &self,
        thread: &mut ThreadRecord,
        changes: &mut serde_json::Map<String, serde_json::Value>,
    ) {
        const AUTHORITY_FIELDS: [&str; 5] = [
            "mode",
            "permission_posture",
            "auto_approve",
            "allow_shell",
            "trust_mode",
        ];
        if is_delegated(thread.origin)
            && AUTHORITY_FIELDS
                .iter()
                .any(|field| changes.contains_key(*field))
        {
            self.delegated_ceiling(thread.parent_thread_id.as_deref())
                .limit(thread);
            for (field, value) in AUTHORITY_FIELDS.into_iter().zip([
                serde_json::json!(thread.mode),
                serde_json::json!(thread.permission_posture),
                serde_json::json!(thread.auto_approve),
                serde_json::json!(thread.allow_shell),
                serde_json::json!(thread.trust_mode),
            ]) {
                changes.insert(field.to_string(), value);
            }
            if thread.child_posture.is_some() {
                changes.insert(
                    "child_posture".to_string(),
                    serde_json::json!(thread.child_posture),
                );
            }
        }
    }

    pub fn thread_allows_shell(&self, thread: &ThreadRecord) -> bool {
        thread.allow_shell
            && (!is_delegated(thread.origin)
                || self
                    .delegated_ceiling(thread.parent_thread_id.as_deref())
                    .allow_shell)
    }

    pub fn thread_trusts_workspace(&self, thread: &ThreadRecord) -> bool {
        thread.trust_mode
            && (!is_delegated(thread.origin)
                || self
                    .delegated_ceiling(thread.parent_thread_id.as_deref())
                    .trust_mode)
    }

    pub(super) fn capped_turn(
        &self,
        thread: &ThreadRecord,
        direct_message: bool,
        requested: RuntimePolicyProjection,
    ) -> (RuntimePolicyProjection, bool, bool) {
        if !(direct_message && is_delegated(thread.origin)) {
            return (requested, true, true);
        }
        let ceiling = self.delegated_ceiling(thread.parent_thread_id.as_deref());
        (
            ceiling.cap(requested),
            ceiling.allow_shell,
            ceiling.trust_mode,
        )
    }

    pub(super) fn capped_to_parent(&self, request: CreateThreadRequest) -> CreateThreadRequest {
        let ceiling = self.delegated_ceiling(request.parent_thread_id.as_deref());
        CreateThreadRequest {
            mode: Some(ceiling.policy.mode_setting().to_string()),
            permission_posture: Some(ceiling.policy.permission_wire().to_string()),
            allow_shell: Some(request.allow_shell.unwrap_or(false) && ceiling.allow_shell),
            trust_mode: Some(false),
            auto_approve: None,
            ..request
        }
    }

    pub(super) fn delegated_ceiling(&self, parent_thread_id: Option<&str>) -> Ceiling {
        let load = |id: Option<&str>| id.and_then(|id| self.load_thread_record(id).ok());
        let Some(mut parent) = load(parent_thread_id) else {
            return Ceiling::UNKNOWN_PARENT;
        };
        let mut ceiling = Ceiling::of(&parent);
        for _ in 0..MAX_DELEGATION_DEPTH {
            if !is_delegated(parent.origin) {
                return ceiling;
            }
            let Some(next) = load(parent.parent_thread_id.as_deref()) else {
                break;
            };
            ceiling = ceiling.within(Ceiling::of(&next));
            parent = next;
        }
        ceiling.within(Ceiling::UNKNOWN_PARENT)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tools(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_string()).collect()
    }

    #[test]
    fn delegated_threads_deny_interactive_tools_their_tools_list_does_not_name() {
        for origin in [ThreadOrigin::Subagent, ThreadOrigin::FleetWorker] {
            let inherited = disallowed_tools(Some(origin), None, &tools(&["bash"])).unwrap();
            assert_eq!(
                inherited,
                tools(&["bash", "request_user_input", "request_plugin_install"])
            );
            let granted = tools(&["read", "request_user_input"]);
            let named = disallowed_tools(Some(origin), Some(&granted), &[]).unwrap();
            assert_eq!(named, tools(&["request_plugin_install"]));
        }
        for origin in [
            None,
            Some(ThreadOrigin::Conversation),
            Some(ThreadOrigin::FleetCoordinator),
            Some(ThreadOrigin::Automation),
        ] {
            assert_eq!(disallowed_tools(origin, None, &[]), None);
        }
    }

    #[test]
    fn messaging_a_delegated_thread_keeps_its_route_and_only_narrows_tools() {
        let request = || StartTurnRequest {
            prompt: "continue".into(),
            model: Some("client-model".into()),
            model_provider: Some("openai".into()),
            model_provider_id: Some("openai".into()),
            reasoning_effort: Some("max".into()),
            allowed_tools: Some(tools(&["read", "write", "request_user_input"])),
            ..Default::default()
        };
        let granted = tools(&["read", "grep_files"]);
        let mut req = request();
        keep_route(&mut req, Some(ThreadOrigin::Subagent), Some(&granted));
        assert_eq!(req.model, None);
        assert_eq!(req.model_provider, None);
        assert_eq!(req.model_provider_id, None);
        assert_eq!(req.reasoning_effort, None);
        assert_eq!(req.allowed_tools, Some(tools(&["read"])));

        let mut conversation = request();
        keep_route(
            &mut conversation,
            Some(ThreadOrigin::Conversation),
            Some(&granted),
        );
        assert_eq!(conversation.model.as_deref(), Some("client-model"));
        assert_eq!(conversation.reasoning_effort.as_deref(), Some("max"));
        assert_eq!(conversation.allowed_tools, request().allowed_tools);
    }
}

#[cfg(test)]
mod permission_tests {
    use std::path::PathBuf;
    use std::sync::Arc;

    use super::super::{RuntimeThreadManagerConfig, UpdateThreadRequest, install_mock_engine};
    use super::*;
    use crate::core::ops::{Op, TurnSpec};
    use crate::tools::subagent::{SubAgentThreadHost, SubAgentThreadRegistration};
    use codewhale_runtime::config::Config;

    fn manager(dir: &std::path::Path) -> Arc<RuntimeThreadManager> {
        Arc::new(
            RuntimeThreadManager::open(
                Config::default(),
                PathBuf::from("."),
                RuntimeThreadManagerConfig {
                    mcp_auth_context: Default::default(),
                    task_data_dir: dir.to_path_buf(),
                    sessions_dir: None,
                    data_dir: dir.to_path_buf(),
                    max_active_threads: 4,
                },
            )
            .expect("manager"),
        )
    }

    async fn parent(manager: &RuntimeThreadManager, posture: &str, mode: &str) -> ThreadRecord {
        manager
            .create_thread(CreateThreadRequest {
                mode: Some(mode.to_string()),
                permission_posture: Some(posture.to_string()),
                allow_shell: Some(true),
                ..Default::default()
            })
            .await
            .expect("parent")
    }

    async fn saved_full_access_worker(
        manager: &RuntimeThreadManager,
        parent_thread_id: &str,
        origin: ThreadOrigin,
    ) -> ThreadRecord {
        manager
            .create_thread(CreateThreadRequest {
                auto_approve: Some(true),
                allow_shell: Some(true),
                trust_mode: Some(true),
                parent_thread_id: Some(parent_thread_id.to_string()),
                parent_edge_kind: Some(crate::runtime_threads::ThreadEdgeKind::Spawned),
                origin: Some(origin),
                ..Default::default()
            })
            .await
            .expect("worker")
    }

    fn cap_of(
        manager: &RuntimeThreadManager,
        worker: &ThreadRecord,
    ) -> (bool, ApprovalMode, bool, AppMode) {
        let (policy, _, may_trust) = manager.capped_turn(
            worker,
            true,
            RuntimePolicyProjection {
                mode: AppMode::Agent,
                permission: ApprovalMode::Bypass,
            },
        );
        (
            policy.auto_approve(),
            policy.permission,
            may_trust,
            policy.mode,
        )
    }

    async fn message(
        manager: &RuntimeThreadManager,
        thread_id: &str,
    ) -> (bool, ApprovalMode, bool, AppMode) {
        send(
            manager,
            thread_id,
            StartTurnRequest {
                prompt: "continue".into(),
                auto_approve: Some(true),
                permission_posture: Some("full_access".into()),
                ..Default::default()
            },
        )
        .await
    }

    async fn send(
        manager: &RuntimeThreadManager,
        thread_id: &str,
        request: StartTurnRequest,
    ) -> (bool, ApprovalMode, bool, AppMode) {
        let mut harness = install_mock_engine(manager, thread_id).await;
        manager.start_turn(thread_id, request).await.expect("turn");
        match harness.rx_op.recv().await {
            Some(Op::SendMessage(TurnSpec {
                auto_approve,
                approval_mode,
                trust_mode,
                mode,
                ..
            })) => (auto_approve, approval_mode, trust_mode, mode),
            other => panic!("expected SendMessage, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn a_message_to_a_worker_chat_never_exceeds_its_parent_chat() {
        let dir = tempfile::tempdir().expect("tempdir");
        let manager = manager(dir.path());
        let cases = [
            ("ask", "agent", ApprovalMode::Suggest, AppMode::Agent),
            (
                "accept_edits",
                "agent",
                ApprovalMode::AcceptEdits,
                AppMode::Agent,
            ),
            (
                "accept_edits",
                "plan",
                ApprovalMode::AcceptEdits,
                AppMode::Plan,
            ),
        ];
        for (posture, mode, expected, expected_mode) in cases {
            let parent = parent(&manager, posture, mode).await;
            let worker =
                saved_full_access_worker(&manager, &parent.id, ThreadOrigin::Subagent).await;
            assert_eq!(
                message(&manager, &worker.id).await,
                (false, expected, false, expected_mode),
                "{posture} {mode}"
            );
            let fleet =
                saved_full_access_worker(&manager, &parent.id, ThreadOrigin::FleetWorker).await;
            assert_eq!(
                cap_of(&manager, &fleet),
                (false, expected, false, expected_mode),
                "{posture} {mode}"
            );
        }
        let parent = parent(&manager, "full_access", "agent").await;
        let worker = saved_full_access_worker(&manager, &parent.id, ThreadOrigin::Subagent).await;
        let (auto_approve, approval_mode, ..) = message(&manager, &worker.id).await;
        assert!(auto_approve);
        assert_eq!(approval_mode, ApprovalMode::Bypass);
    }

    #[tokio::test]
    async fn a_worker_chat_without_a_readable_parent_asks() {
        let dir = tempfile::tempdir().expect("tempdir");
        let manager = manager(dir.path());
        let full = parent(&manager, "full_access", "agent").await;
        let mut worker = saved_full_access_worker(&manager, &full.id, ThreadOrigin::Subagent).await;
        worker.parent_thread_id = Some("thr_missing".into());
        manager.store.save_thread(&worker).expect("save");
        let (auto_approve, approval_mode, trust_mode, _) = message(&manager, &worker.id).await;
        assert!(!auto_approve);
        assert_eq!(approval_mode, ApprovalMode::Suggest);
        assert!(!trust_mode);
    }

    #[tokio::test]
    async fn a_new_worker_chat_is_saved_with_its_parents_permissions() {
        let dir = tempfile::tempdir().expect("tempdir");
        let workspace = tempfile::tempdir().expect("workspace");
        let manager = manager(dir.path());
        let parent = parent(&manager, "accept_edits", "agent").await;
        let host = RuntimeThreadSubagentHost {
            manager: Arc::downgrade(&manager),
        };
        let thread_id = host
            .ensure_subagent_thread(SubAgentThreadRegistration {
                agent_id: "agent_permissions".into(),
                parent_thread_id: Some(parent.id.clone()),
                workspace: workspace.path().to_path_buf(),
                model: None,
                allow_shell: true,
                allowed_tools: None,
                disallowed_tools: Vec::new(),
            })
            .await
            .expect("worker chat");
        let worker = manager.load_thread_record(&thread_id).expect("record");
        assert!(!worker.auto_approve);
        assert!(!worker.trust_mode);
        assert_eq!(worker.permission_posture.as_deref(), Some("accept_edits"));
    }

    #[tokio::test]
    async fn forking_a_worker_chat_keeps_the_parents_limit() {
        for origin in [ThreadOrigin::Subagent, ThreadOrigin::FleetWorker] {
            let dir = tempfile::tempdir().expect("tempdir");
            let manager = manager(dir.path());
            let asks = parent(&manager, "ask", "agent").await;
            let worker = saved_full_access_worker(&manager, &asks.id, origin).await;
            let forked = manager.fork_thread(&worker.id).await.expect("fork");
            assert_eq!(forked.origin, None);
            assert!(!forked.auto_approve);
            assert!(!forked.trust_mode);
            assert_eq!(forked.permission_posture.as_deref(), Some("ask"));
            let (auto_approve, approval_mode, trust_mode, _) = send(
                &manager,
                &forked.id,
                StartTurnRequest {
                    prompt: "continue".into(),
                    ..Default::default()
                },
            )
            .await;
            assert!(!trust_mode);
            assert_eq!(
                (auto_approve, approval_mode),
                (false, ApprovalMode::Suggest)
            );
        }
    }

    #[tokio::test]
    async fn retrying_in_a_worker_chat_keeps_the_parents_limit() {
        for origin in [ThreadOrigin::Subagent, ThreadOrigin::FleetWorker] {
            let dir = tempfile::tempdir().expect("tempdir");
            let manager = manager(dir.path());
            let asks = parent(&manager, "ask", "agent").await;
            let worker = saved_full_access_worker(&manager, &asks.id, origin).await;
            crate::runtime_threads::tests::seed_turns_with_user_messages(
                &manager,
                &worker.id,
                &["first", "second"],
            )
            .expect("turns");
            let sessions_dir = manager.sessions_dir();
            let prepared = manager
                .prepare_retry_in_sessions_dir(&worker.id, 0, sessions_dir)
                .await
                .expect("prepare retry");
            assert_eq!(prepared.original_user_text(), Some("second"));
            let (retried, ..) = manager
                .publish_prepared_fork_guarded(prepared)
                .await
                .expect("retry");
            assert_eq!(retried.origin, None);
            assert!(!retried.auto_approve);
            assert!(!retried.trust_mode);
            assert_eq!(retried.permission_posture.as_deref(), Some("ask"));
            let (auto_approve, approval_mode, trust_mode, _) = send(
                &manager,
                &retried.id,
                StartTurnRequest {
                    prompt: "second".into(),
                    ..Default::default()
                },
            )
            .await;
            assert!(!trust_mode);
            assert_eq!(
                (auto_approve, approval_mode),
                (false, ApprovalMode::Suggest)
            );
        }
    }

    #[tokio::test]
    async fn changing_a_worker_chats_settings_stays_within_its_parent() {
        let dir = tempfile::tempdir().expect("tempdir");
        let manager = manager(dir.path());
        let asks = parent(&manager, "ask", "agent").await;
        for request in [
            UpdateThreadRequest {
                permission_posture: Some("full_access".into()),
                ..Default::default()
            },
            UpdateThreadRequest {
                trust_mode: Some(false),
                ..Default::default()
            },
        ] {
            let worker =
                saved_full_access_worker(&manager, &asks.id, ThreadOrigin::FleetWorker).await;
            let updated = manager
                .update_thread(&worker.id, request)
                .await
                .expect("update");
            assert!(!updated.auto_approve);
            assert!(!updated.trust_mode);
            assert_eq!(updated.permission_posture.as_deref(), Some("ask"));
        }
        let worker = saved_full_access_worker(&manager, &asks.id, ThreadOrigin::FleetWorker).await;
        let renamed = manager
            .update_thread(
                &worker.id,
                UpdateThreadRequest {
                    title: Some("Parser".into()),
                    ..Default::default()
                },
            )
            .await
            .expect("rename");
        assert!(renamed.auto_approve);
    }

    #[tokio::test]
    async fn shell_stays_off_in_a_worker_chat_when_its_parent_has_none() {
        let dir = tempfile::tempdir().expect("tempdir");
        let manager = manager(dir.path());
        let no_shell = manager
            .create_thread(CreateThreadRequest {
                allow_shell: Some(false),
                permission_posture: Some("ask".into()),
                ..Default::default()
            })
            .await
            .expect("parent");
        let worker =
            saved_full_access_worker(&manager, &no_shell.id, ThreadOrigin::FleetWorker).await;
        assert!(!manager.thread_allows_shell(&worker));
        assert!(!manager.thread_trusts_workspace(&worker));
        let coordinator = manager
            .create_thread(CreateThreadRequest {
                allow_shell: Some(false),
                origin: Some(ThreadOrigin::FleetCoordinator),
                ..Default::default()
            })
            .await
            .expect("coordinator");
        let managed =
            saved_full_access_worker(&manager, &coordinator.id, ThreadOrigin::FleetWorker).await;
        assert!(manager.thread_allows_shell(&managed));
        assert_eq!(
            cap_of(&manager, &managed),
            (false, ApprovalMode::Suggest, false, AppMode::Agent)
        );
    }
}
