use crate::daemon_client::{
    HostOwnerProbe, OwnerConfigMismatch, OwnerVersionMismatch, PublicationChangedBeforeAttach,
    UnavailablePublication,
};
use anyhow::Result;
use codewhale_engine::runtime_threads::{RuntimeProcessOwnerLock, RuntimeStoreBinding};
use codewhale_localization::{MessageId, resolve_locale, tr};
#[cfg(unix)]
use codewhale_paths::daemon_socket::SocketPathInputs;
use codewhale_runtime::runtime_control::owner_work;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::time::Instant;

const OWNER_WAIT: Duration = Duration::from_secs(5);
const OWNER_POLL: Duration = Duration::from_millis(25);

pub(super) enum RuntimeHostAdmission {
    Attached(Box<crate::daemon_client::OwnerClient>),
    Bootstrap {
        lock: RuntimeProcessOwnerLock,
        binding: Option<RuntimeStoreBinding>,
        recovery: Option<Arc<UnavailablePublication>>,
    },
}

#[derive(Debug, thiserror::Error)]
#[error(
    "Runtime host admission deadline expired; the store lease at {} stayed held without a reachable owner endpoint, and no attachment was sent",
    .store.display()
)]
pub(super) struct NoReachableOwner {
    store: PathBuf,
}

#[cfg(unix)]
pub(crate) async fn alternate_owner_endpoints(
    selected: PathBuf,
    selected_store: PathBuf,
) -> Result<Vec<PathBuf>> {
    owner_work(move || {
        alternate_owner_endpoints_with(
            &selected,
            &selected_store,
            &SocketPathInputs::from_environment(None)?,
        )
    })
    .await
}

#[cfg(unix)]
pub(super) fn alternate_owner_endpoints_with(
    selected: &Path,
    selected_store: &Path,
    inputs: &SocketPathInputs,
) -> Result<Vec<PathBuf>> {
    let store = codewhale_engine::runtime_threads::checked_runtime_store_root(
        selected_store.to_path_buf(),
    )?;
    let default_home = inputs
        .user_home
        .as_ref()
        .map(|home| home.join(codewhale_paths::CODEWHALE_APP_DIR));
    let mut homes = vec![inputs.codewhale_home_override.clone()];
    match (inputs.codewhale_home_override.as_ref(), default_home) {
        (None, Some(default)) => homes.push(Some(default)),
        (Some(home), Some(default))
            if *home == default
                || home
                    .canonicalize()
                    .is_ok_and(|home| default.canonicalize().is_ok_and(|other| home == other)) =>
        {
            homes.push(None);
        }
        _ => {}
    }
    let mut endpoints = Vec::new();
    for codewhale_home_override in homes {
        for xdg_runtime_dir in [inputs.xdg_runtime_dir.clone(), None] {
            let variant = SocketPathInputs {
                explicit: None,
                codewhale_home_override: codewhale_home_override.clone(),
                xdg_runtime_dir,
                ..inputs.clone()
            };
            for root in [None, Some(store.as_path())] {
                if let Ok(endpoint) =
                    codewhale_paths::daemon_socket::store_selected_socket_path(root, &variant)
                    && endpoint != selected
                    && !endpoints.contains(&endpoint)
                {
                    endpoints.push(endpoint);
                }
            }
        }
    }
    Ok(endpoints)
}

/// Observe first, then hold the existing store lease through all recovery.
/// Only pre-write publication changes or lease contention can re-observe.
pub(super) async fn admit_runtime_host(
    config_path: Option<PathBuf>,
    selected_socket: Option<PathBuf>,
    selected_store: PathBuf,
    alternate_endpoints: Vec<PathBuf>,
) -> Result<RuntimeHostAdmission> {
    match admit(
        config_path,
        selected_socket,
        selected_store.clone(),
        alternate_endpoints,
    )
    .await
    {
        Ok(admission) => Ok(admission),
        Err(error) => Err(explain(error, &selected_store).await),
    }
}

async fn admit(
    config_path: Option<PathBuf>,
    selected_socket: Option<PathBuf>,
    selected_store: PathBuf,
    alternate_endpoints: Vec<PathBuf>,
) -> Result<RuntimeHostAdmission> {
    let deadline = Instant::now() + OWNER_WAIT;
    let mut mismatch: Option<OwnerConfigMismatch> = None;
    loop {
        if Instant::now() >= deadline {
            return Err(match mismatch {
                Some(mismatch) => mismatch.into(),
                None => NoReachableOwner {
                    store: selected_store,
                }
                .into(),
            });
        }
        let probe = match crate::daemon_client::probe_owner_for_host_startup(
            config_path.clone(),
            selected_socket.clone(),
            &selected_store,
        )
        .await
        {
            Err(error) if error.is::<PublicationChangedBeforeAttach>() => {
                tokio::time::sleep(OWNER_POLL).await;
                continue;
            }
            result => result?,
        };
        let (binding, recovery) = match probe {
            HostOwnerProbe::Attached(client) => return Ok(RuntimeHostAdmission::Attached(client)),
            HostOwnerProbe::Absent => (None, None),
            HostOwnerProbe::Unavailable(publication) => {
                let binding = super::validate_selected_owner_receipt(
                    publication.receipt().clone(),
                    selected_store.clone(),
                )
                .await?;
                (Some(binding), Some(publication))
            }
        };
        let store = selected_store.clone();
        let existing = binding.clone();
        let create = recovery.is_none();
        let lock = owner_work(move || {
            if let Some(binding) = existing.as_ref() {
                binding.validate_existing_store()?;
            }
            RuntimeProcessOwnerLock::try_acquire_for_host(&store, create)
        })
        .await?;
        let Some(lock) = lock else {
            let located = crate::daemon_client::locate_store_owners(
                config_path.clone(),
                selected_store.clone(),
                alternate_endpoints.clone(),
            )
            .await?;
            mismatch = located.mismatch;
            for owner in located.owners {
                match crate::daemon_client::probe_located_owner(owner).await {
                    Ok(HostOwnerProbe::Attached(client)) => {
                        return Ok(RuntimeHostAdmission::Attached(client));
                    }
                    Ok(HostOwnerProbe::Absent | HostOwnerProbe::Unavailable(_)) => {}
                    Err(error) if error.is::<PublicationChangedBeforeAttach>() => {}
                    Err(error) => return Err(error),
                }
            }
            tokio::time::sleep(OWNER_POLL).await;
            continue;
        };
        let store = selected_store.clone();
        let existing = binding.clone();
        let lock = owner_work(move || {
            lock.validate_at_root(&store)?;
            if let Some(binding) = existing.as_ref() {
                binding.validate_existing_store()?;
            }
            Ok(lock)
        })
        .await?;
        let current = match recovery.as_ref() {
            Some(publication) => publication.revalidate().await?,
            None => {
                crate::daemon_client::publication_is_absent(
                    config_path.clone(),
                    selected_socket.clone(),
                )
                .await?
            }
        };
        if !current {
            drop(lock);
            tokio::time::sleep(OWNER_POLL).await;
            continue;
        }
        return Ok(RuntimeHostAdmission::Bootstrap {
            lock,
            binding,
            recovery,
        });
    }
}

async fn explain(error: anyhow::Error, store: &Path) -> anyhow::Error {
    let unanswered = error
        .chain()
        .any(|cause| cause.is::<tokio::time::error::Elapsed>());
    let (id, running) = if let Some(skew) = error.downcast_ref::<OwnerVersionMismatch>() {
        (MessageId::RuntimeHostVersionMismatch, skew.running.clone())
    } else if error.is::<OwnerConfigMismatch>() {
        (MessageId::RuntimeHostConfigMismatch, String::new())
    } else if error.is::<NoReachableOwner>() {
        (MessageId::RuntimeHostNoReachableOwner, String::new())
    } else if unanswered {
        (MessageId::RuntimeHostUnanswered, String::new())
    } else {
        return error;
    };
    let locale = owner_work(|| codewhale_runtime::settings::Settings::load_read_only())
        .await
        .map_or_else(
            |_| resolve_locale("auto"),
            |settings| resolve_locale(&settings.locale),
        );
    let message = tr(locale, id)
        .replace("{store}", &store.display().to_string())
        .replace("{running}", &running)
        .replace("{version}", env!("CARGO_PKG_VERSION"));
    error.context(message)
}
