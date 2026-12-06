use super::*;
use codewhale_engine::fleet::profile::{AgentProfileIdentityConflict, AgentProfileWriteConflict};
use codewhale_engine::runtime_threads::manager::{
    CreateThreadExecutor, CreateThreadExecutorConfig,
};
use codewhale_engine::saved_whales::{self, SavedWhale};
use codewhale_runtime::runtime_control::owner_work;
use serde_json::Map;

fn failure(error: anyhow::Error) -> ApiError {
    if error.is::<saved_whales::Missing>() {
        ApiError::not_found("Saved whale not found").with_code("saved_whale_not_found")
    } else if error.is::<saved_whales::Stale>() || error.is::<AgentProfileWriteConflict>() {
        ApiError {
            status: StatusCode::PRECONDITION_FAILED,
            code: None,
            message: "Saved whale changed. Reopen it and retry.".into(),
        }
    } else if error.is::<AgentProfileIdentityConflict>() {
        ApiError::conflict("A profile with this ID already exists")
    } else if error.is::<std::io::Error>() {
        ApiError::conflict("Cannot access the saved profile")
    } else {
        ApiError::bad_request(error.to_string())
    }
}

fn revision(headers: &HeaderMap) -> Result<Option<String>, ApiError> {
    let Some(header) = headers.get("if-match") else {
        return Ok(None);
    };
    let raw = header
        .to_str()
        .ok()
        .and_then(|v| v.strip_prefix('"')?.strip_suffix('"'))
        .ok_or_else(|| ApiError::bad_request("Expected a quoted profile revision in If-Match"))?;
    if raw != "new"
        && !(raw.len() == 64
            && raw
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
    {
        return Err(ApiError::bad_request("Invalid profile revision"));
    }
    Ok(Some(raw.to_owned()))
}

async fn scope_home(state: &RuntimeApiState, whale: &mut SavedWhale) {
    if let Some(home) = whale.settings.home_thread_id.as_deref() {
        let local = state.runtime_threads.get_thread(home).await;
        if !local.is_ok_and(|thread| {
            !thread.archived && thread.whale_id.as_deref() == Some(whale.id.as_str())
        }) {
            whale.settings.home_thread_id = None;
        }
    }
}

pub(super) async fn list(
    State(state): State<RuntimeApiState>,
) -> Result<Json<saved_whales::SavedWhaleList>, ApiError> {
    let mut rows = owner_work(saved_whales::list).await.map_err(failure)?;
    for row in &mut rows.whales {
        scope_home(&state, row).await;
    }
    Ok(Json(rows))
}

pub(super) async fn detail(
    State(state): State<RuntimeApiState>,
    Path(id): Path<String>,
) -> Result<Json<SavedWhale>, ApiError> {
    let mut row = owner_work(move || saved_whales::get(&id))
        .await
        .map_err(failure)?;
    scope_home(&state, &mut row).await;
    Ok(Json(row))
}

async fn validate_home(
    state: &RuntimeApiState,
    id: &str,
    fields: &Map<String, Value>,
) -> Result<(), ApiError> {
    if let Some(Value::String(home)) = fields.get("home_thread_id") {
        let thread = state
            .runtime_threads
            .get_thread(home)
            .await
            .map_err(|_| ApiError::bad_request("Unknown local whale home thread"))?;
        if thread.archived || thread.whale_id.as_deref() != Some(id) {
            return Err(ApiError::bad_request(
                "Choose an active local thread created for this whale",
            ));
        }
    }
    Ok(())
}

pub(super) async fn apply_profile(req: &mut CreateThreadRequest) -> Result<(), ApiError> {
    let Some(id) = req.whale_id.clone().filter(|id| id != "default") else {
        return Ok(());
    };
    match owner_work(move || saved_whales::get(&id)).await {
        Ok(whale) => {
            if let Some(transport) = &whale.settings.external_agent_transport {
                let agent = whale
                    .settings
                    .external_agent_id
                    .as_deref()
                    .ok_or_else(|| ApiError::bad_request("Saved ACP agent is missing"))?;
                let executor = req.executor.get_or_insert_with(|| CreateThreadExecutor {
                    kind: "acp".into(),
                    agent_id: agent.into(),
                    ..Default::default()
                });
                if executor.kind != "acp"
                    || executor.agent_id != agent
                    || executor
                        .transport
                        .as_ref()
                        .is_some_and(|value| value != transport)
                    || executor
                        .config
                        .model
                        .as_ref()
                        .is_some_and(|value| Some(value) != whale.model.as_ref())
                {
                    return Err(ApiError::bad_request(
                        "This request conflicts with the saved whale’s ACP agent or model. Reopen the whale or change its saved route.",
                    ));
                }
                executor.transport = Some(transport.clone());
                executor.config.model = whale.model.clone();
            }
            if req.permission_posture.is_none() {
                req.permission_posture = whale.settings.permission_posture;
            }
            if let Some(saved) = whale.settings.child_posture {
                let parse = |v: &str| {
                    codewhale_runtime::runtime_policy::RuntimePolicyProjection::from_request(
                        "agent",
                        Some(v),
                        None,
                    )
                    .map(|p| p.permission)
                    .map_err(failure)
                };
                let ceiling = parse(&saved)?;
                let limit = req
                    .child_posture
                    .as_deref()
                    .map(parse)
                    .transpose()?
                    .map_or(ceiling, |value| value.capped_at(ceiling));
                let parent =
                    codewhale_runtime::runtime_policy::RuntimePolicyProjection::from_request(
                        req.mode.as_deref().unwrap_or("agent"),
                        req.permission_posture.as_deref(),
                        req.auto_approve,
                    )
                    .map_err(failure)?;
                req.child_posture = Some(
                    codewhale_runtime::runtime_policy::approval_wire(
                        limit.capped_at(parent.permission),
                    )
                    .into(),
                );
            }
        }
        Err(err) if err.is::<saved_whales::Missing>() => {}
        Err(err) => return Err(failure(err)),
    }
    Ok(())
}

pub(super) async fn create(
    State(state): State<RuntimeApiState>,
    Json(mut fields): Json<Map<String, Value>>,
) -> Result<(StatusCode, Json<SavedWhale>), ApiError> {
    let Some(Value::String(id)) = fields.remove("id") else {
        return Err(ApiError::bad_request("A specialist ID is required"));
    };
    validate_home(&state, &id, &fields).await?;
    let mut row =
        owner_work(move || recycle::with_home_edit(&id, || saved_whales::save(&id, fields, None)))
            .await
            .map_err(failure)?;
    scope_home(&state, &mut row).await;
    Ok((StatusCode::CREATED, Json(row)))
}

pub(super) async fn edit(
    State(state): State<RuntimeApiState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(fields): Json<Map<String, Value>>,
) -> Result<Json<SavedWhale>, ApiError> {
    let rev = revision(&headers)?.ok_or_else(|| {
        ApiError::bad_request("Read the saved whale and send its revision in If-Match")
    })?;
    validate_home(&state, &id, &fields).await?;
    let mut row = owner_work(move || {
        if fields.contains_key("home_thread_id") {
            recycle::with_home_edit(&id, || saved_whales::save(&id, fields, Some(&rev)))
        } else {
            saved_whales::save(&id, fields, Some(&rev))
        }
    })
    .await
    .map_err(failure)?;
    scope_home(&state, &mut row).await;
    Ok(Json(row))
}

pub(super) async fn remove(
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<StatusCode, ApiError> {
    let rev = revision(&headers)?;
    owner_work(move || recycle::with_home_edit(&id, || saved_whales::remove(&id, rev.as_deref())))
        .await
        .map_err(failure)?;
    Ok(StatusCode::NO_CONTENT)
}

mod recycle;
pub(super) use recycle::recycle;
