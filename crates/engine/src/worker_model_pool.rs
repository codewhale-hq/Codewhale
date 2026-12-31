use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Read as _};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use codewhale_config::catalog::CatalogStatus;
use codewhale_runtime::config::{Config, ProviderIdentity};
use codewhale_util::files::WorkspaceFile;
use serde::{Deserialize, Serialize};

use crate::model_inventory::{ExactRouteInventory, ExactRouteModel, InventoryEvidence};
use crate::provider_readiness::{ProviderReadinessSnapshot, ResolvedProviderReadiness};

const MAX_MODELS: usize = 512;
const MAX_POOL_BYTES: u64 = 512 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkerPoolMode {
    All,
    Selected,
    None,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkerPoolView {
    pub mode: WorkerPoolMode,
    pub models: BTreeSet<String>,
    pub revision: u64,
    pub needs_reselection: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetWorkerPool {
    pub mode: WorkerPoolMode,
    #[serde(default)]
    pub models: BTreeSet<String>,
    pub expected_revision: u64,
    pub binding_id: String,
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum WorkerPoolConflict {
    #[error("Worker model pool changed; reload before applying")]
    Revision,
    #[error("Provider binding changed; refresh before applying")]
    Binding,
    #[error("Provider inventory changed; refresh before applying")]
    Inventory,
}

#[derive(Debug, Serialize, Deserialize)]
struct StoredPool {
    mode: WorkerPoolMode,
    models: BTreeSet<String>,
    revision: u64,
    connection: String,
    #[serde(default)]
    verified_chat_models: BTreeSet<String>,
}

struct PoolFiles {
    home: PathBuf,
    slot: PathBuf,
    scope: String,
}

impl PoolFiles {
    fn for_connection(config: &Config, identity: &ProviderIdentity) -> Result<Self> {
        config
            .verify_provider_identity(identity)
            .map_err(anyhow::Error::msg)?;
        let home = codewhale_paths::codewhale_home()?.context("Codewhale home is unavailable")?;
        let scope = serde_json::to_string(&(
            config.account_profile.as_deref(),
            identity.persisted_kind(),
            identity.persisted_id(),
            identity.key.as_str(),
        ))?;
        let slot = Path::new("worker-model-pool").join(format!(
            "{}.json",
            codewhale_runtime::hashing::sha256_hex(scope.as_bytes())
        ));
        Ok(Self { home, slot, scope })
    }

    fn read(&self) -> Result<Option<StoredPool>> {
        let file = WorkspaceFile::open_resolved_root(&self.home, &self.slot, false)
            .and_then(|file| file.open_file_shared());
        let file = match file {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        let mut data = Vec::new();
        file.take(MAX_POOL_BYTES + 1).read_to_end(&mut data)?;
        ensure!(
            data.len() as u64 <= MAX_POOL_BYTES,
            "Worker model pool is too large"
        );
        Ok(Some(serde_json::from_slice(&data)?))
    }

    fn credential(
        &self,
        config: &Config,
        identity: &ProviderIdentity,
        create: bool,
    ) -> Result<String> {
        let credential = config
            .readonly_health_credential_generation(identity)
            .context("The current connection identity cannot be proved")?;
        let key = crate::session_manager::SessionManager::exec_route_binding_key(
            &self.home.join("worker-model-pool"),
            create,
        )?;
        let provider = config.provider_config_for(identity);
        let global_headers: BTreeMap<_, _> = config.http_headers.iter().flatten().collect();
        let provider_headers: BTreeMap<_, _> = provider
            .and_then(|entry| entry.http_headers.as_ref())
            .into_iter()
            .flatten()
            .collect();
        let connection = serde_json::to_string(&(
            &self.scope,
            global_headers,
            provider_headers,
            provider.and_then(|entry| entry.path_suffix.as_deref()),
        ))?;
        Ok(credential.seal_for_worker_pool(&key, &connection))
    }

    fn view(
        &self,
        config: &Config,
        identity: &ProviderIdentity,
        stored: StoredPool,
    ) -> WorkerPoolView {
        let needs_reselection = stored.mode != WorkerPoolMode::None
            && self.credential(config, identity, false).ok().as_deref()
                != Some(stored.connection.as_str());
        WorkerPoolView {
            mode: stored.mode,
            models: stored.models,
            revision: stored.revision,
            needs_reselection,
        }
    }
}

pub(crate) fn can_bind_queue(config: &Config, identity: &ProviderIdentity) -> bool {
    config
        .readonly_health_credential_generation(identity)
        .is_some()
        || crate::provider_catalog_live::connection_scope(config, identity)
            .is_ok_and(|(_, _, account_bound)| account_bound)
}

pub(crate) fn queued_connection(
    config: &Config,
    identity: &ProviderIdentity,
    create: bool,
) -> Result<String> {
    if config
        .readonly_health_credential_generation(identity)
        .is_none()
    {
        let (binding, _, account_bound) =
            crate::provider_catalog_live::connection_scope(config, identity)
                .map_err(anyhow::Error::msg)?;
        ensure!(
            account_bound,
            "Cannot verify this connection across restarts. Choose a provider with a verifiable account or API key."
        );
        return Ok(format!("account:{binding}"));
    }
    let files = PoolFiles::for_connection(config, identity)?;
    if create {
        WorkspaceFile::open_resolved_root(&files.home, &files.slot, true)?;
    }
    files.credential(config, identity, create)
}

pub fn read(config: &Config, identity: &ProviderIdentity) -> Result<Option<WorkerPoolView>> {
    let files = PoolFiles::for_connection(config, identity)?;
    Ok(files
        .read()?
        .map(|stored| files.view(config, identity, stored)))
}

pub(crate) fn eligible(
    row: &ExactRouteModel,
    inventory: &ExactRouteInventory,
    verified_chat: bool,
) -> bool {
    let evidence = (matches!(inventory.status, CatalogStatus::Fresh)
        && row.evidence == InventoryEvidence::Advertised)
        || (!inventory.discovery_supported
            && row.evidence == InventoryEvidence::ConfiguredUnverified);
    evidence
        && row
            .model_type
            .as_deref()
            .map_or(verified_chat, |kind| kind == "chat")
        && row.tools_supported == Some(true)
        && matches!(
            row.readiness,
            ResolvedProviderReadiness::Ready
                | ResolvedProviderReadiness::SavedUnchecked
                | ResolvedProviderReadiness::ConnectionCheckedModelUnchecked
                | ResolvedProviderReadiness::LocalUnchecked
                | ResolvedProviderReadiness::NoAuthUnchecked
                | ResolvedProviderReadiness::ImportedTokenUnchecked
        )
}

pub fn update(
    config: &Config,
    identity: &ProviderIdentity,
    update: SetWorkerPool,
    health: &ProviderReadinessSnapshot,
) -> Result<WorkerPoolView> {
    ensure!(
        update.models.len() <= MAX_MODELS,
        "Too many selected worker models"
    );
    ensure!(
        (update.mode == WorkerPoolMode::Selected) != update.models.is_empty(),
        "Only Selected mode accepts model IDs, and it requires at least one model"
    );
    ensure!(
        update
            .models
            .iter()
            .all(|model| codewhale_runtime::catalog_cache::valid_catalog_model_id(model)),
        "Invalid worker model ID"
    );
    let files = PoolFiles::for_connection(config, identity)?;
    let file = WorkspaceFile::open_resolved_root(&files.home, &files.slot, true)?;
    let lock_name = format!(
        "{}.lock",
        files
            .slot
            .file_name()
            .expect("pool slot name")
            .to_string_lossy()
    );
    let lock_file = file.sibling(&lock_name)?;
    let mut lock = fd_lock::RwLock::new(lock_file.open_update(true, false)?);
    let _write = lock.write()?;
    let revision = files.read()?.map_or(0, |current| current.revision);
    ensure!(
        update.expected_revision == revision,
        WorkerPoolConflict::Revision
    );
    let (binding, _) = crate::provider_catalog_live::inventory_scope(config, identity)
        .map_err(anyhow::Error::msg)?;
    ensure!(binding == update.binding_id, WorkerPoolConflict::Binding);
    let (connection, verified_chat_models) = if update.mode == WorkerPoolMode::None {
        (String::new(), BTreeSet::new())
    } else {
        let inventory =
            crate::model_inventory::exact_route_inventory(config, identity, health, &[])
                .map_err(anyhow::Error::msg)?;
        ensure!(
            update.models.iter().all(|model| inventory
                .models
                .iter()
                .any(|row| &row.model == model && eligible(row, &inventory, false))),
            "A selected model does not have current chat and tool support"
        );
        let verified_chat_models = inventory
            .models
            .iter()
            .filter(|row| eligible(row, &inventory, false))
            .filter(|row| row.readiness == ResolvedProviderReadiness::Ready)
            .filter(|row| codewhale_runtime::catalog_cache::valid_catalog_model_id(&row.model))
            .filter(|row| update.mode == WorkerPoolMode::All || update.models.contains(&row.model))
            .take(MAX_MODELS)
            .map(|row| row.model.clone())
            .collect();
        let connection = files.credential(config, identity, true)?;
        let (current_binding, _) = crate::provider_catalog_live::inventory_scope(config, identity)
            .map_err(anyhow::Error::msg)?;
        ensure!(
            binding == current_binding && inventory.is_current(config, identity),
            WorkerPoolConflict::Inventory
        );
        (connection, verified_chat_models)
    };
    let stored = StoredPool {
        mode: update.mode,
        models: update.models,
        revision: revision
            .checked_add(1)
            .context("Worker model pool revision exhausted")?,
        connection,
        verified_chat_models,
    };
    let encoded = serde_json::to_vec(&stored)?;
    ensure!(
        encoded.len() as u64 <= MAX_POOL_BYTES,
        "Worker model pool is too large"
    );
    file.replace(&encoded)?;
    Ok(files.view(config, identity, stored))
}

pub fn requires_inventory(config: &Config, identity: &ProviderIdentity) -> Result<bool> {
    let base = config.base_url_for_route(identity);
    Ok(read(config, identity)?.is_some_and(|pool| {
        pool.mode != WorkerPoolMode::None
            && !crate::client::model_listing_unavailable(identity.provider, &base)
            && !crate::provider_lake::live_catalog_unavailable(config, identity)
            && !matches!(
                crate::provider_catalog_live::status_for_route(
                    identity.provider,
                    identity.key.as_str(),
                    &base
                ),
                CatalogStatus::Failed {
                    reason: codewhale_config::catalog::CatalogRefreshError::NotFound
                }
            )
    }))
}

pub fn require_worker(
    config: &Config,
    identity: &ProviderIdentity,
    wire_model: &str,
) -> Result<()> {
    require_worker_with_health(config, identity, wire_model, &Default::default())
}

pub(crate) fn require_worker_with_health(
    config: &Config,
    identity: &ProviderIdentity,
    wire_model: &str,
    health: &ProviderReadinessSnapshot,
) -> Result<()> {
    admit_worker_with_health(config, identity, wire_model, health).map(|_| ())
}

pub(crate) fn admit_worker_with_health(
    config: &Config,
    identity: &ProviderIdentity,
    wire_model: &str,
    health: &ProviderReadinessSnapshot,
) -> Result<Option<WorkerPoolView>> {
    let files = PoolFiles::for_connection(config, identity)?;
    let Some(stored) = files.read()? else {
        return Ok(None);
    };
    let verified_chat = stored.verified_chat_models.contains(wire_model);
    let pool = files.view(config, identity, stored);
    if pool.mode == WorkerPoolMode::None
        || (pool.mode == WorkerPoolMode::Selected && !pool.models.contains(wire_model))
    {
        bail!(
            "This model is outside the selected worker pool for {}",
            identity.key
        );
    }
    ensure!(
        !pool.needs_reselection,
        "The worker pool connection changed; reselect its models"
    );
    let inventory = crate::model_inventory::exact_route_inventory(
        config,
        identity,
        health,
        &[wire_model.to_owned()],
    )
    .map_err(anyhow::Error::msg)?;
    ensure!(
        inventory
            .models
            .iter()
            .any(|row| row.model == wire_model && eligible(row, &inventory, verified_chat))
            && inventory.is_current(config, identity),
        "This worker route lacks current chat and tool evidence"
    );
    Ok(Some(pool))
}

#[cfg(test)]
mod tests {
    use super::*;
    use codewhale_config::catalog::{
        CatalogOffering, ProviderCatalogDelta, base_url_fingerprint, now_unix,
    };

    #[test]
    fn pool_cas_and_exact_credentials_do_not_cross_named_connections() {
        let _home = crate::test_support::SealedHome::new();
        let _catalog = crate::provider_lake::lock_live_snapshot();
        crate::provider_catalog_live::reset_cache_for_test();
        let mut config: Config = toml::from_str(
            r#"
            [providers.primary]
            kind = "openai-compatible"
            base_url = "http://127.0.0.1:18091/v1"
            api_key = "fixture-primary-key"
            [providers.secondary]
            kind = "openai-compatible"
            base_url = "http://127.0.0.1:18091/v1"
            api_key = "fixture-secondary-key"
            "#,
        )
        .unwrap();
        let primary = config.resolve_provider_pin_identity("primary").unwrap();
        let secondary = config.resolve_provider_pin_identity("secondary").unwrap();
        let (binding, _) =
            crate::provider_catalog_live::inventory_scope(&config, &primary).unwrap();
        let base = config.base_url_for_route(&primary);
        let fingerprint = base_url_fingerprint(&base);
        let ticket = crate::provider_catalog_live::begin_refresh_for_identity(
            primary.provider,
            primary.key.as_str(),
            &base,
        );
        crate::provider_catalog_live::record_success_if_current(
            &ticket,
            ProviderCatalogDelta {
                provider: primary.key.to_string(),
                base_url_fingerprint: fingerprint,
                fetched_at: now_unix(),
                offerings: vec![CatalogOffering {
                    provider: primary.key.to_string(),
                    wire_model_id: "same-model".into(),
                    endpoint_key: "chat".into(),
                    tool_call: Some(true),
                    model_type: Some("chat".into()),
                    ..Default::default()
                }],
            },
        )
        .unwrap();
        let write = |expected_revision| SetWorkerPool {
            mode: WorkerPoolMode::Selected,
            models: BTreeSet::from(["same-model".to_string()]),
            expected_revision,
            binding_id: binding.clone(),
        };
        let selected = update(&config, &primary, write(0), &Default::default()).unwrap();
        assert_eq!(selected.revision, 1);
        assert!(!selected.needs_reselection);
        assert_eq!(
            update(&config, &primary, write(0), &Default::default())
                .unwrap_err()
                .downcast_ref::<WorkerPoolConflict>(),
            Some(&WorkerPoolConflict::Revision)
        );
        let mut stale_binding = write(1);
        stale_binding.binding_id.push('x');
        assert_eq!(
            update(&config, &primary, stale_binding, &Default::default())
                .unwrap_err()
                .downcast_ref::<WorkerPoolConflict>(),
            Some(&WorkerPoolConflict::Binding)
        );
        assert!(read(&config, &secondary).unwrap().is_none());
        assert!(require_worker(&config, &primary, "same-model").is_ok());
        assert!(require_worker(&config, &primary, "different-model").is_err());
        let stored = PoolFiles::for_connection(&config, &primary)
            .unwrap()
            .read()
            .unwrap()
            .unwrap();
        assert!(stored.verified_chat_models.is_empty());
        let mut checked = ProviderReadinessSnapshot::default();
        checked.record_models_probe_success(
            &config,
            &primary,
            "same-model",
            config
                .readonly_health_credential_generation(&primary)
                .unwrap(),
        );
        assert!(require_worker_with_health(&config, &primary, "same-model", &checked).is_ok());
        let mut refused = ProviderReadinessSnapshot::default();
        refused.record_failure_message(
            &config,
            &primary,
            "same-model",
            codewhale_error_taxonomy::ErrorCategory::Authentication,
            "fixture credential refused",
        );
        assert!(require_worker_with_health(&config, &primary, "same-model", &refused).is_err());
        let mut header_rotation = config.clone();
        header_rotation
            .provider_config_for_mut(&primary)
            .unwrap()
            .http_headers = Some(std::collections::HashMap::from([(
            "x-account".into(),
            "other-account".into(),
        )]));
        assert!(
            read(&header_rotation, &primary)
                .unwrap()
                .unwrap()
                .needs_reselection
        );
        config.provider_config_for_mut(&primary).unwrap().api_key =
            Some("fixture-rotated-key".into());
        assert!(read(&config, &primary).unwrap().unwrap().needs_reselection);
        assert!(require_worker(&config, &primary, "same-model").is_err());
        let (binding_id, _) =
            crate::provider_catalog_live::inventory_scope(&config, &primary).unwrap();
        let disabled = update(
            &config,
            &primary,
            SetWorkerPool {
                mode: WorkerPoolMode::None,
                models: BTreeSet::new(),
                expected_revision: 1,
                binding_id,
            },
            &Default::default(),
        )
        .unwrap();
        assert_eq!(disabled.revision, 2);
        assert!(require_worker(&config, &primary, "same-model").is_err());
        crate::provider_catalog_live::reset_cache_for_test();
    }

    #[test]
    fn pool_with_maximum_length_ids_and_chat_evidence_is_readable() {
        let _home = crate::test_support::SealedHome::new();
        let config = Config::default();
        let identity = config.active_provider_identity().unwrap();
        let files = PoolFiles::for_connection(&config, &identity).unwrap();
        let models: BTreeSet<_> = (0..MAX_MODELS)
            .map(|index| format!("{index:03}{}", "a".repeat(253)))
            .collect();
        assert!(
            models
                .iter()
                .all(|id| codewhale_runtime::catalog_cache::valid_catalog_model_id(id))
        );
        let stored = StoredPool {
            mode: WorkerPoolMode::Selected,
            verified_chat_models: models.clone(),
            models,
            revision: 1,
            connection: "fixture".to_string(),
        };
        let encoded = serde_json::to_vec(&stored).unwrap();
        let file = WorkspaceFile::open_resolved_root(&files.home, &files.slot, true).unwrap();
        file.replace(&encoded).unwrap();
        let restored = files.read().unwrap().unwrap();
        assert_eq!(restored.models, stored.models);
        assert_eq!(restored.verified_chat_models, stored.verified_chat_models);
    }
}
