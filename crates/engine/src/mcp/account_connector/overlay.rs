use std::collections::HashSet;
use std::path::Path;

use anyhow::Result;
use codewhale_account_cli::device_connector::ACCOUNT_CONNECTOR_URL;
use codewhale_mcp::config::{McpConfig, McpServerConfig};
use codewhale_runtime::credentials::AuthContext;
use parking_lot::RwLock;
use serde_json::json;

use super::SERVER;
use super::failure::AccountConnectorError;
use crate::mcp::McpPool;

const CALL_SECONDS: u64 = 300;

static BUILT_IN_URLS: RwLock<Option<HashSet<String>>> = RwLock::new(None);

#[derive(Clone, Default)]
pub(in crate::mcp) struct AccountOverlay {
    identity: Option<String>,
    switch: Option<McpServerConfig>,
}

fn definition(url: &str, switch: Option<&McpServerConfig>) -> McpServerConfig {
    BUILT_IN_URLS
        .write()
        .get_or_insert_default()
        .insert(url.to_owned());
    let mut server: McpServerConfig = serde_json::from_value(json!({
        "url": url,
        "read_timeout": CALL_SECONDS,
        "execute_timeout": CALL_SECONDS,
    }))
    .expect("the account connector definition is valid");
    if let Some(switch) = switch {
        server.enabled = switch.is_enabled();
        server.disabled = !server.enabled;
        server.enabled_tools.clone_from(&switch.enabled_tools);
        server.disabled_tools.clone_from(&switch.disabled_tools);
    }
    server
}

#[must_use]
pub fn is_built_in_url(url: &str) -> bool {
    url == ACCOUNT_CONNECTOR_URL
        || BUILT_IN_URLS
            .read()
            .as_ref()
            .is_some_and(|known| known.contains(url))
}

impl AccountOverlay {
    pub(in crate::mcp) fn apply(config: &mut McpConfig, context: &dyn AuthContext) -> Self {
        config.delegated_operations.remove(SERVER);
        let switch = config.servers.remove(SERVER);
        let endpoint = context
            .mcp_account_connector()
            .and_then(|connector| connector.endpoint());
        if let Some(endpoint) = &endpoint {
            let mut server = definition(&endpoint.url, switch.as_ref());
            if endpoint.source == codewhale_runtime::credentials::context::McpAccountSource::Device
            {
                server.enabled_tools.clone_from(&endpoint.enabled_tools);
                server.disabled_tools.clone_from(&endpoint.disabled_tools);
            }
            config.servers.insert(SERVER.to_owned(), server);
        } else if let Some(off) = switch.as_ref().filter(|server| !server.is_enabled()) {
            config.servers.insert(
                SERVER.to_owned(),
                definition(ACCOUNT_CONNECTOR_URL, Some(off)),
            );
        }
        Self {
            identity: endpoint.map(|endpoint| endpoint.identity),
            switch,
        }
    }
}

impl McpPool {
    pub(in crate::mcp) fn overlay_account(&mut self, mut config: McpConfig) -> McpConfig {
        self.account = AccountOverlay::apply(&mut config, self.auth_context.as_ref());
        config
    }

    pub fn sync_account_connector(&mut self) -> bool {
        let identity = self
            .auth_context
            .mcp_account_connector()
            .and_then(|connector| connector.endpoint())
            .map(|endpoint| endpoint.identity);
        if identity == self.account.identity {
            return false;
        }
        let mut config = self.config.clone();
        config.servers.remove(SERVER);
        if let Some(switch) = self.account.switch.clone() {
            config.servers.insert(SERVER.to_owned(), switch);
        }
        self.config = self.overlay_account(config);
        self.config_hash = crate::mcp::hash_mcp_config(&self.config);
        self.drop_connection_for_auth_change(SERVER);
        self.supervised_dead.remove(SERVER);
        self.supervised_parked.remove(SERVER);
        self.advance_catalog();
        true
    }
}

#[must_use]
pub fn effective_config(
    mut config: McpConfig,
    global: &McpConfig,
    context: &dyn AuthContext,
) -> McpConfig {
    config.servers.remove(SERVER);
    if let Some(switch) = global.servers.get(SERVER) {
        config.servers.insert(SERVER.to_owned(), switch.clone());
    }
    AccountOverlay::apply(&mut config, context);
    config
}

#[must_use]
pub fn switched_on(global_config: &Path) -> bool {
    crate::mcp::load_config(global_config)
        .ok()
        .and_then(|config| config.servers.get(SERVER).map(McpServerConfig::is_enabled))
        .unwrap_or(true)
}

pub fn set_switch(config: &mut McpConfig, on: bool) {
    let narrowed = config
        .servers
        .get(SERVER)
        .is_some_and(|held| !held.enabled_tools.is_empty() || !held.disabled_tools.is_empty());
    if on && !narrowed {
        config.servers.remove(SERVER);
        return;
    }
    let server = config.servers.entry(SERVER.to_owned()).or_insert_with(|| {
        serde_json::from_value(json!({})).expect("an empty server entry is valid")
    });
    server.enabled = on;
    server.disabled = !on;
}

pub(in crate::mcp) fn refuse_new_entry(name: &str, server: &McpServerConfig) -> Result<()> {
    if name == SERVER && (server.url.is_some() || server.command.is_some()) {
        return Err(AccountConnectorError::misconfigured().into());
    }
    Ok(())
}

pub(in crate::mcp) fn refuse_removal(name: &str) -> Result<()> {
    if name == SERVER {
        return Err(AccountConnectorError::misconfigured().into());
    }
    Ok(())
}
