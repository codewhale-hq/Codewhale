use super::*;

pub(super) fn search_provider_display(config: &Config, app: &App) -> String {
    let locale = app.ui_locale;
    if app.search_override(config).is_some() {
        let active = app
            .tr(MessageId::ConfigCommandSource)
            .replace(
                "{value}",
                app.search_config(config).search_provider().as_str(),
            )
            .replace("{source}", &app.tr(MessageId::ConfigScopeSession));
        let saved = config
            .search
            .as_ref()
            .and_then(|s| s.provider)
            .map_or("any", SearchProvider::as_str);
        return format!("{active} · {} {saved}", app.tr(MessageId::ConfigScopeSaved));
    }
    let resolved = config.search_provider_resolution();
    let source = match resolved.source {
        SearchProviderSource::Default => tr(locale, MessageId::ConfigDefaultValue)
            .trim_matches(&['(', ')'][..])
            .to_string(),
        SearchProviderSource::Config => "config.toml".to_string(),
        SearchProviderSource::EnvOverride => "CODEWHALE_SEARCH_PROVIDER".to_string(),
        // Same token doctor prints: the signal is a Tavily key, not a disk
        // pin, so never name `TAVILY_API_KEY` (the winner may have been a
        // generic `tvly-` `[search] api_key`).
        SearchProviderSource::TavilyKey => "tavily key".to_string(),
    };
    let active = tr(locale, MessageId::ConfigCommandSource)
        .replace("{value}", resolved.provider.as_str())
        .replace("{source}", &source);
    if config.saved_search_provider_is_outranked() {
        let saved = codewhale_runtime::config_persistence::config_toml_path(
            config.loaded_config_path.as_deref(),
        )
        .ok()
        .and_then(|path| codewhale_runtime::config::read_persisted_search_choice(&path).ok())
        .map(|choice| choice.provider.map_or("any", SearchProvider::as_str))
        .unwrap_or("—");
        format!(
            "{active} · {} {saved}",
            tr(locale, MessageId::ConfigScopeSaved)
        )
    } else {
        active
    }
}

pub(super) fn search_third_party_display(app: &App, config: &Config) -> String {
    let resolved = config.live_search_third_party_resolution(app.config_path.as_deref());
    let source = match resolved.source {
        SearchThirdPartySource::Default => tr(app.ui_locale, MessageId::ConfigDefaultValue)
            .trim_matches(&['(', ')'][..])
            .to_string(),
        SearchThirdPartySource::Config => "config.toml".to_string(),
        SearchThirdPartySource::Implied => "implied".to_string(),
    };
    tr(app.ui_locale, MessageId::ConfigCommandSource)
        .replace("{value}", resolved.value.as_str())
        .replace("{source}", &source)
}

pub(crate) fn set_search_third_party(app: &mut App, value: &str) -> ConfigReply {
    let reset = value.eq_ignore_ascii_case("reset");
    let Some(choice) =
        SearchThirdParty::parse(value).or_else(|| reset.then_some(SearchThirdParty::Ask))
    else {
        return ConfigReply::error(ConfigMessage::keyed_with(
            "config_command_invalid_value",
            vec![
                (
                    "key".to_string(),
                    ConfigMessage::literal("search.third_party"),
                ),
                ("value".to_string(), ConfigMessage::literal(value)),
                (
                    "choices".to_string(),
                    ConfigMessage::literal("ask, on, off, reset"),
                ),
            ],
        ));
    };
    let written = if reset {
        codewhale_runtime::config_persistence::persist_unset_table_key(
            app.config_path.as_deref(),
            "search",
            "third_party",
        )
    } else {
        persist_table_string_key(
            app.config_path.as_deref(),
            "search",
            "third_party",
            choice.as_str(),
        )
    };
    match written {
        Ok(path) => ConfigReply::message(format!(
            "search.third_party = {} (saved to {}). Profile and managed restrictions still apply.",
            if reset { "reset" } else { choice.as_str() },
            path.display()
        )),
        Err(err) => ConfigReply::error(ConfigMessage::keyed_with(
            "startup_default_not_saved",
            vec![
                (
                    "setting".to_string(),
                    ConfigMessage::literal("search.third_party"),
                ),
                ("error".to_string(), ConfigMessage::literal(err.to_string())),
            ],
        )),
    }
}

pub(crate) fn set_search_provider(app: &mut App, value: &str, persist: bool) -> ConfigReply {
    let provider = SearchProvider::parse(value);
    if provider.is_none() && !value.trim().eq_ignore_ascii_case("any") {
        return ConfigReply::error(ConfigMessage::keyed_with(
            "config_command_invalid_value",
            vec![
                ("key".to_string(), ConfigMessage::literal("search.provider")),
                ("value".to_string(), ConfigMessage::literal(value)),
                (
                    "choices".to_string(),
                    ConfigMessage::literal(format!("any, {}", SearchProvider::names_hint())),
                ),
            ],
        ));
    };

    match load_command_config(app) {
        Ok(config) if config.saved_search_provider_is_outranked() => {
            return ConfigReply::error(
                tr(app.ui_locale, MessageId::SearchProviderLocked).into_owned(),
            );
        }
        Err(reason) => return ConfigReply::error(reason),
        Ok(_) => {}
    }
    let scope = if persist {
        match codewhale_runtime::config_persistence::persist_search_selection(
            app.config_path.as_deref(),
            provider,
        ) {
            Ok(path) => ConfigMessage::concat(vec![
                ConfigMessage::keyed("config_scope_saved"),
                ConfigMessage::literal(format!(" {}", path.display())),
            ]),
            Err(err) => {
                return ConfigReply::error(ConfigMessage::keyed_with(
                    "startup_default_not_saved",
                    vec![
                        (
                            "setting".to_string(),
                            ConfigMessage::literal("search.provider"),
                        ),
                        ("error".to_string(), ConfigMessage::literal(err.to_string())),
                    ],
                ));
            }
        }
    } else {
        ConfigMessage::keyed("config_scope_session")
    };

    config_action_reply(
        ConfigMessage::keyed_with(
            "config_search_updated",
            vec![
                (
                    "value".to_string(),
                    ConfigMessage::literal(provider.map_or("any", SearchProvider::as_str)),
                ),
                ("scope".to_string(), scope),
            ],
        ),
        AppAction::UpdateSearchProvider {
            provider,
            session_only: !persist,
        },
    )
}
