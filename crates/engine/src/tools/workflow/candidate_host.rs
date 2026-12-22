use codewhale_workflow_py::{DriverError, TaskRequest};
use serde_json::Value;

use super::{IrWorkflowRunStatus, SubAgentWorkflowDriver};
use crate::tools::subagent::{SubAgentStatus, WorktreeSeedHook};

impl SubAgentWorkflowDriver {
    pub(super) async fn parent_seed(
        &self,
        request: &TaskRequest,
    ) -> Result<Option<WorktreeSeedHook>, DriverError> {
        let evaluator = self
            .evaluator
            .lock()
            .map_err(|_| DriverError::Unavailable("evaluator lock poisoned".to_string()))?
            .clone();
        let (Some(evaluator), Some(child)) = (
            evaluator,
            request
                .label
                .as_deref()
                .map(str::trim)
                .filter(|label| !label.is_empty())
                .map(str::to_owned),
        ) else {
            return Ok(None);
        };
        let (reader, id) = (evaluator.clone(), child.clone());
        let staged = tokio::task::spawn_blocking(move || {
            reader
                .lock()
                .map(|evaluator| evaluator.has_staged_parent(&id))
                .map_err(|_| "evaluator lock poisoned".to_string())
        })
        .await
        .map_err(|error| DriverError::Unavailable(error.to_string()))?
        .map_err(DriverError::Unavailable)?;
        if !staged {
            return Ok(None);
        }
        if !request.worktree || request.write_authority.as_deref() != Some("worktree_write") {
            return Err(DriverError::Rejected(
                "a staged parent requires worktree=True and write_authority='worktree_write'"
                    .to_string(),
            ));
        }
        Ok(Some(WorktreeSeedHook::new(move |target| {
            evaluator
                .lock()
                .map_err(|_| "evaluator lock poisoned".to_string())?
                .seed_worktree(&child, target)
        })))
    }

    pub(super) async fn run_candidate_action(&self, request: Value) -> Result<Value, DriverError> {
        let evaluator = self
            .evaluator
            .lock()
            .map_err(|_| DriverError::Unavailable("evaluator lock poisoned".to_string()))?
            .clone()
            .ok_or_else(|| {
                DriverError::Rejected("evaluator was not frozen before Workflow start".to_string())
            })?;
        let action = request
            .get("action")
            .and_then(Value::as_str)
            .ok_or_else(|| DriverError::Rejected("evaluator action is required".to_string()))?;
        if action == "summary" {
            return evaluator
                .lock()
                .map_err(|_| DriverError::Unavailable("evaluator lock poisoned".to_string()))
                .map(|evaluator| evaluator.summary());
        }
        if !matches!(action, "evaluate" | "replay" | "stage_parent") {
            return Err(DriverError::Rejected(
                "unsupported evaluator action".to_string(),
            ));
        }
        let id = request
            .get("candidate_id")
            .and_then(Value::as_str)
            .ok_or_else(|| DriverError::Rejected("candidate_id is required".to_string()))?
            .to_owned();
        if action == "stage_parent" {
            let parent = request
                .get("parent_candidate_id")
                .and_then(Value::as_str)
                .ok_or_else(|| {
                    DriverError::Rejected("parent_candidate_id is required".to_string())
                })?
                .to_owned();
            return tokio::task::spawn_blocking(move || {
                evaluator
                    .lock()
                    .map_err(|_| "evaluator lock poisoned".to_string())?
                    .stage_parent(&id, &parent)
            })
            .await
            .map_err(|error| DriverError::Unavailable(error.to_string()))?
            .map_err(DriverError::Rejected);
        }
        let record = if action == "evaluate" {
            let records = self
                .task_records
                .lock()
                .map_err(|_| DriverError::Unavailable("task ledger lock poisoned".to_string()))?;
            let matches = records
                .values()
                .filter(|record| record.label.as_deref() == Some(id.as_str()))
                .collect::<Vec<_>>();
            if matches.len() != 1 || matches[0].status != IrWorkflowRunStatus::Succeeded {
                return Err(DriverError::Rejected(
                    "candidate task did not complete uniquely".to_string(),
                ));
            }
            Some(matches[0].clone())
        } else {
            None
        };
        let manager = self.manager.clone();
        let cancel = self.runtime.cancel_token.clone();
        tokio::task::spawn_blocking(move || {
            let mut evaluator = evaluator
                .lock()
                .map_err(|_| "evaluator lock poisoned".to_string())?;
            if let Some(record) = record {
                let result = manager
                    .blocking_read()
                    .get_result(&record.agent_id)
                    .map_err(|error| error.to_string())?;
                let workspace = result
                    .workspace
                    .as_ref()
                    .ok_or("completed worker has no worktree receipt")?;
                evaluator.evaluate(
                    &id,
                    workspace,
                    matches!(result.status, SubAgentStatus::Completed),
                    &cancel,
                )
            } else {
                evaluator.replay(&id, &cancel)
            }
        })
        .await
        .map_err(|error| DriverError::Unavailable(error.to_string()))?
        .map_err(DriverError::Rejected)
    }
}
