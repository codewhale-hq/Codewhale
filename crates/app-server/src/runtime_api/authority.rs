use anyhow::Result;
use codewhale_engine::automation_manager::{
    AutomationManager, AutomationRecord, CreateAutomationRequest, RevisionConflict,
    UpdateAutomationRequest,
};
use codewhale_engine::delegated_authority::DelegatedAuthority;
use codewhale_engine::runtime_threads::manager::SharedRuntimeThreadManager;
use codewhale_engine::task_manager::NewTaskRequest;
use codewhale_execpolicy::ApprovalMode;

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

    pub(super) fn admit_create(&self, request: &CreateAutomationRequest) -> Result<(), ApiError> {
        self.admit(
            "save an automation",
            self.held.exceeded_by(
                request.allow_shell,
                request.trust_mode,
                request.auto_approve,
            ),
            request.destination_thread_id.as_deref(),
        )
        .map_err(refusal)
    }

    pub(super) fn admit_trigger(&self, destination: Option<&str>) -> Result<(), ApiError> {
        self.admit("schedule a message", Vec::new(), destination)
            .map_err(refusal)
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
        if self.held == DelegatedAuthority::OWNER {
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

fn refusal(error: anyhow::Error) -> ApiError {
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
    if authority.held == DelegatedAuthority::OWNER {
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
