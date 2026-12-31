use std::path::PathBuf;

use crate::types::CommandMode;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NavigationUserHelp {
    pub name: String,
    pub description: Option<String>,
    pub usage: Option<String>,
    pub aliases: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NavigationBuiltinHelp {
    pub name: String,
    pub usage: String,
    pub description: String,
    pub aliases: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NavigationHelpTopic {
    pub user: Option<NavigationUserHelp>,
    pub builtin: Option<NavigationBuiltinHelp>,
    pub shadowed_names: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NavigationSkill {
    pub name: String,
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NavigationOverview {
    pub model: String,
    pub mode: CommandMode,
    pub mode_label: String,
    pub workspace: PathBuf,
    pub history_count: usize,
    pub total_tokens: u32,
    pub queued_count: usize,
    pub subagent_count: usize,
    pub active_skill: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavigationProviderKind {
    Moonshot,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NavigationProviderLinks {
    pub id: String,
    pub name: String,
    pub credential_url: Option<String>,
    pub docs_url: Option<String>,
    pub guidance: String,
    pub env_names: Vec<String>,
    pub kind: NavigationProviderKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NavigationLinks {
    pub active_provider: String,
    pub locale_tag: String,
    pub providers: Vec<NavigationProviderLinks>,
    pub kimi_route: String,
    pub kimi_console: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkspaceTarget {
    Missing,
    File,
    NotDirectory,
    Directory { canonical_or_candidate: PathBuf },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AnchorWriteError {
    Open(String),
    Write(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubagentRosterDisplay {
    Modal,
    Transcript,
}

pub trait CommandNavigationContext {
    fn open_model_reference(&mut self);
    fn prepare_subagent_roster(&mut self, display: SubagentRosterDisplay);
    fn toggle_window_pin(&mut self);
    fn help_topic(&self, topic: &str) -> NavigationHelpTopic;
    fn cached_skills(&self) -> Vec<NavigationSkill>;
    fn help_is_open(&self) -> bool;
    fn open_help(&mut self);
    fn home_is_blocked(&self) -> bool;
    fn restore_home(&mut self);
    fn overview(&self) -> NavigationOverview;
    fn links(&self) -> NavigationLinks;
}

pub struct ResponseCopyDelivery {
    pub requires_terminal_paste: bool,
    pub recovery_path: Option<PathBuf>,
    pub clipboard_result: Result<(), String>,
}

pub trait CommandResponseCopyContext {
    fn copy_completed_response(&mut self) -> Option<ResponseCopyDelivery>;
    fn show_copy_receipt(&mut self, message: &str, is_error: bool);
}

pub trait CommandVoiceInputContext {
    fn recorder_available(&self) -> bool;
    fn voice_enabled(&self) -> bool;
    fn set_voice_enabled(&mut self, enabled: bool);
    fn send_enabled(&self) -> bool;
    fn set_send_enabled(&mut self, enabled: bool);
    fn control_enabled(&self) -> bool;
    fn set_control_enabled(&mut self, enabled: bool);
}

pub fn public_site_locale_segment(tag: &str) -> &'static str {
    match tag {
        "zh-Hans" | "zh-Hant" => "zh",
        "ja" => "ja",
        "vi" => "vi",
        "ko" => "ko",
        "es-419" => "es",
        "pt-BR" => "pt-BR",
        "ru" => "ru",
        "uk" => "uk",
        "ca" => "ca",
        "de" => "de",
        "fr" => "fr",
        "hi" => "hi",
        "id" => "id",
        _ => "en",
    }
}
