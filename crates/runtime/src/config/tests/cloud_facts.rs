use super::{Config, EnvVarGuard, lock_test_env};

#[test]
fn cloud_facts_are_opt_in_and_layered_profiles_keep_explicit_values() {
    let _guard = lock_test_env();
    let _enabled = EnvVarGuard::remove("CODEWHALE_CLOUD_FACTS");
    let _disabled = EnvVarGuard::remove("CODEWHALE_DISABLE_CLOUD_FACTS");
    let enabled = |text: &str, profile: Option<&str>| {
        let config = Config::from_saved_document(text, profile).expect("config");
        config.cloud_facts_config().settings().enabled
    };
    let off = "[cloud_facts]\nenabled = false\n";
    let on = "[cloud_facts]\nenabled = true\n";
    assert!(!enabled("", None));
    assert!(!enabled("[cloud_facts]\nttl_hours = 12\n", None));
    assert!(!enabled(off, None));
    assert!(enabled(on, None));
    let profile = format!("{off}[profiles.work.cloud_facts]\nttl_hours = 1\n");
    assert!(!enabled(&profile, Some("work")));
    let inherited = format!("{on}[profiles.work.cloud_facts]\nttl_hours = 1\n");
    assert!(enabled(&inherited, Some("work")));
    let disabled_profile = format!("{on}[profiles.work.cloud_facts]\nenabled = false\n");
    assert!(!enabled(&disabled_profile, Some("work")));
    {
        let _env = EnvVarGuard::set("CODEWHALE_CLOUD_FACTS", "0");
        assert!(!enabled("", None));
        assert!(!enabled(on, None));
    }
    {
        let _env = EnvVarGuard::set("CODEWHALE_CLOUD_FACTS", "1");
        assert!(enabled("", None));
        assert!(enabled(off, None));
    }
    let _kill = EnvVarGuard::set("CODEWHALE_DISABLE_CLOUD_FACTS", "1");
    assert!(!enabled(on, None));
}

#[test]
fn retired_registry_channel_and_legacy_registry_url_are_rejected() {
    let _guard = lock_test_env();
    let _enabled = EnvVarGuard::remove("CODEWHALE_CLOUD_FACTS");
    let _disabled = EnvVarGuard::remove("CODEWHALE_DISABLE_CLOUD_FACTS");
    let registry_channel = "[cloud_facts]\nenabled = true\nchannel = \"registry\"\n";
    let config = Config::from_saved_document(registry_channel, None).expect("config");
    let error = config
        .validate()
        .expect_err("retired channel must fail validation");
    assert!(error.to_string().contains("registry"), "{error}");
    assert_eq!(
        config.cloud_facts_config().settings().channel,
        "registry",
        "the retired slug must not silently become stable"
    );
    let legacy_url = "[cloud_facts]\nurl = \"https://codewhale.net/api/facts/v1/registry\"\n";
    let config = Config::from_saved_document(legacy_url, None).expect("config");
    let error = config
        .validate()
        .expect_err("retired URL must fail validation");
    assert!(error.to_string().contains("retired"), "{error}");
    let stable = "[cloud_facts]\nchannel = \"stable\"\nurl = \"https://codewhale.net/api/facts/v1/{channel}\"\n";
    Config::from_saved_document(stable, None)
        .expect("config")
        .validate()
        .expect("stable channel remains valid");
}
