pub(super) async fn refresh(settings: &codewhale_cloud_facts::Settings) -> Option<String> {
    if settings.enabled {
        let now = codewhale_config::catalog::now_unix();
        let result = codewhale_cloud_facts::refresh(settings, true).await;
        let status = codewhale_cloud_facts::status().label(now);
        Some(match result {
            Ok(outcome) => format!("Cloud facts refreshed: {outcome:?} ({status})"),
            Err(error) => format!("Cloud facts refresh failed ({error}). {status}"),
        })
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn disabled_facts_report_nothing() {
        let settings = codewhale_cloud_facts::Settings {
            enabled: false,
            ..Default::default()
        };
        assert!(refresh(&settings).await.is_none());
    }
}
