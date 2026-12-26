#[cfg(test)]
use crate::bridge::invalidate_runtime_bridge;
use crate::http::ADVERTISED_ROUTES;
use crate::owner_calls::runtime_app_models;
use crate::{AppState, AppTransport};
use anyhow::Context as _;
#[cfg(not(test))]
use anyhow::bail;
use anyhow::{Result, anyhow};
use codewhale_config::ConfigStore;
use codewhale_protocol::{AppRequest, AppResponse};
use serde_json::json;
use std::time::Duration;

pub(crate) async fn process_app_request(
    state: &AppState,
    req: AppRequest,
    _transport: AppTransport,
) -> AppResponse {
    match req {
        AppRequest::Capabilities => AppResponse {
            ok: true,
            data: json!({
                "routes": ADVERTISED_ROUTES,
                "interactive_execution": false,
                "goal_execution": false,
                "tool_free_turns": true,
                "full_api_entrypoint": "codewhale app-server --http",
                "config": ["get", "set", "unset", "list", "reload"],
                "events": ["response_start", "response_delta", "response_end"],
                "transport": "stdio+http",
                "config_path": state.config_path.as_ref().map(|p| p.display().to_string()),
            }),
            events: Vec::new(),
        },
        AppRequest::ConfigGet { key } => {
            let cfg = state.config.read().await;
            let value = cfg.get_display_value(&key);
            AppResponse {
                ok: true,
                data: json!({ "key": key, "value": value }),
                events: Vec::new(),
            }
        }
        AppRequest::ConfigSet { key, value } => {
            // Only propagate a mutation that actually happened. `set_value`
            // leaves the config untouched on an unknown key or invalid value,
            // so this is a no-op from the caller's point of view — but
            // `propagate_config` invalidates the cached stdio bridge
            // regardless, and dropping the last reference kills the running
            // child runtime along with its thread map. A single typo'd key
            // would orphan every in-flight thread on that bridge.
            let result = match follow_saved_reasoning(&key, &value) {
                Ok(()) => {
                    let (key, value) = (key.clone(), value.clone());
                    persist_config_mutation(state, move |cfg| cfg.set_value(&key, &value)).await
                }
                Err(error) => Err(error),
            };
            let ok = result.is_ok();
            let message = result.err().map(|e| e.to_string());
            let value = if ok {
                value
            } else {
                codewhale_config::persistence::redact_secrets(&value)
            };
            AppResponse {
                ok,
                data: json!({ "key": key, "value": value, "error": message }),
                events: Vec::new(),
            }
        }
        AppRequest::ConfigUnset { key } => {
            let result = if let Err(error) = follow_saved_reasoning(&key, "default") {
                Err(error)
            } else {
                let key = key.clone();
                update_config_store(state, move |store| {
                    let nested = key.starts_with("stream.")
                        || codewhale_config::notifications::in_namespace(&key)
                        || key.starts_with("providers.")
                        || key == "hook_sinks.unix_socket_path"
                        || store.config.root_alias_key(&key).is_some();
                    let root_key = match key.as_str() {
                        "auth.mode" => Some("auth_mode"),
                        "provider" | "http_headers" | "default_text_model" | "model"
                        | "verbosity" | "log_level" | "telemetry" | "telemetry_endpoint"
                        | "telemetry_cohort" | "approval_policy" | "sandbox_mode" => {
                            Some(key.as_str())
                        }
                        _ if !nested && store.config.extras.contains_key(&key) => {
                            Some(key.as_str())
                        }
                        _ => None,
                    };
                    store.config.unset_value(&key)?;
                    store.config.validate_configured_model()?;
                    match root_key {
                        Some(key) => store.save_root_unset(key),
                        None if nested => store.save(),
                        None => Ok(()),
                    }
                    .map_err(|err| anyhow!("{CONFIG_SAVE_ERROR}: {err}"))
                })
                .await
            };
            let ok = result.is_ok();
            let message = result.err().map(|e| e.to_string());
            AppResponse {
                ok,
                data: json!({ "key": key, "error": message }),
                events: Vec::new(),
            }
        }
        AppRequest::ConfigList => {
            let cfg = state.config.read().await;
            AppResponse {
                ok: true,
                data: json!({ "values": cfg.list_values() }),
                events: Vec::new(),
            }
        }
        AppRequest::ConfigReload => {
            if let Err(error) =
                update_config_store(state, |store| store.config.validate_configured_model()).await
            {
                return AppResponse {
                    ok: false,
                    data: json!({ "error": error.to_string() }),
                    events: Vec::new(),
                };
            }

            AppResponse {
                ok: true,
                data: json!({ "reloaded": true }),
                events: Vec::new(),
            }
        }
        AppRequest::Models => {
            let result = tokio::time::timeout(Duration::from_secs(30), runtime_app_models(state))
                .await
                .context("Runtime model catalog request timed out")
                .and_then(|result| result);
            match result {
                Ok(models) => AppResponse {
                    ok: true,
                    data: json!({ "models": models }),
                    events: Vec::new(),
                },
                Err(error) => AppResponse {
                    ok: false,
                    data: json!({ "error": error.to_string() }),
                    events: Vec::new(),
                },
            }
        }
        AppRequest::ThreadLoadedList => {
            let response = crate::thread_control::loaded(state).await;
            match response {
                Ok(thread_resp) => AppResponse {
                    ok: true,
                    data: json!({ "threads": thread_resp.threads }),
                    events: thread_resp.events,
                },
                Err(err) => AppResponse {
                    ok: false,
                    data: json!({ "error": err.to_string() }),
                    events: Vec::new(),
                },
            }
        }
        AppRequest::SubmitUserInput { request_id, .. } => {
            // This transport cannot deliver a clarification answer, and
            // saying otherwise was the bug: the previous implementation
            // reported `resolved: true` and filed the answers in a map with
            // no reader anywhere in this crate.
            //
            // It cannot be made to work here. `handle_line_during_turn`
            // executes exactly one method while a turn is streaming —
            // `thread/interrupt`. Everything else, `app/request` included,
            // queues until the turn ends, so an answer sent over this
            // transport would wait on the very turn that is waiting for it.
            // The runtime API owns the pending request and can resume the
            // turn, so that is where the reply belongs.
            AppResponse {
                ok: false,
                data: json!({
                    "error": "user_input_reply_unsupported",
                    "request_id": request_id,
                    "message": concat!(
                        "the app-server control transport cannot deliver clarification answers: ",
                        "only `thread/interrupt` runs while a turn is streaming, so an answer sent ",
                        "here would queue behind the turn waiting for it. Reply on the runtime API ",
                        "instead: POST /v1/user-input/{thread_id}/{request_id}."
                    ),
                }),
                events: Vec::new(),
            }
        }
    }
}

/// A thinking level saved in settings.toml outranks config.toml, so a change
/// made here has to reach it as well.
fn follow_saved_reasoning(key: &str, value: &str) -> Result<()> {
    if key == "reasoning_effort" {
        codewhale_runtime::settings::Settings::replace_saved_reasoning_preference(value)?;
    }
    Ok(())
}

/// Install the saved config in the bookkeeping Runtime, then apply it through
/// the already captured canonical owner. Unbound production frontends refuse
/// application while retaining the saved config for explicit recovery.
/// A saved config whose owner reload fails is reported as retained but unapplied.
pub(crate) async fn propagate_config(state: &AppState) -> Result<()> {
    {
        let mut runtime = state.runtime.write().await;
        let snapshot = state.config.read().await.clone();
        runtime.update_config(snapshot);
    }
    if state.captured_owner.is_some() {
        let owner = crate::owner_calls::captured(state)
            .context("config saved but captured Runtime owner is unavailable")?;
        tokio::time::timeout(
            Duration::from_secs(10),
            crate::owner_calls::execute(&owner, crate::RuntimeOwnerRequest::ReloadConfig),
        )
        .await
        .context("config saved; captured owner reload outcome is uncertain, not replayed")?
        .context("config saved but captured owner rejected reload")?;
    } else {
        #[cfg(test)]
        invalidate_runtime_bridge(state).await;
        #[cfg(not(test))]
        bail!("config saved but no captured Runtime owner can apply it");
    }
    Ok(())
}

/// Prefix of a config error that is the server's fault (the file could not
/// be read, parsed, or written), reported over HTTP `/app` as a 500 rather
/// than the 400 a rejected key or value gets.
pub(crate) const CONFIG_LOAD_ERROR: &str = "failed to load config";

/// See [`CONFIG_LOAD_ERROR`].
pub(crate) const CONFIG_SAVE_ERROR: &str = "failed to save config";

/// Apply `mutate` to the config on disk, then propagate the saved result.
///
/// The mutation runs against a freshly loaded store, not the in-memory
/// snapshot, so edits another process (TUI, `codewhale login`) saved since
/// startup survive. With no explicit `--config` the store resolves the same
/// default path the runtime child reads, so the change reaches turns and
/// survives a restart. Any load, mutation, or save failure is returned and
/// nothing is propagated, so the caller never reports `ok` for a change
/// that was not kept.
///
/// The work runs on its own task: once the file is written, a caller that
/// goes away (an HTTP client disconnect) must not leave disk ahead of
/// `state.config`, the live runtime, and the cached bridge.
pub(crate) async fn persist_config_mutation(
    state: &AppState,
    mutate: impl FnOnce(&mut codewhale_config::ConfigToml) -> Result<()> + Send + 'static,
) -> Result<()> {
    update_config_store(state, move |store| {
        mutate(&mut store.config)?;
        store.config.validate_configured_model()?;
        store
            .save()
            .map_err(|err| anyhow!("{CONFIG_SAVE_ERROR}: {err}"))
    })
    .await
}

/// Serialize reloads and writes before reading disk, and finish propagation
/// even if the requesting connection disappears. A reload mutates nothing.
pub(crate) async fn update_config_store(
    state: &AppState,
    update: impl FnOnce(&mut ConfigStore) -> Result<()> + Send + 'static,
) -> Result<()> {
    let state = state.clone();
    tokio::spawn(async move {
        // Own the write guard across load→mutate→save→install so two
        // concurrent mutations cannot overwrite one another. All disk work
        // runs off-runtime; the owned operation still finishes propagation
        // when the requesting connection goes away.
        let mut config = state.config.clone().write_owned().await;
        let config_path = state.config_path.clone();
        tokio::task::spawn_blocking(move || -> Result<()> {
            let mut store = ConfigStore::load(config_path)
                .map_err(|err| anyhow!("{CONFIG_LOAD_ERROR}: {err}"))?;
            update(&mut store)?;
            *config = store.config;
            Ok(())
        })
        .await
        .map_err(|err| anyhow!("config store task failed: {err}"))??;
        propagate_config(&state).await?;
        Ok(())
    })
    .await
    .map_err(|err| anyhow!("config update task failed: {err}"))?
}

#[cfg(test)]
mod reasoning_tests {
    use super::*;
    use codewhale_engine::test_support::{EnvVarGuard, lock_test_env};
    use codewhale_runtime::settings::Settings;

    #[test]
    fn a_config_change_reaches_the_saved_thinking_level() {
        let _env = lock_test_env();
        let home = tempfile::tempdir().unwrap();
        let _home = EnvVarGuard::set("CODEWHALE_HOME", home.path());
        let _config = EnvVarGuard::set("CODEWHALE_CONFIG_PATH", home.path().join("config.toml"));
        let saved = || Settings::load_read_only().unwrap().reasoning_effort;

        follow_saved_reasoning("reasoning_effort", "high").unwrap();
        assert_eq!(saved(), None);

        std::fs::write(
            home.path().join("settings.toml"),
            "reasoning_effort = \"low\"\n",
        )
        .unwrap();
        follow_saved_reasoning("verbosity", "concise").unwrap();
        assert_eq!(saved().as_deref(), Some("low"));
        assert!(follow_saved_reasoning("reasoning_effort", "bogus").is_err());
        assert_eq!(saved().as_deref(), Some("low"));
        follow_saved_reasoning("reasoning_effort", "high").unwrap();
        assert_eq!(saved().as_deref(), Some("high"));
        follow_saved_reasoning("reasoning_effort", "default").unwrap();
        assert_eq!(saved(), None);
    }
}
