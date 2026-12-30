use super::*;

impl SubAgentManager {
    /// List all agents and their status.
    #[must_use]
    /// Snapshot a single agent and tag it with the manager's
    /// classification. The bare `SubAgent::snapshot` defaults
    /// `from_prior_session` to `false`; only the manager knows the
    /// matching boot id, so listing goes through here.
    pub(super) fn snapshot_for_listing(&self, agent: &SubAgent) -> SubAgentResult {
        self.decorate_snapshot(agent, agent.snapshot())
    }

    fn decorate_snapshot(&self, agent: &SubAgent, mut snap: SubAgentResult) -> SubAgentResult {
        snap.from_prior_session = self.is_from_prior_session(agent);
        if agent.status == SubAgentStatus::Running {
            let millis =
                |duration: Duration| u64::try_from(duration.as_millis()).unwrap_or(u64::MAX);
            snap.idle_ms = Some(millis(agent.last_activity_at.elapsed()));
            snap.heartbeat_timeout_ms = Some(millis(
                agent
                    .heartbeat_timeout
                    .unwrap_or(self.running_heartbeat_timeout),
            ));
        }
        if let Some(record) = self.worker_records.get(&agent.id) {
            snap.usage = Some(record.usage.clone());
            snap.worker_status = Some(record.status);
            snap.runtime_permissions =
                Some(codewhale_agent_contract::role::fleet_effective_permissions(
                    &record.spec.agent_type,
                    &record.spec.runtime_profile,
                    None,
                    None,
                ));
            snap.parent_run_id = record
                .parent_run_id
                .clone()
                .or_else(|| record.spec.parent_run_id.clone());
            snap.spawn_depth = record.spec.spawn_depth;
            snap.child_route = record.spec.child_route.clone();
        }
        snap
    }

    /// List all agents currently held by the manager, regardless of
    /// session origin. Use [`Self::list_filtered`] in user-facing tool
    /// paths so prior-session agents stay hidden by default (#405).
    #[cfg(any(test, feature = "test-support"))]
    pub fn list(&self) -> Vec<SubAgentResult> {
        self.agents
            .values()
            .map(|agent| self.snapshot_for_listing(agent))
            .collect()
    }

    fn roster_snapshots<'a>(
        &self,
        agents: impl Iterator<Item = &'a SubAgent>,
    ) -> Vec<SubAgentResult> {
        let mut branches = HashMap::new();
        agents
            .map(|agent| {
                let branch = branches
                    .entry(&agent.workspace)
                    .or_insert_with(|| current_git_branch(&agent.workspace))
                    .clone();
                let checkpoint = agent.checkpoint.as_ref().map(|checkpoint| {
                    checkpoint
                        .without_messages(checkpoint.message_count.max(checkpoint.messages.len()))
                });
                self.decorate_snapshot(agent, agent.snapshot_with_details(branch, checkpoint))
            })
            .collect()
    }

    pub fn list_for_session(&self, active_session_id: &str) -> Vec<SubAgentResult> {
        self.roster_snapshots(
            self.agents
                .values()
                .filter(|agent| self.agent_is_owned_by_session(agent, active_session_id)),
        )
    }

    pub fn agent_list_event(&self, active_session_id: &str) -> Event {
        let now_ms = epoch_millis_now();
        Event::AgentList {
            owner_session_id: active_session_id.to_string(),
            agents: self.list_for_session(active_session_id),
            coordination: self.coordination_detail_projection_for_session(
                active_session_id,
                None,
                24,
            ),
            queued_follow_ups: self.queued_follow_up_counts_for_session(active_session_id),
            roster: crate::agent_roster::build_agent_roster(
                &self.list_worker_records_for_session(active_session_id),
                now_ms,
            ),
        }
    }

    /// Legacy test-global projection for boot-origin filtering (#405).
    /// Production user/model surfaces call `list_filtered_for_session`, which
    /// first requires exact non-empty root-conversation ownership. Its
    /// `include_archived` option includes only that conversation's archived
    /// rows and never makes a foreign or ownerless record visible.
    #[cfg(any(test, feature = "test-support"))]
    pub fn list_filtered(&self, include_archived: bool) -> Vec<SubAgentResult> {
        self.list_filtered_inner(None, include_archived)
    }

    pub fn list_filtered_for_session(
        &self,
        active_session_id: &str,
        include_archived: bool,
    ) -> Vec<SubAgentResult> {
        self.list_filtered_inner(Some(active_session_id), include_archived)
    }

    fn list_filtered_inner(
        &self,
        active_session_id: Option<&str>,
        include_archived: bool,
    ) -> Vec<SubAgentResult> {
        let agents = self
            .agents
            .values()
            .filter(|agent| {
                active_session_id
                    .is_none_or(|session_id| self.agent_is_owned_by_session(agent, session_id))
            })
            .filter(|agent| {
                if include_archived {
                    return true;
                }
                // Live roster: only actually running children (4a). In the
                // legacy unscoped projection, prior-boot Running stays visible
                // for recovery; the scoped production projection has already
                // excluded every foreign conversation above. This
                // excludes completed/failed/cancelled and children that
                // never started (no task_handle) or timed out — same root
                // as the phantom watch entry. Prior-session Running stays
                // visible for recovery even without a handle (persisted
                // without task). Current-session terminals stay visible
                // for result fetch; prior-session terminals hide by default.
                if agent.status == SubAgentStatus::Running {
                    if self.is_from_prior_session(agent) {
                        return true;
                    }
                    return agent.task_handle.is_some() && !self.running_heartbeat_timed_out(agent);
                }
                !self.is_from_prior_session(agent)
            });
        self.roster_snapshots(agents)
    }
}
