use super::*;
use crate::tui::provider_picker::ProviderPickerView;
use codewhale_config::catalog::ProviderCatalogDelta;
use codewhale_config::credentials::CredentialGeneration;
use codewhale_runtime::config::ProviderIdentity;
use std::sync::Arc;

struct ConnectionRoute {
    config: Config,
    base_url: String,
    api_key: Option<String>,
}

struct ConnectionTest {
    identity: ProviderIdentity,
    config: Config,
    base_url: String,
    api_key: String,
    model: String,
    picker: Option<u64>,
}

fn connection_route(
    config: &Config,
    identity: &ProviderIdentity,
) -> std::result::Result<ConnectionRoute, String> {
    config.verify_provider_identity(identity)?;
    let mut scoped = config.clone();
    scoped.scope_to_provider_identity(identity)?;
    let base_url = scoped.active_route_base_url();
    let api_key = scoped
        .active_route_api_key_read_only()
        .ok()
        .filter(|key| !key.trim().is_empty());
    Ok(ConnectionRoute {
        config: scoped,
        base_url,
        api_key,
    })
}

impl ConnectionTest {
    fn proves_key(&self) -> bool {
        codewhale_engine::client::provider_api_key_verification_is_observed_for_route(
            self.identity.provider,
            &self.base_url,
        )
    }

    fn still_current(&self, config: &Config) -> bool {
        connection_route(config, &self.identity).is_ok_and(|route| {
            route.base_url == self.base_url
                && route.api_key.as_deref() == Some(self.api_key.as_str())
        })
    }
}

fn refuse_test(app: &mut App, picker: Option<u64>, reason: String, level: StatusToastLevel) {
    if let Some(id) = picker
        && let Some(picker) = app.view_stack.connection_check_picker(id)
    {
        picker.stop_connection_check();
    }
    app.push_status_toast(reason, level, Some(8_000));
    app.needs_redraw = true;
}

fn prepare_test(
    app: &mut App,
    config: &Config,
    identity: ProviderIdentity,
) -> Option<ConnectionTest> {
    let picker = app.view_stack.running_connection_check();
    let route = match connection_route(config, &identity) {
        Ok(route) => route,
        Err(reason) => {
            refuse_test(app, picker, reason, StatusToastLevel::Error);
            return None;
        }
    };
    let blocked = if !codewhale_engine::client::provider_api_key_check_sends_request(
        identity.provider,
        &route.base_url,
    ) {
        Some(MessageId::ProviderTestConnectionNoEndpoint)
    } else if route.api_key.is_none() {
        Some(MessageId::ProviderTestConnectionNeedKey)
    } else {
        None
    };
    if let Some(id) = blocked {
        let reason = app.tr(id).replace("{provider}", identity.key.as_str());
        refuse_test(app, picker, reason, StatusToastLevel::Warning);
        return None;
    }
    Some(ConnectionTest {
        identity,
        model: route.config.default_model(),
        config: route.config,
        base_url: route.base_url,
        api_key: route.api_key?,
        picker,
    })
}

pub(super) async fn test_connection(
    app: &mut App,
    engine_handle: &EngineHandle,
    config: &Config,
    identity: ProviderIdentity,
) {
    test_connection_with_verifier(
        app,
        engine_handle,
        config,
        identity,
        Arc::new(LiveProviderKeyVerifier),
    )
    .await;
}

pub(super) async fn test_connection_with_verifier(
    app: &mut App,
    engine_handle: &EngineHandle,
    config: &Config,
    identity: ProviderIdentity,
    verifier: Arc<dyn ProviderKeyVerifier + Send + Sync>,
) {
    let Some(test) = prepare_test(app, config, identity) else {
        return;
    };
    let runtime_status = query_provider_runtime_status(engine_handle).await;
    let (Some(mailbox), Some(id)) = (app.dispatch_completion_tx.clone(), test.picker) else {
        let outcome = verifier
            .verify(test.identity.provider, &test.api_key, &test.base_url)
            .await;
        finish_test(app, config, test, runtime_status, outcome);
        return;
    };
    let proves_key = test.proves_key();
    let task = tokio::spawn(async move {
        let outcome = verifier
            .verify(test.identity.provider, &test.api_key, &test.base_url)
            .await;
        let apply: crate::tui::app::DispatchApplyFn = Box::new(move |app, _, config| {
            if app.view_stack.connection_check_picker(id).is_some() {
                finish_test(app, config, test, runtime_status, outcome);
            }
            Ok(())
        });
        let _ = mailbox.send(apply).await;
    });
    if let Some(picker) = app.view_stack.connection_check_picker(id) {
        picker.watch_connection_check(task.abort_handle(), proves_key);
    }
    app.needs_redraw = true;
}

fn finish_test(
    app: &mut App,
    config: &Config,
    test: ConnectionTest,
    runtime_status: Option<ProviderRuntimeStatus>,
    outcome: std::result::Result<Option<ProviderCatalogDelta>, String>,
) {
    if test.still_current(config) {
        record_outcome(app, &test, outcome);
    } else {
        let message = app
            .tr(MessageId::ProviderTestConnectionChanged)
            .replace("{provider}", test.identity.key.as_str());
        app.push_status_toast(message, StatusToastLevel::Info, Some(8_000));
    }
    let fresh = ProviderPickerView::new_with_runtime_status(&*app, config, runtime_status)
        .with_provider_health(&app.provider_health);
    if let Some(id) = test.picker
        && let Some(picker) = app.view_stack.connection_check_picker(id)
    {
        picker.finish_connection_check(fresh);
    }
    app.needs_redraw = true;
}

fn record_outcome(
    app: &mut App,
    test: &ConnectionTest,
    outcome: std::result::Result<Option<ProviderCatalogDelta>, String>,
) {
    let ConnectionTest {
        identity,
        config,
        base_url,
        api_key,
        model,
        ..
    } = test;
    let generation =
        CredentialGeneration::derive(base_url, &codewhale_secrets::normalize_api_key(api_key));
    let named = |app: &App, id: MessageId| app.tr(id).replace("{provider}", identity.key.as_str());
    let (message, level) = match outcome {
        Ok(roster) => {
            publish_verified_roster(config, identity, base_url, roster);
            if test.proves_key() {
                app.provider_health
                    .record_models_probe_success(config, identity, model, generation);
                (
                    app.tr(MessageId::ProviderConnectionChecked).into_owned(),
                    StatusToastLevel::Success,
                )
            } else {
                app.provider_health
                    .record_server_reached(config, identity, model, generation);
                (
                    named(app, MessageId::ProviderTestConnectionKeyUnchecked),
                    StatusToastLevel::Info,
                )
            }
        }
        Err(reason) => {
            let safe = sanitize_probe_status(&reason, api_key);
            app.provider_health.record_models_probe_failure(
                config,
                identity,
                model,
                generation,
                provider_verification_error_category(&reason),
                &safe,
            );
            (
                named(app, MessageId::ProviderTestConnectionFailed).replace("{error}", &safe),
                StatusToastLevel::Error,
            )
        }
    };
    app.push_status_toast(message, level, Some(8_000));
}
