use super::*;
use base64::Engine as _;

#[derive(Debug, Deserialize)]
pub(super) struct TriggerListQuery {
    #[serde(default)]
    thread_id: Option<String>,
    #[serde(default)]
    status: Option<DelayedTriggerStatus>,
    #[serde(default)]
    limit: Option<usize>,
    cursor: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct Cursor {
    created_at: chrono::DateTime<chrono::Utc>,
    id: String,
    thread_id: Option<String>,
    status: Option<DelayedTriggerStatus>,
}

pub(super) async fn list_triggers(
    State(state): State<RuntimeApiState>,
    Query(query): Query<TriggerListQuery>,
) -> Result<Response, ApiError> {
    let manager = state.automations.lock().await;
    page(&manager, query)
}

fn page(manager: &AutomationManager, query: TriggerListQuery) -> Result<Response, ApiError> {
    let limit = query.limit.unwrap_or(50).clamp(1, 200);
    let after = query
        .cursor
        .as_deref()
        .map(|raw| {
            URL_SAFE_NO_PAD
                .decode(raw)
                .ok()
                .and_then(|bytes| serde_json::from_slice::<Cursor>(&bytes).ok())
                .filter(|key| {
                    key.thread_id == query.thread_id
                        && key.status == query.status
                        && !key.id.is_empty()
                })
                .ok_or_else(|| ApiError::bad_request("Invalid trigger cursor or changed filters"))
        })
        .transpose()?;
    let mut rows = manager
        .trigger_page(
            query.status,
            query.thread_id.as_deref(),
            after.as_ref().map(|key| (key.created_at, key.id.as_str())),
            Some(limit + 1),
        )
        .map_err(|e| ApiError::internal(format!("Failed to list triggers: {e}")))?;
    let mut headers = HeaderMap::new();
    let more = rows.len() > limit;
    headers.insert(
        "x-codewhale-has-more",
        HeaderValue::from_static(if more { "true" } else { "false" }),
    );
    if more {
        rows.truncate(limit);
        let row = &rows[limit - 1];
        let cursor = Cursor {
            created_at: row.created_at,
            id: row.trigger_id.clone(),
            thread_id: query.thread_id,
            status: query.status,
        };
        let value = serde_json::to_vec(&cursor).map_err(|e| ApiError::internal(e.to_string()))?;
        headers.insert(
            "x-codewhale-next-cursor",
            HeaderValue::from_str(&URL_SAFE_NO_PAD.encode(value))
                .map_err(|e| ApiError::internal(e.to_string()))?,
        );
    }
    Ok((headers, Json(rows)).into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn tied_triggers_keep_array_shape_and_continue_after_filtering() {
        let root = tempfile::tempdir().unwrap();
        let manager = AutomationManager::open_for_test(root.path().into()).unwrap();
        let dir = root.path().join("triggers");
        std::fs::create_dir_all(&dir).unwrap();
        let stamp = chrono::Utc::now();
        let request = |limit, cursor| TriggerListQuery {
            status: Some(DelayedTriggerStatus::Pending),
            thread_id: Some("a".into()),
            limit,
            cursor,
        };
        for count in [50, 200, 201] {
            for index in 0..count + 2 {
                let id = format!("trig_{index:04}");
                let record = serde_json::json!({
                    "trigger_id": id, "message":"check", "created_at":stamp, "fire_at":stamp,
                    "destination_thread_id": if index == 0 {"b"} else {"a"},
                    "status":if index==1 {"fired"} else {"pending"}
                });
                std::fs::write(
                    dir.join(format!("{id}.json")),
                    serde_json::to_vec(&record).unwrap(),
                )
                .unwrap();
            }
            for limit in [None, Some(200)] {
                let mut cursor = None;
                let mut ids = Vec::new();
                loop {
                    let response = page(&manager, request(limit, cursor.take())).unwrap();
                    cursor = response
                        .headers()
                        .get("x-codewhale-next-cursor")
                        .map(|v| v.to_str().unwrap().to_owned());
                    let more = ids.len() + limit.unwrap_or(50) < count;
                    assert_eq!(
                        response.headers()["x-codewhale-has-more"],
                        if more { "true" } else { "false" }
                    );
                    assert_eq!(cursor.is_some(), more);
                    if cursor.is_some() {
                        let mut changed = request(limit, cursor.clone());
                        changed.thread_id = Some("b".into());
                        assert!(page(&manager, changed).is_err());
                    }
                    let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024)
                        .await
                        .unwrap();
                    let rows: Vec<DelayedTriggerRecord> = serde_json::from_slice(&bytes).unwrap();
                    assert_eq!(rows.len(), limit.unwrap_or(50).min(count - ids.len()));
                    ids.extend(rows.into_iter().map(|row| row.trigger_id));
                    if !more {
                        break;
                    }
                }
                assert_eq!(
                    ids,
                    (2..count + 2)
                        .map(|i| format!("trig_{i:04}"))
                        .collect::<Vec<_>>()
                );
            }
        }
        assert!(page(&manager, request(None, Some("!".into()))).is_err());
    }
}
