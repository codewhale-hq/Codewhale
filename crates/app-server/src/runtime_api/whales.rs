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
        ApiError::not_found("Saved whale not found")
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

pub(super) async fn list() -> Result<Json<Value>, ApiError> {
    let rows = owner_work(saved_whales::list).await.map_err(failure)?;
    Ok(Json(json!({"whales": rows})))
}

pub(super) async fn detail(Path(id): Path<String>) -> Result<Json<SavedWhale>, ApiError> {
    owner_work(move || saved_whales::get(&id))
        .await
        .map(Json)
        .map_err(failure)
}

pub(super) async fn create(
    Json(mut fields): Json<Map<String, Value>>,
) -> Result<(StatusCode, Json<SavedWhale>), ApiError> {
    let Some(Value::String(id)) = fields.remove("id") else {
        return Err(ApiError::bad_request("A specialist ID is required"));
    };
    let row = owner_work(move || saved_whales::save(&id, fields, None))
        .await
        .map_err(failure)?;
    Ok((StatusCode::CREATED, Json(row)))
}

pub(super) async fn edit(
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(fields): Json<Map<String, Value>>,
) -> Result<Json<SavedWhale>, ApiError> {
    let rev = revision(&headers)?.ok_or_else(|| {
        ApiError::bad_request("Read the saved whale and send its revision in If-Match")
    })?;
    owner_work(move || saved_whales::save(&id, fields, Some(&rev)))
        .await
        .map(Json)
        .map_err(failure)
}

pub(super) async fn remove(
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<StatusCode, ApiError> {
    let rev = revision(&headers)?;
    owner_work(move || saved_whales::remove(&id, rev.as_deref()))
        .await
        .map_err(failure)?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Recycle {
    workspace: Option<PathBuf>,
}

pub(super) async fn recycle(
    State(state): State<RuntimeApiState>,
    Path(id): Path<String>,
    Json(input): Json<Recycle>,
) -> Result<Json<Value>, ApiError> {
    let mut request = CreateThreadRequest {
        workspace: input.workspace,
        ..Default::default()
    };
    if id == "default" {
        let soul = owner_work(codewhale_engine::whale_soul::load)
            .await
            .map_err(failure)?;
        if !soul.text.is_empty() {
            request.system_prompt = Some(soul.text);
        }
        let (_, Json(thread)) = create_thread(State(state), Json(request)).await?;
        return Ok(Json(json!({"home_thread_id":thread.id})));
    }
    let lookup = id.clone();
    let whale = owner_work(move || saved_whales::get(&lookup))
        .await
        .map_err(failure)?;
    request.operation_key = Some(format!(
        "whale-recycle-{}",
        codewhale_runtime::hashing::sha256_hex(
            serde_json::to_vec(&(&id, &whale.revision, &request.workspace))
                .map_err(|_| ApiError::internal("Cannot encode whale revision"))?
        )
    ));
    request.system_prompt = whale.soul;
    request.permission_posture = whale.settings.permission_posture;
    if let Some(agent_id) = whale.settings.external_agent_id {
        request.executor = Some(CreateThreadExecutor {
            kind: "acp".into(),
            agent_id,
            config: CreateThreadExecutorConfig {
                model: whale.model,
                ..Default::default()
            },
            ..Default::default()
        });
    } else {
        request.model = whale.model;
        request.model_provider_id = whale.model_provider_id;
    }
    let (_, Json(thread)) = create_thread(State(state), Json(request)).await?;
    let home = thread.id.clone();
    owner_work(move || {
        saved_whales::save(
            &id,
            Map::from_iter([("home_thread_id".into(), Value::String(home))]),
            Some(&whale.revision),
        )
    })
    .await
    .map_err(failure)?;
    Ok(Json(json!({"home_thread_id":thread.id})))
}
