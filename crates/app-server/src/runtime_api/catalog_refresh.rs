use std::sync::Weak;
use std::time::{Duration, SystemTime};

use codewhale_engine::client::CodewhaleClient;
use codewhale_engine::codex_model_cache;
use codewhale_runtime::config::Config;
use parking_lot::RwLock;

pub(super) const CHECK_INTERVAL: Duration = Duration::from_secs(30 * 60);
pub(super) const SWEEP_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);

pub(super) async fn keep_current(live: Weak<RwLock<Config>>) {
    let mut last_sweep = SystemTime::now();
    loop {
        tokio::time::sleep(CHECK_INTERVAL).await;
        let Some(live) = live.upgrade() else {
            return;
        };
        if !paused(&live.read()) {
            check(&live, &mut last_sweep, SystemTime::now());
        }
    }
}

fn paused(config: &Config) -> bool {
    codewhale_engine::models_dev_live::automatic_checks_off(config.catalog_auto_refresh_enabled())
}

pub(super) fn check(live: &RwLock<Config>, last_sweep: &mut SystemTime, now: SystemTime) {
    let config = live.read().clone();
    if sweep_due(*last_sweep, now) {
        sweep(&config);
        *last_sweep = now;
    } else {
        CodewhaleClient::spawn_unavailable_provider_catalog_retry(&config);
        refresh_chatgpt(&config, codex_model_cache::spawn_refresh_retry);
    }
}

fn sweep_due(last: SystemTime, now: SystemTime) -> bool {
    now.duration_since(last)
        .map_or(true, |elapsed| elapsed >= SWEEP_INTERVAL)
}

pub(super) fn sweep(config: &Config) {
    if tokio::runtime::Handle::try_current().is_err() {
        return;
    }
    CodewhaleClient::spawn_active_provider_catalog_refresh(config);
    CodewhaleClient::spawn_configured_provider_catalog_refresh(config);
    refresh_chatgpt(config, codex_model_cache::spawn_refresh_if_stale);
}

fn refresh_chatgpt(config: &Config, refresh: fn(&Config)) {
    if !cfg!(any(test, feature = "test-support")) {
        refresh(config);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use codewhale_engine::test_support::EnvVarGuard;

    #[test]
    fn a_missed_sweep_is_retried_before_the_day_long_lifetime_ends() {
        let start = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
        let lifetime = Duration::from_secs(
            codewhale_engine::provider_catalog_live::DEFAULT_PROVIDER_CATALOG_TTL_SECS,
        );
        assert!(!sweep_due(start, start + CHECK_INTERVAL));
        assert!(sweep_due(start, start + SWEEP_INTERVAL));
        assert!((SWEEP_INTERVAL + CHECK_INTERVAL) * 3 < lifetime);
        assert!(sweep_due(start, start - Duration::from_secs(60)));
    }

    #[test]
    fn turning_off_automatic_checks_pauses_the_repeated_ones() {
        let _env = codewhale_engine::test_support::lock_test_env();
        let mut config = Config::default();
        config.catalog = Some(codewhale_runtime::config::CatalogConfig {
            auto_refresh: false,
        });
        for path in [None, Some("/tmp/local-models.json")] {
            let _path = match path {
                Some(path) => EnvVarGuard::set("CODEWHALE_MODELS_DEV_PATH", path),
                None => EnvVarGuard::remove("CODEWHALE_MODELS_DEV_PATH"),
            };
            assert!(paused(&config));
        }
    }
}
