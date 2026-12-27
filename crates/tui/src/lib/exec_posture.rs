use anyhow::{Result, bail};
use codewhale_app_server::exec_agent::exec_sandbox_elevation_authorized;
use codewhale_engine::runtime_options::PermissionMode;
use codewhale_execpolicy::ApprovalMode;
use codewhale_localization::{MessageId, resolve_locale, tr};
use codewhale_runtime::config::{Config, PostureLimit, RunPosture};

const CONFLICT: &str = "--permission-mode cannot be combined with --auto, --full-access, or --yolo";

#[derive(Debug, Clone, Default)]
pub(super) struct ExecPostureRequest {
    pub(super) auto: bool,
    pub(super) full_access: bool,
    pub(super) permission_mode: Option<PermissionMode>,
    pub(super) sandbox: Option<String>,
    pub(super) allow_sandbox_elevation: bool,
    pub(super) external_agent: bool,
    pub(super) fleet_worker: bool,
}

impl ExecPostureRequest {
    pub(super) fn from_launch(cli: &super::Cli, args: &super::ExecArgs) -> Self {
        Self {
            auto: args.auto,
            full_access: cli.yolo,
            permission_mode: cli.permission_mode,
            sandbox: args.sandbox.clone(),
            allow_sandbox_elevation: args.allow_sandbox_elevation,
            external_agent: args
                .agent
                .as_deref()
                .or(cli.agent.as_deref())
                .is_some_and(|id| !id.trim().is_empty()),
            fleet_worker: args.parent_death_watch
                || args.tool_authority_json.is_some()
                || std::env::var_os("CODEWHALE_FLEET_CAPTURE_ID").is_some(),
        }
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct ExecPosture {
    pub(super) auto_mode: bool,
    pub(super) permission_mode: Option<PermissionMode>,
    pub(super) sandbox: Option<String>,
    pub(super) allow_sandbox_elevation: bool,
    pub(super) notices: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    Access,
    Sandbox,
    Elevation,
}

impl ExecPosture {
    fn approval(&self, config: &Config) -> Option<ApprovalMode> {
        if self.auto_mode {
            return Some(ApprovalMode::Bypass);
        }
        match self.permission_mode {
            Some(mode) => mode.approval_mode(),
            None => Some(
                config
                    .approval_policy
                    .as_deref()
                    .and_then(ApprovalMode::from_config_value)
                    .unwrap_or_default(),
            ),
        }
    }

    fn limit(&self, config: &Config, external_agent: bool) -> Result<Option<PostureLimit>> {
        let as_configured = !self.auto_mode
            && self.permission_mode.is_none()
            && self.sandbox.is_none()
            && !self.allow_sandbox_elevation;
        if as_configured && !external_agent {
            return Ok(None);
        }
        config.posture_limit(RunPosture {
            approval: self.approval(config),
            sandbox_mode: self.sandbox.as_deref(),
            unsandboxed_retry: exec_sandbox_elevation_authorized(
                self.allow_sandbox_elevation,
                self.sandbox.as_deref(),
            ),
            external_agent,
        })
    }

    fn only(&self, part: Part) -> Self {
        let access = part == Part::Access;
        Self {
            auto_mode: access && self.auto_mode,
            permission_mode: if access {
                self.permission_mode
            } else {
                Some(PermissionMode::Plan)
            },
            sandbox: self.sandbox.clone().filter(|_| part == Part::Sandbox),
            allow_sandbox_elevation: part == Part::Elevation && self.allow_sandbox_elevation,
            notices: Vec::new(),
        }
    }

    fn limited_part(
        &self,
        config: &Config,
        external_agent: bool,
        limit: PostureLimit,
    ) -> Result<(Part, PostureLimit)> {
        let order = if matches!(limit, PostureLimit::Sandbox { .. }) {
            [Part::Sandbox, Part::Elevation, Part::Access]
        } else {
            [Part::Access, Part::Sandbox, Part::Elevation]
        };
        for part in order {
            if let Some(limit) = self.only(part).limit(config, external_agent)? {
                return Ok((part, limit));
            }
        }
        let part = if self.sandbox.is_some() {
            Part::Sandbox
        } else {
            Part::Access
        };
        Ok((part, limit))
    }

    fn hold(&mut self, config: &Config, request: &ExecPostureRequest) -> Result<()> {
        let external_agent = request.external_agent;
        let configured_sandbox = Some(config.configured_sandbox_mode())
            .filter(|mode| !exec_sandbox_elevation_authorized(false, Some(mode.as_str())));
        for part in [Part::Elevation, Part::Sandbox] {
            if self.only(part).limit(config, external_agent)?.is_none() {
                continue;
            }
            self.notices
                .push(held_notice(&self.flag(part, config, request)));
            if part == Part::Elevation {
                self.allow_sandbox_elevation = false;
            } else {
                self.sandbox = configured_sandbox.clone();
            }
        }

        let Some(limit) = self.limit(config, external_agent)? else {
            return Ok(());
        };
        self.notices
            .push(held_notice(&self.flag(Part::Access, config, request)));
        if !external_agent && matches!(limit, PostureLimit::Sandbox { .. }) {
            self.sandbox = configured_sandbox;
            if self.limit(config, external_agent)?.is_none() {
                return Ok(());
            }
        }

        let asked = self.approval(config);
        self.auto_mode = false;
        for mode in [None, Some(PermissionMode::Ask), Some(PermissionMode::Plan)] {
            self.permission_mode = mode;
            let within_asked = match (self.approval(config), asked) {
                (None, _) => true,
                (Some(next), Some(asked)) => next.capped_at(asked) == next,
                (Some(_), None) => false,
            };
            if within_asked && self.limit(config, external_agent)?.is_none() {
                break;
            }
        }
        Ok(())
    }

    fn asking_would_pass(&self, config: &Config, request: &ExecPostureRequest) -> bool {
        let asking = Self {
            permission_mode: Some(PermissionMode::Ask),
            sandbox: self.sandbox.clone(),
            allow_sandbox_elevation: self.allow_sandbox_elevation,
            ..Self::default()
        };
        matches!(asking.limit(config, request.external_agent), Ok(None))
    }

    fn flag(&self, part: Part, config: &Config, request: &ExecPostureRequest) -> String {
        match part {
            Part::Elevation => "--allow-sandbox-elevation".to_string(),
            Part::Sandbox => format!(
                "--sandbox {}",
                request.sandbox.as_deref().unwrap_or_default()
            ),
            Part::Access if request.auto => "--auto".to_string(),
            Part::Access if request.full_access => "--full-access".to_string(),
            Part::Access => match (request.permission_mode, self.auto_mode) {
                (Some(mode), _) => format!("--permission-mode {}", mode.as_str()),
                (None, true) => "--full-access (CODEWHALE_YOLO)".to_string(),
                (None, false) => match config.approval_policy.as_deref() {
                    Some(policy) if self.asking_would_pass(config, request) => {
                        format!("--agent (approval_policy = \"{policy}\")")
                    }
                    _ => "--agent".to_string(),
                },
            },
        }
    }
}

pub(super) fn resolve_exec_posture(
    config: &mut Config,
    request: ExecPostureRequest,
) -> Result<ExecPosture> {
    let configured_yolo = config.yolo.unwrap_or(false);
    let yolo = request.full_access || configured_yolo;
    super::validate_cli_permission_mode(
        request.permission_mode,
        config,
        request.auto || yolo,
        CONFLICT,
    )?;
    let external_agent = request.external_agent;
    let yolo_from_env = configured_yolo
        && ["CODEWHALE_YOLO", "DEEPSEEK_YOLO"]
            .iter()
            .any(|name| std::env::var_os(name).is_some());
    let explicit_full_access = request.auto || request.full_access || yolo_from_env;
    let mut posture = ExecPosture {
        auto_mode: request.auto
            || yolo
            || request.permission_mode == Some(PermissionMode::FullAccess),
        permission_mode: request.permission_mode,
        sandbox: request.sandbox.as_deref().map(str::to_ascii_lowercase),
        allow_sandbox_elevation: request.allow_sandbox_elevation,
        notices: Vec::new(),
    };

    if configured_yolo
        && !explicit_full_access
        && posture.limit(config, external_agent)?.is_some()
        && posture
            .only(Part::Access)
            .limit(config, external_agent)?
            .is_some()
    {
        posture.auto_mode = false;
        posture.notices.push(held_notice("yolo = true"));
    }
    if let Some(limit) = posture.limit(config, external_agent)? {
        if !request.fleet_worker {
            let (part, limit) = posture.limited_part(config, external_agent, limit)?;
            bail!("{}", refusal(&posture.flag(part, config, &request), &limit));
        }
        posture.hold(config, &request)?;
    }
    if configured_yolo && !posture.auto_mode {
        config.yolo = None;
    }
    if let Some(sandbox) = posture.sandbox.as_deref() {
        config.sandbox_mode = Some(sandbox.to_string());
    }
    if posture.auto_mode && config.shell_is_managed_off() {
        posture
            .notices
            .push(message(MessageId::ExecPolicyShellOff).into_owned());
    }
    Ok(posture)
}

fn message(id: MessageId) -> std::borrow::Cow<'static, str> {
    tr(resolve_locale("auto"), id)
}

fn held_notice(flag: &str) -> String {
    message(MessageId::ExecPolicyHeld).replace("{flag}", flag)
}

fn refusal(flag: &str, limit: &PostureLimit) -> String {
    let (id, allowed) = match limit {
        PostureLimit::Approval { allowed } => {
            (MessageId::ExecPolicyApprovalRefused, allowed.as_str())
        }
        PostureLimit::Sandbox { allowed } => {
            (MessageId::ExecPolicySandboxRefused, allowed.as_str())
        }
        PostureLimit::Shell => (MessageId::ExecPolicyShellRefused, ""),
    };
    message(id)
        .replace("{flag}", flag)
        .replace("{allowed}", allowed)
}

#[cfg(test)]
#[path = "exec_posture_tests.rs"]
mod tests;
