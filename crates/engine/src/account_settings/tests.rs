use super::*;
use crate::test_support::SealedHome;
use codewhale_config::descriptors::defaults::DEFAULT_TEXT_MODEL;

const CANARY: &str = "canary-never-shared";

fn computer(home: &SealedHome, config: &str, settings: &str) -> ThisComputer {
    let path = home.codewhale_home().join("config.toml");
    std::fs::write(&path, config).unwrap();
    std::fs::write(home.codewhale_home().join("settings.toml"), settings).unwrap();
    ThisComputer::new(Some(&path)).unwrap()
}

fn model(provider: &str, model: &str) -> SyncedModel {
    SyncedModel {
        provider: provider.into(),
        model: model.into(),
    }
}

fn saved(home: &SealedHome, file: &str) -> toml::Value {
    toml::from_str(&std::fs::read_to_string(home.codewhale_home().join(file)).unwrap()).unwrap()
}

#[test]
fn a_fresh_computer_has_made_no_choices() {
    let home = SealedHome::new();
    let view = computer(&home, "", "").read().unwrap();
    assert_eq!(view.settings.theme.as_deref(), Some(DEFAULT_TUI_THEME));
    assert_eq!(view.settings.language, None);
    assert_eq!(view.provider.as_deref(), Some("deepseek"));
    assert_eq!(
        view.unchosen,
        [
            SyncedField::Theme,
            SyncedField::DefaultModel,
            SyncedField::PinnedModels
        ]
    );
    assert!(view.held_back.is_empty());
}

#[test]
fn the_config_file_from_a_first_launch_is_not_a_choice() {
    let home = SealedHome::new();
    let path = home.codewhale_home().join("config.toml");
    codewhale_runtime::config::ensure_config_file_exists(Some(path.clone()))
        .unwrap()
        .expect("a new config file");
    assert!(
        saved(&home, "config.toml")
            .get("default_text_model")
            .is_none()
    );
    let view = ThisComputer::new(Some(&path)).unwrap().read().unwrap();
    assert_eq!(
        view.settings.default_model,
        Some(model("deepseek", DEFAULT_TEXT_MODEL))
    );
    assert!(view.unchosen.contains(&SyncedField::DefaultModel));
}

#[test]
fn a_model_line_from_an_earlier_version_is_not_a_choice() {
    assert!(SHIPPED_DEFAULT_MODELS.contains(&DEFAULT_TEXT_MODEL));
    let home = SealedHome::new();
    for shipped in SHIPPED_DEFAULT_MODELS {
        let config = format!("default_text_model = \"{shipped}\"\n");
        let view = computer(&home, &config, "").read().unwrap();
        assert!(
            view.unchosen.contains(&SyncedField::DefaultModel),
            "{shipped}"
        );
    }
}

#[test]
fn a_provider_default_written_during_setup_is_not_a_choice() {
    let home = SealedHome::new();
    let entry = computer(&home, "provider = \"zai\"\n", "")
        .read()
        .unwrap()
        .settings
        .default_model
        .unwrap();
    let config = format!(
        "provider = \"zai\"\n[providers.zai]\nmodel = \"{}\"\n",
        entry.model
    );
    let view = computer(&home, &config, "").read().unwrap();
    assert_eq!(view.settings.default_model, Some(entry));
    assert!(view.unchosen.contains(&SyncedField::DefaultModel));
}

#[test]
fn a_theme_that_was_once_the_default_is_not_certain() {
    assert!(SHIPPED_DEFAULT_THEMES.contains(&DEFAULT_TUI_THEME));
    let home = SealedHome::new();
    for theme in SHIPPED_DEFAULT_THEMES {
        let view = computer(&home, "", &format!("theme = \"{theme}\"\n"))
            .read()
            .unwrap();
        assert!(
            view.unchosen.contains(&SyncedField::Theme)
                || view.unproven.contains(&SyncedField::Theme),
            "{theme}"
        );
    }
}

#[test]
fn a_language_this_version_does_not_know_is_not_shared() {
    let home = SealedHome::new();
    for settings in ["", "locale = \"auto\"\n", "locale = \"tlh\"\n"] {
        let view = computer(&home, "", settings).read().unwrap();
        assert_eq!(view.settings.language, None, "{settings}");
    }
}

#[test]
fn saving_another_setting_does_not_turn_an_unknown_language_into_a_choice() {
    let home = SealedHome::new();
    let computer = computer(&home, "", "locale = \"tlh\"\n");
    Settings::transact(|settings| settings.set("low_motion", "true")).unwrap();
    let saved = std::fs::read_to_string(home.codewhale_home().join("settings.toml")).unwrap();
    assert!(saved.contains("low_motion = true"), "{saved}");
    assert_eq!(computer.read().unwrap().settings.language, None);
}

#[test]
fn picking_a_model_is_remembered_beside_the_settings() {
    let home = SealedHome::new();
    let path = home.codewhale_home().join("config.toml");
    computer(&home, "provider = \"zai\"\n", "");
    route_preferences::set(&path, "provider", "zai").unwrap();
    let record = home.codewhale_home().join("settings.sync.json");
    assert!(!record.exists(), "a provider alone picks no model");

    route_preferences::set(&path, "model", "GLM-5.2").unwrap();
    let record: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(record).unwrap()).unwrap();
    assert_eq!(
        record["pickedModel"],
        serde_json::json!({ "provider": "zai", "model": "GLM-5.2" })
    );
    assert_eq!(record["consent"], "notAsked");

    let elsewhere = home.codewhale_home().join("other.toml");
    std::fs::write(&elsewhere, "provider = \"zai\"\n").unwrap();
    route_preferences::set(&elsewhere, "model", "GLM-5.1").unwrap();
    let after = std::fs::read_to_string(home.codewhale_home().join("settings.sync.json")).unwrap();
    assert!(after.contains("GLM-5.2") && !after.contains("GLM-5.1"));
}

#[test]
fn reading_shares_only_the_four_settings() {
    let home = SealedHome::new();
    let config = format!(
        "provider = \"zai\"\napi_key = \"{CANARY}\"\n[providers.zai]\nmodel = \"GLM-5.2\"\napi_key = \"{CANARY}\"\n"
    );
    let settings = format!(
        "theme = \"claude\"\nlocale = \"fr\"\nbackground_color = \"#101010\"\nlow_motion = true\n[[pinned_models]]\nprovider = \"zai\"\nmodel = \"GLM-5.2\"\nlabel = \"{CANARY}\"\n"
    );
    let view = computer(&home, &config, &settings).read().unwrap();
    assert_eq!(
        view.settings,
        SyncedSettings {
            theme: Some("claude".into()),
            model_preferences: None,
            language: Some("fr".into()),
            default_model: Some(model("zai", "GLM-5.2")),
            pinned_models: Some(vec![model("zai", "GLM-5.2")]),
        }
    );
    assert!(view.unchosen.is_empty());
    assert_eq!(view.unproven, [SyncedField::DefaultModel]);
    let shared = serde_json::to_string(&view.settings).unwrap();
    for private in [CANARY, "101010", "motion"] {
        assert!(!shared.contains(private), "{shared}");
    }
}

#[test]
fn a_custom_address_or_header_holds_the_model_back() {
    let home = SealedHome::new();
    for route in [
        "base_url = \"https://proxy.example/v1\"",
        "http_headers = { \"X-Team\" = \"one\" }",
        "path_suffix = \"/extra\"",
    ] {
        let computer = computer(
            &home,
            &format!("provider = \"zai\"\n[providers.zai]\nmodel = \"GLM-5.2\"\n{route}\n"),
            "[[pinned_models]]\nprovider = \"zai\"\nmodel = \"GLM-5.2\"\n",
        );
        let view = computer.read().unwrap();
        assert_eq!(view.settings.default_model, None, "{route}");
        assert_eq!(view.settings.pinned_models, Some(Vec::new()), "{route}");
        assert!(
            view.held_back
                .contains(&(SyncedField::DefaultModel, HeldBack::CustomProvider)),
            "{route}"
        );

        let usable = computer
            .usable(&SyncedSettings {
                default_model: Some(model("zai", "GLM-5.1")),
                pinned_models: Some(vec![model("zai", "GLM-5.1"), model("openai", "gpt-5.6")]),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(usable.settings.default_model, None, "{route}");
        assert_eq!(
            usable.settings.pinned_models,
            Some(vec![model("openai", "gpt-5.6")]),
            "{route}"
        );
    }
}

#[test]
fn local_custom_and_unknown_providers_are_held_back() {
    let home = SealedHome::new();
    let computer = computer(&home, "", "");
    for provider in ["ollama", "vllm", "codewhale", "custom", "my-proxy", "glm"] {
        let usable = computer
            .usable(&SyncedSettings {
                default_model: Some(model(provider, "some-model")),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(usable.settings.default_model, None, "{provider}");
        assert_eq!(usable.held_back.len(), 1, "{provider}");
    }
}

#[test]
fn a_background_color_or_unknown_name_keeps_the_theme_as_it_is() {
    let home = SealedHome::new();
    let account = SyncedSettings {
        theme: Some("dark".into()),
        ..Default::default()
    };
    let usable = computer(&home, "", "background_color = \"#101010\"\n")
        .usable(&account)
        .unwrap();
    assert_eq!(usable.settings.theme, None);
    assert_eq!(
        usable.held_back,
        [(SyncedField::Theme, HeldBack::BackgroundColor)]
    );

    let computer = computer(&home, "", "");
    assert_eq!(
        computer.usable(&account).unwrap().settings.theme.as_deref(),
        Some("dark")
    );
    let usable = computer
        .usable(&SyncedSettings {
            theme: Some("not-a-theme-yet".into()),
            language: Some("tlh".into()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(usable.settings, SyncedSettings::default());
    assert_eq!(usable.held_back.len(), 2);
}

#[test]
fn a_broken_settings_file_stops_reading_and_writing() {
    let home = SealedHome::new();
    let broken = "theme = [";
    let computer = computer(&home, "", broken);
    let change = SyncedSettings {
        theme: Some("dark".into()),
        ..Default::default()
    };
    assert!(computer.read().is_err());
    assert!(computer.usable(&change).is_err());
    assert!(computer.apply(&change).is_err());
    assert_eq!(
        std::fs::read_to_string(home.codewhale_home().join("settings.toml")).unwrap(),
        broken
    );
}

#[test]
fn applying_changes_the_four_settings_and_keeps_everything_else() {
    let home = SealedHome::new();
    let computer = computer(
        &home,
        &format!(
            "provider = \"zai\"\n[providers.zai]\nmodel = \"GLM-5.2\"\napi_key = \"{CANARY}\"\n[providers.openai]\nbase_url = \"https://proxy.example/v1\"\n"
        ),
        "theme = \"underwater\"\n[[pinned_models]]\nprovider = \"zai\"\nmodel = \"GLM-5.2\"\nlabel = \"Mine\"\n[[pinned_models]]\nprovider = \"openai\"\nmodel = \"gpt-5.6\"\n",
    );
    computer
        .apply(&SyncedSettings {
            theme: Some("dark".into()),
            model_preferences: None,
            language: Some("ja".into()),
            default_model: Some(model("zai", "GLM-5.1")),
            pinned_models: Some(vec![
                model("deepseek", "deepseek-flash"),
                model("zai", "GLM-5.2"),
            ]),
        })
        .unwrap();

    let settings = Settings::load_persisted_read_only().unwrap();
    assert_eq!(settings.theme, "dark");
    assert_eq!(settings.locale, "ja");
    let pins: Vec<_> = settings
        .pinned_models
        .iter()
        .map(|pin| {
            (
                pin.provider.as_str(),
                pin.model.as_str(),
                pin.label.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        pins,
        [
            ("deepseek", "deepseek-flash", None),
            ("zai", "GLM-5.2", Some("Mine")),
            ("openai", "gpt-5.6", None),
        ],
        "labels and pins that stay here are kept"
    );
    let config = saved(&home, "config.toml");
    assert_eq!(config["provider"].as_str(), Some("zai"));
    assert_eq!(
        config["providers"]["zai"]["model"].as_str(),
        Some("GLM-5.1")
    );
    assert_eq!(config["providers"]["zai"]["api_key"].as_str(), Some(CANARY));
    assert_eq!(
        config["providers"]["openai"]["base_url"].as_str(),
        Some("https://proxy.example/v1")
    );
}

#[test]
fn the_sync_record_sits_beside_the_settings_it_describes() {
    let home = SealedHome::new();
    let path = computer(&home, "", "").state_path().unwrap();
    assert_eq!(path, home.codewhale_home().join("settings.sync.json"));
}

#[test]
fn provider_policies_sync_without_sending_account_models_or_replacing_other_routes() {
    use codewhale_account_cli::settings_sync::PortablePreference;
    let home = SealedHome::new();
    let local = computer(
        &home,
        "provider = 'deepseek'\n[providers.deepseek]\nmodel_policy = 'recommended'\n[providers.openai]\nbase_url = 'https://private.example/v1'\nmodel_policy = 'pinned'\nmodel = 'internal'\n",
        "",
    );
    let view = local.read().unwrap();
    assert!(view.settings.default_model.is_none());
    let choices = view.settings.model_preferences.unwrap();
    assert_eq!(choices.len(), 1);
    assert_eq!(
        choices.get("deepseek"),
        Some(&PortablePreference::Recommended {})
    );
    let remote = SyncedSettings {
        default_model: Some(model("deepseek", "deepseek-v4-pro")),
        model_preferences: Some(
            [(
                "anthropic".into(),
                PortablePreference::LatestFamily {
                    model_family: "sonnet".into(),
                },
            )]
            .into_iter()
            .collect(),
        ),
        ..Default::default()
    };
    let usable = local.usable(&remote).unwrap();
    assert!(usable.settings.default_model.is_none());
    local.apply(&usable.settings).unwrap();
    let config = saved(&home, "config.toml");
    assert_eq!(
        config["providers"]["deepseek"]["model_policy"].as_str(),
        Some("recommended")
    );
    assert_eq!(
        config["providers"]["anthropic"]["model_family"].as_str(),
        Some("sonnet")
    );
    assert_eq!(
        config["providers"]["openai"]["model"].as_str(),
        Some("internal")
    );
}
