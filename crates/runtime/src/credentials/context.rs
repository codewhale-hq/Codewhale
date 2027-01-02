//! Injectable ambient-environment access for credential resolution.
//!
//! Ported from pi-mono `packages/ai/src/auth/context.ts` and the `AuthContext`
//! interface in `packages/ai/src/auth/types.ts` (MIT, Copyright (c) 2025 Mario
//! Zechner — full notice in the parent module).
//!
//! pi's motivation applies here unchanged: resolution that reads
//! `process.env` / `std::env` directly is untestable without mutating the real
//! process. Every ambient read the resolver performs itself goes through this
//! trait, so a test can state exactly which variables exist. Resolution never
//! stats the filesystem (#5772): external credential discovery is
//! metadata-only, so the trait deliberately has no file probe.

#[cfg(any(test, feature = "test-support"))]
use std::collections::BTreeMap;

/// Ambient environment access for credential resolution.
pub trait AuthContext: Send + Sync {
    /// Read an environment variable, treating blank values as unset — a blank
    /// `DEEPSEEK_API_KEY=` is a leftover export, not a credential.
    fn env(&self, name: &str) -> Option<String>;

    fn mcp_account_connector(&self) -> Option<&dyn McpAccountConnector> {
        None
    }

    fn plugin_mcp_owner(&self, _workspace: &std::path::Path) -> Option<uuid::Uuid> {
        None
    }

    fn plugin_mcp_lease(&self, _server: &str, _binding: &str) -> Option<String> {
        None
    }

    fn plugin_mcp_generation(&self, _server: &str, _binding: &str) -> Option<u64> {
        None
    }

    fn reject_plugin_mcp_bearer(&self, _server: &str, _binding: &str, _generation: u64) {}

    fn plugin_mcp_bearer(&self, _server: &str, _binding: &str) -> Option<(u64, String)> {
        None
    }

    fn mcp_bearer_generation(&self, server: &str, url: &str, env: &str) -> Option<u64> {
        self.mcp_bearer(server, url, env)
            .map(|(generation, _)| generation)
    }

    fn mcp_bearer(&self, _server: &str, _url: &str, _env: &str) -> Option<(u64, String)> {
        None
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum McpAccountSource {
    Session,
    Device,
    Granted,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpAccountEndpoint {
    pub enabled_tools: Vec<String>,
    pub disabled_tools: Vec<String>,
    pub url: String,
    pub source: McpAccountSource,
    pub identity: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct McpAccountStatus {
    pub endpoint: Option<McpAccountEndpoint>,
    pub revision: Option<String>,
    pub expires_at: Option<String>,
    pub problem: Option<String>,
}

pub trait McpAccountConnector: Send + Sync {
    fn endpoint(&self) -> Option<McpAccountEndpoint>;
    fn status(&self) -> McpAccountStatus;
    fn bind(&self, url: &str) -> Option<u64>;
    fn bound(&self) -> Option<(u64, McpAccountEndpoint)>;
    fn authorization(
        &self,
        generation: u64,
        target: &str,
        rejected: Option<&reqwest::header::HeaderValue>,
    ) -> anyhow::Result<reqwest::header::HeaderValue>;
    fn current(&self, generation: u64) -> bool;
    fn revoke(&self, generation: u64);
    fn observed(&self, generation: u64, problem: Option<&str>);
    fn always_allows(&self, generation: u64, tool: &str) -> bool;
    fn always_allow(&self, generation: u64, tool: &str);

    fn generation(&self) -> Option<u64> {
        self.bound().map(|(generation, _)| generation)
    }
}

/// The real process environment.
#[derive(Debug, Clone, Copy, Default)]
pub struct ProcessAuthContext;

impl AuthContext for ProcessAuthContext {
    fn env(&self, name: &str) -> Option<String> {
        std::env::var(name)
            .ok()
            .filter(|value| !value.trim().is_empty())
    }
}

/// Test double: a fixed set of variables.
#[cfg(any(test, feature = "test-support"))]
#[derive(Debug, Clone, Default)]
pub struct MapAuthContext {
    env: BTreeMap<String, String>,
}

#[cfg(any(test, feature = "test-support"))]
impl MapAuthContext {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_env(mut self, name: &str, value: &str) -> Self {
        self.env.insert(name.to_string(), value.to_string());
        self
    }
}

#[cfg(any(test, feature = "test-support"))]
impl AuthContext for MapAuthContext {
    fn env(&self, name: &str) -> Option<String> {
        self.env
            .get(name)
            .filter(|value| !value.trim().is_empty())
            .cloned()
    }
}
