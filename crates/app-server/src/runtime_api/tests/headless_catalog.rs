use super::*;
use codewhale_config::catalog::{
    CatalogOffering, CatalogSource, CatalogStatus, ProviderCatalogDelta, base_url_fingerprint,
    now_unix,
};
use codewhale_config::models_dev::ModelsDevModalities;
use codewhale_config::route::CapabilityState;

const MODEL: &str = "fixture/vision";
const FIRST_ENDPOINT: &str = "http://127.0.0.1:9/first/v1";
const SECOND_ENDPOINT: &str = "http://127.0.0.1:9/second/v1";

struct CatalogReset;

impl Drop for CatalogReset {
    fn drop(&mut self) {
        cold_process();
        codewhale_runtime::active_workshop::install_active_workshop(None);
    }
}

fn cold_process() {
    codewhale_engine::provider_catalog_live::reset_cache_for_test();
    codewhale_engine::provider_lake::clear_live_snapshot();
}

fn persist_catalog(config: &Config, images: bool) -> Result<()> {
    let identity = config
        .active_provider_identity()
        .map_err(anyhow::Error::msg)?;
    let endpoint = config.base_url_for_route(&identity);
    let fingerprint = base_url_fingerprint(&endpoint);
    let fetched_at = now_unix();
    let ticket =
        codewhale_engine::provider_catalog_live::begin_scoped_refresh(config, &identity, &endpoint)
            .map_err(anyhow::Error::msg)?;
    let provider = identity.key.as_str();
    assert_eq!(
        codewhale_engine::provider_catalog_live::record_success_if_current(
            &ticket,
            ProviderCatalogDelta {
                provider: provider.into(),
                base_url_fingerprint: fingerprint.clone(),
                fetched_at,
                offerings: vec![CatalogOffering {
                    provider: provider.into(),
                    wire_model_id: MODEL.into(),
                    endpoint_key: "chat".into(),
                    modalities: Some(ModelsDevModalities {
                        input: if images {
                            vec!["text".into(), "image".into()]
                        } else {
                            vec!["text".into()]
                        },
                        output: vec!["text".into()],
                    }),
                    source: CatalogSource::Live {
                        base_url_fingerprint: fingerprint,
                        fetched_at,
                    },
                    ..Default::default()
                }],
            },
        ),
        Some(CatalogStatus::Fresh)
    );
    Ok(())
}

fn config_for(identity: &str, endpoint: &str) -> Config {
    let mut config = {
        let __cw_config_init_0_0 = Some(identity.into());
        let mut __cw_config_init_0_value: Config = Default::default();
        __cw_config_init_0_value.provider = __cw_config_init_0_0;
        __cw_config_init_0_value
    };
    let route = if identity == "openrouter" {
        &mut config
            .providers
            .get_or_insert_with(Default::default)
            .openrouter
    } else {
        let route = config
            .providers
            .get_or_insert_with(Default::default)
            .custom
            .entry(identity.into())
            .or_default();
        route.kind = Some("openai-compatible".into());
        route
    };
    route.base_url = Some(endpoint.into());
    route.auth_mode = Some("none".into());
    route.model = Some(MODEL.into());
    config
}

fn image_capability(config: &Config) -> CapabilityState {
    provider_model_image_input_for_api(config, &config.active_provider_identity().unwrap(), MODEL)
}

fn open_server_manager(config: &Config, root: &Path) -> Result<SharedRuntimeThreadManager> {
    let workspace = root.join("workspace");
    fs::create_dir_all(&workspace)?;
    let (manager, _) = open_runtime_threads_for_server(
        config,
        workspace.clone(),
        RuntimeThreadManagerConfig {
            mcp_auth_context: Default::default(),
            data_dir: root.join("runtime"),
            task_data_dir: root.join("tasks"),
            sessions_dir: None,
            max_active_threads: 2,
        },
        Arc::new(codewhale_plugins::PluginRegistry::empty(&workspace)),
    )?;
    Ok(manager)
}

#[test]
fn headless_startup_publishes_cold_endpoint_catalog_capabilities() -> Result<()> {
    // `active_workshop_test_guard()` takes the env barrier before the workshop
    // gate and holds both (#6306), so it is the whole lock acquisition. Taking
    // `lock_test_env()` again here parks this thread on a non-reentrant mutex
    // it already owns; the ordering that #6049 hand-rolled now lives in the guard.
    let _workshop = codewhale_runtime::active_workshop::active_workshop_test_guard();
    let _offline = EnvVarGuard::set("CODEWHALE_DISABLE_CLOUD_FACTS", "1");
    let _live = codewhale_engine::provider_lake::lock_live_snapshot();
    let home = tempfile::tempdir()?;
    let _home = EnvVarGuard::set("CODEWHALE_HOME", home.path());
    let _reset = CatalogReset;
    cold_process();
    let config = config_for("openrouter", FIRST_ENDPOINT);
    persist_catalog(&config, true)?;
    cold_process();

    assert!(
        provider_models_for_api(
            &config,
            &(config).test_identity_for_kind(ProviderKind::Openrouter)
        )
        .contains(&MODEL.to_string())
    );
    assert_eq!(image_capability(&config), CapabilityState::Unknown);
    let _manager = open_server_manager(&config, home.path())?;
    assert_eq!(image_capability(&config), CapabilityState::Supported);
    assert_eq!(
        image_capability(&config_for("openrouter", SECOND_ENDPOINT)),
        CapabilityState::Unknown,
        "another endpoint must not inherit the saved capabilities"
    );
    Ok(())
}

#[tokio::test(flavor = "current_thread")]
async fn headless_reload_publishes_only_the_accepted_identity_and_endpoint() -> Result<()> {
    // The guard owns the env barrier and the workshop gate — see the
    // headless_startup twin.
    let _workshop = codewhale_runtime::active_workshop::active_workshop_test_guard();
    let _offline = EnvVarGuard::set("CODEWHALE_DISABLE_CLOUD_FACTS", "1");
    let _live = codewhale_engine::provider_lake::lock_live_snapshot();
    let home = tempfile::tempdir()?;
    let _home = EnvVarGuard::set("CODEWHALE_HOME", home.path());
    let _reset = CatalogReset;
    cold_process();
    let first = config_for("vision-one", FIRST_ENDPOINT);
    let second = config_for("vision-two", FIRST_ENDPOINT);
    let moved = config_for("vision-one", SECOND_ENDPOINT);
    persist_catalog(&first, true)?;
    persist_catalog(&second, false)?;
    persist_catalog(&moved, false)?;
    cold_process();

    let manager = open_server_manager(&first, home.path())?;
    assert_eq!(image_capability(&first), CapabilityState::Supported);
    assert_eq!(image_capability(&second), CapabilityState::Unknown);

    manager.reload_config(second).await?;
    assert_eq!(
        image_capability(&manager.read_config()),
        CapabilityState::Unsupported
    );
    manager
        .reload_config(config_for("vision-one", "http://127.0.0.1:9/uncached/v1"))
        .await?;
    assert_eq!(
        image_capability(&manager.read_config()),
        CapabilityState::Unknown
    );
    manager.reload_config(moved).await?;
    assert_eq!(
        image_capability(&manager.read_config()),
        CapabilityState::Unsupported
    );
    manager.reload_config(first).await?;
    assert_eq!(
        image_capability(&manager.read_config()),
        CapabilityState::Supported
    );
    Ok(())
}

const LOOPBACK_MODEL: &str = "loopback-live-model";
const UNREACHABLE_ENDPOINT: &str = "http://127.0.0.1:9/unreachable/v1";

fn config_with_loopback_and_unreachable_routes(loopback_endpoint: &str) -> Config {
    let mut config = Config::default();
    config.provider = Some("loopback".to_string());
    let providers = config.providers.get_or_insert_with(Default::default);
    let loopback = providers.custom.entry("loopback".to_string()).or_default();
    loopback.kind = Some("openai-compatible".to_string());
    loopback.base_url = Some(loopback_endpoint.to_string());
    loopback.auth_mode = Some("none".to_string());
    loopback.model = Some("configured-model".to_string());
    let unreachable = providers
        .custom
        .entry("unreachable".to_string())
        .or_default();
    unreachable.kind = Some("openai-compatible".to_string());
    unreachable.base_url = Some(UNREACHABLE_ENDPOINT.to_string());
    unreachable.auth_mode = Some("none".to_string());
    unreachable.model = Some("unreachable-model".to_string());
    config
}

#[tokio::test(flavor = "multi_thread")]
async fn startup_probe_publishes_a_cold_loopback_roster_and_survives_an_unreachable_route()
-> Result<()> {
    let _workshop = codewhale_runtime::active_workshop::active_workshop_test_guard();
    let _offline = EnvVarGuard::set("CODEWHALE_DISABLE_CLOUD_FACTS", "1");
    let _live = codewhale_engine::provider_lake::lock_live_snapshot();
    let home = tempfile::tempdir()?;
    let _home = EnvVarGuard::set("CODEWHALE_HOME", home.path());
    let _probe = EnvVarGuard::set("CODEWHALE_TEST_LOOPBACK_CATALOG_PROBE", "1");
    let _reset = CatalogReset;
    cold_process();

    let upstream = wiremock::MockServer::start().await;
    wiremock::Mock::given(wiremock::matchers::method("GET"))
        .and(wiremock::matchers::path("/v1/models"))
        .respond_with(
            wiremock::ResponseTemplate::new(200)
                .set_body_json(serde_json::json!({"data":[{"id":LOOPBACK_MODEL}]})),
        )
        .mount(&upstream)
        .await;

    let config = config_with_loopback_and_unreachable_routes(&format!("{}/v1", upstream.uri()));
    let active = config
        .active_provider_identity()
        .map_err(anyhow::Error::msg)?;
    let unreachable = config
        .resolve_persisted_provider_identity(Some("custom"), Some("unreachable"))
        .map_err(anyhow::Error::msg)?;

    let _manager = open_server_manager(&config, home.path())?;

    let mut published = false;
    for _ in 0..400 {
        if provider_models_for_api(&config, &active).contains(&LOOPBACK_MODEL.to_string()) {
            published = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    assert!(
        published,
        "startup must probe the cold loopback endpoint and publish its roster"
    );
    assert!(
        upstream
            .received_requests()
            .await
            .is_some_and(|rows| !rows.is_empty()),
        "the startup probe must reach the configured endpoint"
    );

    let unreachable_models = provider_models_for_api(&config, &unreachable);
    assert!(
        unreachable_models.contains(&"unreachable-model".to_string()),
        "an unreachable route keeps its configured row: {unreachable_models:?}"
    );
    assert!(
        !unreachable_models.contains(&LOOPBACK_MODEL.to_string()),
        "an unreachable route must not inherit the loopback roster"
    );
    Ok(())
}
