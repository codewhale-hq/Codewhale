use codewhale_config::{
    ProviderKind, xiaomi_mimo_base_url_for_mode, xiaomi_mimo_mode_uses_standard_endpoint,
};

use super::{
    Config, ProviderIdentity, XIAOMI_MIMO_TOKEN_PLAN_AMS_BASE_URL,
    XIAOMI_MIMO_TOKEN_PLAN_CN_BASE_URL, XIAOMI_MIMO_TOKEN_PLAN_SGP_BASE_URL, normalize_base_url,
};

const XIAOMI_MIMO_STANDARD_ENV_VARS: &[&str] =
    &["XIAOMI_MIMO_API_KEY", "XIAOMI_API_KEY", "MIMO_API_KEY"];
const XIAOMI_MIMO_TOKEN_PLAN_ENV_VARS: &[&str] = &[
    "XIAOMI_MIMO_TOKEN_PLAN_API_KEY",
    "MIMO_TOKEN_PLAN_API_KEY",
    "XIAOMI_MIMO_API_KEY",
    "XIAOMI_API_KEY",
    "MIMO_API_KEY",
];

fn xiaomi_mimo_base_url_uses_token_plan(base_url: &str) -> bool {
    let normalized = normalize_base_url(base_url).to_ascii_lowercase();
    normalized == XIAOMI_MIMO_TOKEN_PLAN_CN_BASE_URL
        || normalized == XIAOMI_MIMO_TOKEN_PLAN_SGP_BASE_URL
        || normalized == XIAOMI_MIMO_TOKEN_PLAN_AMS_BASE_URL
}

fn xiaomi_mimo_base_url_is_pay_as_you_go(base_url: &str) -> bool {
    matches!(
        normalize_base_url(base_url).to_ascii_lowercase().as_str(),
        "https://api.xiaomimimo.com" | "https://api.xiaomimimo.com/v1"
    )
}

#[must_use]
pub fn xiaomi_mimo_env_api_key_vars(
    mode: Option<&str>,
    base_url: Option<&str>,
) -> &'static [&'static str] {
    let normalized_mode =
        mode.map(|value| value.trim().to_ascii_lowercase().replace(['_', ' '], "-"));
    let standard_selected = normalized_mode
        .as_deref()
        .is_some_and(xiaomi_mimo_mode_uses_standard_endpoint)
        || base_url.is_some_and(xiaomi_mimo_base_url_is_pay_as_you_go);
    if standard_selected {
        return XIAOMI_MIMO_STANDARD_ENV_VARS;
    }

    let token_plan_selected = normalized_mode
        .as_deref()
        .and_then(xiaomi_mimo_base_url_for_mode)
        .is_some()
        || base_url.is_some_and(xiaomi_mimo_base_url_uses_token_plan);
    if token_plan_selected {
        return XIAOMI_MIMO_TOKEN_PLAN_ENV_VARS;
    }

    XIAOMI_MIMO_TOKEN_PLAN_ENV_VARS
}

#[must_use]
pub fn xiaomi_mimo_env_api_key_named(
    mode: Option<&str>,
    base_url: Option<&str>,
) -> Option<(&'static str, String)> {
    codewhale_secrets::env_first(xiaomi_mimo_env_api_key_vars(mode, base_url))
}

pub(super) fn provider_env_vars_for_identity(
    config: &Config,
    identity: &ProviderIdentity,
) -> &'static [&'static str] {
    if identity.provider != ProviderKind::XiaomiMimo {
        return identity.provider.provider().env_vars();
    }
    let mode = config
        .provider_config_for(identity)
        .and_then(|entry| entry.mode.as_deref());
    xiaomi_mimo_env_api_key_vars(mode, Some(&config.base_url_for_route(identity)))
}

pub(super) fn provider_env_api_key_named_for_route(
    provider: ProviderKind,
    mode: Option<&str>,
    base_url: Option<&str>,
) -> Option<(&'static str, String)> {
    if provider == ProviderKind::XiaomiMimo {
        xiaomi_mimo_env_api_key_named(mode, base_url)
    } else {
        super::provider_env_api_key_named(provider)
    }
}

#[must_use]
pub fn provider_env_api_key_var_for_route(
    provider: ProviderKind,
    mode: Option<&str>,
    base_url: Option<&str>,
) -> Option<&'static str> {
    provider_env_api_key_named_for_route(provider, mode, base_url).map(|(name, _)| name)
}
