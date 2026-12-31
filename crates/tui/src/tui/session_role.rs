use std::path::Path;

use codewhale_engine::core::engine::EngineHandle;
use codewhale_engine::core::ops::Op;
use codewhale_engine::session_roles::{RoleRefusal, SessionRole, resolve_async};
use codewhale_localization::{MessageId, tr};

use crate::tui::app::{App, StatusToastLevel};
use crate::tui::history::HistoryCell;

impl App {
    pub(crate) fn install_session_role(&mut self, role: Option<SessionRole>) {
        self.session_role = role;
        self.needs_redraw = true;
    }

    pub(crate) fn session_sync_op(&mut self) -> Op {
        Op::SyncSession {
            fresh_route: None,
            expected: None,
            control: self.session_sync_control(),
            session_id: self.current_session_id.clone(),
            messages: self.api_messages.to_messages(),
            system_prompt: self.system_prompt.clone(),
            system_prompt_override: false,
            model: self.model.clone(),
            workspace: self.workspace.clone(),
            mode: self.mode,
            agent_preset: self.agent_preset(),
            session_role: self.session_role.clone(),
        }
    }

    pub(crate) fn session_sync_payload(
        &self,
    ) -> codewhale_command_contract::facets::SessionSyncPayload {
        codewhale_command_contract::facets::SessionSyncPayload {
            session_id: self.current_session_id.clone(),
            messages: self.api_messages.to_messages(),
            system_prompt: self.system_prompt.clone(),
            model: self.model.clone(),
            workspace: self.workspace.clone(),
            mode: crate::commands::contract::to_command_mode(self.mode),
            agent_preset: self.agent_preset(),
        }
    }

    fn session_role_status(&self) -> String {
        let Some(role) = self.session_role.as_ref() else {
            return self
                .tr(MessageId::SessionRoleNone)
                .replace("{command}", "`/role <id>`");
        };
        let mut shown = format!("{} ({})", role.name(), role.id);
        if let Some(path) = role.source_path.as_deref() {
            shown.push_str(&format!(" · {}", path.display()));
        }
        self.tr(MessageId::SessionRoleCurrent)
            .replace("{role}", &shown)
    }
}

pub(crate) async fn launch_session_role(
    program: &str,
    role: Option<&str>,
    resuming: bool,
    other_agent: bool,
    workspace: &Path,
) -> Result<Option<SessionRole>, String> {
    let Some(id) = role else {
        return Ok(None);
    };
    if resuming {
        let locale = codewhale_localization::resolve_locale("auto");
        return Err(tr(locale, MessageId::SessionRoleLocked)
            .replace("{command}", &format!("`{program} --role {id}`")));
    }
    requested(Some(id), other_agent, workspace).await
}

pub(crate) async fn requested(
    role: Option<&str>,
    other_agent: bool,
    workspace: &Path,
) -> Result<Option<SessionRole>, String> {
    match role {
        None => Ok(None),
        Some(_) if other_agent => Err(RoleRefusal::WithExecutor.to_string()),
        Some(id) => resolve_async(id, workspace)
            .await
            .map(Some)
            .map_err(|refusal| refusal.to_string()),
    }
}

pub(crate) async fn show_or_set(app: &mut App, engine: &EngineHandle, id: Option<String>) {
    if let Some(id) = id
        && let Err(message) = set_in_place(app, engine, &id).await
    {
        app.show_command_result(message, StatusToastLevel::Error);
        return;
    }
    let content = app.session_role_status();
    app.add_message(HistoryCell::System {
        content: content.clone(),
    });
    app.show_command_result(content, StatusToastLevel::Info);
}

async fn set_in_place(app: &mut App, engine: &EngineHandle, id: &str) -> Result<(), String> {
    if app.conversation_mode_locked() {
        return Err(app
            .tr(MessageId::SessionRoleLocked)
            .replace("{command}", &format!("`/new --role {id}`")));
    }
    let role = requested(Some(id), app.external_agent.is_some(), &app.workspace).await?;
    engine
        .send(Op::SetSessionRole { role: role.clone() })
        .await
        .map_err(|error| error.to_string())?;
    app.install_session_role(role);
    Ok(())
}
