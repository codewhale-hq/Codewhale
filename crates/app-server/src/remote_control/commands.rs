use super::*;

pub(super) const SENT_WHILE_OFF: &str =
    "Remote Control was off when this was sent. Send it again to run it.";

pub(super) const MAY_HAVE_RUN: &str =
    "This may already have run. Check the session before you send it again.";

pub(super) const REFUSE_ON_STOP: Duration = Duration::from_secs(4);

const ACKNOWLEDGE_MAX: Duration = Duration::from_secs(16);

const WORK_PROMPT_FIELDS: [&str; 13] = [
    "type",
    "runId",
    "turnId",
    "prompt",
    "accountModelOwner",
    "profileConstitution",
    "model",
    "modelProvider",
    "modelProviderId",
    "reasoningEffort",
    "mode",
    "requestedMode",
    "workspace",
];

fn exact_fields(value: &Value, required: &[&str], allowed: &[&str]) -> bool {
    value.as_object().is_some_and(|record| {
        required.iter().all(|key| record.contains_key(*key))
            && record.keys().all(|key| allowed.contains(&key.as_str()))
    })
}

pub(super) fn parse_remote_command(
    value: &Value,
    expected_run_id: &str,
) -> Result<RemoteCommand, String> {
    if value.get("runId").and_then(Value::as_str) != Some(expected_run_id) {
        return Err("A remote command targeted a different run.".to_string());
    }
    match value.get("type").and_then(Value::as_str) {
        Some("prompt.request") => {
            let watch_fields = [
                "watchEvent",
                "watch_event",
                "inputProvenance",
                "input_provenance",
            ];
            if watch_fields.iter().any(|key| value.get(*key).is_some())
                || value
                    .get("metadata")
                    .and_then(Value::as_object)
                    .is_some_and(|metadata| {
                        watch_fields.iter().any(|key| metadata.contains_key(*key))
                    })
            {
                return Err("Automatic watch input is unsupported on this local coordinator; use the attested HTTP owner.".to_string());
            }
            if value.get("structuredReview").is_some() && value.get("runtimeBindingId").is_none() {
                return Err(
                    "A native review requires the authenticated Runtime binding.".to_string(),
                );
            }
            if value.get("attachments").is_some() && value.get("runtimeBindingId").is_none() {
                return Err("Attached files are not available from another device yet.".to_string());
            }
            if value.get("images").is_some() && value.get("runtimeBindingId").is_none() {
                return Err("Image input is unavailable for legacy remote Work; use native Runtime or Runtime Chat.".to_string());
            }
            if value.get("requestedMode").and_then(Value::as_str) == Some("plan")
                && value.get("runtimeBindingId").is_none()
            {
                return Err(
                    "Plan mode is not available from another device yet. Choose it on the computer."
                        .to_string(),
                );
            }
            let work_prompt = exact_fields(
                value,
                &["type", "runId", "turnId", "prompt"],
                &WORK_PROMPT_FIELDS,
            ) && ["mode", "requestedMode"]
                .iter()
                .all(|key| value.get(*key).and_then(Value::as_str) != Some("chat"));
            if !work_prompt {
                // A managed Chat prompt has a rich deny-unknown schema. Any
                // field beyond the known Work shape must satisfy that schema
                // in full; missing binding/version/route/tool fields can
                // never downgrade into the permissive Work parser.
                let prompt: RuntimeChatPrompt =
                    serde_json::from_value(value.clone()).map_err(|_| {
                        "Codewhale sent an invalid Runtime Chat prompt contract.".to_string()
                    })?;
                prompt.validate_shape()?;
                if prompt.run_id != expected_run_id {
                    return Err("A Runtime Chat prompt targeted a different run.".to_string());
                }
                return Ok(RemoteCommand::RuntimeChatPrompt(Box::new(prompt)));
            }
            let turn_id = value
                .get("turnId")
                .and_then(Value::as_str)
                .filter(|value| valid_opaque_ref(value))
                .ok_or_else(|| "A remote prompt had no valid turn id.".to_string())?;
            let prompt = value
                .get("prompt")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty() && value.len() <= 128 * 1024)
                .ok_or_else(|| "A remote prompt was empty or oversized.".to_string())?;
            Ok(RemoteCommand::Prompt {
                turn_id: turn_id.to_string(),
                prompt: prompt.to_string(),
            })
        }
        Some("approval.decision") => {
            if !exact_fields(
                value,
                &["type", "runId", "gate", "decision"],
                &["type", "runId", "gate", "decision", "reason"],
            ) {
                return Err("Codewhale sent an invalid approval contract.".to_string());
            }
            let gate = value
                .get("gate")
                .and_then(Value::as_str)
                .filter(|value| valid_opaque_ref(value))
                .ok_or_else(|| "A remote approval had no valid gate id.".to_string())?;
            let approved = match value.get("decision").and_then(Value::as_str) {
                Some("approved") => true,
                Some("denied") => false,
                _ => return Err("A remote approval had an invalid decision.".to_string()),
            };
            Ok(RemoteCommand::Approval {
                gate: gate.to_string(),
                approved,
            })
        }
        Some("run.control") => {
            let rich_runtime_control =
                value.get("runtimeBindingId").is_some() || value.get("runtimeThreadId").is_some();
            if rich_runtime_control {
                let record = value
                    .as_object()
                    .filter(|record| {
                        record.len() == 7
                            && record.contains_key("type")
                            && record.contains_key("runId")
                            && record.contains_key("action")
                            && record.contains_key("reason")
                            && record.contains_key("turnId")
                            && record.contains_key("runtimeBindingId")
                            && record.contains_key("runtimeThreadId")
                    })
                    .ok_or_else(|| {
                        "Codewhale sent an invalid Runtime Chat interrupt contract.".to_string()
                    })?;
                if record.get("action").and_then(Value::as_str) != Some("interrupt") {
                    return Err("Runtime Chat supports only an exact turn interrupt.".to_string());
                }
                let reason = record
                    .get("reason")
                    .and_then(Value::as_str)
                    .filter(|reason| {
                        !reason.trim().is_empty() && reason.len() <= 800 && !reason.contains('\0')
                    })
                    .ok_or_else(|| "A Runtime Chat interrupt reason is invalid.".to_string())?;
                let _ = reason;
                let turn_id = record
                    .get("turnId")
                    .and_then(Value::as_str)
                    .ok_or_else(|| "A Runtime Chat interrupt turn is invalid.".to_string())?
                    .to_string();
                let scope = RuntimeChatControlScope {
                    runtime_binding_id: record
                        .get("runtimeBindingId")
                        .and_then(Value::as_str)
                        .ok_or_else(|| "A Runtime Chat interrupt binding is invalid.".to_string())?
                        .to_string(),
                    runtime_thread_id: record
                        .get("runtimeThreadId")
                        .and_then(Value::as_str)
                        .ok_or_else(|| "A Runtime Chat interrupt thread is invalid.".to_string())?
                        .to_string(),
                };
                scope.validate_for_turn(&turn_id)?;
                return Ok(RemoteCommand::Control {
                    action: RemoteControlRequest::Interrupt,
                    turn_id: Some(turn_id),
                    runtime_chat: Some(scope),
                });
            }
            if !exact_fields(
                value,
                &["type", "runId", "action", "turnId"],
                &["type", "runId", "action", "turnId", "reason"],
            ) {
                return Err("Codewhale sent an invalid run-control contract.".to_string());
            }
            let action = match value.get("action").and_then(Value::as_str) {
                Some("interrupt") => RemoteControlRequest::Interrupt,
                Some("cancel") => RemoteControlRequest::Cancel,
                _ => return Err("A remote run-control command had an invalid action.".to_string()),
            };
            let turn_id = value
                .get("turnId")
                .and_then(Value::as_str)
                .filter(|turn_id| valid_opaque_ref(turn_id))
                .map(ToString::to_string)
                .ok_or_else(|| "A remote run-control command had an invalid turn.".to_string())?;
            Ok(RemoteCommand::Control {
                action,
                turn_id: Some(turn_id),
                runtime_chat: None,
            })
        }
        _ => Err("Codewhale sent an unsupported remote command.".to_string()),
    }
}

pub(super) async fn refuse_command(
    client: &Client,
    enrollment: &LiveEnrollment,
    runner_id: &str,
    run_id: &str,
    listed: &ListedCommand,
    error: &str,
) -> Result<(), String> {
    let kind = listed.command["type"].as_str().unwrap_or("unknown");
    runner_request(
        client,
        enrollment,
        Method::POST,
        &["api", "local-runners", runner_id, "runs", run_id, "events"],
        &[],
        Some(json!({
            "acknowledgements": [CommandAcknowledgement {
                command_seq: listed.seq,
                command_type: kind.chars().take(64).collect(),
                status: "failed".to_string(),
                turn_id: listed.command["turnId"]
                    .as_str()
                    .filter(|turn_id| valid_opaque_ref(turn_id))
                    .map(ToString::to_string),
                error: Some(error.chars().take(800).collect()),
            }],
            "envelopes": [],
        })),
    )
    .await
    .map(|_| ())
}

pub(super) fn transient(error: &str) -> bool {
    error == "Remote control lost its secure connection."
        || ["(408 ", "(429 ", "(500 ", "(502 ", "(503 ", "(504 "]
            .iter()
            .any(|status| error.contains(&format!("rejected a request {status}")))
}

pub(super) fn worth_repolling(error: &str, patient: bool) -> bool {
    (patient && transient(error)) || error.contains("rejected a request (429 ")
}

pub(super) async fn acknowledge(
    client: &Client,
    enrollment: &LiveEnrollment,
    segments: &[&str],
    body: &Option<Value>,
    patient: bool,
) -> Result<(), String> {
    let mut delay = Duration::from_secs(1);
    loop {
        let sent = runner_request(
            client,
            enrollment,
            Method::POST,
            segments,
            &[],
            body.clone(),
        )
        .await;
        match sent {
            Err(error) if patient && transient(&error) && delay < ACKNOWLEDGE_MAX => {
                tokio::time::sleep(delay).await;
                delay *= 2;
            }
            sent => return sent.map(|_| ()),
        }
    }
}

pub(super) async fn refuse_waiting_commands(
    client: &Client,
    enrollment: &LiveEnrollment,
    runner_id: &str,
    attached_run: &str,
    reason: &str,
) -> Result<(), String> {
    let mut runs = list_runs(client, enrollment, runner_id).await?;
    if !runs.iter().any(|run| run == attached_run) {
        runs.push(attached_run.to_string());
    }
    for run_id in runs {
        refuse_run(client, enrollment, runner_id, &run_id, reason).await?;
    }
    Ok(())
}

pub(super) async fn refuse_run(
    client: &Client,
    enrollment: &LiveEnrollment,
    runner_id: &str,
    run_id: &str,
    reason: &str,
) -> Result<u64, String> {
    let mut since = 0;
    loop {
        let listed = list_commands(client, enrollment, runner_id, run_id, since).await?;
        let Some(last) = listed.iter().map(|command| command.seq).max() else {
            return Ok(since);
        };
        for command in &listed {
            let reason = if command.ack_status == "accepted" {
                MAY_HAVE_RUN
            } else {
                reason
            };
            refuse_command(client, enrollment, runner_id, run_id, command, reason).await?;
        }
        since = last;
    }
}

#[cfg(test)]
#[path = "commands_tests.rs"]
mod tests;
