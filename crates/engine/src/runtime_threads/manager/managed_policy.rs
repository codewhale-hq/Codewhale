use super::*;
use codewhale_config::AppMode;
use codewhale_localization::{Locale, MessageId, tr};
use codewhale_runtime::config::PolicyLimits;

#[derive(Debug)]
pub struct ManagedPolicyRefusal(String);

impl std::fmt::Display for ManagedPolicyRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Your organization doesn't allow {} here. This session keeps its saved permission.",
            self.0
        )
    }
}

impl std::error::Error for ManagedPolicyRefusal {}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(in crate::runtime_threads) struct HeldNote {
    policy: Option<RuntimePolicyProjection>,
    sandbox_mode: Option<String>,
    shell_off: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::runtime_threads) struct HeldPolicy {
    pub(in crate::runtime_threads) policy: RuntimePolicyProjection,
    pub(in crate::runtime_threads) allow_shell: bool,
    pub(in crate::runtime_threads) note: HeldNote,
    lowered: bool,
}

impl HeldPolicy {
    pub(in crate::runtime_threads) fn check_unattended(
        &self,
        origin: Option<ThreadOrigin>,
        requested: RuntimePolicyProjection,
    ) -> Result<()> {
        if matches!(
            origin,
            Some(ThreadOrigin::Automation | ThreadOrigin::FleetWorker)
        ) && self.policy.permission.is_ask_family()
            && self.policy.permission != requested.permission
        {
            bail!(
                "Your organization requires approval for this unattended task. Start it in an interactive session."
            );
        }
        Ok(())
    }

    fn read_only() -> Self {
        Self {
            policy: RuntimePolicyProjection {
                mode: AppMode::Plan,
                permission: ApprovalMode::Suggest,
            },
            allow_shell: false,
            note: HeldNote::default(),
            lowered: true,
        }
    }

    pub(in crate::runtime_threads) fn trust_mode(&self, requested: bool) -> bool {
        requested && !self.lowered && self.policy.mode != AppMode::Plan
    }

    pub(super) fn is_lowered(&self) -> bool {
        self.lowered
    }

    pub(in crate::runtime_threads) fn sandbox_mode(
        &self,
        configured: Option<String>,
    ) -> Option<String> {
        self.note.sandbox_mode.clone().or(configured)
    }
}

pub(in crate::runtime_threads) fn saved_policy(thread: &ThreadRecord) -> RuntimePolicyProjection {
    RuntimePolicyProjection::from_persisted(
        &thread.mode,
        thread.permission_posture.as_deref(),
        thread.auto_approve,
    )
}

pub(in crate::runtime_threads) fn requested_policy(
    thread: &ThreadRecord,
    req: &StartTurnRequest,
) -> Result<RuntimePolicyProjection> {
    if req.mode.is_none() && req.permission_posture.is_none() && req.auto_approve.is_none() {
        return Ok(saved_policy(thread));
    }
    runtime_policy_with_overrides(
        thread,
        req.mode.as_deref(),
        req.permission_posture.as_deref(),
        req.auto_approve,
    )
}

fn hold(
    limits: &PolicyLimits,
    config: &Config,
    asked: RuntimePolicyProjection,
    allow_shell: bool,
    external_agent: bool,
) -> HeldPolicy {
    let wanted = (asked.mode != AppMode::Plan).then_some(asked.permission);
    let held = limits.hold(config, wanted, external_agent);
    let policy = match held.approval {
        approval if approval == wanted => asked,
        Some(permission) => RuntimePolicyProjection {
            mode: asked.mode,
            permission,
        },
        None => HeldPolicy::read_only().policy,
    };
    let shell_off = allow_shell && limits.shell_is_off();
    let lowered = limits
        .hold(config, Some(asked.permission), external_agent)
        .approval
        != Some(asked.permission);
    HeldPolicy {
        policy,
        lowered,
        allow_shell: allow_shell && !shell_off,
        note: HeldNote {
            policy: (policy != asked).then_some(policy),
            sandbox_mode: held.sandbox_mode,
            shell_off,
        },
    }
}

fn note_text(note: &HeldNote, locale: Locale) -> String {
    let permission = note.policy.map(|policy| {
        let label =
            crate::core::authority::permission_label_for(locale, policy.mode, policy.permission);
        tr(locale, MessageId::ManagedPermissionHeld).replace("{label}", &label)
    });
    let sandbox = note
        .sandbox_mode
        .as_deref()
        .map(|mode| tr(locale, MessageId::ManagedSandboxHeld).replace("{mode}", mode));
    let shell = note
        .shell_off
        .then(|| tr(locale, MessageId::ExecPolicyShellOff).into_owned());
    [permission, sandbox, shell]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join("\n")
}

impl RuntimeThreadManager {
    async fn with_policy_config<T: Send + 'static>(
        &self,
        read: impl FnOnce(&Config) -> T + Send + 'static,
    ) -> Result<T> {
        let config = self.read_config().policy_only();
        #[cfg(any(test, feature = "test-support"))]
        let env_ticket = crate::test_support::env_scope_ticket();
        tokio::task::spawn_blocking(move || {
            #[cfg(any(test, feature = "test-support"))]
            let _membership = crate::test_support::join_env_scope(env_ticket);
            read(&config)
        })
        .await
        .context("managed policy worker failed")
    }

    pub(in crate::runtime_threads) async fn hold_policy(
        &self,
        asked: RuntimePolicyProjection,
        allow_shell: bool,
        external_agent: bool,
    ) -> Result<HeldPolicy> {
        self.with_policy_config(move |config| {
            let limits = config.policy_limits()?;
            Ok(hold(&limits, config, asked, allow_shell, external_agent))
        })
        .await?
    }

    pub(super) async fn hold_external_policy(
        &self,
        asked: RuntimePolicyProjection,
    ) -> Result<(HeldPolicy, bool)> {
        self.with_policy_config(move |config| {
            let limits = config.policy_limits()?;
            if limits.requires_local_controls() {
                bail!("This agent cannot enforce the managed shell or sandbox settings. Use Codewhale's own agent.");
            }
            let held = hold(&limits, config, asked, false, true);
            let require_mode = held.policy != asked || limits.requires_external_mode();
            Ok((held, require_mode))
        })
        .await?
    }

    pub async fn prepare_worker_policy(
        &self,
        thread_id: &str,
        engine: &EngineHandle,
    ) -> Result<()> {
        let thread = self.get_thread(thread_id).await?;
        let limits = self.live_policy_limits().await?;
        if !limits.manages_execution() {
            return Ok(());
        }
        let saved = saved_policy(&thread);
        let held = hold(
            &limits,
            &self.read_config(),
            saved,
            thread.allow_shell,
            false,
        );
        held.check_unattended(thread.origin, saved)?;
        let op = Op::ChangeMode {
            mode: held.policy.mode,
            allow_shell: held.allow_shell,
            trust_mode: held.trust_mode(
                self.workspace_file_access(&thread, self.thread_trusts_workspace(&thread))
                    .await,
            ),
            auto_approve: held.policy.auto_approve(),
            approval_mode: held.policy.permission,
            configured_sandbox_mode: held.sandbox_mode(self.read_config().sandbox_mode.clone()),
        };
        let permit = engine.tx_op.clone().reserve_owned().await?;
        let active = self.active.lock().await;
        let op = if active.active_turn_id(thread_id).is_some()
            || active.remote_holds.contains_key(thread_id)
        {
            engine.publish_without_raising(op)
        } else {
            engine.publish_mode_change(&op);
            op
        };
        engine.send_reserved_op(permit, op);
        Ok(())
    }

    pub(super) async fn live_policy_limits(&self) -> Result<PolicyLimits> {
        self.with_policy_config(Config::policy_limits).await?
    }

    pub(super) fn hold_live_policy(
        &self,
        thread: &ThreadRecord,
        limits: &Result<PolicyLimits>,
    ) -> HeldPolicy {
        match limits {
            Ok(limits) => hold(
                limits,
                &self.read_config(),
                saved_policy(thread),
                thread.allow_shell,
                false,
            ),
            Err(error) => {
                tracing::warn!(thread_id = %thread.id, "Managed policy is unreadable; the running turn is read-only: {error:#}");
                HeldPolicy::read_only()
            }
        }
    }

    pub(in crate::runtime_threads) fn approval_decision(
        auto_approve: bool,
        retry_allowed: bool,
        requires_full_access: bool,
    ) -> RuntimeApprovalDecision {
        if !auto_approve {
            return RuntimeApprovalDecision::DenyTool;
        }
        if requires_full_access {
            if retry_allowed {
                RuntimeApprovalDecision::RetryWithFullAccess
            } else {
                RuntimeApprovalDecision::DenyTool
            }
        } else {
            RuntimeApprovalDecision::ApproveTool
        }
    }

    pub(in crate::runtime_threads) async fn unsandboxed_retry_is_allowed(&self) -> bool {
        self.with_policy_config(|config| {
            config.sandbox_mode.as_deref() == Some("danger-full-access")
                && config.unsandboxed_retry_is_allowed()
        })
        .await
        .unwrap_or(false)
    }

    pub async fn allowed_permission(&self, thread: &ThreadRecord) -> Option<&'static str> {
        self.hold_policy(saved_policy(thread), false, thread.executor.is_some())
            .await
            .ok()?
            .note
            .policy
            .map(RuntimePolicyProjection::permission_wire)
    }

    pub async fn refuse_managed_raise(&self, id: &str, req: &UpdateThreadRequest) -> Result<()> {
        let asks = req.permission_posture.is_some()
            || req.auto_approve == Some(true)
            || req
                .mode
                .as_deref()
                .is_some_and(AppMode::is_legacy_bypass_alias);
        if !asks {
            return Ok(());
        }
        let Ok(thread) = self.store.load_thread(id) else {
            return Ok(());
        };
        let Ok(asked) = runtime_policy_with_overrides(
            &thread,
            req.mode.as_deref(),
            req.permission_posture.as_deref(),
            req.auto_approve,
        ) else {
            return Ok(());
        };
        let wanted = asked.permission;
        if wanted.capped_at(saved_policy(&thread).permission) == wanted {
            return Ok(());
        }
        let asked = RuntimePolicyProjection {
            mode: AppMode::Agent,
            permission: wanted,
        };
        let held = self
            .hold_policy(asked, false, thread.executor.is_some())
            .await?;
        if held.policy == asked {
            return Ok(());
        }
        let label =
            crate::core::authority::permission_label_for(Locale::En, AppMode::Agent, wanted);
        Err(ManagedPolicyRefusal(label.into_owned()).into())
    }

    pub(in crate::runtime_threads) async fn announce_held_policy(
        &self,
        turn: &TurnRecord,
        held: &HeldPolicy,
    ) {
        {
            let mut announced = self.announced_policies.lock();
            if held.note == HeldNote::default() {
                announced.remove(&turn.thread_id);
                return;
            }
            let previous = announced.insert(turn.thread_id.clone(), held.note.clone());
            if previous.as_ref() == Some(&held.note) {
                return;
            }
        }
        let message = note_text(&held.note, runtime_receipt_locale().await);
        if let Err(error) = self
            .publish_status_item(&turn.thread_id, &turn.id, message, &HashSet::new())
            .await
        {
            tracing::warn!(turn_id = %turn.id, "Failed to record the managed policy note: {error:#}");
        }
    }
}
