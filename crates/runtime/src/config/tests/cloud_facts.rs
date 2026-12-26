use super::{Config, EnvVarGuard, lock_test_env};

#[test]
fn provider_downloads_default_to_registry_only_and_follow_opt_outs() {
    let _guard = lock_test_env();
    let _enabled = EnvVarGuard::remove("CODEWHALE_CLOUD_FACTS");
    let _disabled = EnvVarGuard::remove("CODEWHALE_DISABLE_CLOUD_FACTS");
    let channels = |text: &str, profile: Option<&str>| {
        let config = Config::from_saved_document(text, profile).expect("config");
        let settings = config.cloud_facts_config().settings();
        (settings.registry_enabled, settings.enabled)
    };
    let off = "[cloud_facts]\nenabled = false\n";
    let on = "[cloud_facts]\nenabled = true\n";
    assert_eq!(channels("", None), (true, false));
    assert_eq!(
        channels("[cloud_facts]\nttl_hours = 12\n", None),
        (true, false)
    );
    assert_eq!(channels(off, None), (false, false));
    assert_eq!(channels(on, None), (true, true));
    let profile = format!("{off}[profiles.work.cloud_facts]\nttl_hours = 1\n");
    assert_eq!(channels(&profile, Some("work")), (false, false));
    {
        let _env = EnvVarGuard::set("CODEWHALE_CLOUD_FACTS", "0");
        assert_eq!(channels("", None), (false, false));
        assert_eq!(channels(on, None), (false, false));
    }
    let _env = EnvVarGuard::set("CODEWHALE_CLOUD_FACTS", "1");
    assert_eq!(channels("", None), (true, true));
    let _kill = EnvVarGuard::set("CODEWHALE_DISABLE_CLOUD_FACTS", "1");
    assert_eq!(channels(on, None), (false, false));
}
