use super::{AgentProfile, Config, FleetTaskSpec, ProviderKind, resolve_fleet_provider_identity};
use anyhow::anyhow;

pub(super) fn unresolved(
    task: &FleetTaskSpec,
    profile: Option<&AgentProfile>,
    config: Option<&Config>,
    model: &str,
    source: &str,
    pinned: bool,
    explicit_provider: Option<&str>,
) -> anyhow::Error {
    let provider = explicit_provider
        .map(|provider| format!("provider=`{provider}`"))
        .unwrap_or_else(|| {
            "no explicit provider (resolves against the session/default provider)".to_owned()
        });
    if pinned {
        return anyhow!(
            "Fleet task `{}` pins model `{model}` with {provider} (source={source}), but that route does not \
             resolve to a real model on any configured provider, so the worker cannot launch. \
             The runtime never infers a provider from a model's spelling — set an explicit \
             provider for this model in the profile, or switch the role to `inherit`.",
            task.id
        );
    }
    if let Some(config) = config
        && let Ok(identity) = resolve_fleet_provider_identity(config, task.worker.as_ref(), profile)
        && identity.provider != ProviderKind::Custom
    {
        return anyhow!(
            "Fleet task `{}` cannot use inherited model `{model}` on `{key}`. \
             In Codewhale, check `/connect {key}` and select an available model with `/model`.",
            task.id,
            key = identity.key
        );
    }
    anyhow!(
        "Fleet task `{}` cannot resolve its inherited model `{model}` with {provider} \
         (source={source}). Check the provider and attach the live route config for custom providers.",
        task.id,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inherited_model_recovery_names_the_selected_provider_without_guessing_from_the_model() {
        let task: FleetTaskSpec = serde_json::from_str(
            r#"{"id":"lint","name":"Lint","instructions":"Check formatting"}"#,
        )
        .unwrap();
        let config: Config = toml::from_str(r#"provider = "deepseek""#).unwrap();
        let message = unresolved(
            &task,
            None,
            Some(&config),
            "team-alias",
            "run.model",
            false,
            None,
        )
        .to_string();
        for expected in ["lint", "team-alias", "/connect deepseek", "/model"] {
            assert!(message.contains(expected), "{message}");
        }
        assert!(!message.contains("custom providers"), "{message}");
        let custom = unresolved(
            &task,
            None,
            None,
            "team-alias",
            "run.model",
            false,
            Some("local-test"),
        )
        .to_string();
        assert!(
            custom.contains("local-test") && custom.contains("live route config"),
            "{custom}"
        );
        assert!(!custom.contains("/connect deepseek"), "{custom}");
    }
}
