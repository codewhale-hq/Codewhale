use std::collections::{BTreeMap, BTreeSet};
use std::convert::Infallible;
use std::net::SocketAddr;
use std::time::Duration;

use async_stream::stream;
use axum::Json;
use axum::extract::{ConnectInfo, Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::sse::{Event as SseEvent, KeepAlive, Sse};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use codewhale_app_server_protocol::runtime::{FleetProfileDocument, FleetProfileDocumentKind};
use codewhale_engine::fleet::NativeFleetExecutor;
use codewhale_engine::fleet::executor::FleetExecutor;
use codewhale_engine::fleet::ledger::{
    FleetEventReplayError, FleetEventReplayTail, FleetLedger, FleetLedgerState,
    FleetTaskLedgerStatus, fleet_ledger_path, subscribe_fleet_ledger_appends,
};
use codewhale_engine::fleet::manager::{
    FleetManager, FleetStatusSnapshot, FleetWorkerInspection, FleetWorkerRuntimeProjection,
    ManagedFleetRunDescriptor,
};
use codewhale_engine::fleet::profile::canonical_public_role_name;
use codewhale_engine::fleet::task_spec::FleetTaskSpecDocument;
use codewhale_engine::fleet::worker_runtime::fleet_write_roots;
use codewhale_engine::runtime_threads::{ThreadRecord, manager::CreateThreadRequest};
use codewhale_protocol::agent_mail::{
    AgentMailSendRequest, AgentMailSendResponse, MissionMailEvent,
};
use codewhale_protocol::fleet::{
    FleetArtifactKind, FleetEventReplay, FleetRun, FleetRunId, FleetRuntimeEvent,
    FleetRuntimeTarget, FleetSecurityPolicy, FleetTaskSpec, FleetWorkerSpec, FleetWorkerStatus,
    FleetWorkflowDescriptor, FleetWorkflowKind,
};

use super::{
    ApiError, RuntimeApiState, auth, finish_agent_mail_send, map_agent_mail_err, map_thread_err,
    refresh_local_default_catalog, runtime_request_model, sse_json, workspace,
};

const DEFAULT_FLEET_EVENT_REPLAY_LIMIT: usize = 250;
const MAX_FLEET_EVENT_REPLAY_LIMIT: usize = 1_000;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct CreateFleetRunRequest {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    coordinator_thread_id: Option<String>,
    target: FleetRuntimeTarget,
    roles: Vec<ManagedFleetRoleRequest>,
    workflow: ManagedFleetWorkflowRequest,
    #[serde(default, alias = "workers")]
    worker_specs: Vec<FleetWorkerSpec>,
    #[serde(default)]
    labels: BTreeMap<String, String>,
    #[serde(default)]
    security_policy: Option<FleetSecurityPolicy>,
    #[serde(default)]
    max_workers: Option<usize>,
    /// Optional run-wide usage ceiling (R6, #5567).
    #[serde(default)]
    usage_ceiling: Option<codewhale_protocol::fleet::FleetUsageCeiling>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ManagedFleetRoleRequest {
    name: String,
    #[serde(default)]
    agent_profile: Option<String>,
    #[serde(default)]
    expected_revision: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ManagedFleetWorkflowRequest {
    id: String,
    kind: FleetWorkflowKind,
    #[serde(alias = "task_specs")]
    tasks: Vec<FleetTaskSpec>,
}

#[derive(Debug, Deserialize)]
pub(super) struct FleetEventsQuery {
    after: Option<String>,
    limit: Option<usize>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct FleetWorkerActionRequest {
    #[serde(default)]
    expected_run_id: Option<String>,
    #[serde(default)]
    expected_task_id: Option<String>,
    #[serde(default)]
    expected_attempt: Option<u32>,
}

impl FleetWorkerActionRequest {
    fn expectation(
        body: Option<Json<Self>>,
    ) -> codewhale_engine::fleet::manager::FleetWorkerExpectation {
        let request = body.map(|Json(request)| request).unwrap_or_default();
        codewhale_engine::fleet::manager::FleetWorkerExpectation {
            run_id: request.expected_run_id,
            task_id: request.expected_task_id,
            attempt: request.expected_attempt,
        }
    }
}

#[derive(Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct ReviveFleetWorkerRequest {
    #[serde(default, alias = "text")]
    prompt: Option<String>,
}

#[derive(Debug, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub(super) struct UpdateFleetWorkerRequest {
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    model_provider: Option<String>,
    #[serde(default)]
    model_provider_id: Option<String>,
    #[serde(default)]
    route_selection: Option<codewhale_engine::model_inventory::RouteSelection>,
}

async fn read_fleet_profiles<T: Send + 'static>(
    state: RuntimeApiState,
    read: impl FnOnce(
        &RuntimeApiState,
        &codewhale_engine::fleet::roster::FleetRoster,
    ) -> Result<T, ApiError>
    + Send
    + 'static,
) -> Result<T, ApiError> {
    #[cfg(any(test, feature = "test-support"))]
    let env_ticket = codewhale_engine::test_support::env_scope_ticket();
    tokio::task::spawn_blocking(move || {
        #[cfg(any(test, feature = "test-support"))]
        let _membership = codewhale_engine::test_support::join_env_scope(env_ticket);
        state
            .workspace_scope
            .validate_sync()
            .map_err(|_| ApiError::conflict("selected workspace identity changed"))?;
        let plugins = state
            .plugin_discovery
            .registry_for_workspace(&state.workspace);
        let roster = codewhale_engine::fleet::identity::load_effective_roster(
            &state.config.read().fleet_config(),
            &state.workspace,
            Some(plugins.as_ref()),
        );
        let result = read(&state, &roster);
        state
            .workspace_scope
            .validate_sync()
            .map_err(|_| ApiError::conflict("selected workspace identity changed"))?;
        result
    })
    .await
    .map_err(|_| ApiError::internal("Fleet profiles could not be read"))?
}

pub(super) async fn list_fleet_profiles(
    State(state): State<RuntimeApiState>,
) -> Result<Json<Value>, ApiError> {
    read_fleet_profiles(state, |_, roster| {
        let profiles = roster
            .members()
            .iter()
            .map(|member| {
                json!({
                    "id": member.id,
                    "display_name": member.display_name,
                    "description": member.description,
                    "origin": member.origin.to_string(),
                })
            })
            .collect::<Vec<_>>();
        Ok(Json(
            json!({"profiles": profiles, "load_error": roster.load_error()}),
        ))
    })
    .await
}

pub(super) async fn get_fleet_profile_document(
    State(state): State<RuntimeApiState>,
    Path(id): Path<String>,
) -> Result<Json<FleetProfileDocument>, ApiError> {
    if id.len() > 160 {
        return Err(ApiError::bad_request("Profile identity is too long"));
    }
    read_fleet_profiles(state, move |state, roster| {
        use codewhale_engine::fleet::profile::{
            FleetProfileScope, MAX_PROFILE_DOCUMENT_BYTES, agent_profile_dir_for_scope,
            parse_agent_profile_document, read_agent_profile_source_document,
        };
        use codewhale_engine::fleet::roster::ProfileOrigin;
        if let Some(error) = roster.load_error() {
            return Err(ApiError::conflict(error));
        }
        let member = roster.get(&id).filter(|member| member.id == id)
            .ok_or_else(|| ApiError::not_found("Profile is not in the effective roster"))?;
        let (kind, path, text, reason) = if matches!(member.origin, ProfileOrigin::Workspace | ProfileOrigin::Personal) {
            let scope = if member.origin == ProfileOrigin::Workspace { FleetProfileScope::Project } else { FleetProfileScope::Personal };
            let text = read_agent_profile_source_document(scope, &state.workspace, &member.source)
                .map_err(|error| ApiError::conflict(error.to_string()))?
                .ok_or_else(|| ApiError::conflict("Profile source disappeared; read the roster again"))?;
            let path = member.source.to_str().ok_or_else(|| ApiError::conflict("Profile source path is not UTF-8"))?.to_owned();
            let directory = agent_profile_dir_for_scope(scope, &state.workspace)
                .map_err(|error| ApiError::conflict(error.to_string()))?;
            let kind = if member.source.parent() == Some(directory.as_path()) {
                let (parsed, saved_whale) = parse_agent_profile_document(&member.source, &text)
                    .map_err(|error| ApiError::conflict(error.to_string()))?;
                if saved_whale {
                    return Err(ApiError::not_found("Profile is not in the effective roster"));
                }
                if parsed.id != id {
                    return Err(ApiError::conflict("Profile identity changed; read the roster again"));
                }
                FleetProfileDocumentKind::Profile
            } else {
                let fleet = codewhale_engine::fleet::store::FleetFile::parse(&text)
                    .map_err(|error| ApiError::conflict(error.to_string()))?;
                if fleet.member(&id).is_none() {
                    return Err(ApiError::conflict("Fleet member changed; read the roster again"));
                }
                FleetProfileDocumentKind::Fleet
            };
            (kind, Some(path), text, "Edit this profile or Fleet in the terminal.".to_owned())
        } else {
            if let Some(authority) = &member.plugin_authority {
                codewhale_plugins::registry::verify_plugin_authority(authority)
                    .map_err(ApiError::conflict)?;
            }
            if member.profile.role.instructions.as_ref().map_or(0, String::len)
                .saturating_add(member.profile.role.description.as_ref().map_or(0, String::len))
                > MAX_PROFILE_DOCUMENT_BYTES
            {
                return Err(ApiError::payload_too_large("Effective profile exceeds the one MiB reading limit"));
            }
            let text = toml::to_string_pretty(&member.profile)
                .map_err(|_| ApiError::internal("Effective profile could not be rendered"))?;
            let reason = match member.origin {
                ProfileOrigin::BuiltIn => "Effective built-in profile; save a personal profile in the terminal to customize this role.",
                ProfileOrigin::Config => "Effective configuration profile; edit its defining configuration.",
                ProfileOrigin::Plugin => "Effective plugin profile; edit its reviewed plugin source.",
                ProfileOrigin::ClaudeCode => "Effective Codewhale profile from Claude Code; edit its original agent file.",
                _ => return Err(ApiError::internal("Profile origin changed while reading")),
            };
            (FleetProfileDocumentKind::Profile, None, text, reason.to_owned())
        };
        if text.len() > MAX_PROFILE_DOCUMENT_BYTES {
            return Err(ApiError::payload_too_large("Profile document exceeds the one MiB editing limit"));
        }
        let origin = member.origin.to_string();
        let revision_bytes = serde_json::to_vec(&(&id, kind, &origin, &path, &text))
            .map_err(|_| ApiError::internal("Profile revision could not be rendered"))?;
        let revision = format!("profile-document-v1-{}", codewhale_runtime::hashing::sha256_hex(revision_bytes));
        Ok(Json(FleetProfileDocument { id, kind, origin, path, text, revision,
            writable: false, refusal_reason: Some(reason) }))
    }).await
}

async fn require_fleet_trust(state: &RuntimeApiState) -> Result<(), ApiError> {
    let workspace = state.workspace.clone();
    codewhale_runtime::runtime_control::owner_work(move || {
        FleetManager::require_workspace_trust(&workspace)
    })
    .await
    .map_err(|error| ApiError::forbidden(error.to_string()).with_code("workspace_trust_required"))
}

pub(super) async fn create_fleet_run(
    State(state): State<RuntimeApiState>,
    headers: HeaderMap,
    Json(request): Json<CreateFleetRunRequest>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    require_fleet_trust(&state).await?;
    let uses_saved_whale = request
        .roles
        .iter()
        .filter_map(|role| role.agent_profile.as_deref())
        .chain(
            request
                .workflow
                .tasks
                .iter()
                .filter_map(|task| task.worker.as_ref()?.agent_profile.as_deref()),
        )
        .any(|selector| selector.trim_start().starts_with("whale:"));
    if uses_saved_whale
        && !state
            .runtime_token
            .as_deref()
            .is_some_and(|token| auth::headers_have_runtime_token(&headers, token))
    {
        return Err(ApiError::forbidden(
            "Saved whale selection requires the Runtime host token",
        ));
    }
    if state.config.read().session_provider_keys_only {
        return Err(ApiError::conflict(
            "External Fleet workers are unavailable under session-only provider key policy; use in-process subagents",
        ));
    }
    if request.target != FleetRuntimeTarget::ThisComputer {
        return Err(ApiError::not_implemented(format!(
            "Fleet target {:?} is not available in this local Runtime; choose this_computer",
            request.target
        )));
    }
    if let Some(id) = &request.coordinator_thread_id {
        require_fleet_coordinator_in_workspace(&state, id).await?;
    }
    let (document, descriptor, max_workers) = prepare_managed_fleet_run(request)?;
    let manager = open_fleet_manager(&state)?;
    let (report, run, detail) = codewhale_runtime::runtime_control::owner_work(move || {
        let report =
            match manager.create_queued_run_with_descriptor(document, max_workers, descriptor) {
                Ok(report) => report,
                Err(error) => {
                    if error
                        .chain()
                        .any(|cause| cause.is::<codewhale_engine::saved_whales::Stale>())
                    {
                        return Ok(Err(ApiError::conflict(format!(
                            "Saved whale changed before mission creation: {error}"
                        ))
                        .with_code("saved_whale_revision_mismatch")));
                    }
                    return Ok(Err(ApiError::bad_request(format!(
                        "Failed to create Fleet run: {error}"
                    ))));
                }
            };
        let ledger_state = match manager.rebuild_state() {
            Ok(state) => state,
            Err(error) => {
                return Ok(Err(ApiError::internal(format!(
                    "Failed to rebuild Fleet state: {error}"
                ))));
            }
        };
        let Some(run) = ledger_state.runs.get(&report.run_id.0) else {
            return Ok(Err(ApiError::internal(
                "Created Fleet run was missing from its ledger",
            )));
        };
        let detail = match fleet_run_detail_json(&manager, run, &ledger_state) {
            Ok(detail) => detail,
            Err(err) => return Ok(Err(err)),
        };
        Ok::<_, anyhow::Error>(Ok((report, run.clone(), detail)))
    })
    .await
    .map_err(|error| ApiError::internal(format!("Fleet run creation task failed: {error}")))??;
    ensure_fleet_coordinator(&state, &run).await?;
    Ok((
        StatusCode::CREATED,
        Json(json!({
            "execution": "awaiting_start",
            "run": detail,
            "warnings": report.warnings,
        })),
    ))
}

async fn require_fleet_coordinator_in_workspace(
    state: &RuntimeApiState,
    id: &str,
) -> Result<ThreadRecord, ApiError> {
    let thread = state
        .runtime_threads
        .get_thread(id)
        .await
        .map_err(map_thread_err)?;
    if thread.archived || thread.workspace != state.workspace {
        return Err(ApiError::bad_request(
            "The coordinator must be an active thread in the Fleet workspace",
        ));
    }
    Ok(thread)
}

async fn ensure_fleet_coordinator(state: &RuntimeApiState, run: &FleetRun) -> Result<(), ApiError> {
    let Some(id) = run.coordinator_thread_id.as_deref() else {
        return Ok(());
    };
    if id != FleetManager::reserved_coordinator_thread_id(&state.workspace, &run.id) {
        require_fleet_coordinator_in_workspace(state, id).await?;
        return Ok(());
    }
    let operation = format!("fleet-coordinator-{id}");
    let pending = |error| {
        ApiError::internal(format!(
            "Fleet run {} has a pending coordinator: {error}",
            run.id.0
        ))
        .with_code("fleet_coordinator_pending")
    };
    let resumed = state
        .runtime_threads
        .recover_reserved_thread_create(&operation, id)
        .await
        .map_err(pending)?;
    let thread = if let Some(thread) = resumed {
        thread
    } else {
        refresh_local_default_catalog(state, None, None, None).await;
        state
            .runtime_threads
            .create_thread_with_reserved_id(
                CreateThreadRequest {
                    operation_key: Some(operation),
                    workspace: Some(state.workspace.clone()),
                    mode: Some("agent".into()),
                    allow_shell: Some(false),
                    origin: Some(codewhale_engine::runtime_threads::ThreadOrigin::FleetCoordinator),
                    run_id: Some(run.id.0.clone()),
                    ..Default::default()
                },
                state.config_path.as_deref(),
                state.config_profile.as_deref(),
                Some(id.to_owned()),
            )
            .await
            .map_err(pending)?
    };
    if thread.id != id || thread.archived || thread.workspace != state.workspace {
        return Err(ApiError::conflict("Fleet coordinator identity changed"));
    }
    Ok(())
}

fn prepare_managed_fleet_run(
    request: CreateFleetRunRequest,
) -> Result<(FleetTaskSpecDocument, ManagedFleetRunDescriptor, usize), ApiError> {
    if request.security_policy.is_some() {
        return Err(ApiError::not_implemented(
            "Managed Fleet security_policy overrides are not executable yet; use named roles and bounded task workspace/tool scopes",
        ));
    }
    if !request.worker_specs.is_empty() {
        return Err(ApiError::not_implemented(
            "Managed Fleet custom worker_specs are not available yet; local Runtime worker IDs are generated per run so worker controls cannot collide across Fleets",
        ));
    }
    if request.roles.is_empty() {
        return Err(ApiError::bad_request(
            "roles must declare at least one named Fleet role",
        ));
    }
    if request.roles.len() > 128 {
        return Err(ApiError::bad_request(
            "roles cannot contain more than 128 entries",
        ));
    }
    if request.workflow.tasks.len() > 64 {
        return Err(ApiError::bad_request(
            "workflow.tasks cannot contain more than 64 entries",
        ));
    }
    let workflow_id = managed_fleet_token("workflow.id", &request.workflow.id)?;
    let workflow_kind = request.workflow.kind;
    let name = request
        .name
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .unwrap_or(workflow_id.as_str())
        .to_string();
    if name.len() > 256 || name.chars().any(char::is_control) {
        return Err(ApiError::bad_request(
            "name must be one printable line no longer than 256 bytes",
        ));
    }

    let mut roles = BTreeMap::new();
    for role in request.roles {
        let normalized = canonical_public_role_name(&managed_fleet_token("role.name", &role.name)?);
        let agent_profile = role
            .agent_profile
            .as_deref()
            .map(|profile| {
                if codewhale_engine::saved_whales::fleet_selector_identity(profile).is_some() {
                    Ok(profile.to_owned())
                } else {
                    managed_fleet_token("role.agent_profile", profile)
                }
            })
            .transpose()?;
        let expected_revision = role
            .expected_revision
            .as_deref()
            .map(|rev| managed_fleet_token("role.expected_revision", rev))
            .transpose()?;
        if expected_revision.is_some()
            && !agent_profile
                .as_deref()
                .is_some_and(|profile| profile.trim_start().starts_with("whale:"))
        {
            return Err(ApiError::bad_request(format!(
                "Fleet role '{normalized}' sets expected_revision without a saved whale agent_profile"
            )));
        }
        if roles
            .insert(normalized.clone(), (agent_profile, expected_revision))
            .is_some()
        {
            return Err(ApiError::bad_request(format!(
                "duplicate Fleet role '{normalized}'"
            )));
        }
    }

    let mut tasks = request.workflow.tasks;
    let mut used_roles = BTreeSet::new();
    for task in &mut tasks {
        let worker = task.worker.as_mut().ok_or_else(|| {
            ApiError::bad_request(format!(
                "Fleet task '{}' must select one named role through worker.role",
                task.id
            ))
        })?;
        let role = worker.role.as_deref().ok_or_else(|| {
            ApiError::bad_request(format!(
                "Fleet task '{}' must select one named role through worker.role",
                task.id
            ))
        })?;
        let role = canonical_public_role_name(&managed_fleet_token("task.worker.role", role)?);
        let (declared_profile, declared_revision) = roles.get(&role).ok_or_else(|| {
            ApiError::bad_request(format!(
                "Fleet task '{}' references undeclared role '{role}'",
                task.id
            ))
        })?;
        if let Some(profile) = declared_profile {
            match worker.agent_profile.as_deref() {
                Some(task_profile) if task_profile != profile => {
                    return Err(ApiError::bad_request(format!(
                        "Fleet task '{}' overrides role '{role}' agent_profile '{profile}' with '{task_profile}'",
                        task.id
                    )));
                }
                None => worker.agent_profile = Some(profile.clone()),
                Some(_) => {}
            }
        }
        if let Some(task_revision) = worker.expected_revision.as_deref() {
            worker.expected_revision = Some(managed_fleet_token(
                "task.worker.expected_revision",
                task_revision,
            )?);
        }
        if let Some(role_revision) = declared_revision {
            match worker.expected_revision.as_deref() {
                Some(task_revision) if task_revision != role_revision => {
                    return Err(ApiError::bad_request(format!(
                        "Fleet task '{}' overrides role '{role}' expected_revision '{role_revision}' with '{task_revision}'",
                        task.id
                    )));
                }
                None => worker.expected_revision = Some(role_revision.clone()),
                Some(_) => {}
            }
        }
        if worker.expected_revision.is_some()
            && !worker
                .agent_profile
                .as_deref()
                .is_some_and(|profile| profile.trim_start().starts_with("whale:"))
        {
            return Err(ApiError::bad_request(format!(
                "Fleet task '{}' sets worker.expected_revision without a saved whale agent_profile",
                task.id
            )));
        }
        worker.role = Some(role.clone());
        used_roles.insert(role);
    }
    let unused_roles = roles
        .keys()
        .filter(|role| !used_roles.contains(*role))
        .cloned()
        .collect::<Vec<_>>();
    if !unused_roles.is_empty() {
        return Err(ApiError::bad_request(format!(
            "Every declared Fleet role must own a Workflow task; unused roles: {}",
            unused_roles.join(", ")
        )));
    }
    reject_parallel_write_collisions(&tasks)?;

    let default_workers = roles.len().min(tasks.len()).max(1);
    let max_workers = request.max_workers.unwrap_or(default_workers);
    if !(1..=128).contains(&max_workers) {
        return Err(ApiError::bad_request(
            "max_workers must be between 1 and 128",
        ));
    }
    let role_names = roles.into_keys().collect::<Vec<_>>();
    Ok((
        FleetTaskSpecDocument {
            name: Some(name),
            labels: request.labels,
            security_policy: None,
            workers: Vec::new(),
            tasks,
            usage_ceiling: request.usage_ceiling,
        },
        ManagedFleetRunDescriptor {
            coordinator_thread_id: request.coordinator_thread_id,
            target: Some(request.target),
            workflow: Some(FleetWorkflowDescriptor {
                id: workflow_id,
                kind: workflow_kind,
            }),
            roles: role_names,
        },
        max_workers,
    ))
}

fn managed_fleet_token(field: &str, value: &str) -> Result<String, ApiError> {
    let value = value.trim();
    if value.is_empty()
        || value.len() > 128
        || !value
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.'))
    {
        return Err(ApiError::bad_request(format!(
            "{field} must be a simple ASCII token no longer than 128 bytes"
        )));
    }
    Ok(value.to_string())
}

pub(super) fn reject_parallel_write_collisions(tasks: &[FleetTaskSpec]) -> Result<(), ApiError> {
    let mut claims = Vec::new();
    for task in tasks {
        let write_roots = fleet_write_roots(task).map_err(|error| {
            ApiError::bad_request(format!(
                "Fleet task '{}' has an invalid write scope: {error}",
                task.id
            ))
        })?;
        for normalized in write_roots {
            claims.push((task.id.as_str(), normalized));
        }
    }
    claims.sort_unstable_by(|(_, left), (_, right)| {
        (left.as_str() != ".")
            .cmp(&(right.as_str() != "."))
            .then_with(|| left.split('/').cmp(right.split('/')))
    });
    let mut covering: Option<(&str, &str)> = None;
    for (owner, path) in &claims {
        if let Some((existing_owner, existing)) = covering
            && managed_paths_overlap(existing, path)
        {
            if existing_owner != *owner {
                return Err(ApiError::bad_request(format!(
                    "Parallel Workflow write scope collision: tasks '{existing_owner}' and '{owner}' both claim overlapping paths"
                )));
            }
        } else {
            covering = Some((*owner, path.as_str()));
        }
    }
    Ok(())
}

fn managed_paths_overlap(left: &str, right: &str) -> bool {
    // `normalize_fleet_relative_path` collapses the workspace root to ".", so
    // a task claiming the whole tree presents as "." rather than as a textual
    // prefix of its siblings. String containment alone never matched it, and
    // two workers could be admitted to write the same tree in parallel.
    if left == "." || right == "." {
        return true;
    }
    left == right
        || left
            .strip_prefix(right)
            .is_some_and(|suffix| suffix.starts_with('/'))
        || right
            .strip_prefix(left)
            .is_some_and(|suffix| suffix.starts_with('/'))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct FleetBuildRequest {
    expected_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct CompareFleetBuilds {
    before: String,
    after: String,
}

pub(super) async fn list_fleet_builds(
    State(state): State<RuntimeApiState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path(run_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    if !peer.ip().is_loopback() {
        return Err(ApiError::forbidden("Fleet history is local only"));
    }
    require_fleet_trust(&state).await?;
    let builds = crate::fleet_preview::list_builds(state.workspace.clone(), Some(run_id))
        .await
        .map_err(|err| ApiError::conflict(format!("{err:#}")))?;
    Ok(Json(json!({"builds":builds})))
}

pub(super) async fn compare_fleet_builds(
    State(state): State<RuntimeApiState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path(run_id): Path<String>,
    Json(request): Json<CompareFleetBuilds>,
) -> Result<Json<crate::fleet_preview::BuildComparison>, ApiError> {
    if !peer.ip().is_loopback() {
        return Err(ApiError::forbidden("Fleet history is local only"));
    }
    require_fleet_trust(&state).await?;
    let comparison = crate::fleet_preview::compare_builds(
        state.workspace.clone(),
        request.before,
        request.after,
    )
    .await
    .map_err(|err| ApiError::conflict(format!("{err:#}")))?;
    if comparison.before.run_id != run_id || comparison.after.run_id != run_id {
        return Err(ApiError::conflict("Choose two builds from this mission"));
    }
    Ok(Json(comparison))
}

pub(super) async fn restore_fleet_build(
    State(state): State<RuntimeApiState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path(run_id): Path<String>,
    Json(request): Json<FleetBuildRequest>,
) -> Result<Json<crate::fleet_preview::Preview>, ApiError> {
    if !peer.ip().is_loopback() {
        return Err(ApiError::forbidden("Fleet history is local only"));
    }
    require_fleet_trust(&state).await?;
    let id = request
        .expected_id
        .ok_or_else(|| ApiError::bad_request("Enter a full build ID"))?;
    crate::fleet_preview::restore_for_run(state.workspace.clone(), id, Some(run_id))
        .await
        .map(Json)
        .map_err(|err| ApiError::conflict(format!("{err:#}")))
}

pub(super) async fn build_fleet_run(
    State(state): State<RuntimeApiState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path(run_id): Path<String>,
    Json(request): Json<FleetBuildRequest>,
) -> Result<Json<crate::fleet_preview::Preview>, ApiError> {
    if !peer.ip().is_loopback() {
        return Err(ApiError::forbidden("Fleet preview is local only"));
    }
    require_fleet_trust(&state).await?;
    let serve = request.expected_id.is_some();
    crate::fleet_preview::prepare(state.workspace.clone(), run_id, request.expected_id, serve)
        .await
        .map(Json)
        .map_err(|err| ApiError::conflict(format!("{err:#}")))
}

pub(super) async fn start_fleet_run(
    State(state): State<RuntimeApiState>,
    Path(run_id): Path<String>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    require_fleet_trust(&state).await?;
    let open_state = state.clone();
    let (manager, durable) = tokio::task::spawn_blocking(move || {
        let manager = open_fleet_manager(&open_state)?;
        let durable = manager.rebuild_state().map_err(|error| {
            ApiError::internal(format!("Failed to rebuild Fleet state: {error}"))
        })?;
        Ok::<_, ApiError>((manager, durable))
    })
    .await
    .map_err(|error| ApiError::internal(format!("Fleet run start task failed: {error}")))??;
    let run = durable
        .runs
        .get(&run_id)
        .ok_or_else(|| ApiError::not_found(format!("Fleet run '{run_id}' not found")))?;
    match run.target {
        Some(FleetRuntimeTarget::ThisComputer) => {}
        Some(target) => {
            return Err(ApiError::not_implemented(format!(
                "Fleet target {target:?} is not available in this local Runtime"
            )));
        }
        None => {
            return Err(ApiError::bad_request(
                "Fleet run has no explicit Runtime target and cannot be started through the managed API",
            ));
        }
    }
    if run.workflow.is_none() || run.roles.is_empty() {
        return Err(ApiError::bad_request(
            "Fleet run has no managed Workflow/role descriptor and cannot be started through the managed API",
        ));
    }
    ensure_fleet_coordinator(&state, run).await?;
    let run_id = FleetRunId::from(run_id);
    let activation_manager = manager.clone();
    let activation_run = run_id.clone();
    let report = codewhale_runtime::runtime_control::owner_work(move || {
        activation_manager.activate_run(&activation_run)
    })
    .await
    .map_err(|error| {
        let message = format!("Failed to start Fleet run '{}': {error}", run_id.0);
        if message.contains("already terminal") {
            ApiError::conflict(message)
        } else {
            ApiError::bad_request(message)
        }
    })?;
    let coordinator_thread_id = run.coordinator_thread_id.clone();
    let max_workers = durable
        .runs
        .get(&run_id.0)
        .and_then(|run| run.max_workers)
        .unwrap_or_else(|| report.worker_ids.len().max(1));
    let workspace = state.workspace.clone();
    let codewhale_binary = state.fleet_codewhale_binary.clone();
    let sessions_dir = state.sessions_dir.clone();
    let runtime_threads = state.runtime_threads.clone();
    let execution_run_id = run_id.clone();
    let workspace_scope = state.workspace_scope.clone();
    tokio::spawn(async move {
        let _workspace_scope = workspace_scope;
        let subprocess = FleetExecutor::new(&workspace).with_sessions_dir(sessions_dir);
        let executor = NativeFleetExecutor::new(
            &workspace,
            runtime_threads,
            coordinator_thread_id,
            subprocess,
        );
        if let Err(error) = manager
            .run_to_completion_with_launcher(
                &execution_run_id,
                max_workers,
                executor,
                &codewhale_binary,
                None,
                Duration::from_millis(250),
            )
            .await
        {
            tracing::error!(
                run_id = %execution_run_id.0,
                error = %error,
                "Runtime API Fleet manager exited with an error"
            );
        }
    });
    Ok((
        StatusCode::ACCEPTED,
        Json(json!({
            "action": "start",
            "execution": "scheduled",
            "run_id": run_id.0,
            "target": "this_computer",
            "leased": report.leased,
            "queued": report.queued,
            "worker_ids": report.worker_ids,
        })),
    ))
}

pub(super) async fn replay_fleet_events(
    State(state): State<RuntimeApiState>,
    Path(run_id): Path<String>,
    Query(query): Query<FleetEventsQuery>,
) -> Result<Json<FleetEventReplay>, ApiError> {
    let (after, limit) = validate_fleet_events_query(query)?;
    let replay = load_fleet_event_replay(state, FleetRunId::from(run_id), after, limit)
        .await
        .map_err(map_fleet_replay_error)?;
    Ok(Json(replay))
}

pub(super) async fn stream_fleet_events(
    State(state): State<RuntimeApiState>,
    Path(run_id): Path<String>,
    Query(query): Query<FleetEventsQuery>,
) -> Result<Sse<impl futures_util::Stream<Item = Result<SseEvent, Infallible>>>, ApiError> {
    let (after, limit) = validate_fleet_events_query(query)?;
    let run_id = FleetRunId::from(run_id);
    // Subscribe before the initial load so no append between the load and the
    // first wait is missed for longer than the fallback poll (#6211 R7b).
    let appends = subscribe_fleet_ledger_appends(&fleet_ledger_path(&state.workspace));
    let wake = Box::pin(appends.clone().notified_owned());
    let (initial, tail) = load_fleet_event_replay_incremental(
        state.clone(),
        FleetEventReplayTail::default(),
        run_id.clone(),
        after.clone(),
        limit,
    )
    .await
    .map_err(map_fleet_replay_error)?;
    let event_stream = replay_live_fleet_events_with_tail(
        state, run_id, after, limit, initial, tail, appends, wake,
    );
    Ok(Sse::new(event_stream).keep_alive(
        KeepAlive::new()
            .interval(Duration::from_secs(15))
            .text("keepalive"),
    ))
}

/// Fallback re-poll when no ledger-append wake arrives. Wakes cover every
/// in-process append; the fallback heals missed wakes, out-of-process
/// writers, and ledger compaction, which replaces rather than appends.
pub(super) const FLEET_SSE_FALLBACK_POLL: Duration = Duration::from_secs(5);

#[cfg(test)]
pub(super) fn replay_live_fleet_events(
    state: RuntimeApiState,
    run_id: FleetRunId,
    after: Option<String>,
    limit: usize,
    initial: FleetEventReplay,
    appends: std::sync::Arc<tokio::sync::Notify>,
    wake: std::pin::Pin<Box<tokio::sync::futures::OwnedNotified>>,
) -> impl futures_util::Stream<Item = Result<SseEvent, Infallible>> {
    replay_live_fleet_events_with_tail(
        state,
        run_id,
        after,
        limit,
        initial,
        FleetEventReplayTail::default(),
        appends,
        wake,
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) fn replay_live_fleet_events_with_tail(
    state: RuntimeApiState,
    run_id: FleetRunId,
    mut after: Option<String>,
    limit: usize,
    initial: FleetEventReplay,
    tail: FleetEventReplayTail,
    appends: std::sync::Arc<tokio::sync::Notify>,
    mut wake: std::pin::Pin<Box<tokio::sync::futures::OwnedNotified>>,
) -> impl futures_util::Stream<Item = Result<SseEvent, Infallible>> {
    stream! {
        let mut page = initial;
        let mut tail = Some(tail);
        loop {
            if page.history_truncated {
                yield Ok(sse_json(
                    "fleet.replay.truncated",
                    json!({
                        "run_id": run_id.0.clone(),
                        "reload_projection": true,
                    }),
                ));
            }
            for event in page.events {
                after = Some(event.cursor.clone());
                yield Ok(fleet_sse_event(&event));
            }
            if !page.has_more {
                tokio::select! {
                    _ = &mut wake => {}
                    _ = tokio::time::sleep(FLEET_SSE_FALLBACK_POLL) => {}
                }
            }
            // Register interest before each read so an append racing it
            // still wakes the next wait (#6211 R7b).
            wake = Box::pin(appends.clone().notified_owned());
            let current_tail = tail.take().unwrap_or_default();
            match load_fleet_event_replay_incremental(
                state.clone(),
                current_tail,
                run_id.clone(),
                after.clone(),
                limit,
            )
            .await
            {
                Ok((next, next_tail)) => {
                    page = next;
                    tail = Some(next_tail);
                }
                Err(FleetEventReplayError::CursorUnavailable { .. }) => {
                    yield Ok(sse_json(
                        "fleet.replay.cursor_unavailable",
                        json!({
                            "run_id": run_id.0.clone(),
                            "reload_projection": true,
                        }),
                    ));
                    return;
                }
                Err(error) => {
                    tracing::warn!(
                        run_id = %run_id.0,
                        error = %error,
                        "Fleet event stream stopped while reading durable history"
                    );
                    yield Ok(sse_json(
                        "fleet.stream.error",
                        json!({ "retryable": true }),
                    ));
                    return;
                }
            }
        }
    }
}

pub(super) async fn load_fleet_event_replay(
    state: RuntimeApiState,
    run_id: FleetRunId,
    after: Option<String>,
    limit: usize,
) -> std::result::Result<FleetEventReplay, FleetEventReplayError> {
    tokio::task::spawn_blocking(move || {
        let manager =
            open_fleet_manager(&state).map_err(|error| FleetEventReplayError::Storage {
                message: error.message,
            })?;
        manager.replay_events(&run_id, after.as_deref(), limit)
    })
    .await
    .map_err(|error| FleetEventReplayError::Storage {
        message: format!("Fleet replay worker failed: {error}"),
    })?
}

pub(super) async fn load_fleet_event_replay_incremental(
    state: RuntimeApiState,
    mut tail: FleetEventReplayTail,
    run_id: FleetRunId,
    after: Option<String>,
    limit: usize,
) -> std::result::Result<(FleetEventReplay, FleetEventReplayTail), FleetEventReplayError> {
    let workspace = state.workspace.clone();
    tokio::task::spawn_blocking(move || {
        let ledger =
            FleetLedger::open(&workspace).map_err(|error| FleetEventReplayError::Storage {
                message: format!("Failed to open Fleet ledger: {error}"),
            })?;
        let replay =
            ledger.replay_events_incremental(&mut tail, &run_id, after.as_deref(), limit)?;
        Ok((replay, tail))
    })
    .await
    .map_err(|error| FleetEventReplayError::Storage {
        message: format!("Fleet replay worker failed: {error}"),
    })?
}

fn validate_fleet_events_query(
    query: FleetEventsQuery,
) -> Result<(Option<String>, usize), ApiError> {
    let after = query
        .after
        .map(|cursor| cursor.trim().to_string())
        .filter(|cursor| !cursor.is_empty());
    if after.as_deref().is_some_and(|cursor| {
        cursor.len() > 96
            || !cursor.starts_with("fev1_")
            || !cursor
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
    }) {
        return Err(ApiError::bad_request(
            "after is not a valid Fleet event cursor",
        ));
    }
    let limit = query.limit.unwrap_or(DEFAULT_FLEET_EVENT_REPLAY_LIMIT);
    if !(1..=MAX_FLEET_EVENT_REPLAY_LIMIT).contains(&limit) {
        return Err(ApiError::bad_request(format!(
            "limit must be between 1 and {MAX_FLEET_EVENT_REPLAY_LIMIT}"
        )));
    }
    Ok((after, limit))
}

fn map_fleet_replay_error(error: FleetEventReplayError) -> ApiError {
    let message = error.to_string();
    match error {
        FleetEventReplayError::UnknownRun { .. } => ApiError::not_found(message),
        FleetEventReplayError::CursorUnavailable { .. } => ApiError::conflict(message),
        FleetEventReplayError::Storage { .. } => ApiError::internal(message),
    }
}

fn fleet_sse_event(event: &FleetRuntimeEvent) -> SseEvent {
    let data = serde_json::to_string(event).unwrap_or_else(|_| "{}".to_string());
    SseEvent::default()
        .id(event.cursor.clone())
        .event(event.event.clone())
        .data(data)
}

pub(super) async fn list_fleet_runs(
    State(state): State<RuntimeApiState>,
) -> Result<Json<Value>, ApiError> {
    let response = tokio::task::spawn_blocking(move || {
        if !codewhale_engine::fleet::ledger::fleet_ledger_path(&state.workspace)
            .try_exists()
            .map_err(|error| {
                ApiError::internal(format!("Failed to inspect Fleet ledger: {error}"))
            })?
        {
            return Ok(json!({
                "status": fleet_status_json(&FleetStatusSnapshot::default()),
                "runs": [],
            }));
        }
        let manager = open_fleet_manager(&state)?;
        let ledger_state = manager
            .rebuild_state()
            .map_err(|err| ApiError::internal(format!("Failed to rebuild Fleet state: {err}")))?;
        let runs: Vec<_> = ledger_state
            .runs
            .values()
            .map(|run| fleet_run_summary_json(&manager, run, &ledger_state))
            .collect::<Result<Vec<_>, _>>()?;
        let status = manager
            .status()
            .map_err(|err| ApiError::internal(format!("Failed to read Fleet status: {err}")))?;
        Ok::<_, ApiError>(json!({
            "status": fleet_status_json(&status),
            "runs": runs,
        }))
    })
    .await
    .map_err(|error| ApiError::internal(format!("Fleet run listing task failed: {error}")))??;
    Ok(Json(response))
}

pub(super) async fn get_fleet_run(
    State(state): State<RuntimeApiState>,
    Path(run_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let detail = tokio::task::spawn_blocking(move || {
        let ledger_state = inspect_fleet_state(&state)?;
        let run = ledger_state
            .runs
            .get(&run_id)
            .ok_or_else(|| ApiError::not_found(format!("Fleet run '{run_id}' not found")))?;
        let manager = open_fleet_manager(&state)?;
        fleet_run_detail_json(&manager, run, &ledger_state)
    })
    .await
    .map_err(|error| ApiError::internal(format!("Fleet run read task failed: {error}")))??;
    Ok(Json(detail))
}

pub(super) async fn get_fleet_run_membership(
    State(state): State<RuntimeApiState>,
    Path(run_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    tokio::task::spawn_blocking(move || {
        let ledger = inspect_fleet_state(&state)?;
        let threads = state
            .runtime_threads
            .read_active_thread_records()
            .map_err(map_thread_err)?;
        let run = ledger
            .runs
            .get(&run_id)
            .ok_or_else(|| ApiError::not_found(format!("Fleet run '{run_id}' not found")))?;
        let sessions = codewhale_engine::session_manager::SessionManager::open_read_only(
            state.sessions_dir.clone(),
        )
        .map_err(|error| ApiError::internal(error.to_string()))?;
        Ok(Json(fleet_run_membership(
            run,
            &ledger,
            &threads,
            sessions.as_ref(),
            &state,
        )))
    })
    .await
    .map_err(|error| ApiError::internal(error.to_string()))?
}

pub(super) async fn list_thread_fleet_runs(
    State(state): State<RuntimeApiState>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    tokio::task::spawn_blocking(move || {
        let thread = state
            .runtime_threads
            .read_thread_record(&id)
            .map_err(map_thread_err)?;
        let ledger = inspect_fleet_state(&state)?;
        let sessions = codewhale_engine::session_manager::SessionManager::open_read_only(
            state.sessions_dir.clone(),
        )
        .map_err(|error| ApiError::internal(error.to_string()))?;
        let mut runs: Vec<_> = ledger
            .runs
            .values()
            .filter(|run| {
                fleet_run_has_thread(&state, run, &ledger, sessions.as_ref(), &id, &thread)
            })
            .map(|run| run.id.0.as_str())
            .collect();
        runs.sort_unstable();
        Ok(Json(json!({"thread_id": id, "run_ids": runs})))
    })
    .await
    .map_err(|error| ApiError::internal(error.to_string()))?
}

#[derive(Deserialize)]
pub(super) struct MissionMailQuery {
    #[serde(default)]
    after: u64,
    limit: Option<usize>,
}

#[derive(Serialize)]
pub(super) struct MissionMailPage {
    run_id: String,
    events: Vec<MissionMailEvent>,
    next_after: u64,
    has_more: bool,
}

impl MissionMailQuery {
    fn limits(self, headers: Option<&HeaderMap>) -> Result<(u64, usize), ApiError> {
        let after = match headers.and_then(|headers| headers.get("last-event-id")) {
            Some(value) => value
                .to_str()
                .ok()
                .and_then(|value| value.parse::<u64>().ok())
                .ok_or_else(|| ApiError::bad_request("Invalid mission mail event cursor"))?,
            None => self.after,
        };
        let limit = self.limit.unwrap_or(50);
        if after > i64::MAX as u64 || !(1..=100).contains(&limit) {
            return Err(ApiError::bad_request(
                "Invalid mission mail cursor or limit",
            ));
        }
        Ok((after, limit))
    }
}

async fn validate_mission_mail_run(state: RuntimeApiState, run_id: String) -> Result<(), ApiError> {
    tokio::task::spawn_blocking(move || {
        if !inspect_fleet_state(&state)?.runs.contains_key(&run_id) {
            return Err(ApiError::not_found(format!(
                "Fleet run '{run_id}' not found"
            )));
        }
        Ok(())
    })
    .await
    .map_err(|error| ApiError::internal(error.to_string()))?
}

async fn read_mission_mail_page(
    state: &RuntimeApiState,
    run_id: &str,
    after: u64,
    limit: usize,
) -> Result<MissionMailPage, ApiError> {
    let mut events = state
        .runtime_threads
        .mission_agent_mail_events(state.workspace.clone(), run_id.to_owned(), after, limit + 1)
        .await
        .map_err(|error| ApiError::internal(error.to_string()))?;
    let has_more = events.len() > limit;
    events.truncate(limit);
    Ok(MissionMailPage {
        run_id: run_id.to_owned(),
        next_after: events.last().map_or(after, |event| event.sequence),
        events,
        has_more,
    })
}

pub(super) async fn list_mission_mail(
    State(state): State<RuntimeApiState>,
    Path(run_id): Path<String>,
    Query(query): Query<MissionMailQuery>,
) -> Result<Json<MissionMailPage>, ApiError> {
    let (after, limit) = query.limits(None)?;
    validate_mission_mail_run(state.clone(), run_id.clone()).await?;
    read_mission_mail_page(&state, &run_id, after, limit)
        .await
        .map(Json)
}

pub(super) async fn stream_mission_mail(
    State(state): State<RuntimeApiState>,
    Path(run_id): Path<String>,
    headers: HeaderMap,
    Query(query): Query<MissionMailQuery>,
) -> Result<Sse<impl futures_util::Stream<Item = Result<SseEvent, Infallible>>>, ApiError> {
    let (after, limit) = query.limits(Some(&headers))?;
    validate_mission_mail_run(state.clone(), run_id.clone()).await?;
    let events = stream! {
        let updates = state.runtime_threads.mission_agent_mail_updates();
        let mut after = after;
        loop {
            let updated = updates.notified();
            let page = match read_mission_mail_page(&state, &run_id, after, limit).await {
                Ok(page) => page,
                Err(error) => {
                    tracing::warn!(message = %error.message, "Mission Agent Mail stream read failed");
                    yield Ok(sse_json("fleet.mail.error", json!({"retryable": true})));
                    return;
                }
            };
            after = page.next_after;
            for event in page.events {
                yield Ok(sse_json("fleet.mail", json!(event)).id(event.sequence.to_string()));
            }
            if !page.has_more {
                tokio::select! {
                    _ = updated => {}
                    _ = tokio::time::sleep(FLEET_SSE_FALLBACK_POLL) => {}
                }
            }
        }
    };
    Ok(Sse::new(events).keep_alive(KeepAlive::new().interval(Duration::from_secs(15))))
}

pub(super) async fn post_mission_mail(
    State(state): State<RuntimeApiState>,
    Path(run_id): Path<String>,
    Json(request): Json<AgentMailSendRequest>,
) -> Result<(StatusCode, Json<AgentMailSendResponse>), ApiError> {
    require_fleet_trust(&state).await?;
    request
        .validate()
        .map_err(|error| ApiError::bad_request(error.to_string()))?;
    let source_id = request.source_thread_id.clone();
    let destination_id = request.destination_thread_id.clone();
    let admission_state = state.clone();
    let admission_run = run_id.clone();
    let (source, destination) = tokio::task::spawn_blocking(move || {
        let state = admission_state;
        let ledger = inspect_fleet_state(&state)?;
        let run = ledger
            .runs
            .get(&admission_run)
            .ok_or_else(|| ApiError::not_found(format!("Fleet run '{admission_run}' not found")))?;
        let sessions = codewhale_engine::session_manager::SessionManager::open_read_only(
            state.sessions_dir.clone(),
        )
        .map_err(|error| ApiError::internal(error.to_string()))?;
        let member = |id: &str| -> Result<ThreadRecord, ApiError> {
            let thread = state
                .runtime_threads
                .read_thread_record(id)
                .map_err(map_thread_err)?;
            if !fleet_run_has_thread(&state, run, &ledger, sessions.as_ref(), id, &thread) {
                return Err(ApiError::forbidden(
                    "Agent Mail address is outside this Fleet run",
                ));
            }
            Ok(thread)
        };
        Ok::<_, ApiError>((member(&source_id)?, member(&destination_id)?))
    })
    .await
    .map_err(|error| ApiError::internal(error.to_string()))??;
    let response = state
        .runtime_threads
        .queue_mission_agent_mail(&state.workspace, &run_id, &source, &destination, request)
        .await
        .map_err(|error| {
            let message = error.to_string();
            if message == "Agent Mail review request already has a reply"
                || message == "Agent Mail review request is closed or expired"
            {
                ApiError::conflict(message)
            } else {
                map_agent_mail_err(error)
            }
        })?;
    finish_agent_mail_send(&state, response).await
}

fn inspect_fleet_state(state: &RuntimeApiState) -> Result<FleetLedgerState, ApiError> {
    codewhale_engine::fleet::ledger::FleetLedger::inspect_existing_state(&state.workspace)
        .map_err(|error| ApiError::internal(error.to_string()))
}

pub(super) fn fleet_thread_is_addressable(requested_id: &str, thread: &ThreadRecord) -> bool {
    !thread.archived && thread.id == requested_id
}

fn fleet_run_has_thread(
    state: &RuntimeApiState,
    run: &FleetRun,
    ledger: &FleetLedgerState,
    sessions: Option<&codewhale_engine::session_manager::SessionManager>,
    requested_id: &str,
    thread: &ThreadRecord,
) -> bool {
    if !fleet_thread_is_addressable(requested_id, thread) {
        return false;
    }
    if run.coordinator_thread_id.as_deref() == Some(thread.id.as_str())
        && thread.workspace == state.workspace
    {
        return true;
    }
    let is_reserved = |worker: &str| {
        FleetManager::reserved_worker_thread_id(&state.workspace, &run.id, worker) == thread.id
    };
    let task_prefix = format!("{}:", run.id.0);
    let reserved_worker = run.worker_specs.iter().any(|spec| is_reserved(&spec.id))
        || ledger
            .tasks
            .range(task_prefix.clone()..)
            .take_while(|(key, _)| key.starts_with(&task_prefix))
            .any(|(_, task)| {
                task.entry.run_id == run.id && task.leased_to.as_deref().is_some_and(is_reserved)
            });
    if reserved_worker
        && (thread.workspace == state.workspace
            || workspace::canonical_workspace(&state.workspace)
                .ok()
                .zip(workspace::canonical_workspace(&thread.workspace).ok())
                .is_some_and(|(root, workspace)| workspace.starts_with(root)))
    {
        return true;
    }
    thread.session_id.as_deref().is_some_and(|session_id| {
        run.task_specs.iter().any(|task| {
            fleet_worker_receipt(run, ledger, task)
                .and_then(|receipt| receipt.saved_session_id.as_deref())
                == Some(session_id)
                && fleet_worker_session(state, sessions, task, session_id, true)
                    .and_then(|(_, holder)| holder)
                    .as_deref()
                    == Some(thread.id.as_str())
        })
    })
}

fn fleet_worker_receipt<'a>(
    run: &FleetRun,
    ledger: &'a FleetLedgerState,
    task: &codewhale_protocol::fleet::FleetTaskSpec,
) -> Option<&'a codewhale_protocol::fleet::FleetReceipt> {
    ledger.task_result(&run.id, &task.id)
}

fn fleet_worker_session<'a>(
    state: &RuntimeApiState,
    sessions: Option<&codewhale_engine::session_manager::SessionManager>,
    task: &codewhale_protocol::fleet::FleetTaskSpec,
    session_id: &'a str,
    check_holder: bool,
) -> Option<(&'a str, Option<String>)> {
    let sessions = sessions?;
    let workspace =
        codewhale_engine::fleet::manager::resolve_task_cwd(&state.workspace, task).ok()?;
    let binding = state.runtime_threads.session_store_binding();
    let owns_session = |metadata: &codewhale_engine::session_manager::SessionMetadata| {
        metadata.workspace == workspace
            && metadata
                .runtime_store
                .as_ref()
                .is_none_or(|owner| owner == &binding)
    };
    let metadata = sessions.load_session_metadata_by_id(session_id).ok()?;
    if !owns_session(&metadata) {
        return None;
    }
    let thread_id = check_holder
        .then(|| {
            let snapshot = sessions
                .inspect_session_snapshot_bounded(
                    session_id,
                    codewhale_protocol::MAX_CANONICAL_HISTORY_BYTES,
                )
                .ok()?;
            if !owns_session(&snapshot.metadata) {
                return None;
            }
            state
                .runtime_threads
                .thread_holding_session_read_only(&snapshot)
                .map(|thread| thread.id)
        })
        .flatten();
    Some((session_id, thread_id))
}

fn fleet_run_membership(
    run: &FleetRun,
    ledger: &FleetLedgerState,
    threads: &[ThreadRecord],
    sessions: Option<&codewhale_engine::session_manager::SessionManager>,
    state: &RuntimeApiState,
) -> Value {
    let coordinator = run.coordinator_thread_id.as_ref().map(|id| {
        let thread = threads.iter().find(|thread| {
            thread.id == *id && !thread.archived && thread.workspace == state.workspace
        });
        json!({
            "assigned_thread_id": id,
            "thread_id": thread.map(|thread| thread.id.as_str()),
            "saved_session_id": thread.and_then(|thread| thread.session_id.as_deref()),
            "availability": if thread.is_some() { "thread" } else { "unavailable" }
        })
    });
    let workers = run.task_specs.iter().map(|task| {
        let key = format!("{}:{}", run.id.0, task.id);
        let receipt = fleet_worker_receipt(run, ledger, task);
        let task_state = ledger
            .tasks
            .get(&key)
            .filter(|state| state.entry.run_id == run.id);
        let attempt = task_state.map(|state| state.entry.attempts).unwrap_or(0);
        let worker_id = task_state
            .and_then(|state| state.leased_to.as_deref())
            .or_else(|| receipt.map(|receipt| receipt.worker_id.as_str()));
        let state_workspace_canon = state.workspace.canonicalize().ok();
        let native_thread = worker_id.and_then(|id| {
            let expected_id = FleetManager::reserved_worker_thread_id(&state.workspace, &run.id, id);
            threads.iter().find(|thread| {
                !thread.archived
                    && (thread.workspace == state.workspace
                        || state_workspace_canon
                            .as_ref()
                            .zip(thread.workspace.canonicalize().ok())
                            .is_some_and(|(s, w)| w == *s || w.starts_with(s)))
                    && ((run.coordinator_thread_id.is_some()
                        && thread.parent_thread_id.as_deref()
                            == run.coordinator_thread_id.as_deref()
                        && thread.parent_edge_kind
                            == Some(codewhale_engine::runtime_threads::ThreadEdgeKind::Coordinates)
                        && thread.task_id.as_deref() == Some(task.id.as_str()))
                        || thread.id == expected_id)
            })
        });
        let (saved_session_id, thread_id) = if let Some(thread) = native_thread {
            (
                thread.session_id.as_deref(),
                Some(thread.id.clone()),
            )
        } else {
            let address = receipt.and_then(|receipt| receipt.saved_session_id.as_deref()).and_then(|session_id| {
                let has_active_thread = threads.iter().any(|thread| thread.session_id.as_deref() == Some(session_id));
                fleet_worker_session(state, sessions, task, session_id, has_active_thread)
            });
            match address {
                Some((session_id, thread_id)) => (Some(session_id), thread_id),
                None => (None, None),
            }
        };
        let live_thread = native_thread.is_some();
        let view = worker_id
            .map(|id| codewhale_engine::fleet::manager::present_worker(ledger, id));
        let scope = task
            .workspace
            .as_ref()
            .map(|workspace| workspace.writable_paths.iter().take(8).map(|path| path.to_string_lossy().into_owned()).collect::<Vec<_>>())
            .unwrap_or_default();
        let title = if scope.is_empty() { task.name.clone() } else { format!("{} · {}", task.name, scope.join(", ")) };
        let lifecycle = match task_state.map(|state| state.status) {
            Some(FleetTaskLedgerStatus::Leased) => view.as_ref().map_or("starting", |view| view.lifecycle),
            Some(FleetTaskLedgerStatus::Completed) => "finished",
            Some(FleetTaskLedgerStatus::Failed) => "failed",
            Some(FleetTaskLedgerStatus::Cancelled) => "interrupted",
            Some(FleetTaskLedgerStatus::Enqueued) | None => "waiting",
        };
        let display_name = view.as_ref().map(|view| view.display_name.clone());
        let availability = if thread_id.is_some() { "thread" } else if saved_session_id.is_some() { "saved_session" } else { "unavailable" };
        json!({"task_id": task.id, "name": task.name, "worker_id": worker_id, "thread_id": thread_id, "saved_session_id": saved_session_id, "availability": availability, "attempt": attempt, "live_thread": live_thread, "title": title, "file_scope": scope, "display_name": display_name, "lifecycle": lifecycle})
    }).collect::<Vec<_>>();
    json!({"run_id": run.id.0, "coordinator": coordinator, "workers": workers})
}

pub(super) async fn list_fleet_run_workers(
    State(state): State<RuntimeApiState>,
    Path(run_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let response = tokio::task::spawn_blocking(move || {
        let ledger_state = inspect_fleet_state(&state)?;
        let run = ledger_state
            .runs
            .get(&run_id)
            .ok_or_else(|| ApiError::not_found(format!("Fleet run '{run_id}' not found")))?;
        let manager = open_fleet_manager(&state)?;
        let workers = run
            .worker_specs
            .iter()
            .map(|worker| {
                manager
                    .inspect_worker(&worker.id)
                    .map(|inspection| {
                        let mut value = fleet_worker_json(&inspection, Some(&ledger_state));
                        if value["run_id"].is_null() {
                            value["run_id"] = json!(run_id);
                        }
                        value
                    })
                    .map_err(|err| {
                        ApiError::internal(format!(
                            "Failed to inspect Fleet worker {}: {err}",
                            worker.id
                        ))
                    })
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok::<_, ApiError>(json!({
            "run_id": run_id,
            "workers": workers,
        }))
    })
    .await
    .map_err(|error| ApiError::internal(format!("Fleet worker listing task failed: {error}")))??;
    Ok(Json(response))
}

pub(super) async fn get_fleet_worker(
    State(state): State<RuntimeApiState>,
    Path(worker_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let response = tokio::task::spawn_blocking(move || {
        if !codewhale_engine::fleet::ledger::fleet_ledger_path(&state.workspace)
            .try_exists()
            .map_err(|error| {
                ApiError::internal(format!("Failed to inspect Fleet ledger: {error}"))
            })?
        {
            return Err(ApiError::not_found(format!(
                "Fleet worker '{worker_id}' not found"
            )));
        }
        let manager = open_fleet_manager(&state)?;
        let inspection = manager.inspect_worker(&worker_id).map_err(|err| {
            ApiError::not_found(format!("Fleet worker '{worker_id}' not found: {err}"))
        })?;
        let ledger_state = manager.rebuild_state().ok();
        Ok::<_, ApiError>(fleet_worker_json(&inspection, ledger_state.as_ref()))
    })
    .await
    .map_err(|error| ApiError::internal(format!("Fleet worker read task failed: {error}")))??;
    Ok(Json(response))
}

pub(super) fn fleet_interrupt_error(action: &str, worker_id: &str, err: anyhow::Error) -> ApiError {
    use codewhale_engine::fleet::manager::FleetControlError;

    let message = format!("Failed to {action} Fleet worker '{worker_id}': {err}");
    match err.downcast_ref::<FleetControlError>() {
        Some(FleetControlError::AssignmentChanged { .. }) => {
            ApiError::conflict(message).with_code("worker_assignment_changed")
        }
        Some(FleetControlError::NoActiveTask { .. } | FleetControlError::LeaseChanged { .. }) => {
            ApiError::conflict(message)
        }
        _ => ApiError::bad_request(message),
    }
}

pub(super) async fn interrupt_fleet_worker(
    State(state): State<RuntimeApiState>,
    Path(worker_id): Path<String>,
    body: Option<Json<FleetWorkerActionRequest>>,
) -> Result<Json<Value>, ApiError> {
    let expected = FleetWorkerActionRequest::expectation(body);
    let response = tokio::task::spawn_blocking(move || {
        let manager = open_fleet_manager(&state)?;
        let inspection = manager
            .interrupt_worker_expecting(&worker_id, &expected)
            .map_err(|err| fleet_interrupt_error("interrupt", &worker_id, err))?;
        let ledger_state = manager.rebuild_state().ok();
        Ok::<_, ApiError>(json!({
            "action": "interrupt",
            "worker": fleet_worker_json(&inspection, ledger_state.as_ref()),
        }))
    })
    .await
    .map_err(|error| {
        ApiError::internal(format!("Fleet worker interrupt task failed: {error}"))
    })??;
    Ok(Json(response))
}

pub(super) async fn stop_fleet_worker(
    State(state): State<RuntimeApiState>,
    Path(worker_id): Path<String>,
    body: Option<Json<FleetWorkerActionRequest>>,
) -> Result<Json<Value>, ApiError> {
    let expected = FleetWorkerActionRequest::expectation(body);
    let response = tokio::task::spawn_blocking(move || {
        let manager = open_fleet_manager(&state)?;
        let inspection = manager
            .interrupt_worker_expecting(&worker_id, &expected)
            .map_err(|err| fleet_interrupt_error("stop", &worker_id, err))?;
        let ledger_state = manager.rebuild_state().ok();
        Ok::<_, ApiError>(json!({
            "action": "stop",
            "worker": fleet_worker_json(&inspection, ledger_state.as_ref()),
        }))
    })
    .await
    .map_err(|error| ApiError::internal(format!("Fleet worker stop task failed: {error}")))??;
    Ok(Json(response))
}

async fn resolve_native_fleet_worker_thread(
    state: &RuntimeApiState,
    worker_id: &str,
    external_code: &'static str,
    external_message: &str,
) -> Result<codewhale_engine::runtime_threads::ThreadRecord, ApiError> {
    let manager = open_fleet_manager(state)?;
    let inspect_id = worker_id.to_string();
    let (inspection, ledger_state) = codewhale_runtime::runtime_control::owner_work(move || {
        let inspection = match manager.inspect_worker(&inspect_id) {
            Ok(inspection) => inspection,
            Err(err) => {
                return Ok(Err(ApiError::not_found(format!(
                    "Fleet worker '{inspect_id}' not found: {err}"
                ))));
            }
        };
        let ledger_state = manager.rebuild_state().ok();
        Ok::<_, anyhow::Error>(Ok((inspection, ledger_state)))
    })
    .await
    .map_err(|error| ApiError::internal(format!("Fleet worker lookup task failed: {error}")))??;
    if inspection.status == codewhale_protocol::fleet::FleetWorkerStatus::Retired {
        return Err(
            ApiError::conflict(format!("Fleet worker '{worker_id}' is retired"))
                .with_code("worker_retired"),
        );
    }
    let is_external_or_remote = fleet_worker_external_agent(ledger_state.as_ref(), &inspection)
        .0
        .is_some()
        || inspection
            .host
            .as_deref()
            .is_some_and(|host| !host.eq_ignore_ascii_case("local"));
    if is_external_or_remote {
        return Err(ApiError::conflict(external_message.to_string()).with_code(external_code));
    }
    let expected_thread_id = inspection
        .current_run_id
        .as_ref()
        .map(|run_id| FleetManager::reserved_worker_thread_id(&state.workspace, run_id, worker_id));
    let thread = if let Some(expected_id) = expected_thread_id.as_deref() {
        state.runtime_threads.get_thread(expected_id).await.ok()
    } else {
        state.runtime_threads.get_thread(worker_id).await.ok()
    };
    let Some(thread) = thread else {
        return Err(ApiError::conflict(format!(
            "Fleet worker '{worker_id}' has no provable native thread checkpoint"
        ))
        .with_code("worker_unprovable"));
    };
    if thread.executor.is_some() {
        return Err(ApiError::conflict(external_message.to_string()).with_code(external_code));
    }
    if thread.archived {
        return Err(
            ApiError::conflict(format!("Fleet worker '{worker_id}' is retired"))
                .with_code("worker_retired"),
        );
    }
    Ok(thread)
}

pub(super) async fn revive_fleet_worker(
    State(state): State<RuntimeApiState>,
    Path(worker_id): Path<String>,
    body: Option<Json<ReviveFleetWorkerRequest>>,
) -> Result<Json<Value>, ApiError> {
    require_fleet_trust(&state).await?;
    let prompt = body
        .and_then(|Json(req)| req.prompt)
        .map(|prompt| prompt.trim().to_string())
        .filter(|prompt| !prompt.is_empty())
        .unwrap_or_else(|| "Continue from checkpoint.".to_string());
    let thread = resolve_native_fleet_worker_thread(
        &state,
        &worker_id,
        "worker_unprovable",
        &format!(
            "Fleet worker '{worker_id}' is not a native local thread worker and has no provable checkpoint"
        ),
    )
    .await?;
    let thread_id = thread.id;
    state
        .runtime_threads
        .ensure_checkpoint_continuable(&thread_id)
        .await
        .map_err(map_fleet_revive_err)?;
    tokio::spawn(async move {
        let revive_state = state.clone();
        let revive_worker_id = worker_id.clone();
        let (manager, lease) = codewhale_runtime::runtime_control::owner_work(move || {
            let manager =
                open_fleet_manager(&revive_state).map_err(|err| anyhow::anyhow!(err.message))?;
            let lease = manager.begin_native_revive(&revive_worker_id)?;
            Ok((manager, lease))
        })
        .await
        .map_err(|err| ApiError::conflict(err.to_string()).with_code("worker_unprovable"))?;
        let started = state
            .runtime_threads
            .continue_thread_from_checkpoint(
                &thread_id,
                codewhale_engine::runtime_threads::manager::StartTurnRequest {
                    prompt,
                    ..Default::default()
                },
            )
            .await;
        let turn = match started {
            Ok(turn) => turn,
            Err(err) => {
                if !state
                    .runtime_threads
                    .fleet_attempt_has_active_turn(&thread_id, &lease.task_id, lease.attempt)
                    .await
                    && let Err(error) = codewhale_runtime::runtime_control::owner_work(move || {
                        manager.withdraw_native_revive(&lease)
                    })
                    .await
                {
                    tracing::error!(
                        %worker_id,
                        %error,
                        "Fleet revive did not start and its earlier result could not be restored"
                    );
                }
                return Err(map_fleet_revive_err(err));
            }
        };
        let (inspection, ledger_state) = codewhale_runtime::runtime_control::owner_work(move || {
            let inspection = manager.confirm_native_revive(&lease)?;
            let ledger_state = manager.rebuild_state().ok();
            Ok((inspection, ledger_state))
        })
        .await
        .map_err(|err| {
            ApiError::internal(format!(
                "Fleet worker '{worker_id}' started a turn, but its status could not be saved: {err}"
            ))
        })?;
        let worker = fleet_worker_json(&inspection, ledger_state.as_ref());
        Ok::<_, ApiError>(Json(json!({
            "action": "revive",
            "worker_id": worker_id,
            "thread_id": thread_id,
            "runtime_thread_id": thread_id,
            "input_source": turn.input_source,
            "turn": turn,
            "worker": worker,
        })))
    })
    .await
    .map_err(|error| ApiError::internal(format!("Fleet worker revive task failed: {error}")))?
}

fn map_fleet_revive_err(err: anyhow::Error) -> ApiError {
    if err.is::<codewhale_engine::runtime_threads::manager::CheckpointThreadRetiredError>() {
        ApiError::conflict(err.to_string()).with_code("worker_retired")
    } else if err
        .is::<codewhale_engine::runtime_threads::manager::CheckpointWorkerUnprovableError>()
    {
        ApiError::conflict(err.to_string()).with_code("worker_unprovable")
    } else {
        map_thread_err(err)
    }
}

pub(super) async fn patch_fleet_worker(
    State(state): State<RuntimeApiState>,
    Path(worker_id): Path<String>,
    Json(req): Json<UpdateFleetWorkerRequest>,
) -> Result<Json<Value>, ApiError> {
    require_fleet_trust(&state).await?;
    if req.model.is_none()
        && req.model_provider.is_none()
        && req.model_provider_id.is_none()
        && req.route_selection.is_none()
    {
        return Err(ApiError::bad_request(
            "At least one of model, model_provider, model_provider_id, or route_selection is required",
        ));
    }
    let thread = resolve_native_fleet_worker_thread(
        &state,
        &worker_id,
        "external_worker_unsupported",
        &format!(
            "Fleet worker '{worker_id}' is an external or remote worker and does not support model hot-switch"
        ),
    )
    .await?;
    let update_req = codewhale_engine::runtime_threads::manager::UpdateThreadRequest {
        model: req.model,
        model_provider: req.model_provider,
        model_provider_id: req.model_provider_id,
        route_selection: req.route_selection,
        ..Default::default()
    };
    let updated = state
        .runtime_threads
        .update_fleet_worker_thread_model(&thread.id, update_req)
        .await
        .map_err(|err| {
            let message = err.to_string();
            if message.contains("worker pool") {
                ApiError::bad_request(message).with_code("worker_pool_disallowed")
            } else {
                map_thread_err(err)
            }
        })?;
    Ok(Json(json!({
        "worker_id": worker_id,
        "runtime_thread_id": updated.id,
        "thread_id": updated.id,
        "model": updated.model,
        "model_provider": updated.model_provider,
        "model_provider_id": updated.model_provider_id,
        "thread": updated,
    })))
}

pub(super) async fn restart_fleet_worker(
    State(state): State<RuntimeApiState>,
    Path(worker_id): Path<String>,
    body: Option<Json<FleetWorkerActionRequest>>,
) -> Result<Json<Value>, ApiError> {
    let expected = FleetWorkerActionRequest::expectation(body);
    require_fleet_trust(&state).await?;
    let open_state = state.clone();
    let manager = tokio::task::spawn_blocking(move || open_fleet_manager(&open_state))
        .await
        .map_err(|error| {
            ApiError::internal(format!("Fleet worker restart open task failed: {error}"))
        })??;
    let restart_manager = manager.clone();
    let restart_worker = worker_id.clone();
    let (report, ledger_state) = codewhale_runtime::runtime_control::owner_work(move || {
        let report = restart_manager.restart_worker_expecting(&restart_worker, &expected)?;
        let ledger_state = restart_manager.rebuild_state().ok();
        Ok::<_, anyhow::Error>((report, ledger_state))
    })
    .await
    .map_err(|err| {
        let message = format!("Failed to restart Fleet worker '{worker_id}': {err}");
        if matches!(
            err.downcast_ref::<codewhale_engine::fleet::manager::FleetControlError>(),
            Some(codewhale_engine::fleet::manager::FleetControlError::AssignmentChanged { .. })
        ) {
            ApiError::conflict(message).with_code("worker_assignment_changed")
        } else if err.is::<codewhale_engine::fleet::manager::FleetRestartConflict>() {
            ApiError::conflict(message)
        } else {
            ApiError::bad_request(message)
        }
    })?;
    let worker = fleet_worker_json(&report.inspection, ledger_state.as_ref());
    let run_id = report.run_id.clone();
    let max_workers = report.max_workers;
    let workspace = state.workspace.clone();
    let codewhale_binary = state.fleet_codewhale_binary.clone();
    let sessions_dir = state.sessions_dir.clone();
    let workspace_scope = state.workspace_scope.clone();
    tokio::spawn(async move {
        let _workspace_scope = workspace_scope;
        let executor = FleetExecutor::new(&workspace).with_sessions_dir(sessions_dir);
        if let Err(err) = manager
            .run_to_completion(
                &run_id,
                max_workers,
                executor,
                &codewhale_binary,
                None,
                Duration::from_millis(250),
            )
            .await
        {
            tracing::error!(
                run_id = %run_id.0,
                error = %err,
                "Runtime API Fleet restart manager exited with an error"
            );
        }
    });
    Ok(Json(json!({
        "action": "restart",
        "execution": "scheduled",
        "run_id": report.run_id.0,
        "worker": worker,
    })))
}

pub(super) async fn stop_fleet_run(
    State(state): State<RuntimeApiState>,
    Path(run_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let response = tokio::task::spawn_blocking(move || {
        let manager = open_fleet_manager(&state)?;
        let run_id = FleetRunId::from(run_id);
        let stopped = manager.stop_run(&run_id).map_err(|err| {
            ApiError::bad_request(format!("Failed to stop Fleet run '{}': {err}", run_id.0))
        })?;
        let status = manager
            .run_status(&run_id)
            .map_err(|err| ApiError::internal(format!("Failed to read Fleet run status: {err}")))?;
        Ok::<_, ApiError>(json!({
            "action": "stop",
            "run_id": run_id.0,
            "stopped": stopped,
            "status": fleet_status_json(&status),
        }))
    })
    .await
    .map_err(|error| ApiError::internal(format!("Fleet run stop task failed: {error}")))??;
    Ok(Json(response))
}

/// Maximum bytes read from a receipt evidence file for the inspection endpoint.
const MAX_RECEIPT_EVIDENCE_READ_BYTES: u64 = 65_536;

pub(super) async fn list_fleet_run_receipts(
    State(state): State<RuntimeApiState>,
    Path(run_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let response = tokio::task::spawn_blocking(move || {
        let ledger_state = inspect_fleet_state(&state)?;
        let Some(run) = ledger_state.runs.get(&run_id) else {
            return Err(ApiError::not_found(format!(
                "Fleet run '{run_id}' not found"
            )));
        };
        let run_id_parsed = FleetRunId::from(run_id.clone());
        let receipts: Vec<Value> = run
            .task_specs
            .iter()
            .filter_map(|task| ledger_state.task_result(&run_id_parsed, &task.id))
            .map(fleet_receipt_json)
            .collect();
        Ok::<_, ApiError>(json!({
            "run_id": run_id,
            "receipts": receipts,
        }))
    })
    .await
    .map_err(|error| ApiError::internal(format!("Fleet receipt listing task failed: {error}")))??;
    Ok(Json(response))
}

pub(super) async fn get_fleet_run_receipt(
    State(state): State<RuntimeApiState>,
    Path((run_id, task_id)): Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    let receipt = tokio::task::spawn_blocking(move || {
        let ledger_state = inspect_fleet_state(&state)?;
        let run_id_parsed = FleetRunId::from(run_id.clone());
        let receipt = ledger_state
            .task_result(&run_id_parsed, &task_id)
            .ok_or_else(|| {
                ApiError::not_found(format!(
                    "no receipt found for run '{run_id}' task '{task_id}'"
                ))
            })?;
        Ok::<_, ApiError>(fleet_receipt_json(receipt))
    })
    .await
    .map_err(|error| ApiError::internal(format!("Fleet receipt read task failed: {error}")))??;
    Ok(Json(receipt))
}

pub(super) async fn inspect_fleet_run_receipt_evidence(
    State(state): State<RuntimeApiState>,
    Path((run_id, task_id)): Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    let response = tokio::task::spawn_blocking(move || {
        let ledger_state = inspect_fleet_state(&state)?;
        let run_id_parsed = FleetRunId::from(run_id.clone());
        let receipt = ledger_state
            .task_result(&run_id_parsed, &task_id)
            .ok_or_else(|| {
                ApiError::not_found(format!(
                    "no receipt found for run '{run_id}' task '{task_id}'"
                ))
            })?;
        // Locate the most recent Receipt-kind artifact.
        let receipt_artifact = receipt
            .artifacts
            .iter()
            .rfind(|a| a.kind == FleetArtifactKind::Receipt)
            .ok_or_else(|| {
                ApiError::not_found(format!(
                    "no verifier evidence file for run '{run_id}' task '{task_id}'"
                ))
            })?;
        // Receipt artifacts are workspace-relative paths recorded by the verifier;
        // reject absolute paths and `..` escapes before joining onto the workspace.
        // An EMPTY recorded path is not a path at all: joining it would resolve
        // to the workspace directory itself and read it as a file.
        if receipt_artifact.path.as_os_str().is_empty() {
            return Err(ApiError::not_found(format!(
                "no verifier evidence file recorded for run '{run_id}' task '{task_id}'"
            )));
        }
        if !codewhale_engine::fleet::artifacts::path_is_confined(&receipt_artifact.path) {
            return Err(ApiError::bad_request(format!(
                "evidence path for run '{run_id}' task '{task_id}' escapes the workspace"
            )));
        }
        let (raw, size_bytes) = codewhale_engine::fleet::artifacts::read_verified(
            &state.workspace,
            receipt_artifact,
            MAX_RECEIPT_EVIDENCE_READ_BYTES,
        )
        .map_err(|err| {
            ApiError::bad_request(format!("Receipt evidence could not be verified: {err}"))
        })?;
        let truncated = size_bytes > MAX_RECEIPT_EVIDENCE_READ_BYTES;
        // Parse as JSON if possible; fall back to a raw string representation.
        let content: Value = serde_json::from_slice(&raw)
            .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&raw).into_owned()));
        Ok::<_, ApiError>(json!({
            "run_id": run_id,
            "task_id": task_id,
            "path": receipt_artifact.path,
            "checksum": receipt_artifact.checksum,
            "size_bytes": size_bytes,
            "truncated": truncated,
            "content": content,
        }))
    })
    .await
    .map_err(|error| {
        ApiError::internal(format!("Fleet receipt evidence read task failed: {error}"))
    })??;
    Ok(Json(response))
}

pub(super) fn open_fleet_manager(state: &RuntimeApiState) -> Result<FleetManager, ApiError> {
    let (exec_config, fleet_config, session_model, route_config) = {
        let config = state.config.read();
        let exec_config = config
            .fleet
            .as_ref()
            .map(|fleet| fleet.exec.clone())
            .unwrap_or_default();
        // The active session route is the operator: workers without a
        // task/profile model pin inherit the model the user picked in /model.
        (
            exec_config,
            config.fleet_config(),
            runtime_request_model(&config, None).ok(),
            config.clone(),
        )
    };
    FleetManager::open(&state.workspace)
        .map(|manager| {
            let manager = manager
                .with_exec_config(exec_config)
                .with_fleet_config(fleet_config)
                .with_sub_agent_manager(state.sub_agent_manager.clone())
                .with_route_health(state.runtime_threads.provider_readiness_handle())
                .with_route_config(route_config);
            match session_model {
                Some(model) => manager.with_session_model(model),
                None => manager,
            }
        })
        .map_err(|err| ApiError::internal(format!("Failed to open Fleet manager: {err}")))
}

fn fleet_run_summary_json(
    manager: &FleetManager,
    run: &FleetRun,
    ledger_state: &FleetLedgerState,
) -> Result<Value, ApiError> {
    let status = manager
        .run_status(&run.id)
        .map_err(|err| ApiError::internal(format!("Failed to read Fleet run status: {err}")))?;
    let task_statuses = ledger_state
        .tasks
        .values()
        .filter(|task| task.entry.run_id == run.id)
        .map(|task| {
            json!({
                "task_id": task.entry.task_id.clone(),
                "name": run
                    .task_specs
                    .iter()
                    .find(|spec| spec.id == task.entry.task_id)
                    .map(|spec| spec.name.clone()),
                "status": fleet_task_status_label(task.status),
                "leased_to": task.leased_to.clone(),
                "attempts": task.entry.attempts,
            })
        })
        .collect::<Vec<_>>();
    let mut agents = std::collections::BTreeMap::new();
    for worker_id in run
        .worker_specs
        .iter()
        .map(|worker| worker.id.as_str())
        .chain(
            ledger_state
                .tasks
                .values()
                .filter(|task| task.entry.run_id == run.id)
                .filter_map(|task| task.leased_to.as_deref()),
        )
    {
        agents.entry(worker_id).or_insert_with(|| {
            codewhale_engine::fleet::manager::present_worker(ledger_state, worker_id)
        });
    }
    let active_agents = agents.values().filter(|agent| agent.is_active()).count();
    let available_agents = agents
        .values()
        .filter(|agent| agent.lifecycle == "waiting" && agent.status == FleetWorkerStatus::Online)
        .count();
    Ok(json!({
        "id": run.id.0.clone(),
        "name": run.name.clone(),
        "lifecycle_status": ledger_state
            .run_status_overrides
            .get(&run.id.0)
            .unwrap_or(&run.status),
        "status": fleet_status_json(&status),
        "target": run.target,
        "workflow": run.workflow.clone(),
        "roles": run.roles.clone(),
        "coordinator_thread_id": run.coordinator_thread_id.as_deref(),
        "task_count": run.task_specs.len(),
        "worker_count": run.worker_specs.len(),
        "agent_counts": {
            "total": agents.len(),
            "active": active_agents,
            "available": available_agents,
        },
        "tasks": task_statuses,
        "labels": run.labels.clone(),
        "created_at": run.created_at.clone(),
        "updated_at": run.updated_at.clone(),
        "completed_at": run.completed_at.clone(),
    }))
}

pub(super) fn fleet_run_detail_json(
    manager: &FleetManager,
    run: &FleetRun,
    ledger_state: &FleetLedgerState,
) -> Result<Value, ApiError> {
    let mut value = fleet_run_summary_json(manager, run, ledger_state)?;
    if let Some(map) = value.as_object_mut() {
        let mut task_specs = run.task_specs.clone();
        for task in &mut task_specs {
            task.metadata
                .remove(codewhale_engine::fleet::worker_runtime::FROZEN_FLEET_MEMBER_METADATA_KEY);
        }
        map.insert("task_specs".to_string(), json!(task_specs));
        map.insert("worker_specs".to_string(), json!(run.worker_specs.clone()));
    }
    Ok(value)
}

fn fleet_status_json(status: &FleetStatusSnapshot) -> Value {
    json!({
        "runs": status.runs,
        "queued": status.queued,
        "running": status.running,
        "completed": status.completed,
        "checks": {
            "passed": status.checks.passed,
            "failed": status.checks.failed,
            "unchecked": status.checks.unchecked,
        },
        "partial": status.partial,
        "failed": status.failed,
        "restarted": status.restarted,
        "escalated": status.escalated,
        "transport_failed": status.transport_failed,
        "task_failed": status.task_failed,
        "verifier_failed": status.verifier_failed,
        "cancelled": status.cancelled,
        "stale": status.stale,
        "workers": status
            .workers
            .iter()
            .map(|(worker_id, status)| {
                (
                    worker_id.clone(),
                    Value::String(worker_status_label(status).to_string()),
                )
            })
            .collect::<serde_json::Map<String, Value>>(),
    })
}

fn fleet_worker_external_agent(
    ledger_state: Option<&codewhale_engine::fleet::ledger::FleetLedgerState>,
    inspection: &FleetWorkerInspection,
) -> (Option<String>, Option<String>) {
    let (Some(ledger), Some(run_id), Some(task_id)) = (
        ledger_state,
        inspection.current_run_id.as_ref(),
        inspection.current_task_id.as_deref(),
    ) else {
        return (None, None);
    };
    let receipt_key = format!("{}:{task_id}", run_id.0);
    if let Some(route) = ledger
        .receipts
        .get(&receipt_key)
        .and_then(|receipt| receipt.resolved_route.as_ref())
        && route.external_agent.is_some()
    {
        return (
            route.external_agent.clone(),
            route.external_agent_transport.clone(),
        );
    }
    if let Some(task_spec) = ledger
        .runs
        .get(&run_id.0)
        .and_then(|run| run.task_specs.iter().find(|task| task.id == task_id))
    {
        return codewhale_engine::fleet::worker_runtime::fleet_worker_launch_external_agent(
            task_spec,
            &[],
        );
    }
    (None, None)
}

pub(super) fn fleet_worker_json(
    inspection: &FleetWorkerInspection,
    ledger_state: Option<&codewhale_engine::fleet::ledger::FleetLedgerState>,
) -> Value {
    let (external_agent, external_agent_transport) =
        fleet_worker_external_agent(ledger_state, inspection);
    json!({
        "worker_id": inspection.worker_id.clone(),
        "status": worker_status_label(&inspection.status),
        "run_id": inspection.current_run_id.as_ref().map(|run_id| run_id.0.clone()),
        "task_id": inspection.current_task_id.clone(),
        "objective": inspection.objective.clone(),
        "objective_kind": "brief",
        "display_name": inspection.presentation.display_name.clone(),
        "assignment_name": inspection.presentation.assignment_name.clone(),
        "file_scope": inspection.presentation.file_scope.clone(),
        "title": inspection.presentation.title.clone(),
        "lifecycle": inspection.presentation.lifecycle,
        "role": inspection.role.clone(),
        "host": inspection.host.clone(),
        "external_agent": external_agent,
        "external_agent_transport": external_agent_transport,
        "latest_heartbeat_at": inspection.latest_heartbeat_at.clone(),
        "latest_event": inspection.latest_event.as_ref().map(fleet_event_json),
        "artifacts": inspection.artifacts.iter().map(fleet_artifact_json).collect::<Vec<_>>(),
        "last_error": inspection.last_error.clone(),
        "alert_state": inspection.alert_state.clone(),
        "runtime_state": inspection.runtime_state.as_ref().map(fleet_worker_runtime_json),
    })
}

fn fleet_worker_runtime_json(runtime: &FleetWorkerRuntimeProjection) -> Value {
    json!({
        "agent_status": runtime.agent_status.clone(),
        "steps_taken": runtime.steps_taken,
        "latest_message": runtime.latest_message.clone(),
        "error": runtime.error.clone(),
        "result_summary": runtime.result_summary.clone(),
        "has_session": runtime.has_session,
    })
}

fn fleet_artifact_json(artifact: &codewhale_protocol::fleet::FleetArtifactRef) -> Value {
    json!({
        "kind": artifact_kind_label(&artifact.kind),
        "path": artifact.path.clone(),
        "checksum": artifact.checksum.clone(),
        "mime_type": artifact.mime_type.clone(),
        "size_bytes": artifact.size_bytes,
    })
}

pub(super) fn fleet_receipt_json(receipt: &codewhale_protocol::fleet::FleetReceipt) -> Value {
    use codewhale_protocol::fleet::{FleetTaskFailureKind, FleetTaskResult};

    let result_label = match receipt.result {
        FleetTaskResult::Pass => "pass",
        FleetTaskResult::Partial => "partial",
        FleetTaskResult::Fail => "fail",
        FleetTaskResult::Skip => "skip",
        FleetTaskResult::Timeout => "timeout",
    };
    let (failure_kind_label, failure_class, retry_eligible) = match receipt.failure_kind.as_ref() {
        Some(FleetTaskFailureKind::Transport) => (
            Some("transport"),
            Some("Infrastructure or network failure during task transport"),
            true,
        ),
        Some(FleetTaskFailureKind::Task) => (
            Some("task"),
            Some("Task logic exited unsuccessfully"),
            false,
        ),
        Some(FleetTaskFailureKind::Verifier) => (
            Some("verifier"),
            Some("Verifier rejected the task output; manual review or code change required"),
            false,
        ),
        None => (None, None, false),
    };
    let evidence_available = receipt
        .artifacts
        .iter()
        .any(|a| a.kind == FleetArtifactKind::Receipt);
    let score_json = receipt.score.as_ref().map(|s| {
        json!({
            "value": s.value,
            "max": s.max,
            "notes": s.notes,
        })
    });
    json!({
        "run_id": receipt.run_id.0.clone(),
        "task_id": receipt.task_id.clone(),
        "worker_id": receipt.worker_id.clone(),
        "attempt": receipt.attempt,
        "terminal_seq": receipt.terminal_seq,
        "outcome": receipt.outcome.as_ref(),
        "completed_at": receipt.completed_at.clone(),
        "result": result_label,
        "failure_kind": failure_kind_label,
        "failure_class": failure_class,
        "retry_eligible": retry_eligible,
        "score": score_json,
        "artifacts": receipt.artifacts.iter().map(fleet_artifact_json).collect::<Vec<_>>(),
        "resolved_route": receipt.resolved_route.as_ref(),
        "saved_session_id": receipt.saved_session_id.clone(),
        "evidence_available": evidence_available,
    })
}

fn fleet_event_json(event: &codewhale_protocol::fleet::FleetWorkerEvent) -> Value {
    json!({
        "seq": event.seq,
        "run_id": event.run_id.0.clone(),
        "worker_id": event.worker_id.clone(),
        "task_id": event.task_id.clone(),
        "timestamp": event.timestamp.clone(),
        "label": codewhale_engine::fleet::control::event_label(&event.payload),
        "payload": event.payload.clone(),
    })
}

fn worker_status_label(status: &FleetWorkerStatus) -> &'static str {
    match status {
        FleetWorkerStatus::Unknown => "unknown",
        FleetWorkerStatus::Online => "online",
        FleetWorkerStatus::Busy => "busy",
        FleetWorkerStatus::Offline => "offline",
        FleetWorkerStatus::Unhealthy => "unhealthy",
        FleetWorkerStatus::Draining => "draining",
        FleetWorkerStatus::Retired => "retired",
    }
}

fn fleet_task_status_label(status: FleetTaskLedgerStatus) -> &'static str {
    match status {
        FleetTaskLedgerStatus::Enqueued => "enqueued",
        FleetTaskLedgerStatus::Leased => "leased",
        FleetTaskLedgerStatus::Completed => "completed",
        FleetTaskLedgerStatus::Failed => "failed",
        FleetTaskLedgerStatus::Cancelled => "cancelled",
    }
}

fn artifact_kind_label(kind: &FleetArtifactKind) -> String {
    match kind {
        FleetArtifactKind::Log => "log".to_string(),
        FleetArtifactKind::Patch => "patch".to_string(),
        FleetArtifactKind::TestResult => "test_result".to_string(),
        FleetArtifactKind::Report => "report".to_string(),
        FleetArtifactKind::Checkpoint => "checkpoint".to_string(),
        FleetArtifactKind::Receipt => "receipt".to_string(),
        FleetArtifactKind::Other(value) => value.clone(),
    }
}
