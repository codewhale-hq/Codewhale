use anyhow::Result;
use axum::Json;
use codewhale_config::AppMode;
use codewhale_engine::automation_manager::{
    AutomationManager, AutomationRecord, CreateAutomationRequest, DelayedTriggerStatus,
    RevisionConflict, UpdateAutomationRequest,
};
use codewhale_engine::delegated_authority::DelegatedAuthority;
use codewhale_engine::runtime_threads::ThreadRecord;
use codewhale_engine::runtime_threads::manager::{
    ManagedPolicyRefusal, SharedRuntimeThreadManager, UpdateThreadRequest,
};
use codewhale_engine::task_manager::NewTaskRequest;
use codewhale_execpolicy::ApprovalMode;
use codewhale_runtime::runtime_policy::RuntimePolicyProjection;
use serde::Serialize;
use tokio::sync::OwnedMutexGuard;

use super::{ApiError, RuntimeApiState, auth::RuntimeAuthCaller, map_thread_err};

#[derive(Debug)]
pub(super) struct OwnerRequired(String);

impl std::fmt::Display for OwnerRequired {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for OwnerRequired {}

impl OwnerRequired {
    pub(super) fn into_api_error(self) -> ApiError {
        ApiError::forbidden(self.0).with_code("owner_required")
    }

    fn check(action: &str, exceeded: &[&str]) -> Result<(), Self> {
        if exceeded.is_empty() {
            return Ok(());
        }
        Err(Self(format!(
            "only the owner, with the Runtime token, may {action} that runs with {}",
            exceeded.join(", ")
        )))
    }
}

const DESTINATION: &str = "the access of its destination_thread_id";

pub(super) struct CallerAuthority {
    held: DelegatedAuthority,
    thread_shell: bool,
    threads: SharedRuntimeThreadManager,
}

/// What a request may hand to unattended work. The Runtime token is the owner.
/// Web, mobile and device sessions, and any caller of a Runtime started without
/// authentication, get the posture a new task has by default.
pub(super) fn caller_authority(
    state: &RuntimeApiState,
    caller: RuntimeAuthCaller,
) -> CallerAuthority {
    if caller == RuntimeAuthCaller::MasterOrLocal && state.runtime_token.is_some() {
        return CallerAuthority::owner(state);
    }
    let config = state.config.read();
    CallerAuthority {
        thread_shell: config.interactive_allow_shell(),
        held: DelegatedAuthority {
            allow_shell: config.allow_shell(),
            trust_mode: false,
            approval: ApprovalMode::AcceptEdits,
        },
        threads: state.runtime_threads.clone(),
    }
}

impl CallerAuthority {
    pub(super) fn owner(state: &RuntimeApiState) -> Self {
        Self {
            held: DelegatedAuthority::OWNER,
            thread_shell: true,
            threads: state.runtime_threads.clone(),
        }
    }

    pub(super) fn admit_task(&self, request: &NewTaskRequest) -> Result<(), ApiError> {
        self.admit(
            "start a task",
            self.held.exceeded_by_task(request),
            request.destination_thread_id.as_deref(),
        )
        .map_err(refusal)
    }

    pub(super) fn is_owner(&self) -> bool {
        self.held == DelegatedAuthority::OWNER
    }

    pub(super) fn admit_create(&self, request: &CreateAutomationRequest) -> Result<()> {
        self.admit(
            "save an automation",
            self.held.exceeded_by(
                request.allow_shell,
                request.trust_mode,
                request.auto_approve,
            ),
            request.destination_thread_id.as_deref(),
        )
    }

    pub(super) fn admit_trigger(&self, destination: Option<&str>) -> Result<()> {
        self.admit("schedule a message", Vec::new(), destination)
    }

    pub(super) async fn admit_thread_update(
        &self,
        state: &RuntimeApiState,
        ids: &[String],
        update: &UpdateThreadRequest,
    ) -> Result<Option<OwnedMutexGuard<AutomationManager>>, ApiError> {
        let may_raise = update.allow_shell == Some(true)
            || update.trust_mode == Some(true)
            || update.auto_approve.is_some()
            || update.permission_posture.is_some()
            || update.mode.is_some()
            || update.whale_id.is_some();
        if self.is_owner() || !may_raise {
            super::file_scope::require_scope_route(update.trust_mode)?;
            return Ok(None);
        }
        let automations = state.automations.clone().lock_owned().await;
        for id in ids {
            let Some(thread) = self.raised_thread(id, update).map_err(map_thread_err)? else {
                continue;
            };
            let scheduled = has_scheduled_work(&automations, &thread.id).map_err(unreadable)?;
            if scheduled || has_unfinished_task(state, &thread.id).await? {
                return Err(OwnerRequired(format!(
                    "only the owner, with the Runtime token, may raise the access of thread {} while an automation, scheduled message or unfinished task runs in it",
                    thread.id
                ))
                .into_api_error());
            }
        }
        super::file_scope::require_scope_route(update.trust_mode)?;
        Ok(Some(automations))
    }

    fn raised_thread(
        &self,
        id: &str,
        update: &UpdateThreadRequest,
    ) -> Result<Option<ThreadRecord>> {
        let mut thread = match self.threads.read_thread_record(id) {
            Ok(thread) => thread,
            Err(error) if is_missing(&error) => return Ok(None),
            Err(error) => return Err(error),
        };
        let current = RuntimePolicyProjection::from_persisted(
            &thread.mode,
            thread.permission_posture.as_deref(),
            thread.auto_approve,
        );
        let within = current.permission.capped_at(self.held.approval) == current.permission;
        let ceiling = DelegatedAuthority {
            allow_shell: self.thread_shell || thread.allow_shell,
            trust_mode: self.held.trust_mode || thread.trust_mode,
            approval: if within {
                self.held.approval
            } else {
                current.permission
            },
        };
        let takes_whale_posture = update.permission_posture.is_none()
            && thread.whale_id.is_none()
            && update.whale_id.as_deref().is_some_and(|id| id != "default");
        let permission = if takes_whale_posture {
            ApprovalMode::Bypass
        } else if update.mode.is_some()
            || update.permission_posture.is_some()
            || update.auto_approve.is_some()
        {
            let keeps_current = update.auto_approve.is_none()
                && !update
                    .mode
                    .as_deref()
                    .is_some_and(AppMode::is_legacy_bypass_alias);
            let posture = update
                .permission_posture
                .as_deref()
                .or(keeps_current.then(|| current.permission_wire()));
            let mode = update.mode.as_deref().unwrap_or(&thread.mode);
            match RuntimePolicyProjection::from_request(mode, posture, update.auto_approve) {
                Ok(policy) => policy.permission,
                Err(_) => return Ok(None),
            }
        } else {
            current.permission
        };
        thread.permission_posture =
            Some(codewhale_runtime::runtime_policy::approval_wire(permission).to_string());
        thread.allow_shell = update.allow_shell.unwrap_or(thread.allow_shell);
        thread.trust_mode = update.trust_mode.unwrap_or(thread.trust_mode);
        Ok(ceiling.exceeded_by_thread(&thread).then_some(thread))
    }

    fn admit(
        &self,
        action: &str,
        mut exceeded: Vec<&'static str>,
        destination: Option<&str>,
    ) -> Result<()> {
        if self.destination_exceeds(destination)? {
            exceeded.push(DESTINATION);
        }
        Ok(OwnerRequired::check(action, &exceeded)?)
    }

    fn destination_exceeds(&self, destination: Option<&str>) -> Result<bool> {
        let Some(id) = destination.map(str::trim).filter(|id| !id.is_empty()) else {
            return Ok(false);
        };
        if self.is_owner() {
            return Ok(false);
        }
        let held = DelegatedAuthority {
            allow_shell: self.thread_shell,
            ..self.held
        };
        match self.threads.read_thread_record(id) {
            Ok(thread) => Ok(held.exceeded_by_thread(&thread)),
            Err(error) if is_missing(&error) => Ok(false),
            Err(error) => Err(error),
        }
    }
}

fn is_missing(error: &anyhow::Error) -> bool {
    error.chain().any(|cause| {
        cause
            .downcast_ref::<std::io::Error>()
            .is_some_and(|io| io.kind() == std::io::ErrorKind::NotFound)
    })
}

#[derive(Debug, Serialize)]
pub(super) struct UpdatedThread {
    #[serde(flatten)]
    thread: ThreadRecord,
    #[serde(skip_serializing_if = "Option::is_none")]
    allowed_permission_posture: Option<&'static str>,
}

fn managed_refusal(error: anyhow::Error) -> ApiError {
    if error.is::<ManagedPolicyRefusal>() {
        return ApiError::forbidden(error.to_string()).with_code("managed_policy");
    }
    map_thread_err(error)
}

pub(super) async fn update_thread(
    state: RuntimeApiState,
    authority: CallerAuthority,
    id: String,
    update: UpdateThreadRequest,
) -> Result<Json<UpdatedThread>, ApiError> {
    let automations = authority
        .admit_thread_update(&state, std::slice::from_ref(&id), &update)
        .await?;
    let updated = tokio::spawn(async move {
        let _automations = automations;
        state
            .runtime_threads
            .refuse_managed_raise(&id, &update)
            .await?;
        let updated = state
            .runtime_threads
            .update_thread_with_shell_policy(
                &id,
                update,
                state.config_path.as_deref(),
                state.config_profile.as_deref(),
            )
            .await;
        if updated.as_ref().is_ok_and(|thread| thread.archived)
            && let Some(mobile) = state.mobile.as_ref()
        {
            mobile.revoke_remote_session(&id);
        }
        let thread = updated?;
        let allowed_permission_posture = state.runtime_threads.allowed_permission(&thread).await;
        Ok::<_, anyhow::Error>(UpdatedThread {
            thread,
            allowed_permission_posture,
        })
    })
    .await
    .map_err(|error| ApiError::internal(format!("thread update task failed: {error}")))?
    .map_err(managed_refusal)?;
    Ok(Json(updated))
}

fn names_thread(destination: Option<&str>, thread: &str) -> bool {
    destination.is_some_and(|id| id.trim().eq_ignore_ascii_case(thread))
}

fn has_scheduled_work(manager: &AutomationManager, thread: &str) -> Result<bool> {
    if manager
        .list_automations()?
        .iter()
        .any(|record| names_thread(record.destination_thread_id.as_deref(), thread))
    {
        return Ok(true);
    }
    for status in [
        DelayedTriggerStatus::Pending,
        DelayedTriggerStatus::Dispatching,
    ] {
        if manager
            .list_triggers(Some(status), None)?
            .iter()
            .any(|record| names_thread(record.destination_thread_id.as_deref(), thread))
        {
            return Ok(true);
        }
    }
    Ok(false)
}

async fn has_unfinished_task(state: &RuntimeApiState, thread: &str) -> Result<bool, ApiError> {
    let tasks = state
        .task_manager
        .list_tasks(None)
        .await
        .map_err(unreadable)?;
    for task in tasks.iter().filter(|task| !task.status.is_terminal()) {
        let task = state
            .task_manager
            .get_task(&task.id)
            .await
            .map_err(unreadable)?;
        if names_thread(task.destination_thread_id.as_deref(), thread)
            || names_thread(task.thread_id.as_deref(), thread)
        {
            return Ok(true);
        }
    }
    Ok(false)
}

fn unreadable(error: anyhow::Error) -> ApiError {
    ApiError::internal(format!("Failed to read scheduled work: {error}"))
}

pub(super) fn refusal(error: anyhow::Error) -> ApiError {
    match error.downcast::<OwnerRequired>() {
        Ok(refused) => refused.into_api_error(),
        Err(error) => map_thread_err(error),
    }
}

/// Check a saved automation and return the revision the change must still see,
/// so the record that was checked is the record that is changed or run.
pub(super) fn admit_saved(
    manager: &AutomationManager,
    id: &str,
    authority: &CallerAuthority,
    action: &str,
    expected_revision: Option<u64>,
) -> Result<Option<u64>> {
    admit_record(manager, id, authority, expected_revision, |record| {
        authority.admit(
            action,
            authority.held.exceeded_by_automation(record),
            record.destination_thread_id.as_deref(),
        )
    })
}

pub(super) fn admit_update(
    manager: &AutomationManager,
    id: &str,
    authority: &CallerAuthority,
    update: &UpdateAutomationRequest,
) -> Result<Option<u64>> {
    admit_record(manager, id, authority, update.expected_revision, |record| {
        authority.admit(
            "edit an automation",
            authority.held.exceeded_by_update(record, update),
            update
                .destination_thread_id
                .as_deref()
                .or(record.destination_thread_id.as_deref()),
        )
    })
}

fn admit_record(
    manager: &AutomationManager,
    id: &str,
    authority: &CallerAuthority,
    expected_revision: Option<u64>,
    admit: impl FnOnce(&AutomationRecord) -> Result<()>,
) -> Result<Option<u64>> {
    if authority.is_owner() {
        return Ok(expected_revision);
    }
    let record = manager.get_automation(id)?;
    admit(&record)?;
    if expected_revision.is_some_and(|expected| expected != record.revision) {
        return Err(RevisionConflict {
            current: record.revision,
        }
        .into());
    }
    Ok(Some(record.revision))
}
