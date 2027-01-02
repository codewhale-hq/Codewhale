use super::*;

impl Engine {
    /// Decide one code round of an `rlm` call's recursive sub-turn. The round
    /// is model-written Python, so it is admitted exactly like an inline
    /// ```repl block carrying the same code; the admitted input is returned
    /// unchanged and the sub-turn runs nothing else.
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn gate_rlm_round(
        &mut self,
        nested_gate_env: &mut NestedGateEnv<'_>,
        parent_id: &str,
        seq: usize,
        name: String,
        input: serde_json::Value,
        tool_catalog: &[codewhale_models::Tool],
        active_tool_names: &mut std::collections::HashSet<String>,
        tool_registry: Option<&crate::tools::ToolRegistry>,
        mode: AppMode,
    ) -> crate::tools::codemode::NestedCallVerdict {
        use crate::tools::codemode::{NestedCallVerdict, NestedDecision};
        if self.has_pending_turn_steer() {
            return NestedCallVerdict::Refused {
                error: ToolError::cancelled(NESTED_STEER_REFUSAL),
                decision: NestedDecision::Refused,
            };
        }
        let refused = |reason: String| NestedCallVerdict::Refused {
            error: ToolError::permission_denied(reason),
            decision: NestedDecision::Refused,
        };

        // Same rule as a nested program call: once the posture the `rlm`
        // call started under has changed, no later round runs on it.
        if !nested_gate_env.authority_changed && self.apply_pending_runtime_authority().await {
            nested_gate_env.authority_changed = true;
        }
        if nested_gate_env.authority_changed {
            return refused(
                "permissions changed while this rlm call was running; retry it with the current permissions".to_string(),
            );
        }
        let code = match input.get("code").and_then(Value::as_str) {
            Some(code) if name == super::tool_catalog::CODE_EXECUTION_TOOL_NAME => code.to_string(),
            _ => return refused("an rlm call may only ask to run a code round".to_string()),
        };
        if !code_execution_offered(mode, tool_catalog, nested_gate_env.tool_policy) {
            return refused("code execution is not available on this turn".to_string());
        }
        let block = codewhale_repl::ReplBlock {
            code,
            start_offset: 0,
            end_offset: 0,
        };
        let posture_before = self.applied_runtime_authority();
        let reason = self
            .repl_fence_blocked_reason(
                std::slice::from_ref(&block),
                "a recursive RLM round's Python in a child kernel",
                &format!("{parent_id}.{seq}"),
                nested_gate_env.client,
                nested_gate_env.turn,
                nested_gate_env.tool_policy,
                tool_catalog,
                tool_registry,
                active_tool_names,
                nested_gate_env.tool_call_budget,
                mode,
                nested_gate_env.fleet_denial_guard,
            )
            .await;
        if self.applied_runtime_authority() != posture_before {
            nested_gate_env.authority_changed = true;
        }
        match reason {
            Some(reason) => refused(reason),
            None => NestedCallVerdict::Run {
                name,
                input,
                supports_parallel: false,
                decision: NestedDecision::Auto,
                hook_context: None,
            },
        }
    }
}
