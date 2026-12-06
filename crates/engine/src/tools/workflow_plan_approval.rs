use codewhale_config::WorkflowConfigToml;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::tools::spec::ApprovalRequirement;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkflowPlanApprovalSummary {
    pub goal: String,
    pub risk: Option<String>,
    pub child_count: usize,
    pub child_labels: Vec<String>,
    pub child_summary: String,
    pub phase_count: usize,
    pub writes: bool,
    pub shell: bool,
    pub network: bool,
    pub secrets: bool,
    pub worktree: bool,
    pub broader_authority: bool,
    pub token_budget: Option<u64>,
    pub budget_label: String,
    pub elevated: bool,
    pub reasons: Vec<String>,
}

impl WorkflowPlanApprovalSummary {
    #[must_use]
    pub fn card_fields(&self) -> Vec<(&'static str, String)> {
        vec![
            ("Goal", self.goal.clone()),
            ("Children", self.child_summary.clone()),
            ("Writes", yn(self.writes).to_string()),
            ("Shell", yn(self.shell).to_string()),
            ("Network", yn(self.network).to_string()),
            ("Budget", self.budget_label.clone()),
        ]
    }

    #[must_use]
    pub fn approval_impacts(&self) -> Vec<String> {
        let mut impacts = Vec::new();
        if !self.goal.is_empty() {
            impacts.push(format!("Goal: {}", truncate(&self.goal, 96)));
        }
        if let Some(risk) = &self.risk {
            impacts.push(format!("Risk: {risk}"));
        }
        impacts.push(format!("Children: {}", self.child_summary));
        if self.phase_count > 0 {
            impacts.push(format!("Phases: {}", self.phase_count));
        }
        impacts.push(format!("Writes: {}", yn(self.writes)));
        impacts.push(format!("Shell: {}", yn(self.shell)));
        impacts.push(format!("Network: {}", yn(self.network)));
        if self.secrets {
            impacts.push(format!("Secrets: {}", yn(self.secrets)));
        }
        if self.worktree {
            impacts.push(format!("Worktree: {}", yn(self.worktree)));
        }
        impacts.push(format!("Budget: {}", self.budget_label));
        if self.broader_authority {
            impacts.push("Broader authority than parent mode".into());
        }
        if self.elevated {
            impacts.push(
                "Elevated workflow — Approve to launch, Edit to revise, Cancel to abort.".into(),
            );
        } else {
            impacts.push("Read-only workflow.".into());
        }
        impacts
    }

    #[must_use]
    pub fn to_receipt(&self, decision: &str, approved_at_ms: u64) -> WorkflowPlanApprovalReceipt {
        WorkflowPlanApprovalReceipt {
            decision: decision.to_string(),
            approved_at_ms,
            goal: self.goal.clone(),
            child_summary: self.child_summary.clone(),
            writes: self.writes,
            shell: self.shell,
            network: self.network,
            secrets: self.secrets,
            worktree: self.worktree,
            broader_authority: self.broader_authority,
            budget_label: self.budget_label.clone(),
            reasons: self.reasons.clone(),
            elevated: self.elevated,
            token_budget: self.token_budget,
            risk: self.risk.clone(),
        }
    }

    #[must_use]
    pub fn is_read_only_envelope(&self) -> bool {
        !self.elevated
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkflowPlanApprovalReceipt {
    pub decision: String,
    pub approved_at_ms: u64,
    pub goal: String,
    pub child_summary: String,
    pub writes: bool,
    pub shell: bool,
    pub network: bool,
    pub secrets: bool,
    pub worktree: bool,
    pub broader_authority: bool,
    pub budget_label: String,
    pub reasons: Vec<String>,
    pub elevated: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_budget: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub risk: Option<String>,
}

#[must_use]
pub fn analyze_workflow_plan_approval(input: &Value) -> WorkflowPlanApprovalSummary {
    let action = input
        .get("action")
        .and_then(Value::as_str)
        .unwrap_or("start");
    if matches!(action, "status" | "cancel") {
        return empty_summary(format!("workflow {action}"));
    }

    let mut summary = analyze_workflow_launch(input);
    if input.get("verify").and_then(Value::as_bool) == Some(true) {
        summary.shell = true;
        summary.elevated = true;
        if !summary.reasons.iter().any(|r| r == "verify_gates") {
            summary.reasons.push("verify_gates".into());
        }
    }
    summary
}

fn analyze_workflow_launch(input: &Value) -> WorkflowPlanApprovalSummary {
    let goal = input
        .get("goal")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| truncate(value, 80))
        .or_else(|| {
            input
                .get("source_path")
                .and_then(Value::as_str)
                .map(|p| format!("source_path: {p}"))
        })
        .or_else(|| {
            input
                .get("script")
                .and_then(Value::as_str)
                .map(|s| truncate(s.lines().next().unwrap_or("inline script"), 80))
        })
        .unwrap_or_else(|| "workflow launch".into());

    let script = input
        .get("script")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let lower = script.to_ascii_lowercase();
    let declared_read_only = input
        .get("write_authority")
        .and_then(Value::as_str)
        .is_some_and(|value| value.eq_ignore_ascii_case("read_only"));
    let writes = !declared_read_only
        && (lower.contains("implement")
            || lower.contains("workspace_write")
            || lower.contains("worktree_write")
            || lower.contains("write_roots")
            || lower.contains("exact_files"));
    let shell = !declared_read_only
        && (lower.contains("bash") || lower.contains("shell") || lower.contains("terminal"));
    let network = lower.contains("web_search")
        || lower.contains("web_fetch")
        || lower.contains("http")
        || lower.contains("mcp_");
    let worktree = !declared_read_only && lower.contains("worktree");
    let elevated = !declared_read_only || network;
    let mut reasons = if declared_read_only {
        vec!["read_only".to_string()]
    } else {
        vec!["script_or_source".to_string()]
    };
    if writes {
        reasons.push("writes".into());
    }
    if shell {
        reasons.push("shell".into());
    }
    if network {
        reasons.push("network".into());
    }
    if worktree {
        reasons.push("worktree".into());
    }
    let child_count = script.matches("task(").count();
    let child_summary = if child_count == 0 {
        "script/source (authority unknown until run)".into()
    } else {
        format!("{child_count} task() calls")
    };
    let token_budget = input.get("token_budget").and_then(Value::as_u64);
    let budget_label = token_budget
        .map(|budget| format!("{budget} tokens"))
        .unwrap_or_else(|| "unbounded".into());
    WorkflowPlanApprovalSummary {
        goal,
        risk: None,
        child_count,
        child_labels: Vec::new(),
        child_summary,
        phase_count: script.matches("phase(").count(),
        writes: writes || elevated,
        shell: shell || elevated,
        network: network || elevated,
        secrets: false,
        worktree,
        broader_authority: false,
        token_budget,
        budget_label,
        elevated,
        reasons,
    }
}

#[must_use]
pub fn workflow_approval_requirement_for(
    input: &Value,
    config: &WorkflowConfigToml,
) -> ApprovalRequirement {
    let action = input
        .get("action")
        .and_then(Value::as_str)
        .unwrap_or("start");
    match action {
        "status" => ApprovalRequirement::Auto,
        "cancel" => ApprovalRequirement::Required,
        _ => {
            let summary = analyze_workflow_plan_approval(input);
            if summary.is_read_only_envelope() {
                if config.auto_start_read_only {
                    ApprovalRequirement::Auto
                } else {
                    ApprovalRequirement::Required
                }
            } else if config.require_approval_for_writes {
                ApprovalRequirement::Required
            } else {
                ApprovalRequirement::Auto
            }
        }
    }
}

fn empty_summary(goal: String) -> WorkflowPlanApprovalSummary {
    WorkflowPlanApprovalSummary {
        goal,
        risk: None,
        child_count: 0,
        child_labels: Vec::new(),
        child_summary: "0 children".into(),
        phase_count: 0,
        writes: false,
        shell: false,
        network: false,
        secrets: false,
        worktree: false,
        broader_authority: false,
        token_budget: None,
        budget_label: "unbounded".into(),
        elevated: false,
        reasons: Vec::new(),
    }
}

fn yn(flag: bool) -> &'static str {
    if flag { "yes" } else { "no" }
}

fn truncate(value: &str, max_chars: usize) -> String {
    let count = value.chars().count();
    if count <= max_chars {
        return value.to_string();
    }
    let mut out: String = value.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn status_action_is_auto_approved_and_read_only() {
        let input = json!({ "action": "status" });
        let summary = analyze_workflow_plan_approval(&input);
        assert!(summary.is_read_only_envelope());
        assert_eq!(
            workflow_approval_requirement_for(&input, &WorkflowConfigToml::default()),
            ApprovalRequirement::Auto
        );
    }

    #[test]
    fn python_script_launch_is_conservatively_elevated_and_counts_tasks() {
        let input = json!({
            "action": "run",
            "script": "phase('Audit')\nawait parallel([task(prompt='a'), task(prompt='b', worktree=True)])\n"
        });
        let summary = analyze_workflow_plan_approval(&input);
        assert!(summary.elevated);
        assert!(summary.worktree);
        assert_eq!(summary.child_count, 2);
        assert_eq!(summary.phase_count, 1);
        assert_eq!(
            workflow_approval_requirement_for(&input, &WorkflowConfigToml::default()),
            ApprovalRequirement::Required
        );
    }

    #[test]
    fn verify_flag_marks_shell_and_verify_gates_reason() {
        let input = json!({
            "action": "run",
            "source_path": ".codewhale/workflows/operate_read_audit.workflow.py",
            "verify": true
        });
        let summary = analyze_workflow_plan_approval(&input);
        assert!(summary.shell);
        assert!(summary.reasons.iter().any(|r| r == "verify_gates"));
    }
}
