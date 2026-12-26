use std::fs;

use anyhow::{Context, Result};
use codewhale_execpolicy::ApprovalMode;
use serde::Deserialize;

use super::{
    Config, default_requirements_path, expand_path, format_config_parse_error,
    load_single_config_file, managed_config_file,
};

const FULL_ACCESS_SANDBOX: &str = "danger-full-access";
const SANDBOX_MODES_BY_REACH: [&str; 4] = [
    "read-only",
    "workspace-write",
    "external-sandbox",
    FULL_ACCESS_SANDBOX,
];

const APPROVALS_BY_REACH: [ApprovalMode; 5] = [
    ApprovalMode::Bypass,
    ApprovalMode::Auto,
    ApprovalMode::AcceptEdits,
    ApprovalMode::Suggest,
    ApprovalMode::Never,
];

#[derive(Debug, Clone, Deserialize, Default)]
pub(super) struct RequirementsFile {
    #[serde(default)]
    pub(super) allowed_approval_policies: Vec<String>,
    #[serde(default)]
    pub(super) allowed_sandbox_modes: Vec<String>,
}

#[derive(Debug, Clone, Default)]
struct ManagedPosture {
    approval_policy: Option<String>,
    sandbox_mode: Option<String>,
    allow_shell: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RunPosture<'a> {
    pub approval: Option<ApprovalMode>,
    pub sandbox_mode: Option<&'a str>,
    pub unsandboxed_retry: bool,
    pub external_agent: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PostureLimit {
    Approval { allowed: String },
    Sandbox { allowed: String },
    Shell,
}

#[derive(Debug, Clone, Default)]
pub struct PolicyLimits {
    requirements: RequirementsFile,
    managed: ManagedPosture,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeldPosture {
    pub approval: Option<ApprovalMode>,
    pub sandbox_mode: Option<String>,
}

impl PolicyLimits {
    #[must_use]
    pub fn limit(&self, config: &Config, run: RunPosture<'_>) -> Option<PostureLimit> {
        let approval = if run.unsandboxed_retry {
            Some(ApprovalMode::Bypass)
        } else {
            run.approval
        };
        let approval_limit = approval
            .and_then(|wanted| config.approval_limit(wanted, &self.requirements, &self.managed));
        let sandbox_limit = config.sandbox_limit(run, &self.requirements, &self.managed);
        let limit = if run.sandbox_mode.is_some() || run.unsandboxed_retry {
            sandbox_limit.or(approval_limit)
        } else {
            approval_limit.or(sandbox_limit)
        };
        let shell_limit =
            (run.external_agent && approval == Some(ApprovalMode::Bypass) && self.shell_is_off())
                .then_some(PostureLimit::Shell);
        limit.or(shell_limit)
    }

    #[must_use]
    pub fn manages_execution(&self) -> bool {
        !self.requirements.allowed_approval_policies.is_empty()
            || !self.requirements.allowed_sandbox_modes.is_empty()
            || self.managed.approval_policy.is_some()
            || self.managed.sandbox_mode.is_some()
            || self.shell_is_off()
    }

    #[must_use]
    pub fn requires_external_mode(&self) -> bool {
        self.managed
            .approval_policy
            .as_deref()
            .is_some_and(|value| {
                ApprovalMode::from_config_value(value) != Some(ApprovalMode::Bypass)
            })
            || (!self.requirements.allowed_approval_policies.is_empty()
                && !self
                    .requirements
                    .allowed_approval_policies
                    .iter()
                    .any(|value| {
                        ApprovalMode::from_config_value(value) == Some(ApprovalMode::Bypass)
                    }))
    }

    #[must_use]
    pub fn requires_local_controls(&self) -> bool {
        self.shell_is_off()
            || self
                .managed
                .sandbox_mode
                .as_deref()
                .is_some_and(|mode| !mode.eq_ignore_ascii_case(FULL_ACCESS_SANDBOX))
            || (!self.requirements.allowed_sandbox_modes.is_empty()
                && !self
                    .requirements
                    .allowed_sandbox_modes
                    .iter()
                    .any(|mode| mode.eq_ignore_ascii_case(FULL_ACCESS_SANDBOX)))
    }

    #[must_use]
    pub fn shell_is_off(&self) -> bool {
        self.managed.allow_shell == Some(false)
    }

    #[must_use]
    pub fn hold(
        &self,
        config: &Config,
        wanted: Option<ApprovalMode>,
        external_agent: bool,
    ) -> HeldPosture {
        let configured = config.configured_sandbox_mode();
        let tighter = [
            Some(configured.as_str()),
            self.managed.sandbox_mode.as_deref(),
            Some("read-only"),
        ];
        let steps = APPROVALS_BY_REACH
            .into_iter()
            .filter(|step| wanted.is_some_and(|wanted| step.capped_at(wanted) == *step));
        for approval in steps {
            let sandboxes = tighter.into_iter().flatten().filter(|_| !external_agent);
            for sandbox_mode in std::iter::once(None).chain(sandboxes.map(Some)) {
                let run = RunPosture {
                    approval: Some(approval),
                    sandbox_mode,
                    unsandboxed_retry: false,
                    external_agent,
                };
                if self.limit(config, run).is_none() {
                    return HeldPosture {
                        approval: Some(approval),
                        sandbox_mode: sandbox_mode.map(str::to_ascii_lowercase),
                    };
                }
            }
        }
        HeldPosture {
            approval: None,
            sandbox_mode: None,
        }
    }
}

impl Config {
    /// Whether organization requirements, rather than a user-editable config
    /// key, own approval posture. User config still outranks TUI settings, but
    /// `/config approval_mode ... --save` may edit that user-owned key.
    /// Sandbox requirements also lock posture: Full Access changes the implicit
    /// sandbox. This conservatively locks even posture changes that would fit.
    #[must_use]
    pub fn approval_policy_is_requirements_managed(&self) -> bool {
        // Fail closed if a present requirements file becomes unreadable or
        // malformed between Config::load and App::new.
        match read_requirements(self) {
            Ok(None) => false,
            Ok(Some(requirements)) => {
                !requirements.allowed_approval_policies.is_empty()
                    || !requirements.allowed_sandbox_modes.is_empty()
            }
            Err(_) => true,
        }
    }

    pub fn policy_only(&self) -> Box<Config> {
        let mut config = Box::<Config>::default();
        config
            .managed_config_path
            .clone_from(&self.managed_config_path);
        config.requirements_path.clone_from(&self.requirements_path);
        config.approval_policy.clone_from(&self.approval_policy);
        config.sandbox_mode.clone_from(&self.sandbox_mode);
        config
    }

    pub fn policy_limits(&self) -> Result<PolicyLimits> {
        Ok(PolicyLimits {
            requirements: read_requirements(self)?.unwrap_or_default(),
            managed: self.managed_posture()?,
        })
    }

    pub fn posture_limit(&self, run: RunPosture<'_>) -> Result<Option<PostureLimit>> {
        Ok(self.policy_limits()?.limit(self, run))
    }

    #[must_use]
    pub fn unsandboxed_retry_is_allowed(&self) -> bool {
        self.posture_limit(RunPosture {
            approval: Some(ApprovalMode::Bypass),
            sandbox_mode: None,
            unsandboxed_retry: true,
            external_agent: false,
        })
        .is_ok_and(|limit| limit.is_none())
    }

    #[must_use]
    pub fn full_access_override_is_allowed(&self) -> bool {
        !self.approval_policy_is_requirements_managed()
            && self.policy_limits().is_ok_and(|limits| {
                limits
                    .hold(self, Some(ApprovalMode::Bypass), false)
                    .approval
                    == Some(ApprovalMode::Bypass)
            })
    }

    #[must_use]
    pub fn configured_sandbox_mode(&self) -> String {
        self.sandbox_mode
            .as_deref()
            .map(str::to_ascii_lowercase)
            .unwrap_or_else(|| {
                approval_mode_or_default(self.approval_policy.as_deref())
                    .agent_baseline_sandbox_mode()
                    .to_string()
            })
    }

    #[must_use]
    pub fn shell_is_managed_off(&self) -> bool {
        self.managed_posture()
            .map_or(true, |managed| managed.allow_shell == Some(false))
    }

    #[must_use]
    pub fn allow_shell_for_run(&self, auto_approve: bool) -> bool {
        (auto_approve || self.allow_shell()) && !self.shell_is_managed_off()
    }

    fn managed_posture(&self) -> Result<ManagedPosture> {
        let Some(path) = managed_config_file(self.managed_config_path.as_deref())? else {
            return Ok(ManagedPosture::default());
        };
        let managed = load_single_config_file(&path)?;
        Ok(ManagedPosture {
            approval_policy: managed.approval_policy,
            sandbox_mode: managed.sandbox_mode,
            allow_shell: managed.allow_shell,
        })
    }

    fn approval_limit(
        &self,
        wanted: ApprovalMode,
        requirements: &RequirementsFile,
        managed: &ManagedPosture,
    ) -> Option<PostureLimit> {
        let looser_than =
            |policy: Option<&str>| wanted.capped_at(approval_mode_or_default(policy)) != wanted;
        let allowed = &requirements.allowed_approval_policies;
        let permits = |mode| {
            allowed
                .iter()
                .any(|value| ApprovalMode::from_config_value(value) == Some(mode))
        };
        let baseline = approval_mode_or_default(self.approval_policy.as_deref());
        let exceeds_baseline = if permits(baseline) {
            looser_than(self.approval_policy.as_deref())
        } else {
            allowed.iter().any(|value| {
                ApprovalMode::from_config_value(value)
                    .is_none_or(|limit| wanted.capped_at(limit) != wanted)
            })
        };
        if !allowed.is_empty() && !permits(wanted) && exceeds_baseline {
            return Some(PostureLimit::Approval {
                allowed: allowed.join(", "),
            });
        }
        managed
            .approval_policy
            .as_deref()
            .filter(|policy| looser_than(Some(*policy)))
            .map(|policy| PostureLimit::Approval {
                allowed: policy.to_string(),
            })
    }

    fn sandbox_limit(
        &self,
        run: RunPosture<'_>,
        requirements: &RequirementsFile,
        managed: &ManagedPosture,
    ) -> Option<PostureLimit> {
        let configured = run.sandbox_mode.or(self.sandbox_mode.as_deref());
        let effective = if run.unsandboxed_retry {
            FULL_ACCESS_SANDBOX
        } else {
            effective_sandbox_mode(run.approval, configured.filter(|_| !run.external_agent))
        };
        let baseline = self.configured_sandbox_mode();
        let allowed = &requirements.allowed_sandbox_modes;
        for mode in run.sandbox_mode.into_iter().chain([effective]) {
            let exceeds_baseline = if allowed
                .iter()
                .any(|value| value.eq_ignore_ascii_case(&baseline))
            {
                sandbox_reaches_past(mode, &baseline)
            } else {
                allowed
                    .iter()
                    .any(|value| sandbox_reaches_past(mode, value))
            };
            if !allowed.is_empty()
                && !allowed.iter().any(|value| value.eq_ignore_ascii_case(mode))
                && exceeds_baseline
            {
                return Some(PostureLimit::Sandbox {
                    allowed: allowed.join(", "),
                });
            }
            if let Some(limit) = managed
                .sandbox_mode
                .as_deref()
                .filter(|limit| sandbox_reaches_past(mode, limit))
            {
                return Some(PostureLimit::Sandbox {
                    allowed: limit.to_string(),
                });
            }
        }
        None
    }
}

fn approval_mode_or_default(policy: Option<&str>) -> ApprovalMode {
    policy
        .and_then(ApprovalMode::from_config_value)
        .unwrap_or_default()
}

fn effective_sandbox_mode(approval: Option<ApprovalMode>, configured: Option<&str>) -> &str {
    let Some(approval) = approval else {
        return "read-only";
    };
    match (approval.agent_baseline_sandbox_mode(), configured) {
        (_, Some("read-only")) => "read-only",
        (FULL_ACCESS_SANDBOX, Some(mode @ ("workspace-write" | "external-sandbox"))) => mode,
        (baseline, _) => baseline,
    }
}

fn sandbox_reaches_past(mode: &str, limit: &str) -> bool {
    let reach = |value: &str| {
        SANDBOX_MODES_BY_REACH
            .iter()
            .position(|known| known.eq_ignore_ascii_case(value.trim()))
    };
    reach(mode).unwrap_or(SANDBOX_MODES_BY_REACH.len()) > reach(limit).unwrap_or(0)
}

fn read_requirements(config: &Config) -> Result<Option<RequirementsFile>> {
    let path = config
        .requirements_path
        .as_deref()
        .map(expand_path)
        .or_else(default_requirements_path);
    let Some(path) = path else {
        return Ok(None);
    };
    if !path.exists() {
        return Ok(None);
    }
    let contents = fs::read_to_string(&path)
        .with_context(|| format!("Failed to read requirements file: {}", path.display()))?;
    toml::from_str(&contents).map(Some).map_err(|err| {
        format_config_parse_error(
            &format!(
                "Failed to parse requirements file {}",
                codewhale_config::quote_os_path(&path)
            ),
            &contents,
            &err,
            false,
        )
    })
}

pub(super) fn apply_requirements(config: &mut Config) -> Result<()> {
    let Some(requirements) = read_requirements(config)? else {
        return Ok(());
    };

    if !requirements.allowed_approval_policies.is_empty() {
        let policy = config
            .approval_policy
            .as_deref()
            .unwrap_or("on-request")
            .to_ascii_lowercase();
        if !requirements.allowed_approval_policies.iter().any(|p| {
            match (
                ApprovalMode::from_config_value(p),
                ApprovalMode::from_config_value(&policy),
            ) {
                (Some(allowed), Some(effective)) => allowed == effective,
                _ => p.eq_ignore_ascii_case(&policy),
            }
        }) {
            anyhow::bail!(
                "approval_policy '{policy}' is not allowed by requirements ({})",
                requirements.allowed_approval_policies.join(", ")
            );
        }
    }
    if !requirements.allowed_sandbox_modes.is_empty() {
        // At config load there is no live turn mode yet. Check the Agent
        // baseline that the engine's resolver derives from the same approval
        // posture; Plan can narrow it later. Explicit settings keep their own
        // allow-list check, and `posture_limit` checks what a launch will
        // really run with.
        let mode = config.configured_sandbox_mode();
        if !requirements
            .allowed_sandbox_modes
            .iter()
            .any(|m| m.eq_ignore_ascii_case(&mode))
        {
            anyhow::bail!(
                "sandbox_mode '{mode}' is not allowed by requirements ({})",
                requirements.allowed_sandbox_modes.join(", ")
            );
        }
    }

    Ok(())
}

#[cfg(test)]
#[path = "tests/managed_posture.rs"]
mod tests;
