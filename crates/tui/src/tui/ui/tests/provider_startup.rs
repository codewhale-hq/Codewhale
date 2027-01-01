pub(super) fn assert_recommended_xai_startup() {
    use codewhale_engine::model_preference::{ModelPreference, preference, resolve_preference};
    let path = codewhale_runtime::config::home_config_path().unwrap();
    let saved = std::fs::read_to_string(path).unwrap();
    let value: toml::Value = toml::from_str(&saved).unwrap();
    assert_eq!(value["route_preferences_version"].as_integer(), Some(1));
    assert_eq!(value["provider"].as_str(), Some("xai"));
    let xai = &value["providers"]["xai"];
    assert_eq!(xai["model_policy"].as_str(), Some("recommended"));
    assert!(xai.get("model").is_none());
    let config: codewhale_runtime::config::Config = toml::from_str(&saved).unwrap();
    let identity = config.active_provider_identity().unwrap();
    let choice = preference(&config, &identity);
    assert_eq!(choice, ModelPreference::Recommended);
    assert_eq!(
        resolve_preference(&config, &identity, &choice).unwrap(),
        codewhale_config::descriptors::defaults::DEFAULT_XAI_MODEL
    );
    let settings = codewhale_runtime::settings::Settings::load().unwrap();
    assert_eq!(settings.default_provider, None);
    assert_eq!(settings.default_model, None);
    assert_eq!(settings.provider_models, None);
}
