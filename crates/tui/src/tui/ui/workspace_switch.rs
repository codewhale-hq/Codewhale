use super::session_state::{live_running_agent_count, sync_runtime_workspace_state};
use super::*;
use crate::tui::history::HistoryCell;
use codewhale_config::{project_approval_policy_is_allowed, project_sandbox_mode_is_allowed};

#[derive(Debug, Default, PartialEq, Eq)]
struct ProjectLimits {
    approval_policy: Option<String>,
    sandbox_mode: Option<String>,
    shell_off: bool,
    other_settings: bool,
}

const LIMIT_KEYS: [&str; 3] = ["approval_policy", "sandbox_mode", "allow_shell"];
const MAX_PROJECT_CONFIG_BYTES: u64 = 1024 * 1024;

async fn project_limits(workspace: PathBuf) -> Result<ProjectLimits, String> {
    let settings = tokio::task::spawn_blocking(move || {
        if codewhale_paths::user_home().is_some_and(|home| {
            codewhale_engine::session_manager::paths_equivalent(&home, &workspace)
        }) {
            return Ok(None);
        }
        let path = [".codewhale", ".deepseek"]
            .map(|dir| workspace.join(dir).join("config.toml"))
            .into_iter()
            .find(|path| path.symlink_metadata().is_ok());
        let Some(path) = path else {
            return Ok(None);
        };
        let unusable = |reason: String| format!("{}: {reason}", path.display());
        let metadata = path
            .symlink_metadata()
            .map_err(|error| unusable(error.to_string()))?;
        if !metadata.is_file() || metadata.len() > MAX_PROJECT_CONFIG_BYTES {
            return Err(unusable("not a readable settings file".to_string()));
        }
        let raw = std::fs::read_to_string(&path).map_err(|error| unusable(error.to_string()))?;
        Ok(Some((path, raw)))
    })
    .await
    .map_err(|error| error.to_string())??;
    settings.map_or_else(
        || Ok(ProjectLimits::default()),
        |(path, raw)| parse_project_limits(&path, &raw),
    )
}

fn parse_project_limits(path: &Path, raw: &str) -> Result<ProjectLimits, String> {
    let unusable = |reason: String| format!("{}: {reason}", path.display());
    let document: toml::Value =
        toml::from_str(raw).map_err(|_| unusable("invalid TOML".to_string()))?;
    if let Some(reason) = codewhale_config::project_policy_error(raw, &document) {
        return Err(unusable(reason));
    }
    let text = |key: &str| {
        document
            .get(key)
            .and_then(toml::Value::as_str)
            .map(str::to_string)
    };
    Ok(ProjectLimits {
        approval_policy: text("approval_policy"),
        sandbox_mode: text("sandbox_mode"),
        shell_off: document.get("allow_shell").and_then(toml::Value::as_bool) == Some(false),
        other_settings: document
            .as_table()
            .is_some_and(|table| table.keys().any(|key| !LIMIT_KEYS.contains(&key.as_str()))),
    })
}

fn apply_project_limits(app: &mut App, config: &mut Config, limits: &ProjectLimits) {
    let (mut shell, trust, mut approval) = app.agent_baseline();
    let current = match approval {
        ApprovalMode::Auto | ApprovalMode::Bypass => "auto",
        ApprovalMode::AcceptEdits => "accept-edits",
        ApprovalMode::Suggest => "suggest",
        ApprovalMode::Never => "never",
    };
    if let Some(policy) = limits
        .approval_policy
        .as_deref()
        .filter(|policy| project_approval_policy_is_allowed(Some(current), policy))
        && let Some(mode) = ApprovalMode::from_config_value(policy)
        && mode != approval
    {
        config.approval_policy = Some(policy.to_string());
        approval = mode;
    }
    if let Some(mode) = limits.sandbox_mode.as_deref().filter(|mode| {
        project_sandbox_mode_is_allowed(app.configured_sandbox_mode.as_deref(), mode)
    }) {
        config.sandbox_mode = Some(mode.to_string());
        app.configured_sandbox_mode = Some(mode.to_string());
    }
    if limits.shell_off {
        config.allow_shell = Some(false);
        shell = false;
    }
    app.set_agent_runtime_baseline(shell, trust, approval);
}

fn refusal(app: &App) -> Option<String> {
    if app.external_agent.is_some() || app.cloud_thread.is_some() {
        return Some(app.tr(MessageId::WorkspaceSwitchElsewhere).into_owned());
    }
    let mut reasons = app.session_transition_blockers();
    let agents = live_running_agent_count(app, Instant::now());
    if agents > 0 {
        reasons.push(format!(
            "/subagents · {}",
            app.tr(MessageId::WorkflowCountRunning)
                .replace("{count}", &agents.to_string())
        ));
    }
    (!reasons.is_empty()).then(|| {
        let mut text = app.tr(MessageId::WorkspaceSwitchBusy).into_owned();
        for reason in reasons {
            text.push_str("\n- ");
            text.push_str(&reason);
        }
        text
    })
}

fn refuse(app: &mut App, reason: String, level: StatusToastLevel) {
    let headline = reason.lines().next().unwrap_or_default().to_string();
    app.show_command_result(headline, level);
    app.add_message(HistoryCell::System { content: reason });
}

pub(crate) async fn switch_workspace(
    app: &mut App,
    engine_handle: &mut EngineHandle,
    config: &mut Config,
    workspace: PathBuf,
) {
    if let Some(reason) = refusal(app) {
        refuse(app, reason, StatusToastLevel::Warning);
        return;
    }

    let shown = codewhale_util::utils::display_path(&workspace);
    if app.workspace == workspace {
        app.show_command_result(
            app.tr(MessageId::WorkspaceUnchanged)
                .replace("{path}", &shown),
            StatusToastLevel::Info,
        );
        return;
    }
    let limits = match project_limits(workspace.clone()).await {
        Ok(limits) => limits,
        Err(error) => {
            let reason = app
                .tr(MessageId::WorkspaceSwitchBadSettings)
                .replace("{error}", &error);
            refuse(app, reason, StatusToastLevel::Error);
            return;
        }
    };

    apply_project_limits(app, config, &limits);
    let trusted = codewhale_runtime::config::is_workspace_trusted(&workspace);
    let (shell, _, approval) = app.agent_baseline();
    if !trusted && approval != ApprovalMode::Bypass {
        app.set_agent_runtime_baseline(shell, false, approval);
        app.trust_mode = false;
    }
    apply_workspace_runtime_state(app, config, workspace.clone());
    sync_runtime_workspace_state(app, workspace.clone()).await;

    replace_tui_engine(app, config, engine_handle).await;
    if !app.api_messages.is_empty() {
        let _ = engine_handle.send(app.session_sync_op()).await;
    }

    app.launch.recent.clear();
    app.launch.total_workspace_sessions = 0;
    app.launch.has_scoped_sessions = false;
    app.launch.row_hitboxes.clear();
    app.launch.workspace.clone_from(&workspace);
    if app.launch.visible {
        app.launch.restore_card();
    } else {
        app.launch.refresh_recent();
    }

    let mut lines = vec![
        app.tr(MessageId::WorkspaceSwitched)
            .replace("{path}", &shown),
    ];
    if !trusted {
        lines.push(app.tr(MessageId::WorkspacePickerUntrusted).into_owned());
    }
    if limits != ProjectLimits::default()
        || config.allow_shell == Some(false)
        || config.approval_policy.is_some()
        || config.sandbox_mode.is_some()
    {
        lines.push(
            app.tr(MessageId::WorkspaceSwitchRestartSettings)
                .into_owned(),
        );
    }
    app.add_message(HistoryCell::System {
        content: lines.join("\n"),
    });
    app.show_command_result(
        app.tr(MessageId::WorkspaceStatus).replace("{path}", &shown),
        StatusToastLevel::Success,
    );
}

#[cfg(test)]
#[path = "tests/workspace_switch.rs"]
mod tests;
