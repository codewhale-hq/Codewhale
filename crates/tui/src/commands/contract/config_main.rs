//! Host adapters for the config command group (FEAT-028 Phase 4).
//!
//! Sole host owner of concrete machinery for the config-group commands. Each
//! delegate calls the existing command implementation and converts its TUI
//! `CommandResult` (message + `AppAction`) into a portable `ConfigReply`
//! (message + `ConfigAction`). The portable handlers depend only on the
//! `CommandConfigContext`/`CommandPetContext`/`CommandTrustContext` facets.

use super::SharedCommandHost;
use codewhale_command_contract::config::{
    CommandAccountState, CommandClaudeApplyOutcome, CommandClaudeArtifacts, CommandClaudePlan,
    CommandConfigContext, CommandLoginContext, CommandLoginStatus, CommandPetContext,
    CommandPetLabel, CommandTrustContext, CommandWorkSurfaceContext, CommandWorkflowSummary,
    ConfigReply, TrustPathError,
};
use codewhale_command_contract::types::{CommandRailPanel, CommandWorkSurfacePlacement};
use std::path::PathBuf;

pub(crate) struct ConfigAdapter<'a> {
    pub(crate) host: SharedCommandHost<'a>,
}

impl CommandConfigContext for ConfigAdapter<'_> {
    fn mcp_config_path(&self) -> PathBuf {
        self.host.app.borrow().mcp_config_path.clone()
    }

    fn hugging_face_mcp_server_name(&self) -> Result<Option<String>, String> {
        let config = codewhale_engine::mcp::load_config(&self.mcp_config_path())
            .map_err(|error| error.to_string())?;
        Ok(configured_hf_mcp_server(&config).map(str::to_owned))
    }

    fn translation_enabled(&self) -> bool {
        self.host.app.borrow().translation_enabled
    }

    fn set_translation_enabled(&mut self, enabled: bool) {
        self.host.app.borrow_mut().translation_enabled = enabled;
    }

    fn config_path(&self) -> Option<PathBuf> {
        self.host.app.borrow().config_path.clone()
    }

    fn audit(
        &mut self,
    ) -> Result<codewhale_command_contract::config::CommandConfigAuditReport, String> {
        let app = self.host.app.borrow();
        crate::commands::config_main_host::config_editability_audit(&app)
    }

    fn workflow_summary(&mut self) -> CommandWorkflowSummary {
        let app = self.host.app.borrow();
        crate::commands::config_main_host::workflow_summary(&app)
    }

    fn subagents_status(
        &mut self,
    ) -> Result<codewhale_command_contract::config::CommandSubagentsReport, String> {
        let app = self.host.app.borrow();
        crate::commands::config_main_host::subagents_status(&app)
    }

    fn subagent(&mut self, key: &str) -> ConfigReply {
        let app = self.host.app.borrow();
        crate::commands::config_main_host::show_subagents_setting(&app, key)
    }

    fn set_subagent(&mut self, key: &str, value: &str, persist: bool) -> ConfigReply {
        let mut app = self.host.app.borrow_mut();
        crate::commands::config_main_host::set_subagents_config_value(&mut app, key, value, persist)
    }

    fn search_provider_status(&mut self) -> ConfigReply {
        let app = self.host.app.borrow();
        crate::commands::config_main_host::show_single_setting(&app, "search.provider")
    }

    fn search_provider_names(&self) -> &'static str {
        codewhale_runtime::config::SearchProvider::names_hint()
    }

    fn set_search_provider(&mut self, value: &str, persist: bool) -> ConfigReply {
        let mut app = self.host.app.borrow_mut();
        crate::commands::config_main_host::set_search_provider(&mut app, value, persist)
    }

    fn notifications_status(&mut self) -> ConfigReply {
        let app = self.host.app.borrow();
        crate::commands::config_main_host::show_notifications_status(&app)
    }

    fn notification(&mut self, key: &str) -> ConfigReply {
        let app = self.host.app.borrow();
        crate::commands::config_main_host::show_notifications_setting(&app, key)
    }

    fn set_notification(&mut self, key: &str, value: &str, persist: bool) -> ConfigReply {
        let mut app = self.host.app.borrow_mut();
        crate::commands::config_main_host::set_notifications_value(&mut app, key, value, persist)
    }

    fn apply_preset(&mut self, name: &str, persist: bool) -> ConfigReply {
        let mut app = self.host.app.borrow_mut();
        crate::commands::config_main_host::apply_preset(&mut app, name, persist)
    }

    fn get_value(&mut self, key: &str) -> ConfigReply {
        let app = self.host.app.borrow();
        crate::commands::config_main_host::show_single_setting(&app, key)
    }

    fn set_value(&mut self, key: &str, value: &str, persist: bool) -> ConfigReply {
        let mut app = self.host.app.borrow_mut();
        crate::commands::config_main_host::set_explicit_setting(&mut app, key, value, persist)
    }

    fn show_settings(
        &mut self,
    ) -> Result<codewhale_command_contract::config::CommandSettingsReport, String> {
        let mut app = self.host.app.borrow_mut();
        crate::commands::config_main_host::show_settings(&mut app)
    }

    fn theme_schema(&self) -> String {
        codewhale_palette::user_theme_schema_json().to_string()
    }

    fn themes_dir(&self) -> Result<String, String> {
        codewhale_palette::user_themes_dir().map(|path| path.display().to_string())
    }

    fn import_theme(
        &mut self,
        source: &str,
        name: Option<&str>,
        replace: bool,
    ) -> Result<String, String> {
        let app = self.host.app.borrow();
        crate::tui::theme_reload::start_import(&app, source, name, replace)
    }

    fn verbose_enabled(&self) -> bool {
        self.host.app.borrow().verbose_transcript
    }

    fn set_verbose_enabled(&mut self, enabled: bool) {
        let mut app = self.host.app.borrow_mut();
        app.verbose_transcript = enabled;
        app.mark_history_updated();
    }

    fn build_plan(&mut self) -> Option<CommandClaudePlan> {
        let mut app = self.host.app.borrow_mut();
        crate::commands::config_main_import_host::build_plan(&mut app)
    }

    fn write_artifacts(&mut self, report: &str, bundle: Option<&str>) -> CommandClaudeArtifacts {
        crate::commands::config_main_import_host::write_artifacts(report, bundle)
    }

    fn apply_import(
        &mut self,
        plan: &CommandClaudePlan,
        report_path: &std::path::Path,
        wrote_report: bool,
    ) -> CommandClaudeApplyOutcome {
        let mut app = self.host.app.borrow_mut();
        crate::commands::config_main_import_host::apply_plan(
            &mut app,
            plan,
            report_path,
            wrote_report,
        )
    }

    fn display_path(&self, path: &std::path::Path) -> String {
        codewhale_util::utils::display_path(path).to_string()
    }
}

pub(crate) struct PetAdapter<'a> {
    pub(crate) host: SharedCommandHost<'a>,
}

impl CommandPetContext for PetAdapter<'_> {
    fn enabled(&self) -> bool {
        self.host.app.borrow().pet_watch.enabled
    }

    fn set_enabled(&mut self, enabled: bool, persist: bool) {
        let mut app = self.host.app.borrow_mut();
        crate::tui::pet_watch::set_enabled(&mut app, enabled);
        if persist {
            app.startup_defaults
                .spawn(crate::tui::startup_defaults::StartupDefaults::pet_mode(
                    enabled,
                ));
        }
    }

    fn still(&self) -> bool {
        self.host.app.borrow().pet_watch.still()
    }

    fn set_still(&mut self, still: bool) {
        let mut app = self.host.app.borrow_mut();
        app.pet_watch.set_still(still);
        app.needs_redraw = true;
    }

    fn set_name(&mut self, name: &str) {
        let mut app = self.host.app.borrow_mut();
        app.pet_watch.set_name(Some(name.to_owned()));
        app.startup_defaults
            .spawn(crate::tui::startup_defaults::StartupDefaults::whale_name(
                name,
            ));
        app.needs_redraw = true;
    }

    fn set_color(&mut self, color: Option<&str>) {
        let mut app = self.host.app.borrow_mut();
        app.pet_watch.set_color(color);
        app.startup_defaults
            .spawn(crate::tui::startup_defaults::StartupDefaults::whale_color(
                color,
            ));
        app.needs_redraw = true;
    }

    fn label(&self, which: CommandPetLabel) -> String {
        use codewhale_localization::MessageId;
        let app = self.host.app.borrow();
        let id = match which {
            CommandPetLabel::ModeOn => MessageId::PetModeOn,
            CommandPetLabel::ModeOff => MessageId::PetModeOff,
            CommandPetLabel::StillOn => MessageId::WhaleStillOn,
            CommandPetLabel::StillOff => MessageId::WhaleStillOff,
            CommandPetLabel::Named => MessageId::WhaleNamed,
            CommandPetLabel::Colored => MessageId::WhaleColored,
            CommandPetLabel::ColorReset => MessageId::WhaleColorReset,
        };
        codewhale_localization::tr(app.ui_locale, id).into_owned()
    }
}

pub(crate) struct TrustAdapter<'a> {
    pub(crate) host: SharedCommandHost<'a>,
}

impl CommandTrustContext for TrustAdapter<'_> {
    fn status_lines(&self) -> Vec<String> {
        let app = self.host.app.borrow();
        crate::commands::trust_note::trust_status_lines(
            crate::commands::trust_note::FolderTrust::of(&app.workspace),
            crate::commands::trust_note::file_scope_state(&app),
            app.ui_locale,
        )
    }

    fn trusted_paths(&self) -> Vec<PathBuf> {
        let workspace = self.host.app.borrow().workspace.clone();
        codewhale_runtime::workspace_trust::WorkspaceTrust::load_for(&workspace)
            .paths()
            .to_vec()
    }

    fn add_trusted_path(&mut self, raw: &str) -> Result<PathBuf, TrustPathError> {
        let workspace = self.host.app.borrow().workspace.clone();
        let path = PathBuf::from(crate::commands::config_main_host::expand_tilde(raw));
        if !path.exists() {
            return Err(TrustPathError::NotFound(path));
        }
        codewhale_runtime::workspace_trust::add(&workspace, &path)
            .map_err(|err| TrustPathError::UpdateFailed(err.to_string()))
    }

    fn remove_trusted_path(&mut self, raw: &str) -> Result<(PathBuf, bool), TrustPathError> {
        let workspace = self.host.app.borrow().workspace.clone();
        let path = PathBuf::from(crate::commands::config_main_host::expand_tilde(raw));
        codewhale_runtime::workspace_trust::remove(&workspace, &path)
            .map(|removed| (path, removed))
            .map_err(|err| TrustPathError::UpdateFailed(err.to_string()))
    }

    fn usage_label(&self) -> String {
        let app = self.host.app.borrow();
        codewhale_localization::tr(
            app.ui_locale,
            codewhale_localization::MessageId::HelpUsageLabel,
        )
        .into_owned()
    }
}

pub(crate) struct LoginAdapter<'a> {
    pub(crate) host: SharedCommandHost<'a>,
}

fn is_enabled_plugin_provider(app: &crate::tui::app::App, provider: &str) -> bool {
    app.plugin_registry
        .active_plugins()
        .into_iter()
        .any(|plugin| plugin.manifest.providers.contains_key(provider))
}

fn connectable_provider(
    app: &crate::tui::app::App,
    config: Option<&codewhale_runtime::config::Config>,
    name: &str,
) -> Option<String> {
    let saved = config.is_some_and(|config| {
        config.provider_identities().iter().any(|identity| {
            identity.provider == codewhale_config::ProviderKind::Custom
                && identity.key.as_str() == name
        })
    });
    if saved || app.provider_models.contains_key(name) {
        return Some(name.to_owned());
    }
    codewhale_config::descriptors::compatibility_for_selector(name)
        .filter(|row| {
            !matches!(
                row.kind,
                codewhale_config::ProviderKind::Custom
                    | codewhale_config::ProviderKind::Antigravity
            )
        })
        .map(|row| row.id.to_owned())
}

impl CommandLoginContext for LoginAdapter<'_> {
    fn login_status(&self) -> CommandLoginStatus {
        use codewhale_secrets::account::{
            AccountSessionState, AccountSessionStore, secure_account_session_secrets,
        };
        let app = self.host.app.borrow();
        let api_base = match codewhale_account_cli::account_api_base(None) {
            Ok(base) => base,
            Err(error) => {
                return CommandLoginStatus {
                    account: CommandAccountState::Unavailable(error.to_string()),
                    api_base: String::new(),
                    provider: app.provider_identity_for_persistence().to_string(),
                    sign_in_open: crate::tui::account_login::ACCOUNT_SIGN_IN_ENABLED,
                };
            }
        };
        let account = match secure_account_session_secrets() {
            Ok(secrets) => {
                match AccountSessionStore::new(secrets, app.config_profile.as_deref(), &api_base)
                    .runtime_info_at(chrono::Utc::now())
                {
                    Ok(info) => match info.state {
                        AccountSessionState::SignedOut => CommandAccountState::SignedOut,
                        AccountSessionState::Authenticated => CommandAccountState::Authenticated,
                        AccountSessionState::OfflineCached => CommandAccountState::OfflineCached,
                        AccountSessionState::Expired => CommandAccountState::Expired,
                        AccountSessionState::Revoked => CommandAccountState::Revoked,
                    },
                    Err(error) => CommandAccountState::Unavailable(error.to_string()),
                }
            }
            Err(error) => CommandAccountState::Unavailable(error.to_string()),
        };
        CommandLoginStatus {
            account,
            api_base,
            provider: app.provider_identity_for_persistence().to_string(),
            sign_in_open: crate::tui::account_login::ACCOUNT_SIGN_IN_ENABLED,
        }
    }

    fn connect(
        &mut self,
        provider: Option<&str>,
    ) -> codewhale_command_contract::config::ConfigReply {
        use codewhale_command_contract::config::ConfigReply;
        let app = self.host.app.borrow();
        match provider {
            None => ConfigReply::action(
                codewhale_command_contract::outcome::ConfigAction::OpenProviderPicker,
            ),
            Some(provider) if is_enabled_plugin_provider(&app, provider) => ConfigReply::action(
                codewhale_command_contract::outcome::ConfigAction::StartPluginLogin {
                    provider: provider.to_owned(),
                },
            ),
            Some(name) => match connectable_provider(&app, self.host.config, name) {
                Some(provider) => ConfigReply::action(
                    codewhale_command_contract::outcome::ConfigAction::OpenProviderSetup {
                        provider: super::to_provider_id(&provider),
                    },
                ),
                None => ConfigReply::error(format!(
                    "Usage: /connect [account|<provider>]\nUnknown provider, or its plugin is not enabled: {name}{}",
                    if crate::tui::account_login::ACCOUNT_SIGN_IN_ENABLED {
                        "\nCodewhale account sign-in is `/login`."
                    } else {
                        ""
                    }
                )),
            },
        }
    }

    fn disconnect(&mut self, provider: &str) -> codewhale_command_contract::config::ConfigReply {
        use codewhale_command_contract::config::ConfigReply;
        let app = self.host.app.borrow();
        if is_enabled_plugin_provider(&app, provider) {
            ConfigReply::action(
                codewhale_command_contract::outcome::ConfigAction::StartPluginLogout {
                    provider: provider.to_owned(),
                },
            )
        } else {
            ConfigReply::error(format!(
                "Usage: /disconnect <provider>\nUnknown or inactive plugin provider: {provider}\nSigning out of Codewhale is `/logout`."
            ))
        }
    }
}

pub(crate) struct WorkSurfaceAdapter<'a> {
    pub(crate) host: SharedCommandHost<'a>,
}

fn to_placement(
    placement: crate::tui::work_surface::WorkSurfacePlacement,
) -> CommandWorkSurfacePlacement {
    use crate::tui::work_surface::WorkSurfacePlacement as P;
    match placement {
        P::Bottom => CommandWorkSurfacePlacement::Bottom,
        P::Top => CommandWorkSurfacePlacement::Top,
        P::Left => CommandWorkSurfacePlacement::Left,
        P::Right => CommandWorkSurfacePlacement::Right,
        P::Off => CommandWorkSurfacePlacement::Off,
    }
}

fn from_placement(
    placement: CommandWorkSurfacePlacement,
) -> crate::tui::work_surface::WorkSurfacePlacement {
    use crate::tui::work_surface::WorkSurfacePlacement as P;
    match placement {
        CommandWorkSurfacePlacement::Bottom => P::Bottom,
        CommandWorkSurfacePlacement::Top => P::Top,
        CommandWorkSurfacePlacement::Left => P::Left,
        CommandWorkSurfacePlacement::Right => P::Right,
        CommandWorkSurfacePlacement::Off => P::Off,
    }
}

fn to_rail_panel(panel: crate::tui::work_surface::RailPanel) -> CommandRailPanel {
    use crate::tui::work_surface::RailPanel as P;
    match panel {
        P::Agents => CommandRailPanel::Agents,
        P::Tasks => CommandRailPanel::Tasks,
        P::Background => CommandRailPanel::Background,
        P::Terminal => CommandRailPanel::Terminal,
        P::Files => CommandRailPanel::Files,
        P::Notepad => CommandRailPanel::Notepad,
        P::Context => CommandRailPanel::Context,
        P::Git => CommandRailPanel::Git,
        P::Price => CommandRailPanel::Price,
    }
}

fn from_rail_panel(panel: CommandRailPanel) -> crate::tui::work_surface::RailPanel {
    use crate::tui::work_surface::RailPanel as P;
    match panel {
        CommandRailPanel::Agents => P::Agents,
        CommandRailPanel::Tasks => P::Tasks,
        CommandRailPanel::Background => P::Background,
        CommandRailPanel::Terminal => P::Terminal,
        CommandRailPanel::Files => P::Files,
        CommandRailPanel::Notepad => P::Notepad,
        CommandRailPanel::Context => P::Context,
        CommandRailPanel::Git => P::Git,
        CommandRailPanel::Price => P::Price,
    }
}

impl CommandWorkSurfaceContext for WorkSurfaceAdapter<'_> {
    fn placement(&self) -> CommandWorkSurfacePlacement {
        to_placement(self.host.app.borrow().work_surface.placement)
    }

    fn panel(&self) -> CommandRailPanel {
        to_rail_panel(self.host.app.borrow().work_surface.panel)
    }

    fn effective_placement(&self) -> CommandWorkSurfacePlacement {
        to_placement(self.host.app.borrow().work_surface.effective_placement())
    }

    fn area_present(&self) -> bool {
        self.host.app.borrow().work_surface.last_area.is_some()
    }

    fn panel_title(&self, panel: CommandRailPanel) -> String {
        from_rail_panel(panel)
            .label(self.host.app.borrow().ui_locale)
            .into_owned()
    }

    fn set_placement(
        &mut self,
        placement: CommandWorkSurfacePlacement,
        persist: bool,
    ) -> ConfigReply {
        let mut app = self.host.app.borrow_mut();
        app.work_surface.placement = from_placement(placement);
        app.work_surface.focused = false;
        if persist {
            let result = crate::commands::config_main_host::set_config_value(
                &mut app,
                "work_surface_placement",
                from_placement(placement).as_setting(),
                true,
            );
            return result;
        }
        ConfigReply::ok()
    }

    fn set_panel(&mut self, panel: CommandRailPanel, persist: bool) -> ConfigReply {
        let mut app = self.host.app.borrow_mut();
        crate::tui::work_surface::select_dock_panel(&mut app, from_rail_panel(panel));
        if persist {
            let result = crate::commands::config_main_host::set_config_value(
                &mut app,
                "rail_panel",
                from_rail_panel(panel).as_setting(),
                true,
            );
            return result;
        }
        ConfigReply::ok()
    }

    fn mark_redraw(&mut self) {
        self.host.app.borrow_mut().needs_redraw = true;
    }
}

fn configured_hf_mcp_server(config: &codewhale_mcp::config::McpConfig) -> Option<&str> {
    config
        .servers
        .iter()
        .find(|(name, server)| looks_like_hf_mcp_server(name, server))
        .map(|(name, _)| name.as_str())
}

fn looks_like_hf_mcp_server(name: &str, server: &codewhale_mcp::config::McpServerConfig) -> bool {
    let compact_name: String = name
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric())
        .flat_map(|ch| ch.to_lowercase())
        .collect();
    if matches!(
        compact_name.as_str(),
        "huggingface" | "huggingfacemcp" | "hfmcp" | "hfmcpserver"
    ) {
        return true;
    }

    server.url.as_deref().is_some_and(|url| {
        let url = url.to_ascii_lowercase();
        url.contains("huggingface.co/mcp") || url.contains("huggingface.co/api/mcp")
    })
}

#[cfg(test)]
mod hf_tests {
    use crate::tui::app::{App, TuiOptions};
    use codewhale_runtime::config::Config;
    use std::{fs, path::PathBuf};
    use tempfile::tempdir;
    fn app_with_mcp_path(mcp_config_path: PathBuf) -> App {
        App::new(
            TuiOptions {
                max_subagents: 2,
                mcp_config_path,
                ..crate::tui::test_support::test_tui_options(PathBuf::from("."))
            },
            &Config::default(),
        )
    }

    #[test]
    fn hf_mcp_status_detects_settings_named_server() {
        let dir = tempdir().expect("tempdir");
        let path = dir.path().join("mcp.json");
        fs::write(
            &path,
            r#"{"mcpServers":{"hf-mcp-server":{"url":"https://huggingface.co/mcp"}}}"#,
        )
        .expect("write mcp config");
        let mut app = app_with_mcp_path(path);

        let result = crate::commands::execute("/hf mcp status", &mut app);

        assert!(!result.is_error);
        let message = result.message.expect("status message");
        assert!(message.contains("appears configured"));
        assert!(message.contains("hf-mcp-server"));
    }

    #[test]
    fn hf_mcp_status_reports_missing_server_without_network() {
        let dir = tempdir().expect("tempdir");
        let path = dir.path().join("mcp.json");
        fs::write(&path, r#"{"servers":{"local":{"command":"node"}}}"#).expect("write mcp config");
        let mut app = app_with_mcp_path(path);

        let result = crate::commands::execute("/hf mcp status", &mut app);

        assert!(!result.is_error);
        assert!(
            result
                .message
                .as_deref()
                .unwrap_or_default()
                .contains("not configured")
        );
    }
}
