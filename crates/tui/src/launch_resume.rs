use std::path::Path;
use std::sync::Arc;

use anyhow::{Result, anyhow};
use codewhale_account_cli::{
    AccountClient, CloudModelChoice, CloudSessionOpenError, is_cloud_session_id,
};
use codewhale_config::ProviderKind;
use codewhale_engine::session_manager::{self, SessionManager};
use codewhale_localization::{MessageId, tr};
use codewhale_runtime::config::{
    Config, explicit_launch_model_override, explicit_launch_provider_override,
};

use crate::{
    Cli, effective_config_profile, exit_refused, join_prompt_parts,
    latest_session_id_for_workspace, pick_session_id, prepare_interactive_config,
    run_interactive_prepared,
    tui::{self, thread_start::CloudLaunch},
};

/// Resolve the opt-in auto-resume setting into a session id plus a receipt.
///
/// Deliberately scoped to the plain interactive launch. `codewhale "do X"`
/// (top-level prompt) and `codewhale exec` are not covered: silently prefixing
/// a one-shot task with a prior conversation would change what is sent to the
/// model, which is not a layout preference the user opted into.
pub(crate) fn resolve_auto_resume(
    workspace: &Path,
    enabled: bool,
) -> (Option<String>, Option<String>) {
    use codewhale_engine::session_resume::{ResumeRequest, decide_auto_resume};

    if !enabled {
        return (None, None);
    }
    let Ok(manager) = SessionManager::default_location() else {
        return (None, None);
    };
    let decision = decide_auto_resume(true, &ResumeRequest::default(), workspace, &manager);
    (
        decision.session_id().map(str::to_string),
        decision.status_message(),
    )
}

pub(crate) async fn refuse_resume_mode_mismatch(
    cli: &Cli,
    config: &Config,
    selector: &str,
    workspace: &Path,
) {
    if cli.conversation_mode.is_none() {
        return;
    }
    let locale = codewhale_localization::resolve_locale("auto");
    let outcome = match tui::conversation_mode::load_saved_for_resume(locale, selector, workspace) {
        Ok(saved) => {
            tui::conversation_mode::launch_conversation_mode(
                config,
                locale,
                cli.conversation_mode.as_deref(),
                Some(&saved),
            )
            .await
        }
        Err(message) => Err(message),
    };
    if let Err(message) = outcome {
        exit_refused("codewhale", &message);
    }
}

pub fn resumes_from_the_cloud(args: &[String]) -> bool {
    let id = match args {
        [flag, ..] if flag == "--cloud" => return true,
        [flag, id, ..] if flag == "--resume" => id,
        [id] => id,
        _ => return false,
    };
    is_cloud_session_id(id) && !is_local_session(id)
}

pub fn names_a_cloud_session(id: &str) -> bool {
    uuid::Uuid::try_parse(id).is_ok() && resumes_from_the_cloud(&[id.to_string()])
}

pub fn cloud_flag_refusal(flag: &str) -> String {
    tr(
        codewhale_localization::resolve_locale("auto"),
        MessageId::CloudFlagUnused,
    )
    .replace("{flag}", flag)
}

fn is_local_session(selector: &str) -> bool {
    selector == "latest"
        || SessionManager::default_location()
            .map_or(true, |manager| has_local_candidate(&manager, selector))
}

fn has_local_candidate(manager: &SessionManager, selector: &str) -> bool {
    if uuid::Uuid::try_parse(selector).is_ok()
        && (manager.session_document_exists(selector) || manager.session_has_checkpoint(selector))
    {
        return true;
    }
    !matches!(
        manager.resolve_recoverable_session_id_prefix(selector),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound
    )
}

pub(crate) async fn cloud_session(cli: &Cli, selector: Option<&str>) -> Option<CloudLaunch> {
    let id = selector.filter(|id| is_cloud_session_id(id) && !is_local_session(id))?;
    let locale = codewhale_localization::resolve_locale("auto");
    let profile = effective_config_profile(cli);
    let thread = id.to_string();
    let opened = tokio::task::spawn_blocking(move || {
        AccountClient::new(profile.as_deref(), None)
            .map_err(|_| CloudSessionOpenError::Unreachable)?
            .open_cloud_session(&thread)
    })
    .await
    .unwrap_or(Err(CloudSessionOpenError::Unreachable));
    match opened {
        Ok(session) => Some(CloudLaunch::Session(Box::new(session))),
        Err(error) => exit_refused(
            "codewhale",
            &tr(
                locale,
                match error {
                    CloudSessionOpenError::SignedOut => MessageId::CloudOpenSignedOut,
                    CloudSessionOpenError::SignInLimited { enrolled: true } => {
                        MessageId::CloudSignInLimited
                    }
                    CloudSessionOpenError::SignInLimited { enrolled: false } => {
                        MessageId::CloudSignInLimitedSetting
                    }
                    CloudSessionOpenError::NotFound => MessageId::CloudOpenNotFound,
                    CloudSessionOpenError::NoComputer => MessageId::CloudOpenNoComputer,
                    CloudSessionOpenError::Unreachable => MessageId::CloudOpenUnreachable,
                },
            )
            .replace("{id}", id),
        ),
    }
}

pub(crate) fn initial_model(config: &Config, resuming: bool) -> Result<String> {
    if resuming {
        return Ok(codewhale_engine::model_preference::launch_model(config));
    }
    Ok(interactive_launch_model(config)
        .map_err(anyhow::Error::msg)?
        .unwrap_or_default())
}

pub(crate) fn follows_family(config: &Config) -> bool {
    use codewhale_engine::model_preference::{ModelPreference, preference, uses_policy};
    config.active_provider_identity().is_ok_and(|identity| {
        uses_policy(config, &identity)
            && matches!(
                preference(config, &identity),
                ModelPreference::LatestFamily(family) if !family.trim().is_empty()
            )
    })
}

pub(crate) fn interactive_launch_model(config: &Config) -> Result<Option<String>, String> {
    use codewhale_engine::local_ollama::{NO_CHAT_MODEL, NOT_ANSWERING};

    match codewhale_engine::model_preference::try_launch_model(config) {
        Err(reason)
            if matches!(reason.as_str(), NOT_ANSWERING | NO_CHAT_MODEL)
                && config.active_provider_identity().is_ok_and(|identity| {
                    identity.provider == ProviderKind::Ollama && identity.key.as_str() == "ollama"
                }) =>
        {
            Ok(Some(
                codewhale_config::descriptors::defaults::DEFAULT_OLLAMA_MODEL.to_owned(),
            ))
        }
        Err(_)
            if follows_family(config)
                || codewhale_engine::model_preference::unavailable_launch_recommendation(
                    config,
                )
                .is_some() =>
        {
            Ok(None)
        }
        result => result.map(Some),
    }
}

pub(crate) async fn refresh_model_catalogs(cli: &Cli, config: &Config) {
    // Seed ProviderLake from the secret-free Models.dev disk cache before any
    // picker/inventory read, then kick a best-effort background refresh (#4187).
    // Failures are quiet: bundled catalog rows always remain available.
    codewhale_engine::models_dev_live::maybe_load_persisted_cache();
    codewhale_engine::models_dev_live::spawn_background_refresh_if_enabled(
        config.catalog_auto_refresh_enabled(),
    );
    if cli.cloud {
        return;
    }
    let identity = config.active_provider_identity().ok();
    if cli.agent.is_none()
        && identity
            .as_ref()
            .is_some_and(|route| route.provider == codewhale_config::ProviderKind::OpencodeGo)
        && codewhale_runtime::config::explicit_launch_model_override()
            .is_some_and(|model| !model.eq_ignore_ascii_case("auto"))
    {
        codewhale_engine::provider_lake::refresh_account_catalog_before_first_request(config).await;
    } else {
        codewhale_engine::client::CodewhaleClient::spawn_active_provider_catalog_refresh(config);
    }
    // The picker lists every configured route, so the relays this session is
    // not currently on are probed too; otherwise a relay's roster stays empty
    // until the user switches to it.
    codewhale_engine::client::CodewhaleClient::spawn_configured_provider_catalog_refresh(config);
    codewhale_engine::codex_model_cache::spawn_refresh_if_stale(config);
}

pub(crate) async fn run_in_the_cloud(
    cli: &Cli,
    config: &Config,
    pending_telemetry_notice: Option<codewhale_engine::telemetry_notice::PendingTelemetryNotice>,
    plugin_registry: Arc<codewhale_plugins::PluginRegistry>,
) -> Result<()> {
    let mut prepared = prepare_interactive_config(cli, config, true)?;
    prepared.cloud = Some(cloud_task(
        (!cli.prompt.is_empty()).then(|| join_prompt_parts(&cli.prompt)),
    ));
    run_interactive_prepared(
        cli,
        prepared,
        None,
        None,
        None,
        pending_telemetry_notice,
        plugin_registry,
    )
    .await
}

fn cloud_task(task: Option<String>) -> CloudLaunch {
    let provider = explicit_launch_provider_override().map(|id| {
        ProviderKind::parse(&id).unwrap_or_else(|| {
            exit_refused(
                "codewhale",
                &tr(
                    codewhale_localization::resolve_locale("auto"),
                    MessageId::CloudKeyNotPortable,
                )
                .replace("{provider}", &id),
            )
        })
    });
    CloudLaunch::Task {
        task: task.filter(|task| !task.trim().is_empty()),
        model: CloudModelChoice {
            provider,
            model: explicit_launch_model_override(),
        },
    }
}

pub(crate) fn resolve_session_id(
    session_id: Option<String>,
    last: bool,
    workspace: &Path,
) -> Result<String> {
    if last {
        return latest_session_id_for_workspace(workspace)?.ok_or_else(|| {
            let hint = SessionManager::default_location()
                .ok()
                .and_then(|manager| manager.missing_workspace_session_hint(workspace))
                .map(|missing| {
                    format!(
                        " If you renamed {}, preview the move with `codewhale sessions migrate --old-path {} --new-path {} --dry-run`.",
                        missing.display(),
                        session_manager::shell_quote_path(&missing),
                        session_manager::shell_quote_path(workspace),
                    )
                })
                .unwrap_or_default();
            anyhow!(
                "No saved sessions found for workspace {}. Use `codewhale sessions` to list all sessions, or `codewhale resume <SESSION_ID>` to resume one explicitly.{hint}",
                workspace.display()
            )
        });
    }
    if let Some(id) = session_id {
        return Ok(id);
    }
    pick_session_id()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mounted_session_id_cannot_retarget_a_new_prefix_match() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let manager = SessionManager::new(dir.path().join("sessions"))?;
        let mut saved = session_manager::create_saved_session(&[], "test", dir.path(), 0, None);
        saved.metadata.id = "mounted-123".to_string();
        manager.save_session(&saved)?;
        let mut second = session_manager::create_saved_session(&[], "test", dir.path(), 0, None);
        second.metadata.id = "mounted-1234".to_string();
        manager.save_session(&second)?;
        assert!(manager.attach_session_by_prefix("mounted-").is_err());
        let (attached, lease) = manager.attach_session(&saved.metadata.id)?;
        assert_eq!(attached.session.metadata.id, saved.metadata.id);
        drop(lease);
        assert!(manager.attach_session("mounted-12").is_err());
        Ok(())
    }

    #[test]
    fn local_launch_recognizes_documents_checkpoints_and_prefixes() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let manager = SessionManager::new(dir.path().join("sessions"))?;
        let saved = session_manager::create_saved_session(&[], "test", dir.path(), 0, None);
        let recovering = session_manager::create_saved_session(&[], "test", dir.path(), 0, None);
        manager.save_session(&saved)?;
        manager.save_checkpoint(&recovering)?;
        for session in [&saved, &recovering] {
            let id = &session.metadata.id;
            assert!(has_local_candidate(&manager, id));
            assert!(has_local_candidate(&manager, &id[..12]));
        }
        assert!(!has_local_candidate(
            &manager,
            &uuid::Uuid::new_v4().to_string()
        ));
        Ok(())
    }
}
