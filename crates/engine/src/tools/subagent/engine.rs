//! Captured child authority projected onto the canonical Engine registry.
//! This module owns no model loop, tool registry, approval decision or history.
use super::*;

/// Captured billing origin and the existing worker projection only. This
/// carries no ChildGrant, tool/config authority, job, kernel or new ledger.
#[derive(Clone)]
pub struct ChildAccountingProjection {
    cost_scope: crate::cost_status::CostScopeToken,
    accounting_origin: Option<crate::cost_status::NativeUsageOrigin>,
    manager: SharedSubAgentManager,
    mailbox: Option<Mailbox>,
    owner: String,
}
impl ChildAccountingProjection {
    pub(super) fn capture(runtime: &SubAgentRuntime, owner: &str) -> Self {
        let accounting_origin = {
            let origin = runtime.context.accounting_origin.clone();
            #[cfg(any(test, feature = "test-support"))]
            let origin = origin.or_else(|| runtime.accounting_origin.test_session_origin());
            origin
        };
        let cost_scope = accounting_origin.as_ref().map_or(
            runtime.accounting_origin.cost_scope,
            crate::cost_status::NativeUsageOrigin::scope,
        );
        Self {
            cost_scope,
            accounting_origin,
            manager: runtime.manager.clone(),
            mailbox: runtime.mailbox.clone(),
            owner: owner.to_owned(),
        }
    }
    pub fn publish(
        &self,
        record: &crate::cost_status::RuntimeUsageRecord,
    ) -> std::io::Result<Option<u64>> {
        crate::cost_status::record_runtime_usage(
            self.cost_scope,
            self.accounting_origin.as_ref(),
            record,
        );
        let reported = record.settlement.as_ref().is_some_and(|revision| {
            revision.coverage == crate::llm_client::ProviderUsageCoverage::Reported
                || (revision.coverage == crate::llm_client::ProviderUsageCoverage::Incomplete
                    && record.usage.usage != Usage::default())
        });
        if reported && let Some(mailbox) = &self.mailbox {
            let _ = mailbox.send(MailboxMessage::usage_record(&self.owner, record.clone()));
        }
        Ok(reported
            .then(|| priced_usd_microusd(&record.usage.route.audit_frozen(&record.usage.usage)))
            .flatten())
    }

    async fn publish_async(
        &self,
        record: &crate::cost_status::RuntimeUsageRecord,
    ) -> std::io::Result<Option<u64>> {
        let accounting = self.clone();
        let record = record.clone();
        #[cfg(any(test, feature = "test-support"))]
        let origin = crate::cost_status::test_cost_scope_id();
        codewhale_runtime::runtime_control::owner_work(move || {
            #[cfg(any(test, feature = "test-support"))]
            let _origin = crate::cost_status::bind_test_cost_scope(origin);
            accounting.publish(&record).map_err(anyhow::Error::from)
        })
        .await
        .map_err(std::io::Error::other)
    }

    pub async fn project_settled(
        &self,
        record: &crate::cost_status::RuntimeUsageRecord,
    ) -> std::io::Result<()> {
        let manager = self.manager.clone();
        let owner = self.owner.clone();
        let record = record.clone();
        codewhale_runtime::runtime_control::owner_work(move || {
            let mut manager = manager.blocking_write();
            manager.record_worker_source(&owner, &record)?;
            Ok(())
        })
        .await
        .map_err(std::io::Error::other)
    }

    pub(super) async fn publish_auxiliary_usage(
        &self,
        record: &crate::cost_status::RuntimeUsageRecord,
    ) {
        if let Err(error) = self.publish_async(record).await {
            tracing::warn!(
                target: "subagent",
                owner = %self.owner,
                %error,
                "auxiliary review usage publication failed"
            );
        }
        if let Err(error) = self.project_settled(record).await {
            tracing::warn!(
                target: "subagent",
                owner = %self.owner,
                %error,
                "auxiliary review usage projection failed"
            );
        }
    }
}

pub const CHILD_APPROVAL_TIMEOUT: Duration = Duration::from_secs(60);

pub(crate) fn settled_by_withdrawal(
    withdrawn: &mut HashSet<String>,
    id: &impl AsRef<str>,
    decision: &std::result::Result<ChildApprovalReply, tokio::sync::oneshot::error::RecvError>,
) -> bool {
    decision.is_err() && withdrawn.remove(id.as_ref())
}

#[derive(Clone)]
pub struct ChildAuthority {
    pub grant: codewhale_agent_contract::worker_profile::ChildGrant,
    pub(super) disallowed_tools: Vec<String>,
    pub(super) accept_edits: bool,
    pub agent_type: FleetRole,
    pub owner_agent_id: String,
    pub owner_agent_name: String,
    pub(super) coordination_manager: SharedSubAgentManager,
    pub(super) enforce_write_claim: bool,
    pub runtime: SubAgentRuntime,
    pub person_wait: Arc<PersonWaitClock>,
    pub executed_actions:
        Arc<std::sync::Mutex<Vec<crate::core::authority::auto_review::AutoReviewChildAction>>>,
}
impl std::fmt::Debug for ChildAuthority {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ChildAuthority")
            .field("owner", &self.owner_agent_id)
            .field("grant", &self.grant)
            .finish_non_exhaustive()
    }
}
impl ChildAuthority {
    const ACTION_ALIASES: &'static [(&'static str, &'static str, &'static str)] =
        CANONICAL_ACTION_ALIASES;
    pub fn capture(
        runtime: SubAgentRuntime,
        agent_type: FleetRole,
        owner_agent_id: String,
        owner_agent_name: String,
        explicit_allowed_tools: Option<Vec<String>>,
    ) -> Arc<Self> {
        let parent_shell = if !runtime
            .context
            .features
            .enabled(codewhale_runtime::features::Feature::ShellTool)
            || tool_denied(Some(&runtime.context.disallowed_tools), "bash")
        {
            ShellPolicy::None
        } else {
            ShellPolicy::from_legacy_allow_shell(runtime.allow_shell)
        };
        let mut effective = runtime.worker_profile.clone();
        effective.shell = effective.shell.min_with(parent_shell);
        let scope = intersect_explicit_tool_scope(&effective.tools, explicit_allowed_tools);
        let grant = codewhale_agent_contract::worker_profile::ChildGrant::resolve(
            &agent_type,
            &effective,
            scope,
            !runtime.would_exceed_depth(),
        );
        let executed_actions = runtime
            .manager
            .try_read()
            .ok()
            .and_then(|manager| manager.executed_actions_handle(&owner_agent_id))
            .unwrap_or_default();
        Arc::new(Self {
            grant,
            disallowed_tools: effective.denied_tools,
            accept_edits: runtime.accept_edits,
            agent_type,
            owner_agent_id,
            owner_agent_name,
            coordination_manager: runtime.manager.clone(),
            enforce_write_claim: true,
            runtime,
            person_wait: Arc::new(PersonWaitClock::default()),
            executed_actions,
        })
    }
    /// One child builder used by Core's actual turn registry. The supplied
    /// runtime already carries the exact turn route and nested completion inbox.
    pub fn tool_registry_builder(
        &self,
        runtime: SubAgentRuntime,
        todos: SharedTodoList,
    ) -> ToolRegistryBuilder {
        ToolRegistryBuilder::new().with_full_agent_surface_options(
            Some(runtime.client.clone()),
            runtime.model.clone(),
            runtime.manager.clone(),
            runtime.clone(),
            runtime.agent_tool_surface_options.clone(),
            todos,
        )
    }
    pub fn accounting_projection(&self) -> ChildAccountingProjection {
        ChildAccountingProjection::capture(&self.runtime, &self.owner_agent_id)
    }
    pub fn usage_origin(&self) -> Option<crate::cost_status::NativeUsageOrigin> {
        let origin = self.runtime.context.accounting_origin.clone();
        #[cfg(any(test, feature = "test-support"))]
        let origin = origin.or_else(|| self.runtime.accounting_origin.test_session_origin());
        origin
    }
    pub fn accounting_origin(&self) -> (crate::cost_status::CostScopeToken, String, String) {
        (
            self.runtime.accounting_origin.cost_scope,
            self.runtime.accounting_origin.session_id.clone(),
            self.owner_agent_id.clone(),
        )
    }
    pub async fn settle_response(
        &self,
        record: &crate::cost_status::RuntimeUsageRecord,
    ) -> std::io::Result<()> {
        let accounting = self.accounting_projection();
        accounting.publish_async(record).await?;
        accounting.project_settled(record).await
    }
    pub async fn project_settled_response(
        &self,
        record: &crate::cost_status::RuntimeUsageRecord,
    ) -> std::io::Result<()> {
        self.accounting_projection().project_settled(record).await
    }
    pub fn new_execution_id(&self) -> String {
        new_child_execution_id(&self.owner_agent_id)
    }
    pub fn pause_person_wait(&self) -> PersonWaitPause {
        self.person_wait.pause()
    }
    pub fn nested_runtime(
        &self,
        context: ToolContext,
        completion: mpsc::Sender<SubAgentCompletion>,
        fork: SubAgentForkContext,
    ) -> SubAgentRuntime {
        let mut runtime = self.runtime.clone();
        runtime.context = context;
        runtime.parent_agent_id = Some(self.owner_agent_id.clone());
        runtime.worker_profile.shell = self.grant.shell_policy();
        runtime.agent_tool_surface_options.shell_policy = self.grant.shell_policy();
        runtime.parent_completion_tx = Some(completion);
        runtime.fork_context = Some(fork);
        runtime
    }
    pub fn typed_error(error: anyhow::Error) -> ToolError {
        match error.downcast::<ToolError>() {
            Ok(error) => error,
            Err(error) => ToolError::permission_denied(error.to_string()),
        }
    }
    pub fn validate_context(&self, context: &ToolContext) -> std::result::Result<(), ToolError> {
        if context.workspace != self.runtime.context.workspace
            || context.owner_agent_id.as_deref() != Some(self.owner_agent_id.as_str())
            || context.state_namespace != self.runtime.context.state_namespace
        {
            return Err(ToolError::permission_denied(
                "child caller identity or workspace changed before dispatch",
            ));
        }
        if context
            .cancel_token
            .as_ref()
            .is_some_and(CancellationToken::is_cancelled)
            || self.runtime.cancel_token.is_cancelled()
        {
            return Err(ToolError::cancelled("child dispatch cancelled"));
        }
        Ok(())
    }
    pub async fn run_tool_bounded<F, T>(&self, future: F) -> std::result::Result<T, ToolError>
    where
        F: std::future::Future<Output = std::result::Result<T, ToolError>>,
    {
        let deadline = budget_handback::wall_deadline(&self.runtime);
        match run_tool_with_person_aware_timeout(
            self.runtime.tool_timeout,
            deadline,
            &self.person_wait,
            future,
        )
        .await
        {
            Some(result) => result,
            None => Err(ToolError::execution_failed(
                "child tool or original work deadline exhausted",
            )),
        }
    }
    pub fn approval_receipt_store(
        &self,
    ) -> std::result::Result<crate::approval_log::ApprovalReceiptStore, String> {
        self.runtime
            .approval_receipt_store
            .clone()
            .unwrap_or_else(|| Err("child caller has no captured approval receipt store".into()))
    }
    pub fn context(self: &Arc<Self>) -> ToolContext {
        let mut context = self
            .runtime
            .context
            .clone()
            .with_owner_agent(self.owner_agent_id.clone(), self.owner_agent_name.clone())
            .with_shell_policy(self.grant.shell_policy());
        context.disallowed_tools = self.disallowed_tools.clone();
        context.child_host = Some(self.clone());
        context
    }
    pub fn validate(&self, registry: &ToolRegistry, name: &str, input: &Value) -> Result<()> {
        if !self.grant.desktop && is_machine_control_tool(name) {
            return Err(admission_denied(format!(
                "[tool.family.denied] Desktop/computer-control tool `{name}` is not available to sub-agents. Run it in the parent session instead, or ask the user."
            )));
        }
        if codewhale_tools::names::is_interactive_tool(name)
            && !codewhale_tools::names::explicit_scope_names(self.grant.scope.as_deref(), name)
        {
            return Err(admission_denied(format!(
                "[tool.family.denied] `{name}` waits for a person and is not available to sub-agents unless their tools list names it. Decide with the evidence you have and report open questions in your result."
            )));
        }
        if self.grant_blocks_tool(registry, name) {
            return Err(admission_denied(format!(
                "Tool {name} is not available to this read-only worker because its process path does not share the hardened evidence boundary. Use read/search, classifier-bounded bash reads, or the verifier's bounded Run tool instead."
            )));
        }
        let action = input.get("action").and_then(Value::as_str);
        if self.grant.surface == codewhale_agent_contract::worker_profile::ToolSurface::Evidence
            && name == "Web"
            && !matches!(action, Some("search" | "fetch"))
        {
            return Err(admission_denied(
                "Tool Web is limited to search/fetch in the read-only evidence profile",
            ));
        }
        if name == "agent" {
            match parse_agent_tool_action(input) {
                Ok(parsed_action) => {
                    let action_name = parsed_action.canonical_name();
                    if !self.agent_action_permitted(action_name) {
                        if matches!(parsed_action, AgentToolAction::Claim) {
                            return Err(admission_denied(format!(
                                "agent action=claim widens an enforced write scope, and the Fleet role `{role}` has no write authority to widen. Use an `implement` or `general` role.",
                                role = self.agent_type.as_str()
                            )));
                        }
                        if matches!(parsed_action, AgentToolAction::Release) {
                            return Err(admission_denied(format!(
                                "agent action=release requires write authority, and the Fleet role `{role}` has no write authority. Use an `implement` or `general` role.",
                                role = self.agent_type.as_str()
                            )));
                        }
                        return Err(admission_denied(format!(
                            "agent action={action_name} is not permitted for this sub-agent role `{role}`.",
                            role = self.agent_type.as_str()
                        )));
                    }
                }
                Err(_) if !self.grant.spawn && !self.runtime.fleet_coordination_active() => {
                    return Err(admission_denied(
                        "Tool agent not allowed for this sub-agent; report the blocked probe to the parent instead of working around it",
                    ));
                }
                Err(_) => {}
            }
        }
        let family_action_allowed = if !Self::ACTION_ALIASES
            .iter()
            .any(|(family, _, _)| *family == name)
        {
            true
        } else if let Some(action) = action {
            self.is_action_allowed(name, action)
        } else {
            self.grant
                .scope
                .as_ref()
                .is_none_or(|list| list.iter().any(|allowed| allowed == name))
        };
        if !self.is_tool_allowed(name) || !family_action_allowed {
            return Err(admission_denied(format!(
                "Tool {name} not allowed for this sub-agent; report the blocked probe to the parent instead of working around it"
            )));
        }
        // #3217: authoritative per-role posture — read-only roles cannot mutate
        // and non-`Full`-shell roles cannot run shell, regardless of whether
        // the parent session is auto-approved. This closes the auto-approve
        // bypass where a read-only child could quietly write or shell out.
        if let Some(grant) = registry.delegated_mcp_read(name) {
            if !self.grant.network
                || !self
                    .grant
                    .scope
                    .as_ref()
                    .is_some_and(|scope| scope.iter().any(|entry| entry == name))
            {
                return Err(admission_denied(
                    "[role.scope.denied] This connector needs an explicit child tool and network grant.",
                ));
            }
            if !grant.current() {
                return Err(admission_denied(
                    "[role.binding.stale] This connector binding has changed.",
                ));
            }
            if !grant.permits_arguments(input) {
                return Err(admission_denied(
                    "[role.disclosure.denied] This connector payload is outside the delegated read grant.",
                ));
            }
        }
        if !self.posture_permits_tool(registry, name, Some(input)) {
            if crate::mcp::McpPool::is_mcp_tool(name) {
                return Err(admission_denied(
                    "[role.effect.denied] This role requires an operator-authorized connector read.",
                ));
            }
            if self.allows_bounded_readonly_bash(name) {
                // #6015: the same rule text and next steps as the durable
                // authority and the executor, from the one classifier.
                let lane =
                    crate::tools::shell::readonly_enforced_lane_available(registry.context());
                return Err(admission_denied(
                    match crate::tools::shell::agent_readonly_bash_verdict(input) {
                        Err(rejection) => format!(
                            "{} (tool {name}, Fleet role `{role}`)",
                            crate::tools::shell::readonly_refusal(&rejection, lane),
                            role = self.agent_type.as_str(),
                        ),
                        Ok(()) => format!(
                            "[shell.readonly.command] Tool {name} input did not match the bounded read-only shell grammar for Fleet role `{role}`. {guidance}",
                            role = self.agent_type.as_str(),
                            guidance =
                                codewhale_execpolicy::command_safety::readonly_command_help()
                        ),
                    },
                ));
            }
            return Err(admission_denied(format!(
                "[role.posture.denied] Tool {name} is not permitted for the read-only Fleet role `{role}`. Use an `implement` or `general` role (or `custom` with an explicit allowed_tools list) to mutate the workspace or run shell commands.",
                role = self.agent_type.as_str()
            )));
        }
        // Denied network capability cannot be expanded by answering a prompt.
        if self.network_is_denied() {
            reject_network_reaching_input(name, input).map_err(Self::typed_error)?;
        }
        reject_subagent_terminal_takeover(name, input).map_err(Self::typed_error)?;
        if self.write_is_denied() {
            reject_unbounded_verification(name, input, !self.shell_is_denied())
                .map_err(Self::typed_error)?;
        }
        // The centralized envelope check. Everything above is name- or
        // shape-specific; this one is derived from the tool's real capabilities
        // and this call's canonical action, so it also covers the tools no list
        // in this file can name — repository plugins, runtime MCP server tools,
        // and anything registered later. The bounded read-only bash carve-out
        // (#5426/#5438) carries its proven-read-only evidence so the envelope
        // classifies it Bounded instead of refusing it as Executes.
        if let Some(spec) = registry.get(name) {
            crate::tools::execution_envelope::enforce_execution_envelope(
                name,
                input,
                spec.as_ref(),
                self.execution_envelope(),
                self.bounded_readonly_bash_evidence(name, input)
                    || self.member_coordination(spec.as_ref()),
            )
            .map_err(admission_denied)?;
        }
        Ok(())
    }
    pub async fn validate_claim(
        &self,
        registry: &ToolRegistry,
        name: &str,
        input: &Value,
    ) -> Result<Vec<String>> {
        self.validate(registry, name, input)?;
        let canonical = codewhale_execpolicy::canonical_action::canonical_action_alias(name, input);
        let scope_aware_write = matches!(
            canonical,
            "write" | "edit" | "write_file" | "edit_file" | "apply_patch" | "fim_edit"
        ) || (name == "pandoc_convert"
            && input.get("output_path").is_some());
        if scope_aware_write && self.enforce_write_claim {
            let paths = mutation_paths(name, input, &self.runtime.context.workspace)?;
            if paths.is_empty() {
                return Err(admission_denied(format!(
                    "Write tool {name} did not expose a bounded repo-relative target for coordination"
                )));
            }
            let held = self.coordination_manager.clone().read_owned().await;
            let owner = self.owner_agent_id.clone();
            codewhale_runtime::runtime_control::owner_work(move || {
                held.validate_write_scope(&owner, &paths)
                    .map_err(anyhow::Error::msg)
            })
            .await
            .map_err(|error| admission_denied(error.to_string()))?;
        } else if self.enforce_write_claim
            // The typed read-only boundary above already rejected mutation.
            && !self.write_is_denied()
            && !is_internal_coordination_state_tool(name)
            && !registry.get(name).is_some_and(|spec| self.member_coordination(spec.as_ref()))
            // Shell runs are governed by the execution envelope, sandbox and
            // approval posture. The write claim coordinates bounded file
            // tools; it no longer denies a child its shell while a peer writes.
            && !is_unbounded_shell_run(name, input)
            && registry.get(name).is_some_and(|spec| {
                let canonical = canonical_action_alias(name, input);
                let is_shell_control = matches!(
                    canonical,
                    "exec_shell_wait" | "exec_shell_interact" | "exec_shell_cancel"
                );
                let capabilities = spec.capabilities();
                !is_shell_control
                    && (spec.approval_requirement_for(input) == ApprovalRequirement::Suggest
                        || (!spec.is_read_only_for(input)
                            && capabilities.iter().any(|capability| {
                                matches!(
                                    capability,
                                    ToolCapability::WritesFiles
                                        | ToolCapability::ExecutesCode
                                        | ToolCapability::Network
                                )
                            })))
            })
        {
            let held = self.coordination_manager.clone().read_owned().await;
            let owner = self.owner_agent_id.clone();
            let (blocking_peers, same_worktree) =
                codewhale_runtime::runtime_control::owner_work(move || {
                    // A peer-free checkout still requires the exact held origin.
                    // The file/root checks stay on the bounded owner worker.
                    if let Some(claim) = held.shared_write_claim(&owner) {
                        held.validate_coordination_claim_root(&owner, claim)
                            .map_err(anyhow::Error::msg)?;
                        Ok((held.live_peer_shared_write_claim_owners(&owner), false))
                    } else {
                        // The isolated lane carries the same premise: admission
                        // lets several unrelated writers share one worktree on
                        // disjoint claims, and an unbounded command cannot prove
                        // it stays inside the owner's share, so a live
                        // same-worktree peer (ancestor chain exempt, exactly as
                        // at admission) blocks it too.
                        let peers = held.live_peer_same_worktree_claim_owners(&owner);
                        let same_worktree = !peers.is_empty();
                        Ok((peers, same_worktree))
                    }
                })
                .await
                .map_err(|error| admission_denied(error.to_string()))?;
            if !blocking_peers.is_empty() {
                if same_worktree {
                    return Err(admission_denied(format!(
                        "Tool {name} cannot prove a bounded file target while another agent holds a write claim in this same worktree (blocking peers: {}). Use a bounded write tool, wait for the peer to settle, or relaunch the peers with separate worktrees. Disjoint write_roots alone do not constrain arbitrary code.",
                        blocking_peers.join(", ")
                    )));
                }
                return Err(admission_denied(format!(
                    "Tool {name} cannot prove a bounded file target while peers are writing in this shared checkout (blocking peers: {}). Use a bounded write tool, or run executable work that needs writes in an isolated worktree. Disjoint write_roots alone do not constrain arbitrary code.",
                    blocking_peers.join(", ")
                )));
            }
        } else if self.enforce_write_claim
            && !self.write_is_denied()
            && !is_internal_coordination_state_tool(name)
            // Unbounded shell in the isolated lane: admission lets several
            // unrelated writers share one worktree on disjoint claims, and a
            // shell command cannot prove it stays inside the owner's share —
            // so a live same-worktree peer (ancestor chain exempt, the same
            // exemptions claim admission consults) blocks it, exactly as the
            // bounded-tool gate above does in both lanes. The shared checkout
            // keeps its documented rule: shell runs there are governed by the
            // execution envelope, sandbox and approval posture, and a shared
            // peer's claim no longer denies a child its shell.
            && is_unbounded_shell_run(name, input)
        {
            let held = self.coordination_manager.clone().read_owned().await;
            let owner = self.owner_agent_id.clone();
            let blocking_peers = codewhale_runtime::runtime_control::owner_work(move || {
                Ok(held.live_peer_same_worktree_claim_owners(&owner))
            })
            .await
            .map_err(|error| admission_denied(error.to_string()))?;
            if !blocking_peers.is_empty() {
                return Err(admission_denied(format!(
                    "Tool {name} cannot prove a bounded file target while another agent holds a write claim in this same worktree (blocking peers: {}). Use a bounded write tool, wait for the peer to settle, or relaunch the peers with separate worktrees. Disjoint write_roots alone do not constrain arbitrary code.",
                    blocking_peers.join(", ")
                )));
            }
        }
        let observed_paths = if scope_aware_write {
            mutation_paths(name, input, &self.runtime.context.workspace)?
        } else {
            Vec::new()
        };
        Ok(observed_paths)
    }
    pub async fn record_settled_writes(&self, paths: Vec<String>) {
        if paths.is_empty() {
            return;
        }
        let mut manager = self.coordination_manager.write().await;
        let shared_checkout = manager
            .worker_records
            .get(&self.owner_agent_id)
            .is_some_and(|record| {
                normalize_subagent_workspace(&record.spec.workspace)
                    == normalize_subagent_workspace(&manager.workspace)
            });
        if shared_checkout && let Some(mailbox) = self.runtime.mailbox.as_ref() {
            let _ = mailbox.send(MailboxMessage::FileWrites {
                agent_id: self.owner_agent_id.clone(),
                turn_seq: 0,
                paths: paths.clone(),
            });
        }
        if let Some(record) = manager.worker_records.get_mut(&self.owner_agent_id) {
            record.delivery_evidence.observed_writes.extend(paths);
        }
    }
    pub fn delegated_call(&self, registry: &ToolRegistry, name: &str, input: &Value) -> bool {
        if self.bounded_readonly_bash_evidence(name, input) {
            return true;
        }
        registry
            .get(name)
            .is_some_and(|spec| match spec.approval_requirement_for(input) {
                ApprovalRequirement::Auto => true,
                ApprovalRequirement::Suggest => {
                    self.grant.files == codewhale_agent_contract::worker_profile::FileGrant::Write
                        && (((self.accept_edits
                            || Self::role_can_delegate_writes(&self.agent_type))
                            && self.write_targets_pass_exclusions(registry, name, input))
                            || self.workspace_write_carve_out_permits(registry, name, input))
                }
                ApprovalRequirement::Required => false,
            })
    }
    pub fn role_can_delegate_writes(agent_type: &FleetRole) -> bool {
        // Builder is the named implementation role. Custom may write only when
        // its profile, explicit scope, and execution envelope all agree.
        matches!(agent_type, FleetRole::Builder | FleetRole::Custom)
    }

    fn write_targets_pass_exclusions(
        &self,
        registry: &ToolRegistry,
        name: &str,
        input: &Value,
    ) -> bool {
        crate::core::authority::paths_pass_write_carve_out_exclusions(
            &registry.context().workspace,
            &raw_mutation_target_paths(name, input),
        )
    }

    pub fn workspace_write_carve_out_permits(
        &self,
        registry: &ToolRegistry,
        name: &str,
        input: &Value,
    ) -> bool {
        // This is a bounded convenience for write-capable children, not an
        // authority escalation: every target must resolve inside the workspace
        // and still pass sensitive-path, repository-law, and claim checks.
        if self.grant.files != codewhale_agent_contract::worker_profile::FileGrant::Write {
            return false;
        }
        crate::core::authority::paths_within_workspace_write_carve_out(
            &registry.context().workspace,
            &raw_mutation_target_paths(name, input),
        )
    }

    fn member_coordination(&self, spec: &dyn crate::tools::spec::ToolSpec) -> bool {
        spec.allows_team_member(&self.owner_agent_id, &self.runtime.context.workspace)
    }

    pub fn posture_permits_tool(
        &self,
        registry: &ToolRegistry,
        name: &str,
        input: Option<&Value>,
    ) -> bool {
        // Delegation depth governs `agent`; write posture must not accidentally
        // suppress it or turn depth into a mutation permission.
        if name == "agent" {
            return true;
        }
        if let Some(grant) = registry.delegated_mcp_read(name) {
            return grant.current()
                && self.grant.network
                && self
                    .grant
                    .scope
                    .as_ref()
                    .is_some_and(|scope| scope.iter().any(|entry| entry == name))
                && input.is_none_or(|input| grant.permits_arguments(input));
        }
        match registry.get(name) {
            Some(spec) if self.member_coordination(spec.as_ref()) => true,
            Some(spec) => match input.map_or_else(
                || spec.approval_requirement(),
                |input| spec.approval_requirement_for(input),
            ) {
                ApprovalRequirement::Auto => true,
                ApprovalRequirement::Suggest => {
                    self.grant.files == codewhale_agent_contract::worker_profile::FileGrant::Write
                }
                ApprovalRequirement::Required => {
                    // An outbound read needs approval because its payload can
                    // disclose data. That hold does not grant shell/write
                    // authority; network/envelope and parent approval gates
                    // below independently decide whether this child may send it.
                    let capabilities = spec.capabilities();
                    if capabilities.contains(&ToolCapability::ReadOnly)
                        && capabilities.contains(&ToolCapability::Network)
                        && !capabilities.contains(&ToolCapability::ExecutesCode)
                        && !capabilities.contains(&ToolCapability::WritesFiles)
                    {
                        return true;
                    }

                    // #5426 acceptance point 1: the bounded read-only shell.
                    // `allows_bounded_readonly_bash` admits canonical `bash`
                    // to the inspection grant through the raw-shell deny
                    // list; a call the agent read-only classifier proves
                    // mutation-free is Auto-class evidence, not a held
                    // mutation, so the gate must not demand a full shell
                    // grant for it. Judged by the same predicate
                    // `BashTool::execute` enforces under
                    // `ShellPolicy::ReadOnly` (shell.rs), so this admission
                    // can never widen past the execute-time refusal — the
                    // first live dogfood against #5428 was denied all three
                    // canonical inspection commands here because the gate
                    // consulted only `Required` → `Full`.
                    if self.allows_bounded_readonly_bash(name)
                        && input.is_some_and(crate::tools::shell::agent_readonly_bash_input)
                    {
                        return true;
                    }
                    // `Verify` holds process-start authority for the bounded
                    // verification surface; the envelope below still refuses
                    // its ExecutesCode/WritesFiles calls by capability.
                    self.grant.shell >= codewhale_agent_contract::worker_profile::ShellGrant::Verify
                }
            },
            None => true,
        }
    }

    pub fn is_tool_denied(&self, name: &str) -> bool {
        // The shared matcher canonicalizes legacy/lowercase spellings before
        // applying exact or prefix rules. For example `exec_shell*` denies
        // `bash`, and `write_file*` denies `write`, in roots and children alike.
        tool_denied(Some(&self.disallowed_tools), name)
    }

    pub fn allows_bounded_readonly_bash(&self, name: &str) -> bool {
        name == "bash"
            && self.grant.shell == codewhale_agent_contract::worker_profile::ShellGrant::Inspect
    }

    pub fn legacy_action_alias(family: &str, action: &str) -> Option<&'static str> {
        Self::ACTION_ALIASES
            .iter()
            .find_map(|(candidate_family, candidate_action, alias)| {
                (*candidate_family == family && *candidate_action == action).then_some(*alias)
            })
    }

    pub fn is_action_allowed(&self, family: &str, action: &str) -> bool {
        let alias = Self::legacy_action_alias(family, action);
        // Read-only inspection keeps two deliberate evidence carve-outs:
        // classifier-bounded Bash reads and Web search/fetch. They bypass only
        // the coarse family sentinel; action, posture, and envelope checks still
        // reject mutation, arbitrary shell, and non-evidence Web actions.
        let bounded_readonly_bash = self.allows_bounded_readonly_bash(family) && action == "run";
        let web_readonly_action = family.eq_ignore_ascii_case("Web")
            && matches!(action, "search" | "fetch")
            && self.network_is_denied();
        if self.is_tool_denied(family)
            || !bounded_readonly_bash
                && !web_readonly_action
                && alias.is_some_and(|name| self.is_tool_denied(name))
        {
            return false;
        }
        match &self.grant.scope {
            None => true,
            Some(list) => {
                list.iter().any(|name| name.eq_ignore_ascii_case(family))
                    || alias.is_some_and(|alias| explicit_scope_permits(list, alias))
            }
        }
    }

    pub fn is_tool_allowed(&self, name: &str) -> bool {
        if name == "agent" && !self.grant.spawn && !self.runtime.fleet_coordination_active() {
            return false;
        }
        if codewhale_tools::names::is_interactive_tool(name)
            && !codewhale_tools::names::explicit_scope_names(self.grant.scope.as_deref(), name)
        {
            return false;
        }
        if self.is_tool_denied(name) && !self.allows_bounded_readonly_bash(name) {
            return false;
        }
        match &self.grant.scope {
            None => true,
            Some(list) => {
                explicit_scope_permits(list, name)
                    || Self::ACTION_ALIASES.iter().any(|(family, _, alias)| {
                        *family == name && list.iter().any(|allowed| allowed == alias)
                    })
            }
        }
    }

    pub(crate) fn can_collect_background_tests(&self) -> bool {
        use codewhale_agent_contract::worker_profile::{ShellGrant, ToolSurface};
        self.grant.shell == ShellGrant::Full
            && self.grant.surface != ToolSurface::Evidence
            && self.is_tool_allowed("task_shell_wait")
    }

    pub fn grant_blocks_tool(&self, registry: &ToolRegistry, name: &str) -> bool {
        let lower = name.to_ascii_lowercase();
        // Desktop / machine-control is never in a child's grant.
        if !self.grant.desktop && is_machine_control_tool(name) {
            return true;
        }
        if codewhale_tools::names::is_interactive_tool(name)
            && !codewhale_tools::names::explicit_scope_names(self.grant.scope.as_deref(), name)
        {
            return true;
        }
        // Core's virtual search returns this child's filtered catalog; it is
        // not a registered process tool. Scope and deny checks still follow.
        let evidence_tool = codewhale_tools::names::is_tool_search_tool(name)
            || crate::tools::registry::readonly_evidence_tool_name(name)
            || registry
                .get(name)
                .is_some_and(|tool| crate::tools::registry::readonly_evidence_tool(tool.as_ref()));
        // The Evidence surface admits only the hardened evidence tools and
        // `agent` (delegation).
        if self.grant.surface == codewhale_agent_contract::worker_profile::ToolSurface::Evidence
            && lower != "agent"
            && !evidence_tool
            && !registry
                .get(name)
                .is_some_and(|spec| self.member_coordination(spec.as_ref()))
        {
            return true;
        }
        // Below a Full shell grant the raw process surface is gone — except
        // canonical `bash` under Inspect, which the read-only classifier
        // bounds at dispatch.
        let raw_shell = lower == "bash"
            || lower.starts_with("exec_shell")
            || matches!(
                lower.as_str(),
                "exec_wait" | "exec_interact" | "task_shell_start" | "task_shell_wait"
            )
            || lower.starts_with("terminal/")
            || lower.starts_with("terminal_");
        raw_shell
            && self.grant.shell < codewhale_agent_contract::worker_profile::ShellGrant::Full
            && !self.allows_bounded_readonly_bash(name)
    }

    pub fn network_is_denied(&self) -> bool {
        !self.grant.network
    }

    pub fn write_is_denied(&self) -> bool {
        self.grant.files != codewhale_agent_contract::worker_profile::FileGrant::Write
    }

    pub fn shell_is_denied(&self) -> bool {
        self.grant.shell < codewhale_agent_contract::worker_profile::ShellGrant::Verify
    }

    pub fn execution_envelope(&self) -> crate::tools::execution_envelope::ExecutionEnvelope {
        // The capability envelope is the grant's own projection: catalog and
        // dispatch derive it from the same fields, never from a deny-list
        // sentinel or a role re-mapping that could disagree with them.
        crate::tools::execution_envelope::ExecutionEnvelope {
            write: self.grant.files == codewhale_agent_contract::worker_profile::FileGrant::Write,
            network: self.grant.network,
            shell: !self.shell_is_denied(),
        }
    }

    pub fn envelope_permits(&self, registry: &ToolRegistry, name: &str, input: &Value) -> bool {
        let envelope = self.execution_envelope();
        if envelope.is_unrestricted() {
            return true;
        }
        match registry.get(name) {
            Some(spec) => crate::tools::execution_envelope::enforce_execution_envelope(
                name,
                input,
                spec.as_ref(),
                envelope,
                self.bounded_readonly_bash_evidence(name, input)
                    || self.member_coordination(spec.as_ref()),
            )
            .is_ok(),
            None => true,
        }
    }

    pub fn bounded_readonly_bash_evidence(&self, name: &str, input: &Value) -> bool {
        self.allows_bounded_readonly_bash(name)
            && crate::tools::shell::agent_readonly_bash_input(input)
    }

    pub fn agent_action_permitted(&self, action: &str) -> bool {
        match action {
            "read_board" | "post_board" | "wait_board" => self.runtime.fleet_coordination_active(),
            "status" | "roster" => self.grant.spawn || self.runtime.fleet_coordination_active(),
            "claim" | "release" => {
                self.grant.files == codewhale_agent_contract::worker_profile::FileGrant::Write
                    && !self.is_tool_denied("agents/coordinate")
            }
            _ => self.grant.spawn,
        }
    }

    pub fn visibility_representative_input(&self, name: &str) -> Option<Value> {
        // Visibility and dispatch consult the same capability guard. These
        // representative calls let a read-only bash schema survive catalog
        // shaping without treating an empty input as arbitrary shell authority.
        if self.grant.shell != codewhale_agent_contract::worker_profile::ShellGrant::Inspect {
            return None;
        }
        match name {
            "bash" => Some(json!({"command": "pwd"})),
            _ => None,
        }
    }

    pub fn can_admit_any_mcp_tool(&self) -> bool {
        (self.grant.surface != codewhale_agent_contract::worker_profile::ToolSurface::Evidence
            || self.grant.scope.as_ref().is_some_and(|scope| {
                scope
                    .iter()
                    .any(|name| crate::mcp::McpPool::is_mcp_tool(name) && !name.contains('*'))
            }))
            && self.grant.network
            && !self.grant.scope.as_ref().is_some_and(Vec::is_empty)
            && !self.is_tool_denied("mcp*")
    }

    pub async fn admitted_mcp_servers(
        self: &Arc<Self>,
        runtime: &SubAgentRuntime,
    ) -> HashSet<String> {
        if !self.can_admit_any_mcp_tool() {
            return HashSet::new();
        }
        let Some(pool) = runtime.mcp_pool.as_ref() else {
            return HashSet::new();
        };
        let routes = {
            let guard = pool.lock().await;
            guard.resolved_tool_servers()
        };
        if routes.is_empty() {
            return HashSet::new();
        }
        let mcp_registry = ToolRegistryBuilder::new()
            .with_mcp_tools(Arc::clone(pool))
            .await
            .build(self.context());
        self.tools_for_model(&mcp_registry, &self.agent_type)
            .into_iter()
            .filter_map(|tool| routes.get(&tool.name).cloned())
            .collect()
    }

    pub(crate) fn connected_mcp_tools_for_model(
        &self,
        registry: &ToolRegistry,
        connected: Vec<Tool>,
    ) -> Vec<Tool> {
        let connected: HashSet<_> = connected.into_iter().map(|tool| tool.name).collect();
        self.tools_for_model(registry, &self.agent_type)
            .into_iter()
            .filter(|tool| connected.contains(&tool.name))
            .collect()
    }

    pub fn tools_for_model(&self, registry: &ToolRegistry, agent_type: &FleetRole) -> Vec<Tool> {
        // Filter the full registry in deny-first order. These catalog filters
        // reduce accidental exposure, but are never the authority boundary:
        // execute() repeats role, scope, posture, envelope, and claim checks.
        let _ = agent_type;
        let api_tools = registry.to_api_tools();
        let filtered = match &self.grant.scope {
            None => api_tools,
            Some(list) => api_tools
                .into_iter()
                .filter(|tool| {
                    explicit_scope_permits(list, &tool.name)
                        || is_action_family(&tool.name)
                            && tool.input_schema["properties"]["action"]["enum"]
                                .as_array()
                                .is_some_and(|actions| {
                                    actions.iter().any(|action| {
                                        action.as_str().is_some_and(|action| {
                                            Self::legacy_action_alias(&tool.name, action)
                                                .is_some_and(|alias| {
                                                    list.iter().any(|n| n == alias)
                                                })
                                        })
                                    })
                                })
                })
                .collect::<Vec<_>>(),
        };
        let mut tools = filtered
            .into_iter()
            .filter(|tool| {
                tool.name != "agent" || self.grant.spawn || self.runtime.fleet_coordination_active()
            })
            .filter(|tool| {
                !self.is_tool_denied(&tool.name) || self.allows_bounded_readonly_bash(&tool.name)
            })
            .filter(|tool| !self.grant_blocks_tool(registry, &tool.name))
            .filter(|tool| {
                let representative = self.visibility_representative_input(&tool.name);
                self.posture_permits_tool(registry, &tool.name, representative.as_ref())
            })
            .filter(|tool| {
                if is_action_family(&tool.name) {
                    return true;
                }
                let representative = self
                    .visibility_representative_input(&tool.name)
                    .unwrap_or_else(|| json!({}));
                self.envelope_permits(registry, &tool.name, &representative)
            })
            .collect::<Vec<_>>();

        for tool in &mut tools {
            if tool.name == "bash"
                && self.grant.shell == codewhale_agent_contract::worker_profile::ShellGrant::Inspect
            {
                crate::tools::shell::strip_readonly_bash_schema_properties(&mut tool.input_schema);
            }
            if !is_action_family(&tool.name) {
                continue;
            }
            // Indexing `["properties"]["action"]["enum"]` mutably would
            // fabricate an `"action": {"enum": null}` property on schemas
            // that have no action discriminator (the lowercase `bash`
            // command/timeout shape) — a phantom node that fails Moonshot
            // MFJS validation. Only shape enums that already exist.
            let Some(actions) = tool
                .input_schema
                .pointer_mut("/properties/action/enum")
                .and_then(serde_json::Value::as_array_mut)
            else {
                continue;
            };
            actions.retain(|action| {
                let Some(action) = action.as_str() else {
                    return false;
                };
                let evidence_action = self.grant.surface
                    != codewhale_agent_contract::worker_profile::ToolSurface::Evidence
                    || tool.name != "Web"
                    || matches!(action, "search" | "fetch");
                let mut representative = self
                    .visibility_representative_input(&tool.name)
                    .unwrap_or_else(|| json!({}));
                representative["action"] = json!(action);
                evidence_action
                    && self.is_action_allowed(&tool.name, action)
                    && self.envelope_permits(registry, &tool.name, &representative)
            });
        }
        // `agent` is not a `CANONICAL_ACTION_ALIASES` family, so the pruner
        // above never reaches it — and it must not become one, because
        // `canonical_action_alias` feeds `execution_envelope`, where `agent`'s
        // `ExecutesCode` capability is deliberately reclassified `Bounded`.
        // Shape its enum explicitly instead.
        for tool in &mut tools {
            if tool.name != "agent" {
                continue;
            }
            let Some(actions) = tool
                .input_schema
                .pointer_mut("/properties/action/enum")
                .and_then(serde_json::Value::as_array_mut)
            else {
                continue;
            };
            actions.retain(|action| {
                action
                    .as_str()
                    .is_some_and(|action| self.agent_action_permitted(action))
            });
            let permitted: Vec<String> = actions
                .iter()
                .filter_map(|action| action.as_str().map(str::to_string))
                .collect();
            let permitted_refs: Vec<&str> = permitted.iter().map(String::as_str).collect();
            tool.description = agent_tool_description_for(&permitted_refs);
            if let Some(description) = tool
                .input_schema
                .pointer_mut("/properties/action/description")
            {
                *description = Value::String(agent_action_description_for(&permitted_refs));
            }
            if let Some(branches) = tool
                .input_schema
                .pointer_mut("/dependentSchemas/action/anyOf")
                .and_then(Value::as_array_mut)
            {
                branches.retain(|branch| {
                    branch
                        .pointer("/properties/action/const")
                        .and_then(Value::as_str)
                        .is_some_and(|action| permitted_refs.contains(&action))
                });
            }
        }
        tools.retain(|tool| {
            tool.input_schema["properties"]["action"]["enum"]
                .as_array()
                .is_none_or(|actions| !actions.is_empty())
        });
        tools
    }
}

pub(super) struct AgentActionGuide {
    pub name: &'static str,
    pub description: &'static str,
    pub example: &'static str,
}

pub(super) const AGENT_ACTION_GUIDES: &[AgentActionGuide] = &[
    AgentActionGuide {
        name: "start",
        description: "start launches a worker and returns immediately; verbose=true returns the full receipt. Healthy workers continue after an ordinary parent response.",
        example: r#"{"action":"start","prompt":"<complete brief>","type":"<role>"}"#,
    },
    AgentActionGuide {
        name: "roster",
        description: "roster lists roles with their resolved routes and capability/cost evidence.",
        example: r#"{"action":"roster"}"#,
    },
    AgentActionGuide {
        name: "status",
        description: "status inspects running or retained workers; unscoped status stays compact.",
        example: r#"{"action":"status"}"#,
    },
    AgentActionGuide {
        name: "peek",
        description: "peek inspects a worker with agent_id and also returns recent_activity (the child's last 12 tool calls with input/result previews, oldest dropped first under the byte budget), last_assistant_text, and work_summary (tool_calls_total, tool_counts, edit_calls, last_activity_at), or recent_activity_unavailable with the reason.",
        example: r#"{"action":"peek","agent_id":"<agent_id>"}"#,
    },
    AgentActionGuide {
        name: "message",
        description: "message delivers a note to a running child at its next step boundary without interrupting it (queued when the child has no live input channel).",
        example: r#"{"action":"message","agent_id":"<agent_id>","message":"<note>"}"#,
    },
    AgentActionGuide {
        name: "followup",
        description: "followup delivers notes to a running child or continues an interrupted child from its checkpoint; use the returned agent_id for subsequent waits/messages. Retrying followup on the original interrupted id reuses its successor. Bulk targets return individual continuation mappings and errors.",
        example: r#"{"action":"followup","agent_id":"<agent_id>","message":"<note>"}"#,
    },
    AgentActionGuide {
        name: "interrupt",
        description: "interrupt stops the current turn while preserving the child checkpoint; an optional reason string is recorded.",
        example: r#"{"action":"interrupt","agent_id":"<agent_id>","reason":"<why>"}"#,
    },
    AgentActionGuide {
        name: "wait",
        description: "wait only observes; see until.",
        example: r#"{"action":"wait","until":"all"}"#,
    },
    AgentActionGuide {
        name: "claim",
        description: "claim widens your own enforced write scope (see write_roots).",
        example: r#"{"action":"claim","write_roots":["<dir>"]}"#,
    },
    AgentActionGuide {
        name: "release",
        description: "release clears write claims whose owner is no longer running; pass agent_id to clear one, omit it to sweep.",
        example: r#"{"action":"release"}"#,
    },
    AgentActionGuide {
        name: "post_board",
        description: "post_board coordinates on the shared session Fleet board; post_board also accepts mentions (array of extra @names beyond those in body).",
        example: r#"{"action":"post_board","body":"<post>"}"#,
    },
    AgentActionGuide {
        name: "read_board",
        description: "read_board reads the shared session Fleet board.",
        example: r#"{"action":"read_board"}"#,
    },
    AgentActionGuide {
        name: "wait_board",
        description: "wait_board blocks on the shared session Fleet board; wait_board blocks up to timeout_secs (integer, default 30, max 120).",
        example: r#"{"action":"wait_board"}"#,
    },
    AgentActionGuide {
        name: "plan",
        description: "plan publishes the mission plan to the shared session Fleet board.",
        example: r#"{"action":"plan","title":"<title>","goal":{"title":"<goal>","line":"<line>"}}"#,
    },
    AgentActionGuide {
        name: "switch_model",
        description: "switch_model resumes a worker on a new model keeping history, with an optional reason string.",
        example: r#"{"action":"switch_model","agent_id":"<agent_id>","model":"<provider/model>"}"#,
    },
    AgentActionGuide {
        name: "cancel",
        description: "cancel permanently cancels a running child.",
        example: r#"{"action":"cancel","agent_id":"<agent_id>"}"#,
    },
];

const AGENT_ACTION_PREAMBLE: &str = "Each action accepts only the fields documented for it; other fields are rejected with the closest accepted spelling.";

pub(super) fn agent_action_names() -> Vec<&'static str> {
    AGENT_ACTION_GUIDES.iter().map(|guide| guide.name).collect()
}

pub(super) fn agent_action_description_for(allowed: &[&str]) -> String {
    let mut sections = vec![AGENT_ACTION_PREAMBLE.to_string()];
    for guide in AGENT_ACTION_GUIDES {
        if allowed.contains(&guide.name) {
            sections.push(guide.description.to_string());
        }
    }
    sections.join(" ")
}

pub(super) fn agent_action_description() -> String {
    agent_action_description_for(&agent_action_names())
}

pub(super) fn agent_tool_description_for(allowed: &[&str]) -> String {
    let has = |name: &str| allowed.contains(&name);
    let mut text = String::new();
    if has("start") {
        text.push_str("Delegate focused work and keep working. Start early; one agent per independent part, same message. Start with action=start and prompt; it returns an agent_id immediately and results arrive automatically, so continue other work or end your turn instead of polling. Read-only roles need no extra fields. Use multiple starts for independent tasks and `workflow` when steps need order or gates. type selects the Fleet role: general (multi-step work with full tools), explore (find and read code, read-only), planner (plan a change with read-only probes), reviewer (grade a diff or design), implement (make a scoped code change), test (run checks and report evidence), advisor (read-only design counsel), or custom (allowed_tools on the parent's posture). ");
        if has("roster") {
            text.push_str("Roster, profile, model and thinking are optional. Call action=roster to inspect the selected Fleet's exact model routes, capability badges, provenance and readiness; a configured route is not proof of live access. ");
        }
        text.push_str("Workers have no default turn, wall-clock, or token budget; only configured operator, role and inherited limits apply. Give write work to type=implement and verify it with type=test or `Run` action=\"verifiers\" after writes settle. ");
        if has("claim") {
            text.push_str("action=claim widens your own enforced write scope when a write refusal names a path. ");
        }
        text.push_str("Write each prompt as a complete brief: the goal, the files the child owns and must not touch, how to verify, and what to return.");
    } else {
        text.push_str("Use only the permitted actions listed in the schema; delegation is not part of this worker's authority. ");
        if has("roster") {
            text.push_str("Call action=roster to inspect roles and their resolved routes. ");
        }
        if has("read_board") || has("post_board") || has("wait_board") || has("plan") {
            text.push_str(
                "Use the permitted board actions to coordinate on the shared session Fleet board. ",
            );
        }
        text.push_str("Report what only the parent can do as a BLOCKER.");
    }
    if has("followup") {
        text.push(' ');
        text.push_str(&subagent_followup_recovery("<agent_id>"));
    }
    let examples: Vec<&str> = AGENT_ACTION_GUIDES
        .iter()
        .filter(|guide| has(guide.name))
        .map(|guide| guide.example)
        .collect();
    if !examples.is_empty() {
        text.push_str(" Examples: ");
        text.push_str(&examples.join(" "));
    }
    text
}

/// Worker metadata and its existing transcript projection. Core Session remains
/// the request/history owner; these snapshots are delivery/resume receipts.
pub struct ChildJob {
    pub authority: Arc<ChildAuthority>,
    pub assignment: SubAgentAssignment,
    pub started_at: Instant,
    pub max_steps: u32,
    pub deadline: Option<Instant>,
    pub fork_context: bool,
    parking: Option<Arc<std::sync::atomic::AtomicBool>>,
    artifact: Arc<tokio::sync::Mutex<Option<SubAgentTranscriptArtifactWriter>>>,
    running_transcript: tokio::sync::Mutex<RunningTranscriptSlot>,
    pub requests: std::sync::atomic::AtomicU32,
    logical_steps: std::sync::atomic::AtomicU32,
    initial_submission_assigned: std::sync::atomic::AtomicBool,
    response_received: std::sync::atomic::AtomicBool,
    selected_model: std::sync::Mutex<String>,
    pub(super) accepted_steers: std::sync::Mutex<Vec<String>>,
    stop_reason: std::sync::Mutex<Option<(String, AgentLimitKind)>>,
    activation_provider_stop: std::sync::Mutex<Option<String>>,
    activation_admission_index: std::sync::Mutex<Option<usize>>,
    activation_terminal_stop:
        std::sync::Mutex<codewhale_agent_contract::worker_profile::ChildActivationStopReason>,
}

const CHILD_TRANSCRIPT_WAIT: Duration = Duration::from_secs(120);

/// Minimum spacing between running transcript-handle snapshots. The running
/// handle is for inspection; rebuilding its bounded tail on every child message
/// cost each step a serialization of up to the full transcript budget (#7902).
const CHILD_RUNNING_TRANSCRIPT_PUBLISH_INTERVAL: Duration = Duration::from_secs(2);

#[derive(Default)]
struct RunningTranscriptSlot {
    published_at: Option<Instant>,
    pending: Option<RunningTranscript>,
}

impl RunningTranscriptSlot {
    fn wait(&self) -> Option<Duration> {
        let next = self.published_at? + CHILD_RUNNING_TRANSCRIPT_PUBLISH_INTERVAL;
        next.checked_duration_since(Instant::now())
            .filter(|wait| !wait.is_zero())
    }
}

struct RunningTranscript {
    messages: AppendLog,
    steps: u32,
    checkpoint: SubAgentCheckpoint,
    artifact: Option<Value>,
}

pub(crate) struct PreparedChildHistory {
    artifact: tokio::sync::OwnedMutexGuard<Option<SubAgentTranscriptArtifactWriter>>,
    checkpoints: Vec<Message>,
    new_len: usize,
}

impl PreparedChildHistory {
    pub(crate) fn commit(mut self) {
        if let Some(writer) = self.artifact.as_mut() {
            writer.pending_compaction = Some((self.new_len, self.checkpoints));
        }
    }
}

impl ChildJob {
    pub async fn admitted(
        authority: Arc<ChildAuthority>,
        assignment: SubAgentAssignment,
        started_at: Instant,
        max_steps: u32,
        fork_context: bool,
        parking: Option<Arc<std::sync::atomic::AtomicBool>>,
    ) -> Result<Arc<Self>> {
        let deadline = budget_handback::wall_deadline(&authority.runtime);
        let artifact = SubAgentTranscriptArtifactWriter::for_runtime(
            &authority.runtime,
            &authority.owner_agent_id,
        )
        .await?;
        let selected_model = authority.runtime.model.clone();
        let _ = tokio::runtime::Handle::try_current()
            .map_err(|_| anyhow!("child admission requires the existing Engine scheduler"))?;
        Ok(Arc::new(Self {
            authority,
            assignment,
            started_at,
            max_steps,
            deadline,
            fork_context,
            parking,
            artifact: Arc::new(tokio::sync::Mutex::new(Some(artifact))),
            running_transcript: Default::default(),
            requests: std::sync::atomic::AtomicU32::new(0),
            logical_steps: std::sync::atomic::AtomicU32::new(0),
            initial_submission_assigned: std::sync::atomic::AtomicBool::new(false),
            response_received: std::sync::atomic::AtomicBool::new(false),
            selected_model: std::sync::Mutex::new(selected_model),
            accepted_steers: Default::default(),
            stop_reason: std::sync::Mutex::new(None),
            activation_provider_stop: std::sync::Mutex::new(None),
            activation_admission_index: std::sync::Mutex::new(None),
            activation_terminal_stop: std::sync::Mutex::new(
                codewhale_agent_contract::worker_profile::ChildActivationStopReason::Error,
            ),
        }))
    }
    pub fn take_initial_submission_id(&self) -> Option<String> {
        let activation = self.authority.runtime.activation.as_ref()?;
        (!self
            .initial_submission_assigned
            .swap(true, std::sync::atomic::Ordering::AcqRel))
        .then(|| activation.identity.initial_submission_id.clone())
    }

    pub async fn record_initial_admission(
        self: &Arc<Self>,
        submission_id: Option<&str>,
        turn_id: &str,
        messages: &AppendLog,
    ) -> Result<()> {
        let Some(activation) = self.authority.runtime.activation.as_ref() else {
            return Ok(());
        };
        let Some(submission_id) = submission_id else {
            return Ok(());
        };
        anyhow::ensure!(
            submission_id == activation.identity.initial_submission_id,
            "child initial submission identity changed"
        );
        let message_index = messages
            .len()
            .checked_sub(1)
            .ok_or_else(|| anyhow!("child initial input was not appended"))?;
        anyhow::ensure!(
            messages[message_index].role == codewhale_models::Role::User,
            "child initial input is not a user message"
        );
        self.project(messages, self.steps()).await?;
        let message_index = self
            .artifact
            .lock()
            .await
            .as_ref()
            .and_then(|writer| writer.persisted_messages.checked_sub(1))
            .ok_or_else(|| anyhow!("child initial input has no durable transcript index"))?;
        use sha2::Digest as _;
        let prefix_sha256 = sha2::Sha256::digest(serde_json::to_vec(messages)?)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        super::record_child_admission(
            &self.authority.runtime.manager,
            &activation.identity,
            codewhale_agent_contract::worker_profile::ChildInitialAdmission {
                submission_id: submission_id.to_owned(),
                turn_id: turn_id.to_owned(),
                message_index,
                prefix_sha256,
            },
        )
        .await?;
        *self
            .activation_admission_index
            .lock()
            .unwrap_or_else(|error| error.into_inner()) = Some(message_index);
        Ok(())
    }

    pub async fn record_route_replacement(
        &self,
        current: &SubAgentRuntime,
        next: &SubAgentRuntime,
        source: SpawnRouteSource,
        note: String,
        error: &anyhow::Error,
    ) {
        let mut manager = self.authority.runtime.manager.write().await;
        if let Some(origin) = current.route_origin.as_deref() {
            manager.record_refused_route(
                &origin.route,
                &current.client.redact_model_bound_text(&error.to_string()),
            );
        }
        manager.record_route_replacement(&self.authority.owner_agent_id, next, source, note);
    }
    pub fn can_replace_first_request(&self) -> bool {
        self.steps() == 1
            && !self
                .response_received
                .load(std::sync::atomic::Ordering::Acquire)
            && !self.authority.runtime.cancel_token.is_cancelled()
    }
    pub fn installed_replacement(&self, model: &str) {
        self.logical_steps
            .store(0, std::sync::atomic::Ordering::Relaxed);
        *self
            .selected_model
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = model.to_owned();
    }
    pub async fn record_request_nudge(
        &self,
        turn_id: &str,
        request_index: u32,
        text: &str,
        cancel: &CancellationToken,
    ) -> Result<()> {
        let deadline = self
            .deadline
            .map(tokio::time::Instant::from_std)
            .into_iter()
            .chain(self.authority.runtime.context.turn_deadline)
            .chain(Some(
                tokio::time::Instant::now() + self.authority.runtime.tool_timeout,
            ))
            .min()
            .expect("captured tool timeout bounds receipt persistence");
        let artifact = self.artifact.clone();
        let acquire = tokio::time::timeout_at(deadline, artifact.lock_owned());
        let mut artifact = tokio::select! {
            biased;
            () = cancel.cancelled() => return Err(anyhow!("child request receipt cancelled")),
            () = self.authority.runtime.cancel_token.cancelled() => return Err(anyhow!("child request receipt cancelled")),
            result = acquire => result.map_err(|_| anyhow!("child request receipt deadline elapsed"))?,
        };
        let turn_id = turn_id.to_string();
        let text = text.to_string();
        let persist = tokio::task::spawn_blocking(move || {
            artifact
                .as_mut()
                .ok_or_else(|| anyhow!("child transcript writer is unavailable"))?
                .record_request_nudge(&turn_id, request_index, &text)
        });
        tokio::select! {
            biased;
            () = cancel.cancelled() => Err(anyhow!("child request receipt cancelled")),
            () = self.authority.runtime.cancel_token.cancelled() => Err(anyhow!("child request receipt cancelled")),
            result = tokio::time::timeout_at(deadline, persist) => result
                .map_err(|_| anyhow!("child request receipt deadline elapsed"))?
                .map_err(|error| anyhow!("child receipt writer failed: {error}"))?,
        }
    }

    pub async fn project(self: &Arc<Self>, messages: &AppendLog, steps: u32) -> Result<()> {
        let artifact_metadata = tokio::time::timeout(CHILD_TRANSCRIPT_WAIT, async {
            let mut artifact = self.artifact.clone().lock_owned().await;
            if let Some(writer) = artifact.as_mut() {
                let unsynced = writer.unsynced_messages(messages)?;
                if unsynced.is_empty() && writer.pending_compaction.is_none() {
                    Ok(Some(writer.metadata(true)))
                } else {
                    let unsynced = unsynced.to_vec();
                    let len = messages.len();
                    codewhale_runtime::runtime_control::owner_work(move || {
                        let writer = artifact.as_mut().expect("child transcript writer");
                        writer.append_messages(&unsynced, true)?;
                        writer.synced_live_messages = len;
                        Ok(Some(writer.metadata(true)))
                    })
                    .await
                }
            } else {
                Ok(None)
            }
        })
        .await
        .map_err(|_| anyhow!("child transcript writer is still busy; checkpoint not advanced"))??;
        let checkpoint = build_subagent_checkpoint(
            &self.authority.owner_agent_id,
            "Core child Session checkpoint",
            messages,
            steps,
            true,
        );
        let metadata = checkpoint.without_messages(checkpoint.message_count);
        self.project_checkpoint(checkpoint).await?;
        self.publish_running_transcript(RunningTranscript {
            messages: messages.snapshot(),
            steps,
            checkpoint: metadata,
            artifact: artifact_metadata,
        })
        .await;
        Ok(())
    }

    /// Publish the running transcript handle now, or once the interval since
    /// the previous publish has passed. The latest update always lands, even if
    /// the child then goes quiet in a long tool call; finish and cancel replace
    /// it with the end state.
    async fn publish_running_transcript(self: &Arc<Self>, update: RunningTranscript) {
        let mut slot = self.running_transcript.lock().await;
        let Some(wait) = slot.wait() else {
            slot.pending = None;
            slot.published_at = Some(Instant::now());
            self.insert_running_transcript(update).await;
            return;
        };
        if slot.pending.replace(update).is_none() {
            let job = Arc::downgrade(self);
            tokio::spawn(async move {
                let mut next = Some(wait);
                while let Some(wait) = next {
                    tokio::time::sleep(wait).await;
                    let Some(job) = job.upgrade() else { return };
                    next = job.publish_trailing_transcript().await;
                }
            });
        }
    }

    async fn publish_trailing_transcript(&self) -> Option<Duration> {
        let mut slot = self.running_transcript.lock().await;
        if let Some(wait) = slot.wait() {
            return slot.pending.is_some().then_some(wait);
        }
        let update = slot.pending.take()?;
        let running = !self.authority.runtime.cancel_token.is_cancelled()
            && self
                .authority
                .runtime
                .manager
                .read()
                .await
                .get_result(&self.authority.owner_agent_id)
                .is_ok_and(|agent| agent.status == SubAgentStatus::Running);
        if running {
            slot.published_at = Some(Instant::now());
            self.insert_running_transcript(update).await;
        }
        None
    }

    async fn insert_running_transcript(&self, update: RunningTranscript) {
        let duration_ms = u64::try_from(self.started_at.elapsed().as_millis()).unwrap_or(u64::MAX);
        insert_subagent_full_transcript_handle_with_metadata(
            &self.authority.runtime,
            &self.authority.owner_agent_id,
            &self.authority.agent_type,
            &self.assignment,
            &SubAgentStatus::Running,
            None,
            Some(&update.checkpoint),
            update.artifact,
            &update.messages,
            update.steps,
            duration_ms,
            self.fork_context,
        )
        .await;
    }

    pub(crate) async fn prepare_history_replacement(
        &self,
        old: AppendLog,
        new: &[Message],
    ) -> Result<PreparedChildHistory> {
        let mut artifact = self.artifact.clone().lock_owned().await;
        let new_len = new.len();
        let checkpoints = new
            .iter()
            .filter(|message| {
                codewhale_models::turn_classify::is_wire_compaction_checkpoint_message(message)
            })
            .cloned()
            .collect::<Vec<_>>();
        codewhale_runtime::runtime_control::owner_work(move || {
            if let Some(writer) = artifact.as_mut() {
                writer.sync_messages(&old, true)?;
            }
            Ok(PreparedChildHistory {
                artifact,
                checkpoints,
                new_len,
            })
        })
        .await
    }

    pub(crate) async fn before_retract(&self, old: AppendLog, keep: usize) -> Result<()> {
        self.persist_replacement(move |writer| {
            let retained = old
                .get(..keep)
                .ok_or_else(|| anyhow!("invalid child retraction index"))?;
            writer.sync_messages(&old, true)?;
            writer.record_compaction(&old, retained)
        })
        .await
    }

    async fn persist_replacement(
        &self,
        persist: impl FnOnce(&mut SubAgentTranscriptArtifactWriter) -> Result<()> + Send + 'static,
    ) -> Result<()> {
        let mut artifact = self.artifact.clone().lock_owned().await;
        codewhale_runtime::runtime_control::owner_work(move || {
            if let Some(writer) = artifact.as_mut() {
                persist(writer)?;
                writer.append_messages(&[] as &[codewhale_models::Message], true)?;
            }
            Ok(())
        })
        .await
    }

    pub(crate) fn stop_for_limit(&self, kind: AgentLimitKind) {
        let reason = match kind {
            AgentLimitKind::Step => "child model-step work budget exhausted",
            AgentLimitKind::WallTime => "child wall-time work budget exhausted",
        };
        self.stop_reason
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get_or_insert_with(|| (reason.to_owned(), kind));
    }
    pub fn budget_reason(&self) -> Option<String> {
        self.stop_reason
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
            .map(|(reason, _)| reason.clone())
    }
    pub fn steps(&self) -> u32 {
        self.logical_steps
            .load(std::sync::atomic::Ordering::Relaxed)
    }
    pub fn provider_refused(&self, error: &anyhow::Error) {
        if !provider_request_refusal_proven(error) {
            self.response_received
                .store(true, std::sync::atomic::Ordering::Release);
        }
        if matches!(
            error.downcast_ref::<LlmError>(),
            Some(LlmError::RateLimited { .. } | LlmError::QuotaWindow { .. })
        ) && let Some(governor) = self.authority.runtime.governor.as_ref()
        {
            governor.record_rate_limited(Instant::now());
        }
    }
    pub fn dispatched(
        self: &Arc<Self>,
        logical_step: u32,
        source: String,
        route: crate::cost_status::EffectiveRouteEnvelope,
    ) -> ChildDispatchedRequest {
        if let Some(governor) = self.authority.runtime.governor.as_ref() {
            governor.record_attempt(Instant::now());
        }
        self.logical_steps
            .fetch_max(logical_step, std::sync::atomic::Ordering::Relaxed);
        self.requests
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let origin = self.authority.usage_origin();
        ChildDispatchedRequest {
            accounting_source: crate::cost_status::NativeUsageSource::capture_with_origin(
                source,
                crate::cost_status::UsageSpendOwner::Auxiliary,
                origin,
            ),
            job: self.clone(),
            route,
            settled: None,
        }
    }
    pub fn record_activation_provider_stop(&self, reason: Option<&str>, failed: bool) {
        if self.authority.runtime.activation.is_none() {
            return;
        }
        *self
            .activation_provider_stop
            .lock()
            .unwrap_or_else(|error| error.into_inner()) =
            (!failed).then(|| reason.map(str::to_owned)).flatten();
    }

    pub fn record_activation_terminal_stop(
        &self,
        status: crate::core::events::TurnOutcomeStatus,
        cancelled: bool,
    ) {
        use codewhale_agent_contract::worker_profile::ChildActivationStopReason as Stop;
        let provider = self
            .activation_provider_stop
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let stop = if cancelled {
            Stop::Aborted
        } else if self.budget_reason().is_some() {
            Stop::Error
        } else if matches!(provider.as_deref(), Some("refusal")) {
            Stop::Refusal
        } else if status == crate::core::events::TurnOutcomeStatus::Completed {
            Stop::Completed
        } else if codewhale_models::is_output_limit_stop_reason(provider.as_deref()) {
            Stop::MaxTokens
        } else {
            Stop::Error
        };
        *self
            .activation_terminal_stop
            .lock()
            .unwrap_or_else(|error| error.into_inner()) = stop;
    }

    async fn capture_activation_output_off_runtime(
        &self,
        admission: usize,
        streamed_text: String,
    ) -> Result<Option<codewhale_agent_contract::worker_profile::ChildActivationOutput>> {
        let mut artifact =
            tokio::time::timeout(CHILD_TRANSCRIPT_WAIT, self.artifact.clone().lock_owned())
                .await
                .map_err(|_| {
                    anyhow!("child transcript writer is still busy; activation output not captured")
                })?;
        let owner_agent_id = self.authority.owner_agent_id.clone();
        tokio::task::spawn_blocking(move || {
            let writer = artifact
                .as_mut()
                .ok_or_else(|| anyhow!("child transcript writer is unavailable"))?;
            writer.append_messages(&[] as &[codewhale_models::Message], true)?;
            let messages =
                super::load_subagent_transcript_artifact(&writer.state_root, &owner_agent_id)?;
            let selected =
                messages
                    .iter()
                    .enumerate()
                    .skip(admission + 1)
                    .rev()
                    .find(|(_, message)| {
                        matches!(
                            message.role,
                            codewhale_models::Role::Assistant
                                | codewhale_models::Role::InterruptedAssistant
                        ) && !message.content.is_empty()
                    });
            let selected = if let Some((index, message)) = selected {
                Some((index, message.content.clone()))
            } else if !streamed_text.is_empty() {
                let message = Message {
                    role: codewhale_models::Role::InterruptedAssistant,
                    content: vec![ContentBlock::Text {
                        text: streamed_text,
                        cache_control: None,
                    }],
                };
                let index = writer.persisted_messages;
                writer.append_messages(std::slice::from_ref(&message), true)?;
                Some((index, message.content))
            } else {
                None
            };
            selected
                .map(|(index, content)| -> Result<codewhale_agent_contract::worker_profile::ChildActivationOutput> {
                    use sha2::Digest as _;
                    Ok(
                        codewhale_agent_contract::worker_profile::ChildActivationOutput {
                            transcript_message_index: index,
                            content_sha256: sha2::Sha256::digest(serde_json::to_vec(&content)?)
                                .iter()
                                .map(|byte| format!("{byte:02x}"))
                                .collect(),
                        },
                    )
                })
                .transpose()
        })
        .await
        .map_err(|error| anyhow!("child activation output capture failed: {error}"))?
    }

    async fn capture_activation_output(&self, streamed_text: String) -> Result<()> {
        let Some(activation) = self.authority.runtime.activation.as_ref() else {
            return Ok(());
        };
        let admission = *self
            .activation_admission_index
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let Some(admission) = admission else {
            return Ok(());
        };
        let output = self
            .capture_activation_output_off_runtime(admission, streamed_text)
            .await?;
        let stop_reason = *self
            .activation_terminal_stop
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        super::record_child_output(
            &self.authority.runtime.manager,
            &activation.identity,
            output,
            stop_reason,
        )
        .await
    }

    async fn sync_transcript_artifact_metadata(
        &self,
        messages: &AppendLog,
        durable: bool,
    ) -> Option<Value> {
        let artifact = self.artifact.clone();
        let agent_id = self.authority.owner_agent_id.clone();
        let messages = messages.snapshot();
        tokio::task::spawn_blocking(move || {
            let mut artifact = artifact.blocking_lock();
            sync_transcript_artifact_metadata(artifact.as_mut(), &agent_id, &messages, durable)
        })
        .await
        .unwrap_or_else(|error| {
            tracing::warn!(
                target: "subagent",
                ?error,
                agent_id = %self.authority.owner_agent_id,
                "failed to join sub-agent transcript artifact sync task"
            );
            None
        })
    }

    pub fn provider_responded(&self) {
        // Even an incomplete/failed decoder means the provider accepted this
        // request. It is never eligible for first-request route replacement.
        self.response_received
            .store(true, std::sync::atomic::Ordering::Release);
    }
    /// Report a settled sub-agent LLM response to the fleet's rate-limit
    /// governor. Successes are fleet-wide: every successful provider
    /// response advances the additive-increase streak, regardless of which
    /// child produced it.
    pub fn response_settled(&self, success: bool) {
        if success && let Some(governor) = self.authority.runtime.governor.as_ref() {
            governor.record_success(Instant::now());
        }
    }
    pub async fn finish(
        self: &Arc<Self>,
        messages: &AppendLog,
        steps: u32,
        status: SubAgentStatus,
        text: Option<String>,
        reason: Option<&str>,
    ) -> Result<SubAgentResult> {
        self.project(messages, steps).await?;
        self.finish_projected(messages, steps, status, text, reason)
            .await
    }

    async fn finish_projected(
        &self,
        messages: &AppendLog,
        steps: u32,
        status: SubAgentStatus,
        text: Option<String>,
        reason: Option<&str>,
    ) -> Result<SubAgentResult> {
        self.running_transcript.lock().await.pending = None;
        if self.authority.runtime.cancel_token.is_cancelled() {
            // `project` has durably synced this exact Core Session and updated
            // the captured worker. Return that checkpoint rather than discarding
            // it while projecting the cancellation result.
            let checkpoint = self
                .authority
                .runtime
                .manager
                .read()
                .await
                .get_result(&self.authority.owner_agent_id)?
                .checkpoint;
            let artifact_metadata = self.sync_transcript_artifact_metadata(messages, true).await;
            return Ok(cancelled_subagent_result(
                &self.authority.runtime,
                &self.authority.owner_agent_id,
                &self.authority.agent_type,
                &self.assignment,
                messages,
                steps,
                self.max_steps,
                checkpoint.as_ref(),
                self.parking.as_ref(),
                artifact_metadata,
                self.started_at,
                self.fork_context,
                " in Core child turn",
            )
            .await);
        }
        let partial = (status == SubAgentStatus::BudgetExhausted).then(|| {
            budget_handback::partial_text(
                messages,
                &self.authority.owner_agent_id,
                self.fork_context,
                text.as_deref(),
                |text| self.authority.runtime.client.redact_model_bound_text(text),
            )
        });
        let repaired_messages;
        let messages = if status == SubAgentStatus::BudgetExhausted {
            let mut cloned = messages.to_messages();
            budget_handback::repair_stopped_tool_calls(
                &mut cloned,
                reason.unwrap_or("child work budget exhausted"),
            );
            repaired_messages = AppendLog::from(cloned);
            &repaired_messages
        } else {
            messages
        };
        let checkpoint = build_subagent_checkpoint(
            &self.authority.owner_agent_id,
            reason.unwrap_or_else(|| subagent_status_name(&status)),
            messages,
            steps,
            matches!(status, SubAgentStatus::Interrupted(_)),
        );
        let duration_ms = u64::try_from(self.started_at.elapsed().as_millis()).unwrap_or(u64::MAX);
        let artifact_metadata = self
            .sync_transcript_artifact_metadata(messages, status != SubAgentStatus::Running)
            .await;
        insert_subagent_full_transcript_handle_with_metadata(
            &self.authority.runtime,
            &self.authority.owner_agent_id,
            &self.authority.agent_type,
            &self.assignment,
            &status,
            partial.as_ref().or(text.as_ref()),
            Some(&checkpoint),
            artifact_metadata,
            messages,
            steps,
            duration_ms,
            self.fork_context,
        )
        .await;
        let mut result = self
            .authority
            .runtime
            .manager
            .read()
            .await
            .get_result(&self.authority.owner_agent_id)?;
        result.status = status;
        result.result = text;
        result.steps_taken = steps;
        result.checkpoint = Some(checkpoint);
        result.duration_ms = duration_ms;
        result.model = self
            .selected_model
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        result.needs_input = match &result.status {
            SubAgentStatus::Interrupted(reason) => result
                .checkpoint
                .as_ref()
                .map(|checkpoint| needs_input_for_interrupted_checkpoint(reason, checkpoint)),
            _ => None,
        };
        result.usage = self
            .authority
            .runtime
            .manager
            .read()
            .await
            .worker_records
            .get(&self.authority.owner_agent_id)
            .map(|record| record.usage.clone());
        if let Some(partial) = partial {
            let cause = reason.unwrap_or("child work budget exhausted");
            let preservation_note = budget_work_preservation_note(
                &self.authority.runtime.manager,
                &self.authority.owner_agent_id,
                cause,
            )
            .await;
            let digest = match preservation_note.as_deref() {
                Some(note) => format!("{partial}\n\n{note}"),
                None => partial.clone(),
            };
            let artifact = budget_handback::write_digest_artifact(
                &self.authority.runtime,
                &self.authority.owner_agent_id,
                digest,
            )
            .await;
            let mut handback_note = "The host preserves the recorded work without another model request; the assignment is not complete.".to_string();
            if let Some(artifact) = artifact {
                handback_note.push_str(&format!(
                    " Recorded work is saved as this child's deliverable: {}.",
                    artifact.display()
                ));
            }
            if let Some(note) = preservation_note {
                handback_note.push(' ');
                handback_note.push_str(&note);
            }
            let kind = self
                .stop_reason
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .as_ref()
                .map(|(_, kind)| *kind);
            result = budget_partial_result_with_note(result, kind, cause, &handback_note, &partial);
        }
        release_resident_leases_for(&self.authority.owner_agent_id);
        Ok(result)
    }
}

/// Exact primary dispatch ownership with durable reservation before invocation.
/// Dropping retains the captured origin's Unknown reservation and any unacknowledged
/// final in the existing journal. Billing precedes worker projection.
pub struct ChildDispatchedRequest {
    accounting_source: crate::cost_status::NativeUsageSource,
    job: Arc<ChildJob>,
    route: crate::cost_status::EffectiveRouteEnvelope,
    settled: Option<crate::cost_status::RuntimeUsageRecord>,
}
/// Only a typed authoritative rejection proves the dispatched operation
/// produced no billable response. Network/body/cancellation ambiguity does not.
pub fn provider_request_refusal_proven(error: &anyhow::Error) -> bool {
    matches!(
        error.downcast_ref::<LlmError>(),
        Some(
            LlmError::ConnectError { .. }
                | LlmError::RateLimited { .. }
                | LlmError::QuotaWindow { .. }
                | LlmError::QuotaExhausted(_)
                | LlmError::AuthenticationError(_)
                | LlmError::AuthorizationError(_)
                | LlmError::InvalidRequest { .. }
                | LlmError::ModelError(_)
                | LlmError::ContentPolicyError(_)
                | LlmError::ContextLengthError(_)
        )
    )
}
impl ChildDispatchedRequest {
    pub async fn settle_open_error(&mut self, error: &anyhow::Error) {
        let wire = self.accounting_source.observed_wire();
        let coverage = if wire.last_transmission.is_some() {
            wire.usage_coverage(false, false)
        } else {
            match error.downcast_ref::<LlmError>().map(LlmError::transmission) {
                Some(crate::llm_client::RequestTransmission::NotDispatched) => {
                    crate::llm_client::ProviderUsageCoverage::NotDispatched
                }
                Some(crate::llm_client::RequestTransmission::Rejected) => {
                    crate::llm_client::ProviderUsageCoverage::Rejected
                }
                _ => crate::llm_client::ProviderUsageCoverage::Missing,
            }
        };
        let record = self.accounting_source.prepare_record(
            &self.route,
            &Usage::default(),
            coverage,
            crate::cost_status::RuntimeUsageMissingReason::RequestOutcomeUnknown,
            &wire,
        );
        let accounting = self.job.authority.accounting_projection();
        let _ = accounting.publish_async(&record).await;
        if let Err(error) = accounting.project_settled(&record).await {
            tracing::warn!(%error, "worker usage projection failed");
        }
        self.settled = Some(record);
    }
    pub async fn settle(&mut self, usage: &Usage, complete: bool) {
        let reason = if complete {
            crate::cost_status::RuntimeUsageMissingReason::SuccessWithoutUsage
        } else {
            crate::cost_status::RuntimeUsageMissingReason::RequestOutcomeUnknown
        };
        let coverage = if complete && usage_has_reported_data(usage) {
            crate::llm_client::ProviderUsageCoverage::Reported
        } else if usage_has_reported_data(usage) {
            crate::llm_client::ProviderUsageCoverage::Incomplete
        } else {
            crate::llm_client::ProviderUsageCoverage::Missing
        };
        let record = self.accounting_source.prepare_record(
            &self.route,
            usage,
            coverage,
            reason,
            &self.accounting_source.observed_wire(),
        );
        let accounting = self.job.authority.accounting_projection();
        let _ = accounting.publish_async(&record).await;
        self.settled = Some(record.clone());
        if let Err(error) = accounting.project_settled(&record).await {
            tracing::warn!(%error, "worker usage publication failed");
        }
    }
}

#[derive(Debug)]
pub(super) struct UnsettledChildCancellation(pub(super) String);
impl std::fmt::Display for UnsettledChildCancellation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}; approval receipts may remain pending", self.0)
    }
}
impl std::error::Error for UnsettledChildCancellation {}

struct ChildActorGuard {
    handle: crate::core::engine::EngineHandle,
    actor: tokio::task::AbortHandle,
    joined: bool,
}
impl Drop for ChildActorGuard {
    fn drop(&mut self) {
        if self.joined {
            return;
        }
        self.handle.cancel();
        self.actor.abort();
        // Emergency abandonment cannot promise a durable decision. Preserve
        // unmatched Asked receipts for the existing protected recovery reader;
        // routine Stop stays in drive_child_actor through the owned join.
    }
}

/// One existing input's pending-count receipt. The actual Core outcome owns
/// commit/drop; abandoning the transport also retires its UI pending counter.
#[cfg(any(test, feature = "test-support"))]
pub fn send_test_child_input(
    tx: &mpsc::UnboundedSender<SubAgentInput>,
    text: &str,
    interrupt: bool,
    pending: Arc<std::sync::atomic::AtomicUsize>,
) {
    tx.send(SubAgentInput {
        text: text.into(),
        interrupt,
        pending: Some(pending),
    })
    .unwrap();
}

struct InputSettlement(SubAgentInput);
impl Drop for InputSettlement {
    fn drop(&mut self) {
        self.0.mark_taken();
    }
}

/// The parent session's compaction policy, re-resolved for the route this
/// child actually dispatches on: the parent's trigger rides the same fraction
/// of the child's window, and window, image support and summary route follow
/// the child's exact route. The opt-out, summarizer instructions, retention
/// budget and cost ownership are inherited unchanged.
pub(crate) fn bind_child_compaction_config(
    runtime: &SubAgentRuntime,
) -> crate::compaction::CompactionConfig {
    let parent = &runtime.compaction;
    let route = runtime
        .client
        .effective_route_envelope(&runtime.model, chrono::Utc::now());
    let candidate = runtime.client.resolve_model_route(&runtime.model).ok();
    let route_limits = candidate
        .as_ref()
        .and_then(|candidate| crate::route_budget::known_route_limits(candidate.limits()))
        .or_else(|| runtime.client.route_limits());
    let window = crate::route_budget::route_context_window_tokens(
        route.provider,
        &route.model,
        route_limits,
    );
    let parent_window = parent.effective_context_window.filter(|window| *window > 0);
    let token_threshold = match parent_window {
        Some(parent_window) if parent_window == window => parent.token_threshold,
        parent_window => {
            crate::route_budget::compaction_threshold_for_route_at_percent_with_window(
                route.provider,
                &route.model,
                route_limits,
                Some(window),
                parent_window.map_or(
                    codewhale_runtime::context_budget::DEFAULT_COMPACTION_TRIGGER_PERCENT,
                    |parent_window| {
                        parent.token_threshold as f64 * 100.0 / f64::from(parent_window)
                    },
                ),
            )
        }
    };
    let image_input = candidate
        .as_ref()
        .map_or(crate::model_profile::SupportState::Unknown, |candidate| {
            candidate.capabilities().image_input
        });
    crate::compaction::CompactionConfig {
        token_threshold,
        model: runtime.model.clone(),
        image_input,
        effective_context_window: Some(window),
        focus: None,
        runtime_cost_owner: parent.runtime_cost_owner.clone(),
        workspace: Some(runtime.context.workspace.clone()),
        ..parent.clone()
    }
}

pub(super) fn response_schema_contract(schema: &Value) -> String {
    format!(
        "\n\nFor this read-only Workflow task, return exactly one JSON value matching the following response schema. This replaces the default report sections and Markdown format. Include the requested findings and evidence in that JSON value, with no surrounding fences or prose.\n{schema}"
    )
}

/// One transport adapter into the same Core actor and its run_turn pipeline.
/// It owns no provider, tool planning, approval decision, or request history.
#[allow(clippy::too_many_arguments)]
pub(super) async fn run_child_agent(
    runtime: &SubAgentRuntime,
    agent_id: String,
    agent_type: FleetRole,
    prompt: String,
    assignment: SubAgentAssignment,
    allowed_tools: Option<Vec<String>>,
    fork_context: bool,
    started_at: Instant,
    max_steps: u32,
    parking: Option<Arc<std::sync::atomic::AtomicBool>>,
    input_rx: mpsc::UnboundedReceiver<SubAgentInput>,
) -> Result<SubAgentResult> {
    let (runtime, attachment) = if runtime.cancel_token.is_cancelled() {
        (runtime.clone(), None)
    } else {
        prepare_child_membership(
            runtime,
            &assignment,
            &agent_id,
            &agent_type,
            allowed_tools.as_deref(),
        )
        .await?
    };
    let (owner_agent_name, executed_actions) = {
        let manager = runtime.manager.read().await;
        let name = manager
            .get_result(&agent_id)
            .map(|agent| subagent_result_display_name(&agent))
            .unwrap_or_else(|_| {
                assignment
                    .role
                    .clone()
                    .unwrap_or_else(|| agent_type.as_str().to_owned())
            });
        (name, manager.executed_actions_handle(&agent_id))
    };
    let branch_workspace = runtime.context.workspace.clone();
    let branch = tokio::task::spawn_blocking(move || current_git_branch(&branch_workspace))
        .await
        .ok()
        .flatten();
    let mut authority = ChildAuthority::capture(
        runtime.clone(),
        agent_type.clone(),
        agent_id.clone(),
        owner_agent_name.clone(),
        allowed_tools.clone(),
    );
    let identity = subagent_capability_block(
        &owner_agent_name,
        &runtime,
        &authority.grant,
        branch.as_deref(),
    );
    if let Some(actions) = executed_actions
        && let Some(auth) = Arc::get_mut(&mut authority)
    {
        auth.executed_actions = actions;
    }
    let response_schema = runtime.workflow_response_schema.as_ref();
    let mut system = build_subagent_system_prompt_with_memory_for_contract(
        &agent_type,
        &assignment,
        &runtime.context,
        response_schema.is_none(),
    );
    let board_access = runtime.fleet_coordination_active()
        && authority.is_tool_allowed("agent")
        && !tool_denied(Some(&runtime.context.disallowed_tools), "agent");
    if board_access {
        system.push_str(&board::worker_board_section());
    }
    if let Some(persona) = runtime
        .activation
        .as_ref()
        .and_then(|activation| activation.configuration.persona.as_deref())
    {
        anyhow::ensure!(
            persona.len() <= 32 * 1024,
            "child persona exceeds the reviewed limit"
        );
        system.push_str("\n\n");
        system.push_str(persona);
    }
    if let Some(schema) = response_schema {
        system.push_str(&response_schema_contract(schema));
    }
    let prompt = format!(
        "{prompt}\n\n{}\n\n{identity}",
        child_runtime_budget_context(&runtime, max_steps)
    );
    let fork = if fork_context {
        match runtime.fork_context.as_ref() {
            Some(fork) => Some(fork.with_resolved_state_block().await),
            None => None,
        }
    } else {
        None
    };
    let mut seed = build_initial_subagent_messages_with_system(
        &prompt,
        &assignment,
        &agent_type,
        &system,
        fork.as_ref(),
    );
    let admitted_mcp_servers = authority.admitted_mcp_servers(&runtime).await;
    crate::core::engine::filter_messages_mcp_server_instructions(&mut seed, &admitted_mcp_servers);
    let initial = seed
        .pop()
        .ok_or_else(|| anyhow!("child assignment has no task message"))?;
    if board_access
        && let Some(preview) = runtime
            .manager
            .read()
            .await
            .fleet_worker_handoff(&runtime.context.state_namespace, &agent_id)
    {
        seed.push(crate::runtime_handoff::harness_notice_runtime_message(
            &runtime.client.redact_model_bound_text(&preview),
        ));
    }
    if let Some(section) =
        subagent_inherited_instructions_section(&runtime.parent_pinned_project_instructions)
    {
        system.push_str("\n\n");
        system.push_str(&section);
    }
    let content = initial
        .content
        .iter()
        .filter_map(|block| match block {
            ContentBlock::Text { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n");
    let job = ChildJob::admitted(
        authority.clone(),
        assignment,
        started_at,
        max_steps,
        fork_context,
        parking,
    )
    .await?;
    if runtime.cancel_token.is_cancelled() {
        // No tool/model is admitted. Preserve the same full seed and the
        // existing Park-vs-Cancel projection, including a step-zero checkpoint.
        seed.push(initial);
        let artifact_metadata = {
            let artifact = job.artifact.clone();
            let agent_id = agent_id.clone();
            let messages = seed.clone();
            tokio::task::spawn_blocking(move || -> Result<Option<Value>> {
                let mut artifact = artifact.blocking_lock();
                if let Some(writer) = artifact.as_mut() {
                    writer.sync_messages(&messages, false)?;
                }
                Ok(sync_transcript_artifact_metadata(
                    artifact.as_mut(),
                    &agent_id,
                    &messages,
                    true,
                ))
            })
            .await
            .map_err(|error| anyhow!("child cancelled transcript sync failed: {error}"))??
        };
        let checkpoint =
            build_subagent_checkpoint(&agent_id, "Core child Session checkpoint", &seed, 0, true);
        return Ok(cancelled_subagent_result(
            &runtime,
            &agent_id,
            &agent_type,
            &job.assignment,
            &seed,
            0,
            max_steps,
            Some(&checkpoint),
            job.parking.as_ref(),
            artifact_metadata,
            started_at,
            fork_context,
            " before Core child admission",
        )
        .await);
    }
    let api = runtime.api_config.as_deref().ok_or_else(|| anyhow!(
        "child Engine requires its captured provider configuration; no ambient route is admitted"
    ))?;
    let config = crate::core::engine::EngineConfig {
        workspace: runtime.context.workspace.clone(),
        model: runtime.model.clone(),
        max_steps: codewhale_runtime::turn_budget::resolve_max_model_steps(Some(max_steps)),
        compaction: bind_child_compaction_config(&runtime),
        subagent_api_timeout: runtime.step_api_timeout,
        stream_retry_limits: api.stream_retry_limits(),
        stream_open_timeout: api.stream_open_timeout(),
        auto_review_policy: runtime.auto_review_policy.as_ref().clone(),
        tools: api.tools.clone(),
        tools_always_load: allowed_tools.iter().flatten().cloned().collect(),
        reasoning_only_max_reprompts: api.reasoning_only_max_reprompts(),
        reasoning_only_on_output_limit: api.reasoning_only_on_output_limit(),
        reasoning_only_reprompt_message: Some(api.reasoning_only_reprompt_message().to_string()),
        locale_tag: runtime.locale_tag.clone(),
        search_third_party: api.search.as_ref().and_then(|search| search.third_party),
        search_consent_implied: api.search_consent_implied(),
        ..Default::default()
    };
    let (mut core, handle) = crate::core::engine::Engine::new_child_admitted(
        config,
        api,
        authority,
        subagent_request_system_prompt(&system),
        attachment,
    )?;
    core.install_child_job(job.clone(), seed)?;
    let spec = core.child_turn_spec(content, allowed_tools)?;
    handle.send(crate::core::ops::Op::SendMessage(spec)).await?;
    drive_child_actor(core, handle, job, input_rx).await
}

/// Project an already-decided Core observation under its captured owner.
/// The existing audit/approval writers retain authority; capacity waits are
/// bounded by the caller's cancellation and captured deadline/tool timeout.
pub async fn forward_child_gate_observation(
    runtime: &SubAgentRuntime,
    owner: &str,
    mut event: Event,
    cancel: &CancellationToken,
    deadline: Option<tokio::time::Instant>,
) {
    let Event::ToolGateDecision {
        agent_id,
        receipt_id,
        call_digest,
        ..
    } = &mut event
    else {
        return;
    };
    if agent_id.is_none() {
        *agent_id = Some(owner.to_owned());
    }
    *receipt_id = None;
    *call_digest = None;
    let Some(tx) = runtime.event_tx.as_ref() else {
        return;
    };
    let deadline = deadline
        .into_iter()
        .chain(runtime.context.turn_deadline)
        .chain(Some(tokio::time::Instant::now() + runtime.tool_timeout))
        .min()
        .expect("captured tool timeout bounds observation delivery");
    let permit = tokio::select! {
        biased;
        () = runtime.cancel_token.cancelled() => None,
        () = cancel.cancelled() => None,
        result = tokio::time::timeout_at(deadline, tx.reserve()) => result.ok().and_then(Result::ok),
    };
    if let Some(permit) = permit {
        permit.send(event);
    } else {
        // Available capacity can still carry the final observation after
        // cancellation. A full/closed host cannot keep the actor alive.
        let _ = tx.try_send(event);
    }
}

async fn forward_child_request_receipt(
    runtime: &SubAgentRuntime,
    owner: &str,
    message: String,
    cancel: &CancellationToken,
    deadline: Option<tokio::time::Instant>,
) {
    let deadline = deadline
        .into_iter()
        .chain(runtime.context.turn_deadline)
        .chain(Some(tokio::time::Instant::now() + runtime.tool_timeout))
        .min()
        .expect("captured tool timeout bounds receipt delivery");
    let activity = AgentProgressEventMeta::new(AgentWorkerStatus::Running);
    let manager = tokio::select! {
        biased;
        () = runtime.cancel_token.cancelled() => None,
        () = cancel.cancelled() => None,
        result = tokio::time::timeout_at(deadline, runtime.manager.write()) => result.ok(),
    };
    if let Some(mut manager) = manager {
        manager.touch(owner);
        manager.record_worker_event(
            owner,
            activity.worker_status,
            Some(message.clone()),
            activity.step,
            activity.tool_name.clone(),
        );
    }
    let Some(tx) = runtime.event_tx.as_ref() else {
        return;
    };
    let event = Event::AgentProgress {
        owner_session_id: runtime.context.state_namespace.clone(),
        id: owner.to_string(),
        status: message,
        activity,
        parent_run_id: runtime.parent_agent_id.clone(),
        spawn_depth: runtime.spawn_depth,
    };
    let permit = tokio::select! {
        biased;
        () = runtime.cancel_token.cancelled() => None,
        () = cancel.cancelled() => None,
        result = tokio::time::timeout_at(deadline, tx.reserve()) => result.ok().and_then(Result::ok),
    };
    if let Some(permit) = permit {
        permit.send(event);
    } else {
        let _ = tx.try_send(event);
    }
}

/// Service the existing Core event/approval/input queues until its actor
/// settles. Shared by the real launch and its exact Core transport tests.
pub async fn drive_child_actor(
    core: crate::core::engine::Engine,
    handle: crate::core::engine::EngineHandle,
    job: Arc<ChildJob>,
    mut input_rx: mpsc::UnboundedReceiver<SubAgentInput>,
) -> Result<SubAgentResult> {
    let runtime = job.authority.runtime.clone();
    let agent_id = job.authority.owner_agent_id.clone();
    let mut attach_heartbeat = true;
    let mut actor = tokio::spawn(Box::pin(core.run_child()));
    let mut guard = ChildActorGuard {
        handle: handle.clone(),
        actor: actor.abort_handle(),
        joined: false,
    };
    let mut approvals = futures_util::stream::FuturesUnordered::new();
    let mut withdrawn_approvals = std::collections::HashSet::new();
    let mut approval_deliveries = futures_util::stream::FuturesUnordered::<
        std::pin::Pin<Box<dyn std::future::Future<Output = Result<()>> + Send>>,
    >::new();
    let mut steers = futures_util::stream::FuturesUnordered::new();
    let mut events = handle.rx_event.write().await;
    let mut input_open = true;
    let mut pending_input: Option<InputSettlement> = None;
    let mut cancellation_deadline = None;
    let mut tool_names: HashMap<String, String> = HashMap::new();
    // The launch permit alone is not a started turn. Project only Core's
    // admitted lifecycle event, once across work, report and route retries.
    let mut started = false;
    let mut streamed_text = String::new();
    let mut observe_start = |event: &Event| {
        if runtime.activation.is_some()
            && let Event::MessageDelta { content, .. } = event
        {
            streamed_text.push_str(content);
        }
        if !started && matches!(event, Event::TurnStarted { .. }) {
            started = true;
            if let Some(mailbox) = runtime.mailbox.as_ref() {
                let _ = mailbox.send(MailboxMessage::started(
                    &agent_id,
                    job.authority.agent_type.clone(),
                ));
            }
        }
    };
    let mut result = loop {
        if runtime.cancel_token.is_cancelled() && cancellation_deadline.is_none() {
            handle.cancel();
            cancellation_deadline = Some(tokio::time::Instant::now() + CHILD_STOP_SETTLE_GRACE);
        }
        use futures_util::StreamExt;
        tokio::select! {
            biased;
            () = runtime.cancel_token.cancelled(), if !handle.is_cancelled() => handle.cancel(),
            joined = &mut actor => {
                guard.joined = true;
                break joined.map_err(|e| anyhow!(UnsettledChildCancellation(format!("child Core actor failed: {e}"))))?;
            },
            () = async {
                match cancellation_deadline {
                    Some(deadline) => tokio::time::sleep_until(deadline).await,
                    None => std::future::pending::<()>().await,
                }
            } => {
                actor.abort();
                let _ = (&mut actor).await;
                guard.joined = true;
                break Err(anyhow!(UnsettledChildCancellation("child cancellation settlement deadline elapsed".into())));
            },
            mut manager = runtime.manager.write(), if attach_heartbeat => {
                attach_heartbeat = false;
                if let Some(agent) = manager.agents.get_mut(&agent_id)
                    && agent.started_at == job.started_at
                {
                    agent.retry_heartbeat = Arc::downgrade(handle.turn_heartbeat());
                }
            },
            input = input_rx.recv(), if input_open && pending_input.is_none() => match input {
                Some(input) => pending_input = Some(InputSettlement(input)),
                None => input_open = false,
            },
            reservation = handle.reserve_steer(), if pending_input.is_some() => {
                let input = pending_input.take().expect("selected pending input");
                match reservation {
                    Ok(permit) => {
                        let outcome = if input.0.interrupt { permit.send_replacing_with_outcome(input.0.text.clone()) }
                            else { permit.send_with_outcome(input.0.text.clone()) };
                        steers.push(async move { let result = outcome.await; (input, result) });
                    }
                    Err(_) => drop(input), // Core closed before admission: explicitly dropped.
                }
            },
            Some((input, _outcome)) = steers.next(), if !steers.is_empty() => {
                // Core's commit/drop outcome, not transport admission, retires it.
                drop(input);
            },
            Some((id, decision)) = approvals.next(), if !approvals.is_empty() => {
                if settled_by_withdrawal(&mut withdrawn_approvals, &id, &decision) {
                    continue;
                }
                if runtime.cancel_token.is_cancelled() || handle.is_cancelled() {
                    // Core observes the exact cancelled TurnControl before any
                    // queued Allow; do not stall its join on another inbox send.
                    handle.cancel();
                } else {
                    let handle = handle.clone();
                    approval_deliveries.push(Box::pin(async move {
                        match decision {
                            Ok(reply) => handle.accept_child_approval(id, reply).await,
                            Err(_) => handle.deny_tool_call_unavailable(id).await,
                        }
                    }));
                }
            },
            Some(delivered) = approval_deliveries.next(), if !approval_deliveries.is_empty() => {
                if let Err(error) = delivered {
                    tracing::warn!(%error, "child approval did not match a durable Core decision");
                }
            },
            event = events.recv() => {
                let Some(event) = event else { break Err(anyhow!("child Core event stream closed before join")); };
                observe_start(&event);
                match &event {
                    Event::ApprovalRequired { id, tool_name, description, publication, .. } => {
                        let (_, answer) = runtime.manager.write().await.register_child_approval(&agent_id, id, tool_name, description, publication.clone())?;
                        let key = id.clone(); approvals.push(async move { (key, answer.await) });
                        record_agent_progress(&runtime, &agent_id, AgentProgressEventMeta::new(AgentWorkerStatus::WaitingForUser)
                            .with_tool(tool_name.clone()).with_approval_id(id.clone()), description.clone());
                        if let Some(tx) = runtime.event_tx.as_ref().filter(|_| runtime.parent_can_prompt) {
                            let admitted_cancel = handle.captured_turn_cancel();
                            let sent = tokio::select! {
                                biased;
                                () = runtime.cancel_token.cancelled() => false,
                                () = admitted_cancel.cancelled() => false,
                                result = tx.send(event.clone()) => result.is_ok(),
                            };
                            if !sent {
                                if runtime.cancel_token.is_cancelled() || handle.is_cancelled() {
                                    handle.cancel();
                                } else {
                                    runtime.manager.write().await.cancel_child_approval(id);
                                    {
                                        let handle = handle.clone();
                                        let id = id.clone();
                                        approval_deliveries.push(Box::pin(async move { handle.deny_tool_call_unavailable(id).await }));
                                    }
                                }
                            }
                        } else if runtime.cancel_token.is_cancelled() || handle.is_cancelled() {
                            handle.cancel();
                        } else {
                            runtime.manager.write().await.cancel_child_approval(id);
                            {
                                        let handle = handle.clone();
                                        let id = id.clone();
                                        approval_deliveries.push(Box::pin(async move { handle.deny_tool_call_unavailable(id).await }));
                                    }
                        }
                    }
                    Event::ApprovalWithdrawn { id } => {
                        withdrawn_approvals.insert(id.clone());
                        runtime.manager.write().await.cancel_child_approval(id);
                        if let Some(tx) = runtime.event_tx.as_ref() {
                            tokio::select! {
                                biased;
                                () = runtime.cancel_token.cancelled() => { let _ = tx.try_send(event.clone()); }
                                result = tx.send(event.clone()) => { let _ = result; }
                            }
                        }
                    }
                    Event::ToolGateDecision { .. } => {
                        forward_child_gate_observation(
                            &runtime,
                            &agent_id,
                            event,
                            &handle.captured_turn_cancel(),
                            job.deadline.map(Into::into),
                        ).await;
                    }
                    Event::ToolCallStarted { id, name, .. } => {
                        tool_names.insert(id.clone(), name.clone());
                    }
                    Event::ToolExecutionStarted { id } => {
                        if let Some(mailbox) = runtime.mailbox.as_ref() {
                            let tool_name = tool_names.get(id).cloned().unwrap_or_else(|| "tool".to_string());
                            let _ = mailbox.send(MailboxMessage::ToolCallStarted { agent_id: agent_id.clone(), tool_name, step: job.steps() });
                        }
                    }
                    Event::ToolCallComplete { id, name, result, .. } => {
                        let label = tool_names.remove(id).unwrap_or_else(|| name.clone());
                        record_agent_progress(&runtime, &agent_id, AgentProgressEventMeta::new(AgentWorkerStatus::RunningTool).with_tool(name.clone()),
                            format!("{label} {}", if result.is_ok() { "done" } else { "failed" }));
                    }
                    Event::Status { message, .. }
                        if message.starts_with(crate::core::events::REQUEST_NUDGE_RECEIPT_PREFIX) => {
                        forward_child_request_receipt(&runtime, &agent_id, message.clone(),
                            &handle.captured_turn_cancel(), job.deadline.map(Into::into)).await;
                    }
                    Event::Status { message, .. } => record_agent_progress(&runtime, &agent_id,
                        AgentProgressEventMeta::new(AgentWorkerStatus::Running), message.clone()),
                    _ => {} // Session is projected by Core; aggregate usage is never rebilled here.
                }
            },
        }
    };
    if !guard.joined {
        handle.cancel();
        result = match tokio::time::timeout(CHILD_STOP_SETTLE_GRACE, &mut actor).await {
            Ok(joined) => joined.map_err(|error| {
                anyhow!(UnsettledChildCancellation(format!(
                    "child Core actor failed: {error}"
                )))
            })?,
            Err(_) => {
                actor.abort();
                let _ = (&mut actor).await;
                Err(anyhow!(UnsettledChildCancellation(
                    "child cancellation settlement deadline elapsed".into()
                )))
            }
        };
        guard.joined = true;
    }
    // The join can win over events already queued by Core. Retain its start
    // and final gate observations; this projection never asks or decides a call.
    while let Ok(event) = events.try_recv() {
        observe_start(&event);
        if let Event::ApprovalWithdrawn { id } = &event {
            runtime.manager.write().await.cancel_child_approval(id);
            if let Some(tx) = &runtime.event_tx {
                let _ = tx.try_send(event);
            }
        } else if let Event::Status { message, .. } = &event
            && message.starts_with(crate::core::events::REQUEST_NUDGE_RECEIPT_PREFIX)
        {
            forward_child_request_receipt(
                &runtime,
                &agent_id,
                message.clone(),
                &handle.captured_turn_cancel(),
                job.deadline.map(Into::into),
            )
            .await;
        } else if matches!(event, Event::ToolGateDecision { .. }) {
            forward_child_gate_observation(
                &runtime,
                &agent_id,
                event,
                &handle.captured_turn_cancel(),
                job.deadline.map(Into::into),
            )
            .await;
        }
    }
    // Joining drops the Core receiver and every unsettled steer. Retire those
    // exact outcomes even when the join branch won before the outcome branch.
    use futures_util::StreamExt;
    while let Some(delivered) = approval_deliveries.next().await {
        if let Err(error) = delivered {
            tracing::warn!(%error, "child approval did not match a durable Core decision");
        }
    }
    while let Some((input, _outcome)) = steers.next().await {
        drop(input);
    }
    drop(pending_input);
    while let Ok(input) = input_rx.try_recv() {
        input.mark_taken();
    }
    let pending = {
        let mut manager = runtime.manager.write().await;
        if manager
            .agents
            .get(&agent_id)
            .is_some_and(|agent| agent.started_at == job.started_at)
        {
            manager.touch(&agent_id);
        }
        manager.pending_requests_for_agent(&agent_id)
    };
    for pending in pending {
        runtime
            .manager
            .write()
            .await
            .cancel_child_approval(&pending.approval_id);
        if let Some(tx) = runtime.event_tx.as_ref() {
            let event = Event::ApprovalWithdrawn {
                id: pending.approval_id,
            };
            if runtime.cancel_token.is_cancelled() {
                let _ = tx.try_send(event);
            } else if let Some(deadline) = job.deadline {
                let _ = tokio::time::timeout_at(deadline.into(), tx.send(event)).await;
            } else {
                let _ = tx.send(event).await;
            }
        }
    }
    if !result
        .as_ref()
        .err()
        .is_some_and(|error| error.downcast_ref::<UnsettledChildCancellation>().is_some())
        && let Err(error) = job.capture_activation_output(streamed_text).await
    {
        result = Err(error.context("child activation output capture failed"));
    }
    result
}

async fn prepare_child_membership(
    runtime: &SubAgentRuntime,
    assignment: &SubAgentAssignment,
    agent_id: &str,
    role: &FleetRole,
    allowed_tools: Option<&[String]>,
) -> Result<(
    SubAgentRuntime,
    Option<crate::extension_host::HostAttachment>,
)> {
    let mut scoped_runtime = runtime.clone();
    let extension_host = if codewhale_plugins::activation::extension_host_policy_enabled() {
        if let Some(plugins) = runtime.context.plugin_registry.as_ref() {
            let selected = if let Some(preset) = assignment.native_preset.as_ref() {
                let plugins = Arc::clone(plugins);
                let preset = preset.clone();
                let policy = codewhale_plugins::activation::extension_host_policy_enabled();
                #[cfg(any(test, feature = "test-support"))]
                let env_scope = crate::test_support::env_scope_ticket();
                tokio::task::spawn_blocking(move || {
                    #[cfg(any(test, feature = "test-support"))]
                    let _env_scope = crate::test_support::join_env_scope(env_scope);
                    let _policy = codewhale_plugins::activation::PolicyScope::propagate(policy);
                    plugins.with_native_preset(preset)
                })
                .await
                .map_err(|error| anyhow!("Native preset validation worker failed: {error}"))?
                .map_err(anyhow::Error::msg)?
            } else {
                plugins.as_ref().clone()
            };
            let attachment = crate::extension_host::manager().attach(Arc::new(selected));
            attachment.set_identity(
                runtime
                    .context
                    .execution
                    .session_objects
                    .as_ref()
                    .map(|session| session.session_id.clone()),
                Some(agent_id.to_owned()),
            );
            attachment.reconcile().await.map_err(anyhow::Error::msg)?;
            scoped_runtime.context = scoped_runtime
                .context
                .clone()
                .with_plugin_registry(attachment.plugin_view());
            if !matches!(role, FleetRole::Scout | FleetRole::Reviewer)
                && let Some(parent_pool) = runtime.mcp_pool.as_ref()
            {
                let profile = &runtime.worker_profile;
                let scope = intersect_explicit_tool_scope(
                    &profile.tools,
                    allowed_tools.map(<[String]>::to_vec),
                );
                let grant = codewhale_agent_contract::worker_profile::ChildGrant::resolve(
                    role,
                    profile,
                    scope,
                    !runtime.would_exceed_depth(),
                );
                let mut pool = parent_pool
                    .lock()
                    .await
                    .fork_for_plugins(attachment.plugin_view())?
                    .with_disallowed_tools(profile.denied_tools.clone());
                let only = if grant.network {
                    pool.permitted_server_names_for_allowed_tools(grant.scope.as_deref())
                } else {
                    Some(Default::default())
                };
                for (name, error) in pool.connect_only(only.as_ref()).await {
                    tracing::warn!("child MCP server {name} unavailable: {error}");
                }
                scoped_runtime.mcp_pool = Some(Arc::new(tokio::sync::Mutex::new(pool)));
            }
            Some(attachment)
        } else if assignment.native_preset.is_some() {
            return Err(anyhow!(
                "Native composition requires the caller's reviewed plugin inventory"
            ));
        } else {
            None
        }
    } else if assignment.native_preset.is_some() {
        return Err(anyhow!(
            "Native composition requires Experimental extension_host"
        ));
    } else {
        None
    };

    Ok((scoped_runtime, extension_host))
}

/// Counters for one logical Engine model step. They do not dispatch or own
/// a turn; the existing outer run_turn loop consumes this policy decision.
#[derive(Default)]
pub struct ChildRequestRetries {
    transient: u32,
    timeouts: u32,
}
pub enum ChildRequestRecovery {
    Retry {
        delay: Duration,
        note: String,
    },
    Interrupted {
        checkpoint_reason: &'static str,
        message: String,
    },
}
impl ChildRequestRetries {
    pub fn decide(
        &mut self,
        runtime: &SubAgentRuntime,
        error: &anyhow::Error,
    ) -> Option<ChildRequestRecovery> {
        if let Some(error @ (LlmError::QuotaWindow { .. } | LlmError::RateLimited { .. })) =
            error.downcast_ref::<LlmError>()
            && (matches!(error, LlmError::QuotaWindow { .. })
                || error.suggested_retry_delay().is_some_and(|delay| {
                    delay > codewhale_runtime::retry_status::MAX_PROVIDER_PAUSE
                }))
        {
            return Some(ChildRequestRecovery::Interrupted {
                checkpoint_reason: "api_rate_limited",
                message: format!(
                    "Provider quota window requires continuation after reset: {error}"
                ),
            });
        }
        let transmission = error.downcast_ref::<LlmError>().map_or(
            crate::llm_client::RequestTransmission::OutcomeUnknown,
            LlmError::transmission,
        );
        if transmission == crate::llm_client::RequestTransmission::OutcomeUnknown {
            return Some(ChildRequestRecovery::Interrupted {
                checkpoint_reason: "request_outcome_unknown",
                message: format!(
                    "Provider request outcome unknown; checkpoint preserved without automatic replay: {error:#}"
                ),
            });
        }
        if matches!(
            error.downcast_ref::<LlmError>(),
            Some(LlmError::ConnectError {
                transient: true,
                timed_out: true,
                ..
            })
        ) {
            if self.timeouts >= SUBAGENT_API_TIMEOUT_MAX_RETRIES {
                return Some(ChildRequestRecovery::Interrupted {
                    checkpoint_reason: "api_timeout",
                    message: format!(
                        "Connection timed out before request dispatch after {}ms on {} attempt(s); checkpoint preserved for continuation",
                        runtime.step_api_timeout.as_millis(),
                        self.timeouts.saturating_add(1)
                    ),
                });
            }
            self.timeouts = self.timeouts.saturating_add(1);
            let delay = subagent_api_timeout_retry_delay(
                self.timeouts,
                runtime.api_timeout_retry_base_backoff,
            );
            return Some(ChildRequestRecovery::Retry {
                delay,
                note: format!(
                    "Connection timed out before request dispatch after {}ms; retrying connection {}/{} in {}ms",
                    runtime.step_api_timeout.as_millis(),
                    self.timeouts,
                    SUBAGENT_API_TIMEOUT_MAX_RETRIES,
                    delay.as_millis()
                ),
            });
        }
        let retryable =
            retryable_subagent_provider_failure(error, self.transient.saturating_add(1))?;
        if self.transient >= SUBAGENT_TRANSIENT_PROVIDER_MAX_RETRIES {
            return Some(ChildRequestRecovery::Interrupted {
                checkpoint_reason: retryable.checkpoint_reason,
                message: format!(
                    "{} after {} API attempt(s): {error:#}; checkpoint preserved for continuation",
                    retryable.label,
                    self.transient.saturating_add(1)
                ),
            });
        }
        self.transient = self.transient.saturating_add(1);
        Some(ChildRequestRecovery::Retry {
            delay: retryable.delay,
            note: format!(
                "{}; retrying API request {}/{} in {}ms ({error:#})",
                retryable.label,
                self.transient,
                SUBAGENT_TRANSIENT_PROVIDER_MAX_RETRIES,
                retryable.delay.as_millis()
            ),
        })
    }
}

/// Reuse the approved first-request route policy. The caller installs it in
/// the existing Engine; this helper has no provider, planner or retry loop.
pub fn approved_first_request_replacement(
    job: &ChildJob,
    current: &SubAgentRuntime,
    replacements_tried: &mut usize,
    pin_fallback_used: &mut bool,
    error: &anyhow::Error,
) -> Result<Option<(SubAgentRuntime, SpawnRouteSource, String)>> {
    if !job.can_replace_first_request() {
        return Ok(None);
    }
    let detail: String = current
        .client
        .redact_model_bound_text(&format!("{error}"))
        .chars()
        .take(160)
        .collect();
    if !*pin_fallback_used
        && let Some(origin) = current.route_origin.as_deref()
        && let Some(parent) = origin.parent.as_ref()
        && let Some(why) = pin_refusal_reason(error)
    {
        *pin_fallback_used = true;
        let note: String = format!(
            "{}, which failed authorization ({why}: {detail}); ran on {} instead",
            origin.source, parent.label
        )
        .chars()
        .take(480)
        .collect();
        let mut next = current.clone();
        parent.install(&mut next);
        next.check_worker_pool()?;
        next.route_origin = Some(Arc::new(spawn_route_origin(
            SpawnRouteSource::SessionFallback,
            current.worker_profile.role.as_str(),
            None,
            parent.label.clone(),
            Some(&note),
        )));
        return Ok(Some((next, SpawnRouteSource::SessionFallback, note)));
    }
    let Some(why) = route_replacement_reason(error) else {
        return Ok(None);
    };
    let original = &job.authority.runtime;
    let mut skipped = Vec::new();
    while let Some(route) = original.route_replacements.get(*replacements_tried) {
        *replacements_tried += 1;
        let to = format!(
            "{}/{}",
            route.provider.as_deref().unwrap_or_default(),
            route.model
        );
        match replacement_route_runtime(original, route).and_then(|next| {
            next.check_worker_pool()
                .map_err(|error| error.to_string())?;
            Ok(next)
        }) {
            Ok(mut next) => {
                let from = format!(
                    "{}/{}",
                    current.client.api_provider().as_str(),
                    current.model
                );
                let mut note = format!(
                    "{from} refused the first request before any work ({why}: {detail}); moved to approved replacement {to} (attempt {} of {})",
                    *replacements_tried,
                    original.route_replacements.len()
                );
                if !skipped.is_empty() {
                    note.push_str("; skipped ");
                    note.push_str(&skipped.join("; "));
                }
                let note: String = note.chars().take(480).collect();
                next.route_origin = Some(Arc::new(spawn_route_origin(
                    SpawnRouteSource::RoleReplacement,
                    original.worker_profile.role.as_str(),
                    None,
                    runtime_route_label(&next),
                    Some(&note),
                )));
                return Ok(Some((next, SpawnRouteSource::RoleReplacement, note)));
            }
            Err(unavailable) => skipped.push(format!(
                "{to} ({})",
                unavailable.chars().take(120).collect::<String>()
            )),
        }
    }
    if skipped.is_empty() {
        Ok(None)
    } else {
        Err(anyhow!(
            "no approved replacement route could take the task: {}",
            skipped.join("; ")
        ))
    }
}

pub(super) struct ModelSwitchTarget {
    pub(super) agent_id: String,
    pub(super) agent_type: FleetRole,
    pub(super) running: bool,
}

pub struct VerifiedModelSwitch {
    pub(super) provider_id: Option<String>,
    pub(super) model: String,
    pub(super) reasoning_effort: Option<String>,
    pub(super) requested_reasoning: String,
}

impl SubAgentManager {
    pub(super) fn verify_model_switch_target_for_session(
        &self,
        active_session_id: &str,
        agent_ref: &str,
        caller_agent_id: Option<&str>,
    ) -> Result<ModelSwitchTarget> {
        let source = self.ensure_caller_controls_descendant_for_session(
            active_session_id,
            agent_ref,
            caller_agent_id,
            "agent action=switch_model",
        )?;
        let target = self.continuation_target(&source)?;
        self.ensure_caller_controls_descendant_for_session(
            active_session_id,
            &target,
            caller_agent_id,
            "agent action=switch_model",
        )?;
        let agent = self
            .agents
            .get(&target)
            .ok_or_else(|| anyhow!("Agent {target} not found"))?;
        let running = matches!(agent.status, SubAgentStatus::Running);
        let continuable = agent
            .checkpoint
            .as_ref()
            .is_some_and(checkpoint_has_continuable_history);
        match &agent.status {
            SubAgentStatus::Running if !continuable => anyhow::bail!(
                "Cannot switch model for agent {target}: it is still running and has no continuable checkpoint yet. Wait for its next step before switching so the running worker is not interrupted without history."
            ),
            SubAgentStatus::Interrupted(_) | SubAgentStatus::Completed if !continuable => {
                anyhow::bail!(
                    "Cannot switch model for agent {target}: its status is {} and it has no continuable checkpoint to resume from",
                    subagent_status_name(&agent.status)
                )
            }
            SubAgentStatus::Failed(_)
            | SubAgentStatus::Cancelled
            | SubAgentStatus::BudgetExhausted => anyhow::bail!(
                "Cannot switch model for agent {target}: status is {} ({})",
                subagent_status_name(&agent.status),
                ResumePolicy::InterruptedOrCompleted.describe()
            ),
            _ => {}
        }
        Ok(ModelSwitchTarget {
            agent_id: target,
            agent_type: agent.agent_type.clone(),
            running,
        })
    }
}

pub(super) async fn verify_model_switch_route(
    runtime: &SubAgentRuntime,
    target: &ModelSwitchTarget,
    raw_model: &str,
    thinking: Option<&str>,
) -> Result<VerifiedModelSwitch, ToolError> {
    let mut input = json!({
        "prompt": "Validate the replacement model route.",
        "type": target.agent_type.as_str(),
        "model": raw_model,
    });
    if let Some(thinking) = thinking {
        input["thinking"] = json!(thinking);
    }
    let request = parse_spawn_request(&input)?;
    let mut candidate = runtime.clone();
    bind_spawn_model_route(&mut candidate, &request, None, false, false).await?;
    let provider_id = (candidate.client.admitted_provider_identity()
        != runtime.client.admitted_provider_identity())
    .then(|| runtime_provider_id(&candidate));
    Ok(VerifiedModelSwitch {
        provider_id,
        model: candidate.model,
        reasoning_effort: candidate.reasoning_effort,
        requested_reasoning: subagent_thinking_label(request.thinking).to_string(),
    })
}

pub(super) fn switched_child_route(
    previous: Option<&ChildRouteReceipt>,
    runtime: &SubAgentRuntime,
    verified: &VerifiedModelSwitch,
) -> ChildRouteReceipt {
    ChildRouteReceipt {
        requested_type: previous.map_or_else(
            || runtime.worker_profile.role.as_str().to_string(),
            |route| route.requested_type.clone(),
        ),
        requested_profile: previous.and_then(|route| route.requested_profile.clone()),
        resolved_profile_id: previous.and_then(|route| route.resolved_profile_id.clone()),
        profile_origin: previous.and_then(|route| route.profile_origin.clone()),
        canonical_role: previous.map_or_else(
            || runtime.worker_profile.role.as_str().to_string(),
            |route| route.canonical_role.clone(),
        ),
        provider_id: runtime_provider_id(runtime),
        model_id: verified.model.clone(),
        route_source: SpawnRouteSource::TaskModel.as_str().to_string(),
        fallback_note: None,
        requested_reasoning: verified.requested_reasoning.clone(),
        effective_reasoning: runtime.reasoning_effort.clone(),
        runtime_version: env!("CARGO_PKG_VERSION").to_string(),
        runtime_build_sha: option_env!("CODEWHALE_BUILD_COMMIT")
            .map(|sha| sha.get(..12).unwrap_or(sha).to_string())
            .unwrap_or_else(|| "unknown".to_string()),
    }
}

#[cfg(test)]
mod transcript_work_tests;

#[cfg(test)]
mod owner_origin_tests {
    use super::*;

    #[tokio::test(flavor = "current_thread")]
    async fn extension_child_mcp_fork_keeps_parent_and_worker_denials() {
        use crate::mcp::McpPool;
        let dir = tempfile::tempdir().unwrap();
        let _home = crate::test_support::SealedHome::at(dir.path());
        let _policy = codewhale_plugins::activation::PolicyScope::propagate(true);
        let workspace = dir.path().canonicalize().unwrap();
        let mut runtime = super::super::tests::stub_runtime();
        runtime.context = ToolContext::new(workspace.clone()).with_plugin_registry(Arc::new(
            codewhale_plugins::PluginRegistry::empty(&workspace),
        ));
        runtime.worker_profile.denied_tools = vec!["mcp_worker_*".into()];
        let parent =
            McpPool::new(Default::default()).with_disallowed_tools(vec!["mcp_root_*".into()]);
        runtime.mcp_pool = Some(Arc::new(tokio::sync::Mutex::new(parent)));
        let assignment = SubAgentAssignment::new("fixture".into(), None);
        let (child, _attachment) =
            prepare_child_membership(&runtime, &assignment, "fixture", &FleetRole::Worker, None)
                .await
                .unwrap();
        let child = child.mcp_pool.unwrap();
        let parent = runtime.mcp_pool.unwrap();
        assert!(!Arc::ptr_eq(&parent, &child));
        assert!(parent.lock().await.tool_allowed("mcp_worker_read"));
        let pool = child.lock().await;
        assert!(!pool.tool_allowed("mcp_root_read"));
        assert!(!pool.tool_allowed("mcp_worker_read"));
        assert!(pool.tool_allowed("mcp_other_read"));
    }

    #[test]
    fn child_mcp_server_scope_connects_only_permitted_servers() {
        let server_cfg: codewhale_mcp::config::McpServerConfig =
            serde_json::from_value(serde_json::json!({ "command": "mock" })).unwrap();
        let pool = crate::mcp::McpPool::new(codewhale_mcp::config::McpConfig {
            delegated_operations: Default::default(),
            servers: std::collections::HashMap::from([
                ("alpha".to_string(), server_cfg.clone()),
                ("beta".to_string(), server_cfg.clone()),
                ("blocked".to_string(), server_cfg),
            ]),
            timeouts: codewhale_mcp::config::McpTimeouts::default(),
        })
        .with_disallowed_tools(vec!["mcp_blocked_*".into()]);

        assert!(
            pool.permitted_server_names_for_allowed_tools(None)
                .is_none()
        );
        assert!(
            pool.permitted_server_names_for_allowed_tools(Some(&["list_mcp_resources".into()]))
                .is_none()
        );
        assert!(
            pool.permitted_server_names_for_allowed_tools(Some(&["mcp_*".into()]))
                .is_none()
        );
        let limited = pool
            .permitted_server_names_for_allowed_tools(Some(&[
                "read".into(),
                "mcp_alpha_search".into(),
                "mcp_blocked_read".into(),
            ]))
            .unwrap();
        assert_eq!(
            limited,
            std::collections::HashSet::from(["alpha".to_string()])
        );
        assert_eq!(
            pool.permitted_server_names_for_allowed_tools(Some(&["MCP_ALP*".into()])),
            Some(limited)
        );
        let none_mcp = pool
            .permitted_server_names_for_allowed_tools(Some(&["read".into()]))
            .unwrap();
        assert!(none_mcp.is_empty());
    }

    #[tokio::test]
    async fn canonical_child_bounded_write_checks_exact_held_origin_before_scope_validation() {
        let _environment = crate::test_support::lock_test_env();
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path().canonicalize().unwrap();
        let original = root.join("original");
        let selected = root.join("selected");
        fs::create_dir_all(original.join("src")).unwrap();
        fs::create_dir_all(selected.join("src")).unwrap();
        let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.join("home"));
        let manager = new_shared_subagent_manager(original.clone(), 2);
        {
            let mut held = manager.write().await;
            for lexical in [&original, &selected] {
                let (canonical, file) =
                    codewhale_util::workspace_dir::open_workspace_directory(lexical).unwrap();
                held.admit_coordination_workspace(lexical.clone(), canonical, Arc::new(file))
                    .unwrap();
            }
            let spec = super::super::owner_scoped_coordination_tests::writer(
                "selected-writer",
                &selected,
                "src",
            );
            held.register_worker_with_coordination(spec).unwrap();
        }
        let mut runtime = super::super::tests::stub_runtime();
        runtime.manager = manager.clone();
        runtime.context = ToolContext::new(selected.clone());
        runtime.worker_profile = WorkerRuntimeProfile::for_role(FleetRole::Builder);
        runtime.allow_shell = true;
        let authority = ChildAuthority::capture(
            runtime,
            FleetRole::Builder,
            "selected-writer".into(),
            "writer".into(),
            None,
        );
        let mut registry = ToolRegistry::new(ToolContext::new(selected.clone()));
        registry.register(Arc::new(crate::tools::shell::BashTool::new("Bash")));
        let input = serde_json::json!({"path":"src/lib.rs","content":"x"});
        assert_eq!(
            authority
                .validate_claim(&registry, "write_file", &input)
                .await
                .unwrap(),
            vec!["src/lib.rs".to_string()]
        );
        {
            let mut held = manager.write().await;
            let foreign = held.admitted_coordination_roots[&original].receipt.clone();
            held.worker_origins
                .get_mut("selected-writer")
                .unwrap()
                .scope = Some(foreign);
        }
        let refused = authority
            .validate_claim(&registry, "write_file", &input)
            .await
            .unwrap_err();
        assert!(
            refused.to_string().contains("owner re-admission"),
            "{refused}"
        );
        assert!(
            manager
                .read()
                .await
                .live_peer_shared_write_claim_owners("selected-writer")
                .is_empty()
        );
        assert!(!selected.join("effect").exists());
    }

    #[tokio::test]
    async fn publish_auxiliary_usage_warns_when_worker_projection_fails() {
        use std::io::{Read as _, Seek as _, SeekFrom};
        use tracing::instrument::WithSubscriber as _;

        let _environment = crate::test_support::lock_test_env();
        let tmp = tempfile::tempdir().unwrap();
        let _home =
            crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", tmp.path().join("home"));
        let mut runtime = super::super::tests::stub_runtime();
        runtime.manager = new_shared_subagent_manager(tmp.path().to_path_buf(), 2);
        runtime.context = ToolContext::new(tmp.path().to_path_buf());
        let route = runtime
            .client
            .effective_route_envelope(&runtime.model, chrono::Utc::now());
        let source = crate::cost_status::NativeUsageSource::capture_with_origin(
            "auto-review-return:missing-worker".to_string(),
            crate::cost_status::UsageSpendOwner::Auxiliary,
            None,
        );
        let usage = Usage {
            input_tokens: 12,
            output_tokens: 7,
            ..Usage::default()
        };
        let record = source.reported(&route, &usage);
        let accounting = ChildAccountingProjection::capture(&runtime, "missing-worker");

        let mut output = tempfile::tempfile().unwrap();
        let subscriber = tracing_subscriber::fmt()
            .without_time()
            .with_ansi(false)
            .with_env_filter(tracing_subscriber::EnvFilter::new("warn"))
            .with_writer(std::sync::Mutex::new(output.try_clone().unwrap()))
            .finish();
        accounting
            .publish_auxiliary_usage(&record)
            .with_subscriber(subscriber)
            .await;

        output.seek(SeekFrom::Start(0)).unwrap();
        let mut logs = String::new();
        output.read_to_string(&mut logs).unwrap();
        assert!(
            logs.contains("WARN")
                && logs.contains("auxiliary review usage projection failed")
                && logs.contains("owner=missing-worker")
                && logs.contains("error="),
            "{logs}"
        );
    }

    #[tokio::test]
    async fn capture_activation_output_waits_briefly_for_a_busy_transcript_writer() {
        let tmp = tempfile::tempdir().unwrap();
        let manager = new_shared_subagent_manager(tmp.path().to_path_buf(), 2);
        let agent_id = {
            manager
                .write()
                .await
                .insert_test_running_agent("activation-worker", tmp.path())
        };
        let mut runtime = super::super::tests::stub_runtime();
        runtime.manager = manager.clone();
        runtime.context = ToolContext::new(tmp.path().to_path_buf());
        let authority = ChildAuthority::capture(
            runtime,
            FleetRole::Worker,
            agent_id.clone(),
            "activation-worker".into(),
            None,
        );
        let job = ChildJob::admitted(
            authority,
            SubAgentAssignment::new("capture output".into(), None),
            Instant::now(),
            4,
            false,
            None,
        )
        .await
        .unwrap();
        {
            let mut artifact = job.artifact.lock().await;
            artifact
                .as_mut()
                .unwrap()
                .append_messages(
                    &[Message {
                        role: codewhale_models::Role::User,
                        content: vec![ContentBlock::Text {
                            text: "hello".into(),
                            cache_control: None,
                        }],
                    }],
                    true,
                )
                .unwrap();
        }

        let artifact_hold = job.artifact.lock().await;
        tokio::time::pause();
        let error = tokio::time::timeout(
            CHILD_TRANSCRIPT_WAIT + Duration::from_secs(1),
            job.capture_activation_output_off_runtime(0, "streamed reply".into()),
        )
        .await
        .expect("capture must not wait forever for a stranded writer")
        .unwrap_err();
        tokio::time::resume();
        assert!(
            error
                .to_string()
                .contains("child transcript writer is still busy")
        );

        let capture = tokio::spawn({
            let job = job.clone();
            async move {
                job.capture_activation_output_off_runtime(0, "streamed reply".into())
                    .await
            }
        });
        tokio::task::yield_now().await;
        assert!(!capture.is_finished());
        drop(artifact_hold);
        let captured = tokio::time::timeout(Duration::from_secs(5), capture)
            .await
            .unwrap()
            .unwrap()
            .unwrap()
            .expect("captured streamed output");
        assert_eq!(captured.transcript_message_index, 1);
        assert_eq!(captured.content_sha256.len(), 64);
        assert!(job.artifact.try_lock().is_ok());

        let loaded =
            super::super::load_subagent_transcript_artifact(tmp.path(), &agent_id).unwrap();
        assert_eq!(loaded.len(), 2);
    }

    #[tokio::test]
    async fn child_transcript_only_appends_an_accepted_compaction_checkpoint() {
        let tmp = tempfile::tempdir().unwrap();
        let manager = new_shared_subagent_manager(tmp.path().to_path_buf(), 2);
        let agent_id = manager
            .write()
            .await
            .insert_test_running_agent("compacting-worker", tmp.path());
        let mut runtime = super::super::tests::stub_runtime();
        runtime.manager = manager;
        runtime.context = ToolContext::new(tmp.path().to_path_buf());
        let authority = ChildAuthority::capture(
            runtime,
            FleetRole::Worker,
            agent_id.clone(),
            "compacting-worker".into(),
            None,
        );
        let job = ChildJob::admitted(
            authority,
            SubAgentAssignment::new("compact history".into(), None),
            Instant::now(),
            4,
            false,
            None,
        )
        .await
        .unwrap();
        let old = AppendLog::from_messages(vec![Message {
            role: Role::User,
            content: vec![ContentBlock::Text {
                text: "original request".into(),
                cache_control: None,
            }],
        }]);
        let replacement = vec![crate::compaction::compaction_checkpoint_message(
            &codewhale_models::SystemPrompt::Text(
                "Codewhale handoff note: original request".into(),
            ),
        )];
        let load =
            || super::super::load_subagent_transcript_artifact(tmp.path(), &agent_id).unwrap();

        let abandoned = job
            .prepare_history_replacement(old.clone(), &replacement)
            .await
            .unwrap();
        drop(abandoned);
        assert_eq!(load(), old.to_messages().as_slice());
        job.project(&old, 1).await.unwrap();
        assert_eq!(load(), old.to_messages().as_slice());

        job.prepare_history_replacement(old.clone(), &replacement)
            .await
            .unwrap()
            .commit();
        let next = AppendLog::from_messages(replacement.clone());
        job.project(&next, 1).await.unwrap();
        job.project(&next, 1).await.unwrap();
        assert_eq!(
            load(),
            [old.to_messages().as_slice(), replacement.as_slice()].concat()
        );
    }

    #[tokio::test]
    async fn finish_does_not_hold_artifact_mutex_across_await_points() {
        let tmp = tempfile::tempdir().unwrap();
        let manager = new_shared_subagent_manager(tmp.path().to_path_buf(), 2);
        let agent_id = {
            manager
                .write()
                .await
                .insert_test_running_agent("finish-worker", tmp.path())
        };
        let mut runtime = super::super::tests::stub_runtime();
        runtime.manager = manager.clone();
        runtime.context = ToolContext::new(tmp.path().to_path_buf());
        let handle_store = runtime.context.runtime.handle_store.clone();
        let authority = ChildAuthority::capture(
            runtime,
            FleetRole::Worker,
            agent_id.clone(),
            "finish-worker".into(),
            None,
        );
        let job = ChildJob::admitted(
            authority,
            SubAgentAssignment::new("finish cleanly".into(), None),
            Instant::now(),
            4,
            false,
            None,
        )
        .await
        .unwrap();
        let messages = vec![Message {
            role: codewhale_models::Role::User,
            content: vec![ContentBlock::Text {
                text: "work".into(),
                cache_control: None,
            }],
        }];
        let messages = AppendLog::from_messages(messages);
        job.project(&messages, 1).await.unwrap();

        let manager_hold = manager.write().await;
        let finish_task = tokio::spawn({
            let job = job.clone();
            let messages = messages.clone();
            async move {
                job.finish_projected(
                    &messages,
                    1,
                    SubAgentStatus::Completed,
                    Some("done".into()),
                    None,
                )
                .await
            }
        });
        let lookup = VarHandle {
            kind: "var_handle".to_string(),
            session_id: format!("agent:{agent_id}"),
            name: "full_transcript".to_string(),
            type_name: String::new(),
            length: 0,
            repr_preview: String::new(),
            sha256: String::new(),
        };
        let wait_deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let completed_published = {
                let store = handle_store.lock().await;
                store.get(&lookup).is_some_and(|record| {
                    matches!(
                        &record.value,
                        crate::tools::handle::HandleValue::Json(payload)
                            if payload["status"] == json!("completed")
                    )
                })
            };
            if completed_published {
                break;
            }
            assert!(
                Instant::now() < wait_deadline,
                "finish_projected did not reach post-handle manager.read() await"
            );
            tokio::task::yield_now().await;
        }
        assert!(
            job.artifact.try_lock().is_ok(),
            "artifact mutex must not be held while finish awaits manager.read()"
        );
        drop(manager_hold);

        let result = tokio::time::timeout(Duration::from_secs(5), finish_task)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(result.status, SubAgentStatus::Completed);
        assert_eq!(result.result.as_deref(), Some("done"));
    }

    #[tokio::test]
    async fn running_transcript_handle_is_throttled_but_finish_publishes_the_end_state() {
        let tmp = tempfile::tempdir().unwrap();
        let manager = new_shared_subagent_manager(tmp.path().to_path_buf(), 2);
        let agent_id = {
            manager
                .write()
                .await
                .insert_test_running_agent("throttle-worker", tmp.path())
        };
        let mut runtime = super::super::tests::stub_runtime();
        runtime.manager = manager.clone();
        runtime.context = ToolContext::new(tmp.path().to_path_buf());
        let handle_store = runtime.context.runtime.handle_store.clone();
        let authority = ChildAuthority::capture(
            runtime,
            FleetRole::Worker,
            agent_id.clone(),
            "throttle-worker".into(),
            None,
        );
        let job = ChildJob::admitted(
            authority,
            SubAgentAssignment::new("throttle".into(), None),
            Instant::now(),
            4,
            false,
            None,
        )
        .await
        .unwrap();
        let lookup = VarHandle {
            kind: "var_handle".to_string(),
            session_id: format!("agent:{agent_id}"),
            name: "full_transcript".to_string(),
            type_name: String::new(),
            length: 0,
            repr_preview: String::new(),
            sha256: String::new(),
        };
        let message = |role, text: &str| Message {
            role,
            content: vec![ContentBlock::Text {
                text: text.to_string(),
                cache_control: None,
            }],
        };
        let first = AppendLog::from(vec![message(Role::User, "first")]);
        job.project(&first, 1).await.unwrap();
        let payload = {
            let store = handle_store.lock().await;
            match &store.get(&lookup).expect("running handle").value {
                crate::tools::handle::HandleValue::Json(payload) => payload.clone(),
                _ => panic!("full transcript handle is JSON"),
            }
        };
        assert_eq!(payload["status"], json!("running"));
        assert_eq!(payload["message_count"], json!(1));

        let mut second = first.clone();
        second.push(message(Role::Assistant, "second"));
        job.project(&second, 2).await.unwrap();
        let payload = {
            let store = handle_store.lock().await;
            match &store.get(&lookup).expect("running handle").value {
                crate::tools::handle::HandleValue::Json(payload) => payload.clone(),
                _ => panic!("full transcript handle is JSON"),
            }
        };
        assert_eq!(
            payload["message_count"],
            json!(1),
            "the running handle is not rebuilt on every child message"
        );

        tokio::time::timeout(Duration::from_secs(20), async {
            loop {
                let count = match &handle_store.lock().await.get(&lookup).unwrap().value {
                    crate::tools::handle::HandleValue::Json(payload) => {
                        assert_eq!(payload["status"], json!("running"));
                        payload["message_count"].clone()
                    }
                    _ => panic!("full transcript handle is JSON"),
                };
                if count == json!(2) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .expect("the last throttled message is published without another message");
        job.project(&second, 3).await.unwrap();
        assert!(job.running_transcript.lock().await.pending.is_some());

        let result = job
            .finish_projected(
                &second,
                2,
                SubAgentStatus::Completed,
                Some("done".into()),
                None,
            )
            .await
            .unwrap();
        assert_eq!(result.status, SubAgentStatus::Completed);
        let payload = {
            let store = handle_store.lock().await;
            match &store.get(&lookup).expect("terminal handle").value {
                crate::tools::handle::HandleValue::Json(payload) => payload.clone(),
                _ => panic!("full transcript handle is JSON"),
            }
        };
        assert_eq!(payload["status"], json!("completed"));
        assert_eq!(
            payload["message_count"],
            json!(2),
            "finish always publishes the end state"
        );
        tokio::time::sleep(CHILD_RUNNING_TRANSCRIPT_PUBLISH_INTERVAL + Duration::from_millis(200))
            .await;
        let store = handle_store.lock().await;
        let crate::tools::handle::HandleValue::Json(payload) =
            &store.get(&lookup).expect("terminal handle").value
        else {
            panic!("full transcript handle is JSON");
        };
        assert_eq!(
            payload["status"],
            json!("completed"),
            "a trailing publish never replaces the end state"
        );
    }
}
