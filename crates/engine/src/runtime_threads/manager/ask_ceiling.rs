use super::*;
use crate::tools::subagent::SubAgentStatus;
use codewhale_protocol::ThreadGoalStatus;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(in crate::runtime_threads) struct RemoteHold {
    stopped: bool,
    owner_since: bool,
    asks: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::runtime_threads) struct HeldTurn {
    pub(in crate::runtime_threads) ask: bool,
    pub(in crate::runtime_threads) remote: bool,
    pub(in crate::runtime_threads) automatic: bool,
}

impl RuntimeThreadManager {
    pub(in crate::runtime_threads) async fn hold_to_ask(
        &self,
        thread: &ThreadRecord,
        source: &RuntimeTurnInputSource,
        req: &mut StartTurnRequest,
    ) -> Result<HeldTurn> {
        let automatic = matches!(
            source,
            RuntimeTurnInputSource::AsyncCompletionWake
                | RuntimeTurnInputSource::GoalContinuation { .. }
                | RuntimeTurnInputSource::AgentMail { .. }
                | RuntimeTurnInputSource::Scheduled { .. }
                | RuntimeTurnInputSource::WatchEvent(_)
        );
        let hold = if automatic {
            self.active
                .lock()
                .await
                .remote_holds
                .get(&thread.id)
                .copied()
        } else {
            None
        };
        if hold.is_some_and(|hold| hold.stopped)
            && matches!(source, RuntimeTurnInputSource::AsyncCompletionWake)
        {
            bail!("Remote work in this session was stopped");
        }
        let held = req.ask_ceiling
            || hold.is_some_and(|hold| hold.asks)
            || (automatic && thread.automatic_turns_ask);
        if held && !asks_already(thread) {
            req.permission_posture = Some("ask".to_string());
            req.auto_approve = Some(false);
        }
        if held && thread.trust_mode && thread.executor.is_none() {
            req.trust_mode = Some(false);
        }
        Ok(HeldTurn {
            ask: held,
            remote: req.shared_control || req.ask_ceiling,
            automatic,
        })
    }

    pub async fn stop_remote_work(&self, thread_id: &str) -> Result<bool> {
        let (subagents, shells) = {
            let mut active = self.active.lock().await;
            let Some(hold) = active
                .remote_holds
                .get_mut(thread_id)
                .filter(|hold| !hold.owner_since)
            else {
                return Ok(false);
            };
            hold.stopped = true;
            (
                active
                    .engines
                    .get(thread_id)
                    .map(|state| state.engine.subagent_manager()),
                active.shell_managers.get(thread_id).cloned(),
            )
        };
        let goal = self.pause_goal(thread_id).await;
        let turn_id = {
            let active = self.active.lock().await;
            active
                .remote_holds
                .get(thread_id)
                .filter(|hold| !hold.owner_since)
                .and_then(|_| active.active_turn_id(thread_id))
        };
        let turn = match turn_id {
            Some(turn_id) => self.interrupt_turn(thread_id, &turn_id).await.map(drop),
            None => Ok(()),
        };
        if let Some(subagents) = subagents {
            let mut subagents = subagents.write().await;
            let running = subagents
                .list_for_session(thread_id)
                .into_iter()
                .filter(|agent| agent.status == SubAgentStatus::Running)
                .map(|agent| agent.agent_id)
                .collect::<Vec<_>>();
            for agent_id in running {
                if let Err(error) =
                    subagents.cancel_agent_for_session_by_parent(thread_id, &agent_id)
                {
                    tracing::warn!("could not stop a remote session's agent: {error}");
                }
            }
        }
        if let Some(shells) = shells {
            let owner = thread_id.to_string();
            tokio::task::spawn_blocking(move || match shells.lock() {
                Ok(mut shells) => shells.kill_running_for_session(&owner).map(drop),
                Err(_) => bail!("The session's commands could not be stopped"),
            })
            .await
            .context("stopping the session's commands failed")??;
        }
        goal.and(turn).map(|()| true)
    }

    async fn pause_goal(&self, thread_id: &str) -> Result<()> {
        let Some(goal) = self.get_goal(thread_id).await? else {
            return Ok(());
        };
        if goal.status != ThreadGoalStatus::Active {
            return Ok(());
        }
        self.transition_goal_status(
            thread_id,
            &goal.goal_id,
            ThreadGoalStatus::Active,
            ThreadGoalStatus::Paused,
        )
        .await?;
        self.sync_engine_goal_status(thread_id).await
    }
}

impl ActiveThreads {
    pub(super) fn active_turn_id(&self, thread_id: &str) -> Option<String> {
        self.engines
            .get(thread_id)
            .and_then(|state| state.active_turn.as_ref())
            .map(|turn| turn.turn_id.clone())
            .or_else(|| {
                self.external
                    .get(thread_id)
                    .and_then(|state| state.active_turn.as_ref())
                    .map(|turn| turn.turn_id.clone())
            })
    }

    pub(super) fn holds_to_ask(&self, thread_id: &str) -> bool {
        self.remote_holds
            .get(thread_id)
            .is_some_and(|hold| hold.asks)
    }

    pub(in crate::runtime_threads) fn record_ask_ceiling(
        &mut self,
        thread_id: &str,
        turn: HeldTurn,
    ) {
        if turn.remote {
            self.remote_holds.insert(
                thread_id.to_string(),
                RemoteHold {
                    asks: turn.ask,
                    ..Default::default()
                },
            );
        } else if turn.automatic {
            if turn.ask {
                self.remote_holds
                    .entry(thread_id.to_string())
                    .or_insert(RemoteHold {
                        owner_since: true,
                        ..Default::default()
                    })
                    .asks = true;
            }
        } else if let Some(hold) = self.remote_holds.get_mut(thread_id) {
            *hold = RemoteHold {
                owner_since: true,
                ..Default::default()
            };
        }
    }
}

fn asks_already(thread: &ThreadRecord) -> bool {
    matches!(
        RuntimePolicyProjection::from_persisted(
            &thread.mode,
            thread.permission_posture.as_deref(),
            thread.auto_approve,
        )
        .permission_wire(),
        "ask" | "never"
    )
}
