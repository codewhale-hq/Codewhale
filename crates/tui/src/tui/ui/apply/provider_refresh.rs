use codewhale_runtime::config::Config;

pub(super) async fn refresh(config: &Config) -> Option<String> {
    let settings = config.cloud_facts_config().settings();
    codewhale_cloud_facts::configure(&settings);
    if settings.enabled {
        let now = codewhale_config::catalog::now_unix();
        let result = codewhale_cloud_facts::refresh(&settings, true).await;
        let status = codewhale_cloud_facts::status().label(now);
        Some(match result {
            Ok(outcome) => format!("Cloud facts refreshed: {outcome:?} ({status})"),
            Err(error) => format!("Cloud facts refresh failed ({error}). {status}"),
        })
    } else if settings.registry_enabled {
        Some(
            match codewhale_cloud_facts::refresh_registry(&settings).await {
                Ok(Some(revision)) => format!("Verified provider list revision {revision}."),
                Ok(None) => "No provider update available.".to_owned(),
                Err(error) => format!("Could not refresh the signed provider list ({error})."),
            },
        )
    } else {
        None
    }
}
