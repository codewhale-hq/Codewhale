use super::{SubAgentManager, SubAgentStatus};

impl SubAgentManager {
    #[cfg(any(test, feature = "test-support"))]
    pub fn assign_test_session_owner(&mut self, agent_id: &str, owner_session_id: &str) {
        self.agents
            .get_mut(agent_id)
            .expect("test agent")
            .owner_session_id = owner_session_id.to_string();
        if let Some(record) = self.worker_records.get_mut(agent_id) {
            record.owner_session_id = owner_session_id.to_string();
        }
        if let Some(origin) = self.worker_origins.get_mut(agent_id) {
            origin.owner_session_id = owner_session_id.to_string();
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn finish_test_agent(&mut self, agent_id: &str) {
        if let Some(agent) = self.agents.get_mut(agent_id) {
            agent.status = SubAgentStatus::Completed;
            agent.task_handle = None;
        }
        if let Some(record) = self.worker_records.get_mut(agent_id) {
            record.status = super::AgentWorkerStatus::Completed;
        }
        self.activity_generation = self.activity_generation.wrapping_add(1);
    }

    pub fn activity_generation(&self) -> u64 {
        self.activity_generation
    }

    pub fn has_active_workers(&self) -> bool {
        !self.foreign_live_owners.is_empty()
            || self
                .agents
                .values()
                .any(|agent| agent.status == SubAgentStatus::Running)
            || self
                .worker_records
                .values()
                .any(|record| !record.status.is_terminal())
    }
}
