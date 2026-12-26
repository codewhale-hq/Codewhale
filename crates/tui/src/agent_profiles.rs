use anyhow::{Context, Result, anyhow, bail};
use clap::{Args, Parser, Subcommand};
use codewhale_engine::fleet::profile::{
    AgentProfile, FleetProfileScope, parse_agent_profile_text, read_agent_profile_document,
    save_agent_profile_document, set_markdown_profile_route,
};
use codewhale_engine::fleet::roster::{
    FleetRoster, ProfileOrigin, project_agent_profiles_enabled, untrusted_folder_has_agent_profiles,
};
use codewhale_localization::{Locale, MessageId, tr};
use codewhale_runtime::config::{Config, is_workspace_trusted};
use std::path::Path;

pub(crate) fn project_destination_block(workspace: &Path) -> Option<MessageId> {
    if !project_agent_profiles_enabled() {
        Some(MessageId::FleetDestReasonNoProjectConfig)
    } else if !is_workspace_trusted(workspace) {
        Some(MessageId::FleetDestReasonFolderNotTrusted)
    } else {
        None
    }
}

pub(crate) fn project_save_refusal(workspace: &Path, locale: Locale) -> Option<String> {
    project_destination_block(workspace).map(|reason| {
        if reason == MessageId::FleetDestReasonNoProjectConfig {
            tr(locale, MessageId::FleetDestProjectDisabledSave).into_owned()
        } else {
            tr(locale, MessageId::FleetDestUnavailable).replace("{reason}", &tr(locale, reason))
        }
    })
}

#[derive(Args, Clone, Debug)]
pub(crate) struct AgentProfilesArgs {
    #[command(subcommand)]
    command: Option<AgentProfilesCommand>,
}

#[derive(Clone, Debug, Subcommand)]
enum AgentProfilesCommand {
    #[command(about = "List saved agent profiles")]
    List,
    #[command(about = "Inspect a profile by stable ID")]
    Show { id: String },
    #[command(about = "Save an exact provider and model in a profile")]
    Route {
        id: String,
        provider: String,
        model: String,
    },
}

#[derive(Parser)]
#[command(name = "/agents")]
struct AgentProfilesSlash {
    #[command(flatten)]
    args: AgentProfilesArgs,
}

pub(crate) fn parse_slash(input: &str) -> Result<AgentProfilesArgs> {
    let parsed = AgentProfilesSlash::try_parse_from(
        std::iter::once("/agents").chain(input.split_whitespace()),
    )?;
    Ok(parsed.args)
}

pub(crate) fn run(
    workspace: &Path,
    config: &Config,
    plugins: &codewhale_plugins::PluginRegistry,
    args: AgentProfilesArgs,
    locale: Locale,
) -> Result<String> {
    let profiles = FleetRoster::load_agent_library(&config.fleet_config(), workspace, plugins);
    match args.command.unwrap_or(AgentProfilesCommand::List) {
        AgentProfilesCommand::List => {
            let mut rows: Vec<_> = profiles
                .members()
                .iter()
                .filter(|profile| profile.origin != ProfileOrigin::BuiltIn)
                .map(|profile| profile_summary(profile, locale))
                .chain(profiles.profile_load_issues().iter().map(|issue| {
                    format!(
                        "{} · invalid {} profile · {}",
                        display(&issue.id),
                        issue.origin,
                        display(&issue.source.display().to_string())
                    )
                }))
                .collect();
            if untrusted_folder_has_agent_profiles(workspace) {
                rows.push(format!(
                    "{} {}",
                    tr(locale, MessageId::TrustStartupAgents),
                    tr(locale, MessageId::TrustStartupSteps)
                ));
            }
            if rows.is_empty() {
                return Ok(
                    "No saved profiles. Add a Markdown or TOML file in your agents directory."
                        .into(),
                );
            }
            Ok(rows.join("\n"))
        }
        AgentProfilesCommand::Show { id } => {
            let profile = profiles
                .resolve_member(&format!("member:{id}"))?
                .with_context(|| format!("Agent profile {:?} is unavailable", display(&id)))?;
            Ok(format!(
                "{}\n\n{}\n{}",
                profile_summary(profile, locale),
                display(profile.description.as_deref().unwrap_or("")),
                display(&profile.source.display().to_string())
            ))
        }
        AgentProfilesCommand::Route {
            id,
            provider,
            model,
        } => {
            let profile = profiles
                .resolve_member(&format!("member:{id}"))?
                .with_context(|| format!("Agent profile {:?} is unavailable", display(&id)))?;
            let scope = match profile.origin {
                ProfileOrigin::Personal => FleetProfileScope::Personal,
                ProfileOrigin::Workspace
                    if project_agent_profiles_enabled() && is_workspace_trusted(workspace) =>
                {
                    FleetProfileScope::Project
                }
                _ => bail!("Edit a personal or trusted project profile to save a route"),
            };
            let raw = read_agent_profile_document(scope, workspace, &profile.source)?
                .context("Profile moved on disk. Reopen /agents and retry.")?;
            let snapshot = parse_agent_profile_text(&profile.source, &raw)?;
            anyhow::ensure!(
                snapshot.id == profile.id,
                "Profile identity changed. Reopen /agents before saving."
            );
            anyhow::ensure!(
                snapshot.profile.external_agent.is_none(),
                "External agent profiles own their own model routing"
            );
            anyhow::ensure!(
                !model.eq_ignore_ascii_case("auto"),
                "Choose a concrete model"
            );
            let identity = config
                .resolve_provider_pin_identity(&provider)
                .map_err(|_| anyhow!("Provider is unavailable: {}", display(&provider)))?;
            if identity.provider == codewhale_config::ProviderKind::OpencodeGo {
                tokio::runtime::Handle::try_current()?.block_on(
                    codewhale_engine::provider_lake::update_provider_catalog(config, &identity),
                );
                let status = codewhale_engine::provider_catalog_live::status_for_route(
                    identity.provider,
                    identity.key.as_str(),
                    &config.base_url_for_route(&identity),
                );
                anyhow::ensure!(
                    matches!(status, codewhale_config::catalog::CatalogStatus::Fresh),
                    "Go inventory {} is unavailable ({status:?})",
                    identity.key
                );
            }
            let route = codewhale_engine::route_runtime::resolve_runtime_route_for_identity(
                config,
                &identity,
                Some(&model),
            )
            .map_err(anyhow::Error::msg)?
            .validate()
            .map_err(anyhow::Error::msg)?;
            let provider = route.identity.key.as_str();
            let model = route.candidate.wire_model_id().as_str();
            let next = if profile.source.extension().is_some_and(|ext| ext == "md") {
                set_markdown_profile_route(
                    &profile.source,
                    &raw,
                    Some(provider),
                    Some(model),
                    snapshot.profile.reasoning_effort.as_deref(),
                )?
            } else {
                let mut document: toml_edit::DocumentMut = raw.parse()?;
                for alias in ["model", "model_hint", "model_id"] {
                    document.remove(alias);
                }
                document["provider"] = toml_edit::value(provider);
                document["model"] = toml_edit::value(model);
                document.to_string()
            };
            if scope == FleetProfileScope::Project {
                anyhow::ensure!(
                    is_workspace_trusted(workspace),
                    "Project trust changed. Reopen /agents before saving."
                );
            }
            save_agent_profile_document(
                scope,
                workspace,
                &profile.source,
                Some(&raw),
                &profile.id,
                &next,
            )?;
            Ok(format!(
                "{} · {} / {}",
                display(&profile.id),
                display(provider),
                display(model)
            ))
        }
    }
}

fn profile_summary(profile: &AgentProfile, locale: Locale) -> String {
    let route = if let Some(agent) = profile.profile.external_agent.as_deref() {
        let transport = profile
            .profile
            .external_agent_transport
            .as_deref()
            .map(|value| format!(" · {}", display(value).to_ascii_uppercase()))
            .unwrap_or_default();
        let model = profile
            .profile
            .model
            .as_deref()
            .map(display)
            .unwrap_or_else(|| tr(locale, MessageId::SavedAgentHarnessDefault).into_owned());
        format!("{}{transport} / {model}", display(agent))
    } else {
        format!(
            "{} / {}",
            display(profile.profile.provider.as_deref().unwrap_or("inherit")),
            display(profile.profile.model.as_deref().unwrap_or("inherit"))
        )
    };
    format!(
        "{} · {} · {} · {route}",
        display(&profile.id),
        profile.origin,
        display(&profile.profile.role.name)
    )
}

pub(crate) fn display(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).take(240).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_library_reads_markdown_and_toml_without_starting_a_run() {
        let _home = codewhale_runtime::test_support::SealedHome::new();
        let directory = codewhale_engine::fleet::profile::personal_agent_profile_dir().unwrap();
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(
            directory.join("scope-review.md"),
            "---\nname: scope-review\ndescription: Review changes\n---\nLook for regressions.\n",
        )
        .unwrap();
        std::fs::write(
            directory.join("scope-build.toml"),
            "id = \"scope-build\"\nmodel = \"deepseek-v4-pro\"\n",
        )
        .unwrap();
        std::fs::write(directory.join("acp-member.toml"),"id='acp-member'\nmodel='model-b'\n[whale]\nexternal_agent_id='devin'\nexternal_agent_transport='acp'\n").unwrap();
        let workspace = tempfile::tempdir().unwrap();
        let config = Config::default();
        let plugins = codewhale_plugins::PluginRegistry::empty(workspace.path());
        let list = run(
            workspace.path(),
            &config,
            &plugins,
            parse_slash("").unwrap(),
            Locale::En,
        )
        .unwrap();
        assert!(list.contains("scope-review"), "{list}");
        assert!(list.contains("scope-build"), "{list}");
        assert!(list.contains("devin · ACP / model-b"), "{list}");
        let external = run(
            workspace.path(),
            &config,
            &plugins,
            parse_slash("show acp-member").unwrap(),
            Locale::En,
        )
        .unwrap();
        assert!(external.contains("devin · ACP / model-b"), "{external}");
        let details = run(
            workspace.path(),
            &config,
            &plugins,
            parse_slash("show scope-review").unwrap(),
            Locale::En,
        )
        .unwrap();
        assert!(details.contains("Review changes"), "{details}");
        assert!(!workspace.path().join(".codewhale/fleet.jsonl").exists());
        assert!(!list.contains("/trust on --save"), "{list}");

        let folder_profiles = workspace.path().join(".codewhale/agents");
        std::fs::create_dir_all(&folder_profiles).unwrap();
        std::fs::write(
            folder_profiles.join("folder-review.toml"),
            "id = \"folder-review\"\n",
        )
        .unwrap();
        let list_profiles = || {
            run(
                workspace.path(),
                &config,
                &plugins,
                parse_slash("list").unwrap(),
                Locale::En,
            )
            .unwrap()
        };
        let untrusted = list_profiles();
        assert!(!untrusted.contains("folder-review"), "{untrusted}");
        assert!(untrusted.contains("scope-review"), "{untrusted}");
        assert!(untrusted.contains("/trust on --save"), "{untrusted}");
        crate::test_support::trust_workspace(workspace.path());
        let trusted = list_profiles();
        assert!(trusted.contains("folder-review"), "{trusted}");
        assert!(!trusted.contains("/trust on --save"), "{trusted}");
    }
}
