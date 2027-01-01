use crate::approval_log::ApprovalReceipt;
use anyhow::{Context as _, Result, bail};
use std::sync::Arc;

#[derive(Clone)]
pub struct NativeApprovalPublication(Arc<PublicationState>);

struct PublicationState {
    tool_id: String,
    state: parking_lot::Mutex<PublicationValue>,
    changed: tokio::sync::watch::Sender<u64>,
}

#[derive(Clone)]
pub(crate) struct GoalPreferenceDecision(serde_json::Value);

impl GoalPreferenceDecision {
    pub(crate) fn authorizes(&self, input: &serde_json::Value) -> bool {
        self.0 == *input
    }
}

#[derive(Default)]
struct PublicationValue {
    offered_goal: Option<serde_json::Value>,
    accepted_goal: Option<GoalPreferenceDecision>,
    bound: bool,
    search_choice: Option<Option<codewhale_runtime::config::SearchProvider>>,
    timeout: Option<std::time::Duration>,
    receipt: Option<Result<ApprovalReceipt, String>>,
    publication: Option<Result<(), String>>,
    #[cfg(any(test, feature = "test-support"))]
    mock_controls: Option<(
        tokio_util::sync::CancellationToken,
        Option<tokio::time::Instant>,
    )>,
}

pub(crate) struct ApprovalProducer {
    source: NativeApprovalPublication,
    current: Option<Arc<parking_lot::Mutex<Option<NativeApprovalPublication>>>>,
}

pub(crate) struct ApprovalPublicationBinding {
    source: NativeApprovalPublication,
}

impl std::fmt::Debug for NativeApprovalPublication {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("NativeApprovalPublication(held Core approval)")
    }
}

impl NativeApprovalPublication {
    pub(crate) fn new(tool_id: &str) -> (Self, ApprovalProducer) {
        let (changed, _) = tokio::sync::watch::channel(0);
        let source = Self(Arc::new(PublicationState {
            tool_id: tool_id.to_owned(),
            state: parking_lot::Mutex::new(PublicationValue::default()),
            changed,
        }));
        let producer = ApprovalProducer {
            source: source.clone(),
            current: None,
        };
        (source, producer)
    }

    pub(crate) fn same_request(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    pub(super) fn offer_goal_preference(&self, input: &serde_json::Value) {
        self.0.state.lock().offered_goal = Some(input.clone());
    }

    pub(super) fn accept_goal_preference(&self, input: &serde_json::Value) -> bool {
        let mut state = self.0.state.lock();
        if state.receipt.is_some() || state.offered_goal.as_ref() != Some(input) {
            return false;
        }
        state.accepted_goal = state.offered_goal.take().map(GoalPreferenceDecision);
        true
    }

    pub(super) fn accepted_goal(&self) -> Option<GoalPreferenceDecision> {
        self.0.state.lock().accepted_goal.clone()
    }

    pub(crate) fn bind_search_choice(
        &self,
        choice: Option<codewhale_runtime::config::SearchProvider>,
    ) -> bool {
        let mut state = self.0.state.lock();
        if state.receipt.is_some()
            || state
                .search_choice
                .is_some_and(|previous| previous != choice)
        {
            return false;
        }
        state.search_choice = Some(choice);
        true
    }

    pub(super) fn search_choice(
        &self,
    ) -> Option<Option<codewhale_runtime::config::SearchProvider>> {
        self.0.state.lock().search_choice
    }

    pub(crate) fn is_for(&self, tool_id: &str) -> bool {
        self.0.tool_id == tool_id
    }

    pub(crate) fn bind(&self, tool_id: &str) -> Result<ApprovalPublicationBinding> {
        anyhow::ensure!(
            self.0.tool_id == tool_id,
            "Core approval source identity changed"
        );
        let mut state = self.0.state.lock();
        anyhow::ensure!(
            !state.bound,
            "Core approval already has its publication owner"
        );
        anyhow::ensure!(
            match state.receipt.as_ref() {
                None => true,
                Some(Ok(ApprovalReceipt::Decided { outcome, .. })) => matches!(
                    outcome,
                    crate::approval_log::ApprovalOutcome::Denied
                        | crate::approval_log::ApprovalOutcome::Timeout
                        | crate::approval_log::ApprovalOutcome::Cancelled
                        | crate::approval_log::ApprovalOutcome::Unavailable
                ),
                _ => false,
            },
            "Core approval already settled before publication binding"
        );
        state.bound = true;
        Ok(ApprovalPublicationBinding {
            source: self.clone(),
        })
    }

    pub(crate) fn set_timeout(&self, timeout: Option<std::time::Duration>) {
        self.0.state.lock().timeout = timeout;
    }

    pub(crate) fn timeout_seconds(&self) -> Option<u64> {
        self.0.state.lock().timeout.map(|timeout| timeout.as_secs())
    }

    fn changed(&self) {
        self.0
            .changed
            .send_modify(|epoch| *epoch = epoch.saturating_add(1));
    }

    pub(crate) async fn actual(&self) -> Result<ApprovalReceipt> {
        let mut changed = self.0.changed.subscribe();
        loop {
            if let Some(receipt) = self.0.state.lock().receipt.clone() {
                return receipt.map_err(anyhow::Error::msg);
            }
            changed
                .changed()
                .await
                .context("Core approval outcome channel closed")?;
        }
    }

    pub(crate) async fn published(&self) -> Result<ApprovalReceipt> {
        let mut changed = self.0.changed.subscribe();
        loop {
            let (receipt, publication, bound) = {
                let state = self.0.state.lock();
                (
                    state.receipt.clone(),
                    state.publication.clone(),
                    state.bound,
                )
            };
            if let Some(Err(error)) = receipt.as_ref() {
                bail!("Core approval outcome is unconfirmed: {error}");
            }
            if let Some(Err(error)) = publication.as_ref() {
                bail!("Core approval publication is unconfirmed: {error}");
            }
            if let Some(receipt) = receipt {
                let receipt = receipt.map_err(anyhow::Error::msg)?;
                if !bound || matches!(publication, Some(Ok(()))) {
                    return Ok(receipt);
                }
            }
            changed
                .changed()
                .await
                .context("Core approval publication channel closed")?;
        }
    }

    pub(crate) async fn commit(&self, receipt: ApprovalReceipt) -> Result<()> {
        anyhow::ensure!(
            receipt.approval_id() == self.0.tool_id,
            "Core approval receipt identity changed"
        );
        {
            let mut state = self.0.state.lock();
            anyhow::ensure!(
                state.receipt.is_none(),
                "Core approval already has its winning receipt"
            );
            state.receipt = Some(Ok(receipt));
        }
        self.changed();
        self.published().await?;
        Ok(())
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn set_mock_controls(
        &self,
        cancel: tokio_util::sync::CancellationToken,
        timeout: Option<std::time::Duration>,
    ) {
        let mut state = self.0.state.lock();
        state.timeout = timeout;
        state.mock_controls = Some((
            cancel,
            timeout.map(|timeout| tokio::time::Instant::now() + timeout),
        ));
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn commit_mock_outcome(&self, receipt: ApprovalReceipt) -> Result<bool> {
        anyhow::ensure!(
            receipt.approval_id() == self.0.tool_id,
            "mock Core approval identity changed"
        );
        let mut state = self.0.state.lock();
        if state.receipt.is_some() {
            return Ok(false);
        }
        let receipt = match state.mock_controls.as_ref() {
            Some((cancel, _)) if cancel.is_cancelled() => {
                crate::approval_log::ApprovalReceipt::decided_with(
                    &self.0.tool_id,
                    crate::approval_log::ApprovalOutcome::Cancelled,
                    Some(crate::approval_log::ApprovalDecider::Host),
                )
            }
            Some((_, Some(deadline))) if tokio::time::Instant::now() >= *deadline => {
                crate::approval_log::ApprovalReceipt::decided_with(
                    &self.0.tool_id,
                    crate::approval_log::ApprovalOutcome::Timeout,
                    None,
                )
            }
            _ => receipt,
        };
        state.receipt = Some(Ok(receipt));
        drop(state);
        self.changed();
        Ok(true)
    }

    pub(crate) fn acknowledge(&self, result: Result<(), String>) -> Result<()> {
        let mut state = self.0.state.lock();
        if result.is_ok() {
            anyhow::ensure!(
                matches!(state.receipt.as_ref(), Some(Ok(_))),
                "Core approval receipt is not committed"
            );
        }
        if let Some(previous) = state.publication.as_ref() {
            return previous.clone().map_err(anyhow::Error::msg);
        }
        state.publication = Some(result);
        drop(state);
        self.changed();
        Ok(())
    }

    pub(crate) fn fail_native(&self, error: String) {
        let mut state = self.0.state.lock();
        if state.receipt.is_none() {
            state.receipt = Some(Err(error));
        }
        drop(state);
        self.changed();
    }

    fn close(&self) {
        let mut state = self.0.state.lock();
        if state.receipt.is_none() {
            state.receipt = Some(Err(
                "Core approval ended without a confirmed durable outcome".into(),
            ));
        }
        if state.bound && state.publication.is_none() {
            state.publication = Some(Err(
                "Core approval publication owner ended before acknowledgement".into(),
            ));
        }
        drop(state);
        self.changed();
    }
}

impl ApprovalProducer {
    pub(crate) fn install(
        &mut self,
        current: Arc<parking_lot::Mutex<Option<NativeApprovalPublication>>>,
    ) -> Result<()> {
        let mut slot = current.lock();
        anyhow::ensure!(slot.is_none(), "Core already has a current approval waiter");
        *slot = Some(self.source.clone());
        drop(slot);
        self.current = Some(current);
        Ok(())
    }
}

impl Drop for ApprovalProducer {
    fn drop(&mut self) {
        self.source.close();
        if let Some(current) = self.current.as_ref() {
            let mut slot = current.lock();
            if slot
                .as_ref()
                .is_some_and(|source| source.same_request(&self.source))
            {
                *slot = None;
            }
        }
    }
}

impl Drop for ApprovalPublicationBinding {
    fn drop(&mut self) {
        let _ = self.source.acknowledge(Err(
            "Runtime approval projection ended before durable acknowledgement".into(),
        ));
    }
}

impl super::Engine {
    pub(super) async fn request_tool_approval(
        &mut self,
        tool_id: &str,
        tool_name: &str,
        event: crate::core::events::Event,
    ) -> Result<super::approval::ApprovalResult, crate::tools::spec::ToolError> {
        self.request_tool_approval_until(tool_id, tool_name, event, None)
            .await
    }

    /// [`Self::request_tool_approval`] that stops waiting when `withdraw`
    /// fires, for an approval whose asker went away (an extension's host
    /// cancelled the call, its owner was revoked, the host exited, the
    /// invocation ended). The wait ends with a `Cancelled` outcome in the
    /// approval log and a cancelled error; the call is never decided for the
    /// person, and an answer that arrives afterwards finds no waiter.
    pub(super) async fn request_tool_approval_until(
        &mut self,
        tool_id: &str,
        tool_name: &str,
        event: crate::core::events::Event,
        withdraw: Option<&tokio_util::sync::CancellationToken>,
    ) -> Result<super::approval::ApprovalResult, crate::tools::spec::ToolError> {
        self.request_bound_approval(tool_id, tool_name, event, withdraw, None, false)
            .await
    }
}

impl super::dispatch::ToolExecutionPlan {
    pub(super) fn model_approval_event(
        &self,
        registry: Option<&crate::tools::ToolRegistry>,
        intent_summary: Option<&str>,
    ) -> crate::core::events::Event {
        let (key, group) =
            crate::tools::approval_cache::approval_keys_for_call(registry, &self.name, &self.input);
        crate::core::events::Event::ApprovalRequired {
            publication: None,
            id: self.id.clone(),
            tool_name: self.name.clone(),
            input: self.input.clone(),
            description: self.approval_description.clone(),
            approval_key: key.0,
            approval_grouping_key: group.0,
            intent_summary: if self.read_only {
                None
            } else {
                intent_summary.map(str::to_owned)
            },
            approval_force_prompt: self.approval_force_prompt,
        }
    }
}

#[cfg(test)]
mod goal_tests {
    use super::*;
    use crate::approval_log::{ApprovalDecider, ApprovalReceiptStore};
    use crate::core::engine::tool_catalog::{ToolMode, ToolSurfacePolicy};
    use crate::core::engine::{Engine, EngineConfig};
    use crate::core::events::Event;
    use crate::core::turn::TurnContext;
    use crate::llm_client::mock::{MockLlmClient, canned};
    use crate::tools::goal::{CREATE_GOAL_NAME, CreateGoalTool, new_shared_goal_state};
    use crate::tools::registry::ToolRegistryBuilder;
    use crate::tools::spec::{ToolContext, ToolSpec};
    use codewhale_config::AppMode;
    use codewhale_execpolicy::ApprovalMode;
    use codewhale_models::{ContentBlock, Message, Role};
    use codewhale_runtime::config::Config;
    use serde_json::json;
    use std::time::Duration;

    #[tokio::test]
    async fn goal_preference_is_one_exact_approval_and_never_a_human_decision() {
        let state = new_shared_goal_state();
        let create = CreateGoalTool::new(state.clone());
        let input = json!({"objective":"Check all crates","token_budget":100});
        let changed = json!({"objective":"Check all crates","token_budget":101});
        let (source, _producer) = NativeApprovalPublication::new("one");
        assert!(!source.accept_goal_preference(&input));
        source.offer_goal_preference(&input);
        assert!(!source.accept_goal_preference(&changed));
        assert!(source.accept_goal_preference(&input));
        assert!(!source.accept_goal_preference(&input));
        let mut context = ToolContext::new(".");
        context.approved_goal = source.accepted_goal();
        assert!(context.human_decision.is_none());
        assert!(create.execute(changed, &context).await.is_err());
        assert!(
            create
                .execute(json!({"objective":"Different"}), &context)
                .await
                .is_err()
        );
        assert!(!state.lock().unwrap().is_active());
        create.execute(input, &context).await.unwrap();
        assert_eq!(state.lock().unwrap().token_budget(), Some(100));
    }

    #[tokio::test]
    async fn only_the_held_model_goal_can_use_a_preference_in_a_real_turn() {
        for (mode, opted_in) in [
            (ApprovalMode::Suggest, false),
            (ApprovalMode::Suggest, true),
            (ApprovalMode::AcceptEdits, true),
            (ApprovalMode::Auto, true),
            (ApprovalMode::Bypass, true),
        ] {
            let tmp = tempfile::tempdir().unwrap();
            let input = json!({"objective":"Check all crates","token_budget":100});
            let mock = Arc::new(MockLlmClient::new(vec![
                canned::tool_call_turn("current", CREATE_GOAL_NAME, &input.to_string()),
                canned::simple_text_turn("Done."),
            ]));
            let (mut engine, handle) = Engine::new_with_model_client(
                EngineConfig {
                    workspace: tmp.path().to_owned(),
                    snapshots_enabled: false,
                    subagents_enabled: false,
                    terminal_chrome_enabled: false,
                    ..EngineConfig::default()
                },
                &Config::default(),
                mock,
            );
            let full = mode == ApprovalMode::Bypass;
            engine.session.auto_approve = full;
            engine.session.approval_mode = mode;
            engine.turn_run_origin = crate::core::authority::RunOrigin::Interactive;
            engine.turn_owner_present = true;
            engine.session.add_message(Message {
                role: Role::User,
                content: vec![ContentBlock::Text {
                    text: "Check all crates.".into(),
                    cache_control: None,
                }],
            });
            engine.approval_receipt_store =
                Ok(ApprovalReceiptStore::new(tmp.path().join("sessions")));
            let state = new_shared_goal_state();
            let mut context = ToolContext::new(tmp.path());
            context.auto_approve = full;
            let mut registry = ToolRegistryBuilder::new().build(context);
            registry.register(Arc::new(CreateGoalTool::new(state.clone())));
            let catalog = registry.to_api_tools_with_cache(true);
            let surface = ToolSurfacePolicy::new(
                registry,
                Some(catalog),
                AppMode::Agent,
                &engine.config.tools_always_load,
                false,
                None,
                None,
                Some(8),
                ToolMode::Direct,
            );
            let task = tokio::spawn(async move {
                engine
                    .run_turn(&mut TurnContext::new(8), surface, None, None)
                    .await
            });
            let bound = Duration::from_secs(30);
            let (id, publication) = tokio::time::timeout(bound, async {
                let mut events = handle.rx_event.write().await;
                while let Some(event) = events.recv().await {
                    if let Event::ApprovalRequired {
                        id,
                        input: pending,
                        publication,
                        approval_force_prompt,
                        ..
                    } = event
                    {
                        assert!(approval_force_prompt);
                        assert_eq!(input, pending);
                        return (id, publication.unwrap());
                    }
                }
                panic!("missing goal approval under {mode:?}");
            })
            .await
            .unwrap();
            assert!(
                !handle
                    .approve_goal_from_preference("other", &input)
                    .await
                    .unwrap()
            );
            assert!(
                !handle
                    .approve_goal_from_preference(&id, &json!({"objective":"Changed"}))
                    .await
                    .unwrap()
            );
            if opted_in {
                assert!(
                    handle
                        .approve_goal_from_preference(&id, &input)
                        .await
                        .unwrap(),
                    "{mode:?}"
                );
            } else {
                handle
                    .approve_tool_call_by(&id, ApprovalDecider::Posture)
                    .await
                    .unwrap();
            }
            assert!(matches!(
                publication.actual().await.unwrap(),
                ApprovalReceipt::Decided {
                    decided_by: Some(ApprovalDecider::Posture),
                    ..
                }
            ));
            tokio::time::timeout(bound, task).await.unwrap().unwrap();
            assert_eq!(state.lock().unwrap().is_active(), opted_in, "{mode:?}");
            if opted_in {
                assert_eq!(state.lock().unwrap().token_budget(), Some(100));
            }
            assert!(
                !handle
                    .approve_goal_from_preference(&id, &input)
                    .await
                    .unwrap()
            );
        }
    }
}
