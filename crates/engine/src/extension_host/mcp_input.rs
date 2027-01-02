use anyhow::{Context, Result, ensure};
use serde_json::{Map, Value, json};

pub(super) const MAX_INPUT_ROUNDS: usize = 10;
const MAX_REQUESTS: usize = 64;

pub(super) fn retry_params(original: &Value, result: &Value) -> Result<Value> {
    ensure!(
        original.is_object()
            && original.get("requestState").is_none()
            && original.get("inputResponses").is_none(),
        "MCP retry state must come from the current request"
    );
    let mut params = original.clone();
    if let Some(state) = result.get("requestState") {
        ensure!(state.is_string(), "invalid MCP request state");
        params["requestState"] = state.clone();
    }
    if let Some(requests) = result.get("inputRequests") {
        let requests = requests.as_object().context("invalid MCP input requests")?;
        ensure!(
            requests.len() <= MAX_REQUESTS,
            "MCP input request bound exceeded"
        );
        let mut responses = Map::new();
        for (id, request) in requests {
            ensure!(
                request.get("id").is_none()
                    && request.get("jsonrpc").is_none()
                    && request["method"] == "elicitation/create"
                    && request["params"]["message"].is_string()
                    && request["params"]
                        .get("mode")
                        .is_none_or(|mode| mode == "form")
                    && request["params"]["requestedSchema"]["type"] == "object",
                "MCP embedded input request is not a supported form"
            );
            responses.insert(id.clone(), json!({"action": "decline"}));
        }
        if !responses.is_empty() {
            params["inputResponses"] = Value::Object(responses);
        }
    }
    ensure!(
        params.get("requestState").is_some() || params.get("inputResponses").is_some(),
        "MCP input_required result has neither requests nor state"
    );
    Ok(params)
}
