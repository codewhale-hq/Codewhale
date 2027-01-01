use super::*;

impl engine::ChildJob {
    pub(crate) fn record_accepted_steer(&self, text: &str) {
        self.accepted_steers
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(text.to_owned());
    }

    pub(super) async fn project_checkpoint(&self, checkpoint: SubAgentCheckpoint) -> Result<()> {
        let accepted = std::mem::take(
            &mut *self
                .accepted_steers
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        );
        project_checkpoint(
            &self.authority.runtime,
            &self.authority.owner_agent_id,
            checkpoint,
            accepted,
        )
        .await
    }
}

pub(super) async fn project_checkpoint(
    runtime: &SubAgentRuntime,
    agent_id: &str,
    checkpoint: SubAgentCheckpoint,
    accepted: Vec<String>,
) -> Result<()> {
    if accepted.is_empty() {
        runtime
            .manager
            .write()
            .await
            .update_checkpoint(agent_id, checkpoint);
        return Ok(());
    }
    let manager = Arc::clone(&runtime.manager);
    let id = agent_id.to_string();
    codewhale_runtime::runtime_control::owner_work(move || {
        let mut held = manager.blocking_write();
        if held.install_checkpoint(&id, checkpoint) {
            for text in accepted {
                held.acknowledge_parent_mail(&id, &text);
            }
            held.persist_state_synchronously()?;
        }
        Ok(())
    })
    .await
}

pub(super) fn unresolved_tool_calls_note(messages: &[Message]) -> Option<String> {
    let mut unresolved = Vec::<(&str, &str)>::new();
    for block in messages.iter().flat_map(|message| &message.content) {
        match block {
            ContentBlock::ToolUse { id, name, .. } => unresolved.push((id, name)),
            ContentBlock::ToolResult { tool_use_id, .. } => {
                if let Some(index) = unresolved.iter().position(|(id, _)| id == tool_use_id) {
                    unresolved.remove(index);
                }
            }
            _ => {}
        }
    }
    (!unresolved.is_empty()).then(|| {
        format!(
            "No result was recorded for these tool calls: {}. They may already have taken effect. Check the current state before running any of them again.\n\n",
            unresolved
                .iter()
                .map(|(id, name)| format!("{name} (id {id})"))
                .collect::<Vec<_>>()
                .join(", ")
        )
    })
}

impl SubAgentManager {
    pub(super) fn refresh_foreign_live_workers(&mut self) -> Result<()> {
        if self.foreign_live_owners.is_empty() {
            return Ok(());
        }
        self.with_store_transaction(|_| Ok(()))
    }

    pub(super) fn refuse_foreign_live_worker(
        &mut self,
        agent_id: &str,
        action: &str,
    ) -> Result<()> {
        if self.foreign_live_owners.contains(agent_id) {
            self.refresh_foreign_live_workers()?;
        }
        anyhow::ensure!(
            !self.foreign_live_owners.contains(agent_id),
            "Cannot {action} agent {agent_id}: it is running in another Codewhale process. Use the session that started it."
        );
        Ok(())
    }

    pub fn interrupt_children_for_shutdown(&mut self, session: &str) -> Result<()> {
        let running = self
            .agents
            .values()
            .filter(|agent| {
                agent.status == SubAgentStatus::Running
                    && self.agent_is_owned_by_session(agent, session)
                    && !self.foreign_live_owners.contains(&agent.id)
            })
            .map(|agent| agent.id.clone())
            .collect::<Vec<_>>();
        let mut failure = None;
        for agent_id in running {
            let interrupted = self.with_store_transaction(|held| {
                let mut terminal = held.get_result(&agent_id)?;
                terminal.status =
                    SubAgentStatus::Interrupted(SUBAGENT_SESSION_CLOSED_REASON.to_string());
                terminal.result = Some(SUBAGENT_SESSION_CLOSED_REASON.to_string());
                terminal.needs_input = None;
                held.finish_terminal_result(&agent_id, terminal, true, true)
            });
            if let Err(error) = interrupted {
                failure.get_or_insert(error);
            }
        }
        failure.map_or(Ok(()), Err)
    }

    pub(super) fn saved_write_claim(&self, agent_id: &str) -> Option<(WriteScopeClaim, bool)> {
        if let Some(record) = self
            .coordination
            .write_claims
            .iter()
            .find(|record| record.claim.owner == agent_id)
        {
            return Some((record.claim.clone(), record.isolated_worktree));
        }
        let manifest = self
            .worker_records
            .get(agent_id)?
            .spec
            .launch_manifest
            .as_ref()?;
        let claim = WriteScopeClaim {
            owner: agent_id.to_string(),
            roots: manifest.writable_roots.clone(),
            exact_files: manifest.writable_files.clone(),
            contracts: manifest.coordination_contracts.clone(),
        };
        (!claim.roots.is_empty() || !claim.exact_files.is_empty())
            .then_some((claim, manifest.worktree))
    }

    pub(super) fn require_parent_mail_owner(&mut self, agent_id: &str) -> Result<()> {
        if self.owns_store_record(agent_id)
            || self
                .agents
                .get(agent_id)
                .is_some_and(|agent| agent.session_boot_id == self.current_session_boot_id)
        {
            return Ok(());
        }
        self.with_store_transaction(|held| {
            anyhow::ensure!(held.owns_store_record(agent_id),
                "Cannot queue a message for agent {agent_id} while another Codewhale process owns its record.");
            Ok(())
        })
    }

    pub(super) fn acknowledge_parent_mail(&mut self, agent_id: &str, text: &str) {
        let Some(handed) = self.handed_mail.get_mut(agent_id) else {
            return;
        };
        if let Some(index) = handed.iter().position(|mail| mail.text == text) {
            handed.remove(index);
        }
        if handed.is_empty() {
            self.handed_mail.remove(agent_id);
            if !self.queued_mail.contains_key(agent_id)
                && let Some(record) = self.worker_records.get_mut(agent_id)
            {
                record.follow_up.latest_delivery = Some(AgentRunFollowUpDelivery {
                    delivered: true,
                    timestamp_ms: epoch_millis_now(),
                    message_preview: Some(truncate_preview(text, 120)),
                    reason: None,
                    interrupt: false,
                    continued_from_checkpoint: false,
                });
            }
        }
    }

    pub(super) fn requeue_unread_parent_mail(&mut self, agent_id: &str) {
        let Some(handed) = self.handed_mail.remove(agent_id) else {
            return;
        };
        let Some(latest) = handed.back().map(|mail| mail.text.clone()) else {
            return;
        };
        let queue = self.queued_mail.entry(agent_id.to_string()).or_default();
        for mail in handed.into_iter().rev() {
            queue.push_front(mail);
        }
        if let Some(record) = self.worker_records.get_mut(agent_id) {
            record.follow_up.latest_delivery = Some(AgentRunFollowUpDelivery {
                delivered: false,
                timestamp_ms: epoch_millis_now(),
                message_preview: Some(truncate_preview(&latest, 120)),
                reason: Some("the child stopped before reading this message".to_string()),
                interrupt: false,
                continued_from_checkpoint: false,
            });
        }
    }

    pub(super) fn persistable_parent_mail(&self, agent_id: &str) -> Vec<QueuedParentMessage> {
        self.handed_mail
            .get(agent_id)
            .into_iter()
            .chain(self.queued_mail.get(agent_id))
            .flatten()
            .cloned()
            .collect()
    }

    pub(super) fn restore_parent_mail(&mut self, persisted: &PersistedSubAgent) {
        if self.foreign_live_owners.contains(&persisted.id)
            || self.resume_targets.contains_key(&persisted.id)
            || persisted.queued_mail.is_empty()
        {
            self.queued_mail.remove(&persisted.id);
        } else {
            self.queued_mail
                .insert(persisted.id.clone(), persisted.queued_mail.clone().into());
        }
    }

    pub(super) fn followup_with_unread_parent_mail(
        &self,
        agent_id: &str,
        followup: &str,
    ) -> String {
        let Some(queue) = self
            .queued_mail
            .get(agent_id)
            .filter(|queue| !queue.is_empty())
        else {
            return followup.to_string();
        };
        let earlier = queue
            .iter()
            .map(|mail| mail.text.as_str())
            .collect::<Vec<_>>()
            .join("\n\n");
        format!(
            "Earlier parent messages that were not read before the session stopped, oldest first:\n\n{earlier}\n\nLatest parent message:\n\n{followup}"
        )
    }

    pub(super) fn prune_parent_mail(&mut self) {
        self.queued_mail
            .retain(|id, _| self.agents.contains_key(id));
        self.handed_mail
            .retain(|id, _| self.agents.contains_key(id));
    }
}
