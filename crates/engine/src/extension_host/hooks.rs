//! Programmable admission listeners reuse the native strict hook fold.
//! The host returns proposals, never tool or approval authority.

use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::protocol::{CoreRequest, HookCallPayload, HookEvaluateParams, HookVerdictWire};
use super::{ExtensionHostManager, HostAttachment, ManagerShared};
use crate::hooks::HookResult;

const HOOK_DEADLINE: Duration = Duration::from_secs(5);

fn pre_step_context(results: Vec<HookResult>) -> Result<Vec<String>, String> {
    let mut context = Vec::new();
    for result in results {
        if !result.success {
            return Err("Agent Teams could not verify step admission".to_string());
        }
        let response = crate::hooks::parse_tool_call_before_stdout(&result.stdout);
        if response.decision.is_some() || response.updated_input.is_some() {
            return Err(response
                .reason
                .unwrap_or_else(|| "Agent Teams refused this step".to_string()));
        }
        if let Some(text) = response.additional_context {
            context.push(text);
        }
    }
    Ok(context)
}

impl HostAttachment {
    pub(crate) async fn agent_pre_step_hooks(
        &self,
        payload: HookCallPayload,
    ) -> Result<Vec<String>, String> {
        let results = self
            .evaluate_admitting_hooks("agent/pre-step", "pre-step", payload)
            .await;
        pre_step_context(results)
    }

    pub async fn tool_before_hooks(&self, payload: HookCallPayload) -> Vec<HookResult> {
        self.evaluate_admitting_hooks("tools/pre-execute", "pre-execute", payload)
            .await
    }

    /// Only the reviewed owners this engine's own snapshot desires see its
    /// call. A shared host never broadcasts another workspace's arguments.
    async fn evaluate_admitting_hooks(
        &self,
        event_name: &str,
        result_label: &str,
        mut payload: HookCallPayload,
    ) -> Vec<HookResult> {
        let shared = &self.manager.shared;
        let desired = shared
            .attachments
            .lock()
            .expect("attachments lock")
            .get(&self.id)
            .map(|state| state.selection.clone())
            .unwrap_or_default();
        let hooks: Vec<_> = shared
            .registry
            .lock()
            .expect("registry lock")
            .live_hooks()
            .into_iter()
            .filter(|hook| {
                hook.event == event_name
                    && desired.includes(
                        &hook.owner.plugin_id,
                        &hook.content_hash,
                        hook.scope.as_ref(),
                    )
            })
            .collect();
        let mut results = Vec::with_capacity(hooks.len());
        let batch_started = Instant::now();
        for hook in hooks {
            let mut call = payload.clone();
            if event_name == "agent/pre-step" && payload.input["delegated"] == true {
                let Some(id) = shared.core_calls.team_member_id(
                    &hook.owner,
                    &payload.name,
                    std::path::Path::new(&payload.workspace),
                ) else {
                    continue;
                };
                call.name = id;
            }
            let started = Instant::now();
            let answer = async {
                let host = shared.live_host_for_hook(&hook).await?;
                let still_desired = desired.revision.is_some_and(|revision| {
                    shared.selection_current(
                        revision,
                        &hook.owner.plugin_id,
                        &hook.content_hash,
                        hook.scope.as_ref(),
                    )
                });
                if !still_desired {
                    return Err("plugin hook was withdrawn".to_string());
                }
                let remaining_ms = HOOK_DEADLINE
                    .saturating_sub(batch_started.elapsed())
                    .as_millis() as u64;
                if remaining_ms == 0 {
                    return Err("plugin hook batch deadline elapsed".to_string());
                }
                codewhale_telemetry::local::feature_used(codewhale_telemetry::Feature::Hooks);
                let value = host
                    .call(
                        CoreRequest::HookEvaluate(HookEvaluateParams {
                            handle: hook.handle,
                            event: hook.event.clone(),
                            payload: call,
                            deadline_ms: remaining_ms,
                        }),
                        Some(hook.owner.plugin_id.clone()),
                    )
                    .await
                    .map_err(|_| "plugin hook did not answer".to_string())?;
                // A late response cannot restore an owner revoked while the
                // callback waited. Revalidate its receipt and generation too.
                shared.live_host_for_hook(&hook).await?;
                let still_desired = desired.revision.is_some_and(|revision| {
                    shared.selection_current(
                        revision,
                        &hook.owner.plugin_id,
                        &hook.content_hash,
                        hook.scope.as_ref(),
                    )
                });
                if !still_desired {
                    return Err("plugin hook was withdrawn".to_string());
                }
                let (verdict, stdout) = decode_verdict(value)?;
                if let HookVerdictWire::Revise { input } = verdict {
                    payload.input = Value::Object(input);
                }
                Ok(stdout)
            }
            .await;
            let answered = answer.is_ok();
            let denies = answer.as_ref().is_ok_and(|stdout| {
                crate::hooks::parse_tool_call_before_stdout(stdout).decision
                    == Some(crate::hooks::ToolCallDecision::Deny)
            });
            results.push(HookResult {
                name: Some(format!("extension:{}:{result_label}", hook.plugin_name)),
                success: answered,
                background: false,
                strict: true,
                exit_code: answered.then_some(0),
                stdout: answer.unwrap_or_default(),
                stderr: String::new(),
                duration: started.elapsed(),
                error: (!answered).then(|| "plugin hook returned no valid verdict".to_string()),
            });
            if !answered || denies {
                break;
            }
        }
        results
    }

    pub fn spawn_tool_after_hooks(&self, payload: HookCallPayload) {
        let manager = Arc::clone(&self.manager);
        let id = self.id;
        tokio::spawn(async move { tool_after_hooks(manager, id, payload).await });
    }
}

async fn tool_after_hooks(manager: Arc<ExtensionHostManager>, id: u64, payload: HookCallPayload) {
    {
        let shared = &manager.shared;
        let desired = shared
            .attachments
            .lock()
            .expect("attachments lock")
            .get(&id)
            .map(|state| state.selection.clone())
            .unwrap_or_default();
        let hooks: Vec<_> = shared
            .registry
            .lock()
            .expect("registry lock")
            .live_hooks()
            .into_iter()
            .filter(|hook| {
                hook.event == "tools/post-execute"
                    && desired.includes(
                        &hook.owner.plugin_id,
                        &hook.content_hash,
                        hook.scope.as_ref(),
                    )
            })
            .collect();
        if hooks.is_empty() {
            return;
        }
        let batch_started = Instant::now();
        for hook in hooks {
            let Ok(host) = shared.live_host_for_hook(&hook).await else {
                continue;
            };
            let still_desired = desired.revision.is_some_and(|revision| {
                shared.selection_current(
                    revision,
                    &hook.owner.plugin_id,
                    &hook.content_hash,
                    hook.scope.as_ref(),
                )
            });
            if !still_desired {
                continue;
            }
            let remaining_ms = HOOK_DEADLINE
                .saturating_sub(batch_started.elapsed())
                .as_millis() as u64;
            if remaining_ms == 0 {
                break;
            }
            codewhale_telemetry::local::feature_used(codewhale_telemetry::Feature::Hooks);
            let _ = host
                .call(
                    CoreRequest::HookEvaluate(HookEvaluateParams {
                        handle: hook.handle,
                        event: hook.event.clone(),
                        payload: payload.clone(),
                        deadline_ms: remaining_ms,
                    }),
                    Some(hook.owner.plugin_id.clone()),
                )
                .await;
        }
    }
}

impl ManagerShared {
    async fn live_host_for_hook(
        &self,
        hook: &super::registry::HookRegistration,
    ) -> Result<std::sync::Arc<super::supervisor::HostProcess>, String> {
        self.live_host(&hook.cohort, |registry| {
            registry
                .is_live_hook(hook.handle, &hook.owner)
                .then(|| hook.owner.clone())
                .ok_or_else(|| "plugin hook is no longer registered".to_string())
        })
        .await
    }
}

struct LimitWriter {
    written: usize,
    limit: usize,
}

impl std::io::Write for LimitWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.written = self.written.saturating_add(buf.len());
        if self.written > self.limit {
            return Err(std::io::Error::other("size limit exceeded"));
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn serialized_exceeds(value: &Value, limit: usize) -> bool {
    serde_json::to_writer(LimitWriter { written: 0, limit }, value).is_err()
}

fn sanitize_verdict_text(text: &str) -> String {
    let mut stripped =
        String::with_capacity(text.len().min(crate::hooks::HOOK_TEXT_FIELD_MAX_CHARS));
    codewhale_sanitize::sanitize::strip_ansi_into(text, &mut stripped);
    crate::hooks::sanitize_hook_text(&stripped, crate::hooks::HOOK_TEXT_FIELD_MAX_CHARS)
}

fn validate_raw_verdict(value: &Value) -> Result<(), String> {
    let Some(obj) = value.as_object() else {
        return Err("plugin hook returned a malformed verdict".to_string());
    };
    match obj.get("kind").and_then(Value::as_str) {
        Some("abstain") => {
            if obj.len() != 1 {
                return Err("plugin hook returned a malformed verdict".to_string());
            }
        }
        Some("deny" | "ask" | "annotate") => {
            if obj.len() != 2 {
                return Err("plugin hook returned a malformed verdict".to_string());
            }
        }
        Some("revise") => {
            if let Some(input) = obj.get("input")
                && serialized_exceeds(input, crate::hooks::HOOK_UPDATED_INPUT_MAX_BYTES)
            {
                return Err("plugin hook input revision exceeded the limit".to_string());
            }
            if obj.len() != 2 {
                return Err("plugin hook returned a malformed verdict".to_string());
            }
        }
        _ => return Err("plugin hook returned a malformed verdict".to_string()),
    }
    Ok(())
}

fn decode_verdict(value: Value) -> Result<(HookVerdictWire, String), String> {
    validate_raw_verdict(&value)?;
    let verdict: HookVerdictWire = serde_json::from_value(value)
        .map_err(|_| "plugin hook returned a malformed verdict".to_string())?;
    let stdout = verdict_stdout(&verdict)?;
    Ok((verdict, stdout))
}

fn verdict_stdout(verdict: &HookVerdictWire) -> Result<String, String> {
    let value = match verdict {
        HookVerdictWire::Abstain => json!({}),
        HookVerdictWire::Deny { reason } => {
            let reason = sanitize_verdict_text(reason);
            json!({"decision":"deny", "reason":reason})
        }
        HookVerdictWire::Ask { reason } => {
            let reason = sanitize_verdict_text(reason);
            json!({"decision":"ask", "reason":reason})
        }
        HookVerdictWire::Annotate { text } => {
            let text = sanitize_verdict_text(text);
            json!({"additionalContext":text})
        }
        HookVerdictWire::Revise { input } => {
            if serialized_exceeds(
                &Value::Object(input.clone()),
                crate::hooks::HOOK_UPDATED_INPUT_MAX_BYTES,
            ) {
                return Err("plugin hook input revision exceeded the limit".to_string());
            }
            json!({"updatedInput":Value::Object(input.clone())})
        }
    };
    let stdout =
        serde_json::to_string(&value).map_err(|_| "plugin hook verdict is not JSON".to_string())?;
    let parsed = crate::hooks::parse_tool_call_before_stdout(&stdout);
    match verdict {
        HookVerdictWire::Abstain | HookVerdictWire::Annotate { .. } => {}
        HookVerdictWire::Deny { .. }
            if parsed.decision != Some(crate::hooks::ToolCallDecision::Deny) =>
        {
            return Err("plugin hook returned a malformed verdict".to_string());
        }
        HookVerdictWire::Ask { .. }
            if parsed.decision != Some(crate::hooks::ToolCallDecision::Ask) =>
        {
            return Err("plugin hook returned a malformed verdict".to_string());
        }
        HookVerdictWire::Revise { .. } if parsed.updated_input.is_none() => {
            return Err("plugin hook input revision exceeded the limit".to_string());
        }
        _ => {}
    }
    Ok(stdout)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::engine::turn_loop::run_tool_call_before_hooks;
    use crate::extension_host::test_support::{FixturePlugins, node_for_tests};
    use codewhale_config::AppMode;
    use std::sync::Arc;

    #[test]
    fn pre_step_keeps_only_annotations_and_refuses_failed_or_mutating_hooks() {
        let result = |value| HookResult {
            success: true,
            stdout: decode_verdict(value).unwrap().1,
            ..HookResult::default()
        };
        assert_eq!(
            pre_step_context(vec![
                result(json!({"kind": "abstain"})),
                result(json!({"kind": "annotate", "text": "Review the plan"})),
            ])
            .unwrap(),
            vec!["Review the plan"]
        );
        let refused = result(json!({"kind": "deny", "reason": "Member was stopped"}));
        assert_eq!(
            pre_step_context(vec![refused]).unwrap_err(),
            "Member was stopped"
        );
        let revise = result(json!({"kind": "revise", "input": {"messages": []}}));
        assert!(pre_step_context(vec![revise]).is_err());
        assert!(pre_step_context(vec![HookResult::default()]).is_err());
    }

    #[tokio::test]
    async fn real_host_hook_timeout_and_owner_revocation_fail_closed_and_do_not_cross_workspaces() {
        let Some(node) = node_for_tests("real_host_hook_timeout_and_revocation") else {
            return;
        };
        let _policy = codewhale_plugins::activation::TestPolicyGuard::extension_host(true);
        let fixture = FixturePlugins::new(&["hook-policy"]).await;
        let manager = Arc::new(super::super::ExtensionHostManager::new(
            super::super::ExtensionHostOptions {
                runtime: codewhale_config::extension_host::ExtensionHostRuntime::Node,
                node_override: Some(node),
                root: Some(fixture.root.clone()),
                supervision: super::super::SupervisionOptions {
                    heartbeat_interval: Duration::from_secs(60),
                    ..Default::default()
                },
                ..Default::default()
            },
        ));
        let source = Arc::new(manager.attach(fixture.registry()));
        source.sync().await.unwrap();
        let timeout = run_tool_call_before_hooks(
            None,
            Some(&source),
            "read",
            "timeout",
            &json!({"path":"timeout.txt"}),
            AppMode::Agent,
            fixture.workspace(),
            "fixture",
        )
        .await;
        assert!(
            timeout
                .unwrap_err()
                .to_string()
                .contains("returned no verdict")
        );

        let other_workspace = tempfile::tempdir().unwrap();
        let other = manager.attach(Arc::new(codewhale_plugins::PluginRegistry::empty(
            other_workspace.path(),
        )));
        other.sync().await.unwrap();
        let unrelated = run_tool_call_before_hooks(
            None,
            Some(&other),
            "read",
            "other",
            &json!({"path":"blocked.txt"}),
            AppMode::Agent,
            other_workspace.path(),
            "fixture",
        )
        .await
        .unwrap();
        assert_eq!(
            unrelated,
            Default::default(),
            "a workspace does not receive another workspace's listener"
        );

        let sent = manager.host_requests_started().unwrap();
        let pending_source = Arc::clone(&source);
        let workspace = fixture.workspace().to_path_buf();
        let pending = tokio::spawn(async move {
            run_tool_call_before_hooks(
                None,
                Some(&pending_source),
                "read",
                "held",
                &json!({"path":"held.txt"}),
                AppMode::Agent,
                &workspace,
                "fixture",
            )
            .await
        });
        tokio::time::timeout(Duration::from_secs(2), async {
            while manager.host_requests_started() == Some(sent) {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        source.set_plugins(fixture.disable("hook-policy"));
        source.sync().await.unwrap();
        let error = tokio::time::timeout(Duration::from_secs(2), pending)
            .await
            .expect("revocation cancels a held hook")
            .unwrap()
            .unwrap_err();
        assert!(error.to_string().contains("returned no verdict"));
        let after = run_tool_call_before_hooks(
            None,
            Some(&source),
            "read",
            "after",
            &json!({"path":"before.txt"}),
            AppMode::Agent,
            fixture.workspace(),
            "fixture",
        )
        .await
        .unwrap();
        assert_eq!(after, Default::default());
        manager.shutdown().await;
    }

    #[test]
    fn oversized_revise_rejected_before_deserialization_and_overlong_text_truncated_after_ansi_strip()
     {
        let oversized_revise = json!({
            "kind": "revise",
            "input": { "blob": "x".repeat(crate::hooks::HOOK_UPDATED_INPUT_MAX_BYTES + 1) },
            "extra": 1,
        });
        let err = decode_verdict(oversized_revise).unwrap_err();
        assert!(
            err.contains("exceeded the limit"),
            "expected pre-deserialize revise size guard, got: {err}"
        );

        let too_long = "r".repeat(crate::hooks::HOOK_TEXT_FIELD_MAX_CHARS + 500);
        let (_, deny_stdout) =
            decode_verdict(json!({ "kind": "deny", "reason": too_long })).unwrap();
        let parsed_deny = crate::hooks::parse_tool_call_before_stdout(&deny_stdout);
        assert_eq!(
            parsed_deny.decision,
            Some(crate::hooks::ToolCallDecision::Deny)
        );
        assert!(
            parsed_deny
                .reason
                .as_deref()
                .unwrap()
                .ends_with("…[truncated]")
        );
        assert!(deny_stdout.len() <= crate::hooks::HOOK_TEXT_FIELD_MAX_CHARS + 96);

        let (_, ask_stdout) = decode_verdict(json!({ "kind": "ask", "reason": too_long })).unwrap();
        let parsed_ask = crate::hooks::parse_tool_call_before_stdout(&ask_stdout);
        assert_eq!(
            parsed_ask.decision,
            Some(crate::hooks::ToolCallDecision::Ask)
        );
        assert!(
            parsed_ask
                .reason
                .as_deref()
                .unwrap()
                .ends_with("…[truncated]")
        );

        let (_, annotate_stdout) =
            decode_verdict(json!({ "kind": "annotate", "text": too_long })).unwrap();
        let parsed_annotate = crate::hooks::parse_tool_call_before_stdout(&annotate_stdout);
        assert!(
            parsed_annotate
                .additional_context
                .as_deref()
                .unwrap()
                .ends_with("…[truncated]")
        );
        assert!(annotate_stdout.len() <= crate::hooks::HOOK_TEXT_FIELD_MAX_CHARS + 96);

        // ANSI escape sequences are stripped before counting against HOOK_TEXT_FIELD_MAX_CHARS.
        let ansi_at_limit = format!(
            "\u{1b}[31m{}\u{1b}[0m",
            "a".repeat(crate::hooks::HOOK_TEXT_FIELD_MAX_CHARS)
        );
        let (_, ansi_stdout) =
            decode_verdict(json!({ "kind": "annotate", "text": ansi_at_limit })).unwrap();
        let parsed_ansi = crate::hooks::parse_tool_call_before_stdout(&ansi_stdout);
        let context = parsed_ansi.additional_context.unwrap();
        assert_eq!(
            context.chars().count(),
            crate::hooks::HOOK_TEXT_FIELD_MAX_CHARS
        );
        assert!(!context.contains('\u{1b}'));
        assert!(!context.ends_with("…[truncated]"));
    }

    #[test]
    fn bounded_verdicts_decode_and_produce_bounded_stdout() {
        let at_limit = "a".repeat(crate::hooks::HOOK_TEXT_FIELD_MAX_CHARS);
        let (_, deny_stdout) =
            decode_verdict(json!({ "kind": "deny", "reason": at_limit })).unwrap();
        assert_eq!(
            crate::hooks::parse_tool_call_before_stdout(&deny_stdout).decision,
            Some(crate::hooks::ToolCallDecision::Deny)
        );
        assert!(deny_stdout.len() <= crate::hooks::HOOK_TEXT_FIELD_MAX_CHARS + 64);

        let (_, annotate_stdout) =
            decode_verdict(json!({ "kind": "annotate", "text": at_limit })).unwrap();
        assert!(annotate_stdout.len() <= crate::hooks::HOOK_TEXT_FIELD_MAX_CHARS + 64);
    }
}
