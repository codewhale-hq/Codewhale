//! Codewhale's engine: the one turn loop, tools, agents, context, the
//! session store and thread manager, model clients and the extension host.
#![recursion_limit = "512"]
#![allow(
    clippy::too_many_arguments,
    clippy::uninlined_format_args,
    rustdoc::private_intra_doc_links
)]

pub mod account_settings;
pub mod agent_roster;
pub mod approval_log;
pub mod auto_reasoning;
pub mod automation_manager;
pub mod client;
pub mod codex_model_cache;
pub mod command_catalog;
pub mod compaction;
pub mod compaction_archive;
pub mod conversation_modes;
pub mod core;
pub mod cost_status;
pub mod deepseek_media;
pub mod delegated_authority;
pub mod diagnostics_messages;
pub mod exec_events;
pub mod extension_host;
pub mod external_agents;
pub mod file_scope;
pub mod fleet;
pub mod git_status;
pub mod hooks;
pub mod housekeeping;
pub mod image_attach;
pub mod install_info;
pub mod keybinding_table;
pub mod llm_client;
pub mod llm_error_envelope;
pub mod local_ollama;
pub mod mcp;
pub mod model_inventory;
pub mod model_preference;
pub mod model_profile;
pub mod model_relevance;
pub mod model_routing;
pub mod models_dev_live;
pub mod operate;
pub mod plugin_folders;
pub mod plugin_sandbox;
mod pressure_history;
pub mod pricing;
pub mod profile_constitution;
pub mod project_board;
pub mod project_context;
pub mod project_context_cache;
pub mod prompts;
pub mod provider_catalog_live;
pub mod provider_lake;
pub mod provider_readiness;
pub mod purge;
pub mod reasoning_preference;
pub mod receipts;
pub mod repo_law;
pub mod request_manifest;
pub mod request_tuning;
pub mod rlm;
pub mod route_billing;
pub mod route_budget;
pub mod route_choice;
pub mod route_preferences;
pub mod route_receipt;
pub mod route_runtime;
pub mod runtime_handoff;
pub mod runtime_options;
pub mod runtime_threads;
pub mod saved_whales;
pub mod session_export;
pub mod session_image_prune;
pub mod session_import;
pub mod session_manager;
pub mod session_peek;
pub mod session_projection;
pub mod session_reconcile;
pub mod session_resume;
pub mod session_roles;
pub mod session_secret_scrub;
pub mod session_title;
mod session_usage_persistence;
mod session_usage_store;
pub mod session_visibility;
mod shared_service;
pub mod superfast;
pub mod task_manager;
pub mod telemetry_notice;
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;
pub mod todo_snapshot;
pub mod tool_inspection;
pub mod tools;
pub mod turn_route_plan;
pub mod usage_persistence;
pub mod vision;
pub mod voice;
pub mod whale_soul;
pub mod work_graph;
pub mod worker_model_pool;

pub use codewhale_workflow_py::{
    ReplyDecodeError, compile_schema as compile_response_schema,
    decode_reply as decode_schema_reply, repair_prompt as schema_repair_prompt,
};
pub use jsonschema::Validator as ResponseSchemaValidator;
pub use session_visibility::{
    promote_interactive_session, search_visible_sessions, visible_sessions,
    visible_sessions_lenient, visible_sessions_with_recovery,
};

/// The platform HTTP client builder the engine's model, search, vision and
/// catalog clients start from.
///
/// A session builds these clients once and reqwest snapshots the ambient proxy
/// environment at build time, so one builder decides the route for the whole
/// process lifetime. Installing the loopback fallback here, rather than at
/// selected call sites, keeps those clients on the same proxy rules. Reviewed
/// plugin remotes, guarded fetches and model clients for registry-admitted
/// custom providers do not come through here: they use
/// `codewhale_net::guard::guarded_reqwest_client_builder`, which disables
/// ambient proxies on purpose.
pub(crate) fn platform_client_builder() -> reqwest::ClientBuilder {
    codewhale_net::proxy::install_loopback_proxy(codewhale_release::tls::reqwest_client_builder())
}

pub fn install_lane_git() {
    codewhale_lane::set_git_command(codewhale_dependencies::Git::workspace_command);
}
