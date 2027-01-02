use crate::mcp::{SharedRuntimeMcpServers, project_authority};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};

use codewhale_account_cli::connectors::{AccountConnectors, ConnectorCustody, ConnectorSource};
use codewhale_runtime::config::Config;
use codewhale_runtime::credentials::AuthContext;
use codewhale_runtime::credentials::context::{
    McpAccountConnector, McpAccountEndpoint, McpAccountSource, McpAccountStatus,
};
use parking_lot::{Mutex, RwLock};
use reqwest::header::HeaderValue;

use super::failure::AccountConnectorError;
use super::grant::{AccountGrants, HeldGrant};
use crate::mcp::McpPool;

#[derive(Clone, PartialEq, Eq)]
struct Choice {
    profile: Option<String>,
    global: PathBuf,
    workspace: PathBuf,
    sessions: bool,
    closed: bool,
}

impl Choice {
    fn of(config: &Config, workspace: &Path) -> Self {
        Self {
            profile: config.account_profile.clone(),
            global: config.mcp_config_path(),
            workspace: workspace.to_path_buf(),
            sessions: !config.session_provider_keys_only,
            closed: config.runtime_chat_isolated,
        }
    }
}

enum Selection {
    Fixed(Choice),
    Runtime(Weak<RwLock<Config>>, PathBuf, SharedRuntimeMcpServers),
    #[cfg(test)]
    Fixture(Choice),
}

impl Selection {
    fn choice(&self) -> Option<Choice> {
        match self {
            Self::Fixed(choice) => Some(choice.clone()),
            Self::Runtime(config, workspace, dynamic) => {
                if dynamic.read().contains_key(super::SERVER) {
                    return None;
                }
                Some(Choice::of(&config.upgrade()?.read_recursive(), workspace))
            }
            #[cfg(test)]
            Self::Fixture(choice) => Some(choice.clone()),
        }
        .filter(|choice| !choice.closed)
    }
}

enum Origin {
    Granted(Arc<HeldGrant>),
    Account(Box<(AccountConnectors, ConnectorSource)>),
}

struct Resolved {
    endpoint: McpAccountEndpoint,
    origin: Origin,
}

struct Binding {
    endpoint: McpAccountEndpoint,
    generation: u64,
    custody: ConnectorCustody,
    always: RwLock<HashSet<String>>,
}

fn granted_endpoint(grant: &HeldGrant) -> McpAccountEndpoint {
    McpAccountEndpoint {
        enabled_tools: Vec::new(),
        disabled_tools: Vec::new(),
        url: grant.url.clone(),
        source: McpAccountSource::Granted,
        identity: codewhale_runtime::hashing::sha256_hex(format!(
            "codewhale-granted-connectors-v2\0{}\0{}\0{}",
            grant.url, grant.receipt.revision, grant.issuance
        )),
    }
}

pub struct AccountConnector {
    selection: Selection,
    grants: AccountGrants,
    slot: RwLock<Option<Arc<Binding>>>,
    revoked: RwLock<Option<String>>,
    #[cfg(test)]
    any_origin: bool,
}

impl AccountConnector {
    fn new(selection: Selection, grants: AccountGrants) -> Self {
        Self {
            selection,
            grants,
            slot: RwLock::default(),
            revoked: RwLock::default(),
            #[cfg(test)]
            any_origin: false,
        }
    }

    pub fn for_runtime(
        config: &Arc<RwLock<Config>>,
        grants: AccountGrants,
        workspace: &Path,
        dynamic: SharedRuntimeMcpServers,
    ) -> Self {
        Self::new(
            Selection::Runtime(Arc::downgrade(config), workspace.to_path_buf(), dynamic),
            grants,
        )
    }

    #[cfg(test)]
    pub(super) fn reading_any_origin(mut self) -> Self {
        self.any_origin = true;
        self
    }

    pub(crate) fn pause(&self) {
        self.slot.write().take();
    }

    pub fn clear(&self) {
        if let Some(binding) = self.slot.write().take() {
            self.remember_revocation(&binding);
        }
    }

    fn remember_revocation(&self, binding: &Binding) {
        if binding.endpoint.source == McpAccountSource::Device {
            *self.revoked.write() = Some(binding.endpoint.identity.clone());
        }
    }

    fn resolve(&self) -> Result<Option<Resolved>, String> {
        let Some(choice) = self.selection.choice() else {
            return Ok(None);
        };
        #[cfg(test)]
        let fixture = matches!(self.selection, Selection::Fixture(_))
            && crate::profile_constitution::account_api_base_is_loopback();
        #[cfg(not(test))]
        let fixture = false;
        let grant = self.grants.live();
        if grant.is_none()
            && (!choice.sessions || !(fixture || project_authority::opted_in()) || !self.may_read())
        {
            return Ok(None);
        }
        if !super::switched_on(&choice.global) {
            self.pause();
            return Ok(None);
        }
        if let Some(grant) = grant {
            return Ok(Some(Resolved {
                endpoint: granted_endpoint(&grant),
                origin: Origin::Granted(grant),
            }));
        }
        let api_base = crate::profile_constitution::runtime_account_api_base();
        let accounts = AccountConnectors::open(choice.profile.as_deref(), Some(&api_base))
            .map_err(|error| error.to_string())?;
        let Some(source) = accounts.source().map_err(|error| error.to_string())? else {
            return Ok(None);
        };
        let (identity, enabled_tools, disabled_tools) = if fixture {
            (source.identity(), Vec::new(), Vec::new())
        } else {
            if !matches!(source, ConnectorSource::Device(_)) {
                return Ok(None);
            }
            let Some((receipt, enabled, disabled)) = project_authority::device_receipt(
                &choice.workspace,
                &choice.global,
                &source.identity(),
            ) else {
                return Ok(None);
            };
            if self.revoked.read().as_ref() == Some(&receipt) {
                return Ok(None);
            }
            (receipt, enabled, disabled)
        };
        Ok(Some(Resolved {
            endpoint: McpAccountEndpoint {
                url: source.url(),
                source: match source {
                    ConnectorSource::Session(_) => McpAccountSource::Session,
                    ConnectorSource::Device(_) => McpAccountSource::Device,
                },
                identity,
                enabled_tools,
                disabled_tools,
            },
            origin: Origin::Account(Box::new((accounts, source))),
        }))
    }

    #[cfg(not(any(test, feature = "test-support")))]
    fn may_read(&self) -> bool {
        true
    }

    #[cfg(any(test, feature = "test-support"))]
    fn may_read(&self) -> bool {
        #[cfg(test)]
        if self.any_origin {
            return true;
        }
        crate::profile_constitution::account_api_base_is_loopback()
    }

    fn active(&self, generation: u64) -> Option<Arc<Binding>> {
        self.slot
            .read()
            .as_ref()
            .filter(|binding| binding.generation == generation)
            .cloned()
    }

    fn unbind(&self, generation: u64) -> Option<Arc<Binding>> {
        let mut slot = self.slot.write();
        if slot
            .as_ref()
            .is_some_and(|binding| binding.generation == generation)
        {
            let removed = slot.take();
            if let Some(binding) = &removed {
                self.remember_revocation(binding);
            }
            removed
        } else {
            None
        }
    }
}

impl McpAccountConnector for AccountConnector {
    fn endpoint(&self) -> Option<McpAccountEndpoint> {
        self.resolve().ok().flatten().map(|now| now.endpoint)
    }

    fn status(&self) -> McpAccountStatus {
        match self.resolve() {
            Ok(Some(resolved)) => {
                let receipt = match &resolved.origin {
                    Origin::Granted(grant) => Some(grant.receipt.clone()),
                    Origin::Account(..) => None,
                };
                McpAccountStatus {
                    problem: self.grants.trouble(Some(&resolved.endpoint.identity)),
                    revision: receipt.as_ref().map(|receipt| receipt.revision.clone()),
                    expires_at: receipt.map(|receipt| receipt.expires_at),
                    endpoint: Some(resolved.endpoint),
                }
            }
            Ok(None) => McpAccountStatus::default(),
            Err(problem) => McpAccountStatus {
                problem: Some(problem),
                ..Default::default()
            },
        }
    }

    fn bind(&self, url: &str) -> Option<u64> {
        static NEXT: AtomicU64 = AtomicU64::new(1 << 63);
        let resolved = self.resolve().ok().flatten()?;
        if resolved.endpoint.url != url {
            return None;
        }
        let mut slot = self.slot.write();
        if resolved.endpoint.source == McpAccountSource::Device
            && self.revoked.read().as_ref() == Some(&resolved.endpoint.identity)
        {
            return None;
        }
        if let Some(binding) = slot.as_ref()
            && binding.endpoint == resolved.endpoint
        {
            return Some(binding.generation);
        }
        if let Some(binding) = slot.as_ref() {
            self.remember_revocation(binding);
        }
        let generation = NEXT.fetch_add(1, Ordering::Relaxed);
        *slot = Some(Arc::new(Binding {
            endpoint: resolved.endpoint,
            generation,
            custody: ConnectorCustody::default(),
            always: RwLock::default(),
        }));
        Some(generation)
    }

    fn bound(&self) -> Option<(u64, McpAccountEndpoint)> {
        self.slot
            .read()
            .as_ref()
            .map(|binding| (binding.generation, binding.endpoint.clone()))
    }

    fn authorization(
        &self,
        generation: u64,
        target: &str,
        rejected: Option<&HeaderValue>,
    ) -> anyhow::Result<HeaderValue> {
        let changed = AccountConnectorError::changed;
        let binding = self
            .active(generation)
            .filter(|binding| binding.endpoint.url == target)
            .ok_or_else(changed)?;
        let resolved = self
            .resolve()
            .ok()
            .flatten()
            .filter(|now| now.endpoint == binding.endpoint);
        let Some(resolved) = resolved else {
            self.unbind(generation);
            return Err(changed().into());
        };
        let token = match &resolved.origin {
            Origin::Granted(grant) if rejected.is_none() => grant.token.clone(),
            Origin::Granted(_) => return Err(AccountConnectorError::from_grant_refusal().into()),
            Origin::Account(account) => {
                let (accounts, source) = account.as_ref();
                let rejected = rejected
                    .and_then(|value| value.to_str().ok())
                    .and_then(|value| value.strip_prefix("Bearer "));
                accounts
                    .bearer(source, rejected, &binding.custody)
                    .map_err(|refusal| AccountConnectorError::from_refusal(&refusal))?
            }
        };
        if !self.current(generation) {
            return Err(changed().into());
        }
        let mut value = HeaderValue::from_str(&format!("Bearer {}", token.as_str()))
            .map_err(|_| AccountConnectorError::signed_out())?;
        value.set_sensitive(true);
        Ok(value)
    }

    fn current(&self, generation: u64) -> bool {
        let Some(binding) = self.active(generation) else {
            return false;
        };
        let current = self
            .resolve()
            .ok()
            .flatten()
            .is_some_and(|now| now.endpoint == binding.endpoint);
        if !current {
            self.unbind(generation);
        }
        current && self.active(generation).is_some()
    }

    fn revoke(&self, generation: u64) {
        if let Some(binding) = self.unbind(generation)
            && let Some(grant) = self.grants.live()
            && granted_endpoint(&grant) == binding.endpoint
        {
            self.grants.drop_held(&grant);
        }
    }

    fn observed(&self, generation: u64, problem: Option<&str>) {
        if let Some(binding) = self.active(generation) {
            self.grants.note(&binding.endpoint.identity, problem);
        }
    }

    fn always_allows(&self, generation: u64, tool: &str) -> bool {
        self.active(generation)
            .is_some_and(|binding| binding.always.read().contains(tool))
    }

    fn always_allow(&self, generation: u64, tool: &str) {
        if let Some(binding) = self.active(generation) {
            binding.always.write().insert(tool.to_owned());
        }
    }
}

struct AccountAuthContext {
    base: Arc<dyn AuthContext>,
    account: AccountConnector,
}

impl AuthContext for AccountAuthContext {
    fn env(&self, name: &str) -> Option<String> {
        self.base.env(name)
    }

    fn mcp_account_connector(&self) -> Option<&dyn McpAccountConnector> {
        Some(&self.account)
    }
}

impl crate::mcp::McpAuthContext {
    #[must_use]
    pub fn for_workspace(config: &Config, workspace: &Path) -> Self {
        Self(auth_context(config, workspace))
    }
}

impl McpPool {
    #[must_use]
    pub fn for_config(self, config: &Config) -> Self {
        let mut pool = self.with_backend(config.mcp_backend());
        pool.auth_context = auth_context(
            config,
            pool.workspace.as_deref().unwrap_or_else(|| Path::new("")),
        );
        pool.sync_account_connector();
        pool
    }
}

#[must_use]
pub fn auth_context(config: &Config, workspace: &Path) -> Arc<dyn AuthContext> {
    context_for(Choice::of(config, workspace))
}

#[cfg(test)]
pub(crate) fn fixture_context(config: &Config, workspace: &Path) -> Arc<dyn AuthContext> {
    Arc::new(AccountAuthContext {
        base: crate::mcp::process_mcp_auth_context(),
        account: AccountConnector::new(
            Selection::Fixture(Choice::of(config, workspace)),
            AccountGrants::default(),
        ),
    })
}

#[must_use]
pub fn profile_context(
    profile: Option<&str>,
    workspace: &Path,
    global: &Path,
) -> Arc<dyn AuthContext> {
    context_for(Choice {
        profile: profile.map(str::to_owned),
        global: global.to_path_buf(),
        workspace: workspace.to_path_buf(),
        sessions: true,
        closed: false,
    })
}

fn context_for(choice: Choice) -> Arc<dyn AuthContext> {
    type Known = Vec<(Choice, Arc<dyn AuthContext>)>;
    static CONTEXTS: Mutex<Known> = Mutex::new(Vec::new());
    let mut known = CONTEXTS.lock();
    if let Some((_, context)) = known.iter().find(|(held, _)| *held == choice) {
        return Arc::clone(context);
    }
    let context: Arc<dyn AuthContext> = Arc::new(AccountAuthContext {
        base: crate::mcp::process_mcp_auth_context(),
        account: AccountConnector::new(Selection::Fixed(choice.clone()), AccountGrants::default()),
    });
    known.push((choice, Arc::clone(&context)));
    context
}
