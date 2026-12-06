use super::*;
use codewhale_config::private_directory::PrivateDirectory;
use codewhale_runtime::hashing::sha256_hex;
use std::sync::Arc;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::runtime_api) struct Recycle {
    workspace: Option<PathBuf>,
}

#[derive(Serialize, Deserialize)]
struct HomeAction {
    key: String,
    store: String,
    prior_home: Option<String>,
    instance: Option<uuid::Uuid>,
    request: CreateThreadRequest,
}

#[derive(Serialize, Deserialize)]
struct HomeReceipt {
    workspace: PathBuf,
    home_thread_id: String,
    instance: Option<uuid::Uuid>,
    unavailable: bool,
}

struct Journal {
    dir: PrivateDirectory,
    _lock: std::fs::File,
}

impl Journal {
    fn open(id: &str) -> anyhow::Result<Self> {
        anyhow::ensure!(
            id == "default" || saved_whales::valid_id(id),
            "Invalid whale ID"
        );
        let whale = codewhale_config::codewhale_home()?.join("whales").join(id);
        PrivateDirectory::admit(&whale)?;
        let dir = PrivateDirectory::admit(&whale.join("home-operations"))?;
        let lock = dir.open_internal_file("lock")?;
        anyhow::ensure!(
            codewhale_util::lock::try_lock_file_exclusive(&lock)?,
            "Whale home operation in progress. Retry the same action."
        );
        anyhow::ensure!(dir.is_at_selected_path()?, "Whale home directory changed");
        Ok(Self { dir, _lock: lock })
    }

    fn read<T: serde::de::DeserializeOwned>(&self, name: &str) -> anyhow::Result<Option<T>> {
        self.dir
            .read_private_receipt(name, 2 * 1024 * 1024)?
            .map(|(bytes, _)| serde_json::from_slice(&bytes).map_err(Into::into))
            .transpose()
    }

    fn write(&self, name: &str, value: &impl Serialize) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.dir.is_at_selected_path()?,
            "Whale home directory changed"
        );
        self.dir
            .write_owned_file(name, &serde_json::to_vec(value)?, true)
    }
}

pub(super) fn with_home_edit<T>(
    id: &str,
    edit: impl FnOnce() -> anyhow::Result<T>,
) -> anyhow::Result<T> {
    let journal = Journal::open(id)?;
    anyhow::ensure!(
        journal.read::<HomeAction>("pending")?.is_none(),
        "Finish the pending recycle action before changing the home"
    );
    edit()
}

fn prepare(
    id: &str,
    store: &str,
    key: &str,
    workspace: PathBuf,
    default_posture: &str,
) -> anyhow::Result<HomeAction> {
    let mut request = CreateThreadRequest {
        workspace: Some(workspace),
        whale_id: Some(id.to_owned()),
        operation_key: Some(format!("whale-home-{key}")),
        permission_posture: Some(default_posture.to_owned()),
        ..Default::default()
    };
    let (prior_home, instance) = if id == "default" {
        let soul = codewhale_engine::whale_soul::load()?;
        anyhow::ensure!(soul.writable, "The account owns this whale");
        if !soul.text.is_empty() {
            request.system_prompt = Some(soul.text);
        }
        (None, None)
    } else {
        let whale = saved_whales::get(id)?;
        request.system_prompt = whale.soul;
        if let Some(posture) = whale.settings.permission_posture {
            request.permission_posture = Some(posture);
        }
        request.child_posture = whale.settings.child_posture;
        if let Some(agent_id) = whale.settings.external_agent_id {
            request.executor = Some(CreateThreadExecutor {
                kind: "acp".into(),
                agent_id,
                transport: whale.settings.external_agent_transport,
                config: CreateThreadExecutorConfig {
                    model: whale.model,
                    ..Default::default()
                },
                ..Default::default()
            });
        } else {
            request.model = whale.model;
            request.model_provider_id = whale.model_provider_id;
        }
        (whale.settings.home_thread_id, whale.settings.instance_id)
    };
    if let Some(child) = request.child_posture.as_deref() {
        let parse = |value| {
            codewhale_runtime::runtime_policy::RuntimePolicyProjection::from_request(
                "agent", value, None,
            )
        };
        let parent = parse(request.permission_posture.as_deref())?.permission;
        let effective = parse(Some(child))?.permission.capped_at(parent);
        request.child_posture =
            Some(codewhale_runtime::runtime_policy::approval_wire(effective).into());
    }
    Ok(HomeAction {
        store: store.to_owned(),
        key: key.to_owned(),
        prior_home,
        instance,
        request,
    })
}

fn finish(
    journal: &Journal,
    action: &HomeAction,
    home: &str,
    thread: Option<&ThreadRecord>,
) -> anyhow::Result<bool> {
    let id = action
        .request
        .whale_id
        .as_deref()
        .context("Missing whale identity")?;
    let workspace = action
        .request
        .workspace
        .as_ref()
        .context("Missing whale workspace")?;
    if let Some(thread) = thread {
        anyhow::ensure!(
            thread.id == home
                && thread.whale_id.as_deref() == Some(id)
                && &thread.workspace == workspace,
            "Whale home identity changed"
        );
    }
    let mut unavailable = thread.is_none_or(|thread| thread.archived);
    if id != "default" {
        match saved_whales::get(id) {
            Ok(whale) => {
                let already_linked = whale.settings.home_thread_id.as_deref() == Some(home);
                unavailable |= whale.settings.instance_id != action.instance
                    || (!already_linked && whale.settings.home_thread_id != action.prior_home);
                if !unavailable && !already_linked {
                    saved_whales::save(
                        id,
                        Map::from_iter([("home_thread_id".into(), Value::String(home.to_owned()))]),
                        Some(&whale.revision),
                    )?;
                }
            }
            Err(err) if err.is::<saved_whales::Missing>() => unavailable = true,
            Err(err) => return Err(err),
        }
    }
    journal.write(
        &action.key,
        &HomeReceipt {
            workspace: workspace.clone(),
            home_thread_id: home.to_owned(),
            instance: action.instance,
            unavailable,
        },
    )?;
    journal.dir.remove_raw("pending")?;
    Ok(!unavailable)
}

pub(in crate::runtime_api) async fn recycle(
    State(state): State<RuntimeApiState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(input): Json<Recycle>,
) -> Result<Json<Value>, ApiError> {
    let operation = automation_idempotency_key(&headers)?
        .ok_or_else(|| ApiError::bad_request("Send an Idempotency-Key for the recycle action"))?;
    let store = state
        .runtime_threads
        .session_store_binding()
        .execution_scope;
    let key = sha256_hex(
        serde_json::to_vec(&(&store, &id, &operation))
            .map_err(|_| ApiError::internal("Cannot encode whale operation"))?,
    );
    let workspace = input.workspace.unwrap_or_else(|| state.workspace.clone());
    let task = tokio::spawn(async move {
        let lookup = id.clone();
        let journal = Arc::new(
            owner_work(move || Journal::open(&lookup))
                .await
                .map_err(|_| {
                    ApiError::conflict("Cannot acquire the whale home. Retry the same action.")
                })?,
        );
        let posture = state
            .config
            .read()
            .approval_policy
            .clone()
            .unwrap_or_else(|| "ask".into());
        loop {
            let read = Arc::clone(&journal);
            let action_key = key.clone();
            let specialist = id.clone();
            let path = workspace.clone();
            let posture = posture.clone();
            let owner = store.clone();
            let next = owner_work(move || {
                if let Some(receipt) = read.read::<HomeReceipt>(&action_key)? {
                    let current_instance = if specialist == "default" {
                        None
                    } else {
                        saved_whales::get(&specialist)?.settings.instance_id
                    };
                    anyhow::ensure!(
                        !receipt.unavailable && receipt.instance == current_instance,
                        "The recycled whale home is no longer available"
                    );
                    anyhow::ensure!(
                        receipt.workspace == path,
                        "Operation key already used for a different workspace"
                    );
                    return Ok(Ok(receipt));
                }
                if let Some(pending) = read.read::<HomeAction>("pending")? {
                    anyhow::ensure!(
                        pending.store == owner,
                        "Another runtime owns the pending whale home"
                    );
                    anyhow::ensure!(
                        pending.key != action_key
                            || pending.request.workspace.as_ref() == Some(&path),
                        "Operation key already used for a different workspace"
                    );
                    return Ok(Err(pending));
                }
                let action = prepare(&specialist, &owner, &action_key, path, &posture)?;
                read.write("pending", &action)?;
                Ok(Err(action))
            })
            .await
            .map_err(failure)?;
            let action = match next {
                Ok(receipt) => {
                    let thread = state
                        .runtime_threads
                        .get_thread(&receipt.home_thread_id)
                        .await
                        .map_err(map_thread_err)?;
                    if thread.whale_id.as_deref() != Some(id.as_str())
                        || thread.workspace != workspace
                        || thread.archived
                    {
                        return Err(ApiError::conflict(
                            "The recycled home is no longer available",
                        ));
                    }
                    return Ok(Json(json!({"home_thread_id": thread.id})));
                }
                Err(action) => action,
            };
            let op = action
                .request
                .operation_key
                .as_deref()
                .ok_or_else(|| ApiError::internal("Missing whale operation key"))?;
            let manager = &state.runtime_threads;
            let (home, thread) = match manager
                .thread_create_reservation(op)
                .await
                .map_err(failure)?
            {
                Some((home, false)) if action.key != key => (home, None),
                Some((home, true)) => {
                    let runtime = Arc::clone(manager);
                    let lookup = home.clone();
                    let thread = owner_work(move || runtime.history_operation_thread(&lookup))
                        .await
                        .map_err(failure)?;
                    (home, thread)
                }
                _ => match create_prepared_thread(state.clone(), action.request.clone()).await {
                    Ok((_, Json(thread))) => (thread.id.clone(), Some(thread)),
                    Err(error) => match manager
                        .thread_create_reservation(op)
                        .await
                        .map_err(failure)?
                    {
                        Some((home, false)) if error.code == Some("thread_create_conflict") => {
                            (home, None)
                        }
                        None => {
                            let cleanup = Arc::clone(&journal);
                            owner_work(move || cleanup.dir.remove_raw("pending"))
                                .await
                                .map_err(failure)?;
                            return Err(error);
                        }
                        _ => return Err(error),
                    },
                },
            };
            let completed = action.key == key;
            let reserved = home.clone();
            let write = Arc::clone(&journal);
            let available = owner_work(move || finish(&write, &action, &reserved, thread.as_ref()))
                .await
                .map_err(failure)?;
            if completed {
                if !available {
                    return Err(ApiError::conflict(
                        "The recycled whale home is no longer available",
                    ));
                }
                return Ok(Json(json!({"home_thread_id":home})));
            }
        }
    });
    task.await
        .map_err(|_| ApiError::internal("Retry the whale home action with its original key"))?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unavailable_reservations_leave_a_terminal_receipt_and_release_the_pending_slot()
    -> anyhow::Result<()> {
        let _env = codewhale_engine::test_support::lock_test_env();
        let root = tempfile::tempdir()?;
        let _home = codewhale_engine::test_support::EnvVarGuard::set(
            "CODEWHALE_HOME",
            root.path().join("home"),
        );
        let journal = Journal::open("default")?;
        let action = prepare("default", "runtime", "action", root.path().into(), "ask")?;
        journal.write("pending", &action)?;
        assert!(!finish(&journal, &action, "thr_missing", None)?);
        assert!(journal.read::<HomeAction>("pending")?.is_none());
        let receipt = journal.read::<HomeReceipt>("action")?.unwrap();
        assert!(receipt.unavailable);
        assert_eq!(receipt.home_thread_id, "thr_missing");
        drop(journal);
        with_home_edit("default", || Ok(()))
    }
}
