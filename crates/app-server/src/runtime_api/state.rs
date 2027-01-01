use super::*;

#[derive(Clone)]
pub struct RuntimeApiState(pub(super) Arc<RuntimeApiContext>);

impl std::ops::Deref for RuntimeApiState {
    type Target = RuntimeApiContext;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl std::ops::DerefMut for RuntimeApiState {
    fn deref_mut(&mut self) -> &mut Self::Target {
        Arc::make_mut(&mut self.0)
    }
}

#[derive(Clone)]
pub struct RuntimeApiContext {
    pub(super) config: Arc<parking_lot::RwLock<Config>>,
    pub(super) workspace: PathBuf,
    pub(super) plugin_discovery: Arc<codewhale_plugins::PluginDiscoveryContext>,
    pub(super) plugin_ui_grants: Arc<plugins::PluginUiGrants>,
    pub(super) task_manager: SharedTaskManager,
    pub(super) runtime_threads: SharedRuntimeThreadManager,
    pub(super) cors_origins: Vec<String>,
    pub(super) sessions_dir: PathBuf,
    /// Original `--config` path (if any) used to load the initial config.
    /// Passed to `Config::load` on reload and to persistence helpers so
    /// GUI-driven config changes target the same file the server was
    /// started with, instead of falling back to the default discovery.
    pub(super) config_path: Option<PathBuf>,
    /// Effective initial profile (`--profile` or `DEEPSEEK_PROFILE`).
    /// Reload must retain this overlay so profile-scoped routes do not vanish.
    pub(super) config_profile: Option<String>,
    pub(super) automations: SharedAutomationManager,
    pub(super) sub_agent_manager: SharedSubAgentManager,
    pub(super) runtime_token: Option<String>,
    pub(super) desktop_browser_owner: Option<String>,
    pub(super) skill_state: Arc<Mutex<SkillStateStore>>,
    pub(super) auth_required: bool,
    pub(super) bind_host: String,
    pub(super) bind_port: u16,
    pub(super) mobile_enabled: bool,
    pub(super) mobile: Option<mobile::RuntimeMobileState>,
    pub(super) web: Option<web::RuntimeWebState>,
    /// Executable used by Runtime API-owned Fleet manager loops. Stored on
    /// state so tests and embedded callers can provide a hermetic worker.
    pub(super) fleet_codewhale_binary: String,
    /// Held by the actual owner, shared by all matching listener scopes.
    pub(super) workspace_scopes: Arc<RuntimeWorkspaceScopes>,
    pub(super) workspace_scope: Arc<RuntimeWorkspaceScope>,
    /// The computer this Engine runs on: display socket, human control
    /// lease, device client tokens and `computer.*` events (§3.3).
    pub(super) computer: computer_display::ComputerState,
    /// Fires when the server stops on purpose, so open thread event streams
    /// end with a typed `stream.end` rather than a bare EOF.
    pub(super) shutdown: RuntimeServerShutdown,
    /// Serializes this runtime's git writes (stage/unstage/discard/commit/
    /// branch) so a precondition check and its write are atomic with respect
    /// to other windows on the same server (#6647).
    pub(super) git_writes: Arc<tokio::sync::Mutex<()>>,
    /// Serializes provider switches: each one saves, applies and, when the
    /// apply is refused, takes back its own save before the next one starts.
    pub(super) provider_switches: Arc<tokio::sync::Mutex<()>>,
    pub(super) provider_connect: secrets::ProviderConnect,
    pub(super) mcp_auth: Arc<mcp_auth::McpAuthRegistry>,
    pub(super) remote_control: Arc<crate::remote_control::threads::ThreadRemoteControls>,
    pub(super) remote_computer: Arc<crate::remote_control::computer::ComputerRemote>,
    #[cfg(test)]
    pub(super) compat_stream_test_hook:
        Option<tokio::sync::mpsc::UnboundedSender<CompatStreamTestPoint>>,
    #[cfg(test)]
    pub(super) automation_admission_test_hook:
        Arc<parking_lot::Mutex<Option<AutomationAdmissionTestHook>>>,
}
