//! Saved settings beside the settings this launch would actually use.

use crate::*;
use codewhale_engine::runtime_options::PermissionMode;
use codewhale_execpolicy::ApprovalMode;
use codewhale_runtime::settings::Settings;

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub(crate) struct EffectiveSetting {
    pub(crate) setting: &'static str,
    pub(crate) saved: Option<String>,
    pub(crate) effective: Option<String>,
    pub(crate) source: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) via: Option<String>,
}

impl EffectiveSetting {
    pub(crate) fn overridden(&self) -> bool {
        self.via.is_some() || !matches!(self.source, "default" | "saved")
    }

    fn saved_if(mut self, configured: bool) -> Self {
        if !configured {
            self.saved = None;
            if self.source == "saved" {
                self.source = "default";
            }
        }
        self
    }

    fn line(&self) -> String {
        format!(
            "{} = {} (from {}; saved: {})",
            self.setting,
            self.effective.as_deref().unwrap_or("not set"),
            self.via.as_deref().unwrap_or(self.source),
            self.saved.as_deref().unwrap_or("not set"),
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub(crate) struct EffectiveRuntime {
    pub(crate) settings: Vec<EffectiveSetting>,
    pub(crate) launch_flags: Vec<&'static str>,
    pub(crate) launch_conflict: Option<String>,
}

struct Layers<'a> {
    flags: &'a [&'static str],
    managed: bool,
    project: &'a [(&'static str, bool)],
}

impl Layers<'_> {
    fn row(
        &self,
        setting: &'static str,
        flag: &'static str,
        env: &[&str],
        saved: Option<String>,
        effective: Option<String>,
        env_won: Option<bool>,
    ) -> EffectiveSetting {
        let exported = env.iter().find_map(|name| {
            std::env::var(name)
                .ok()
                .filter(|value| !value.trim().is_empty())
                .map(|value| (*name, value))
        });
        let flagged = self.flags.contains(&flag);
        let applied = exported.as_ref().is_some_and(|(_, value)| {
            env_won.unwrap_or_else(|| {
                effective
                    .as_deref()
                    .is_some_and(|now| now.eq_ignore_ascii_case(value.trim()))
            })
        });
        let (source, via) = if self.project.contains(&(setting, true)) {
            ("project", Some("project config".to_string()))
        } else if applied && flagged {
            ("flag", Some(flag.to_string()))
        } else if applied {
            (
                "environment",
                exported.map(|(name, _)| format!("environment {name}")),
            )
        } else if effective == saved {
            (if saved.is_some() { "saved" } else { "default" }, None)
        } else if self.managed {
            ("managed", Some("managed config".to_string()))
        } else {
            ("project", Some("project config".to_string()))
        };
        EffectiveSetting {
            setting,
            saved,
            effective,
            source,
            via,
        }
    }
}

fn approval_name(mode: ApprovalMode) -> &'static str {
    match mode {
        ApprovalMode::Suggest => "ask",
        ApprovalMode::AcceptEdits => "accept-edits",
        ApprovalMode::Auto => "auto-review",
        ApprovalMode::Bypass => "full-access",
        ApprovalMode::Never => "never",
    }
}

fn startup_permission_mode(config: &Config, settings: &Settings) -> &'static str {
    if config.yolo.unwrap_or(false) && config.approval_policy.is_none() {
        return approval_name(ApprovalMode::Bypass);
    }
    if settings.default_mode.eq_ignore_ascii_case("plan") {
        return PermissionMode::Plan.as_str();
    }
    let policy = config
        .approval_policy
        .as_deref()
        .map(|policy| ApprovalMode::from_config_value(policy).unwrap_or(ApprovalMode::Suggest));
    let posture = settings
        .permission_posture
        .as_deref()
        .and_then(ApprovalMode::from_config_value)
        .filter(|mode| !(config.auto_review_disabled() && *mode == ApprovalMode::Auto));
    approval_name(policy.or(posture).unwrap_or(ApprovalMode::AcceptEdits))
}

fn permission_row(
    options: &RuntimeOptions,
    saved: &Config,
    config: &Config,
    settings: &Settings,
) -> EffectiveSetting {
    let saved_mode = startup_permission_mode(saved, settings);
    let base = startup_permission_mode(config, settings);
    let policy_allows_flag =
        config.approval_policy.is_none() || config.approval_policy == saved.approval_policy;
    let (effective, source, via) = match options.permission_mode {
        Some(mode) if mode == PermissionMode::Plan || policy_allows_flag => {
            (mode.as_str(), "flag", Some("--permission-mode".to_string()))
        }
        _ if options.yolo && base == "full-access" => {
            (base, "flag", Some("--full-access".to_string()))
        }
        _ if base != saved_mode => (
            base,
            "approval_policy",
            Some("the approval policy or Full Access setting in force".to_string()),
        ),
        _ if saved.approval_policy.is_some()
            || saved.yolo.is_some()
            || settings.permission_posture.is_some() =>
        {
            (base, "saved", None)
        }
        _ => (base, "default", None),
    };
    EffectiveSetting {
        setting: "permission_mode",
        saved: Some(saved_mode.to_string()),
        effective: Some(effective.to_string()),
        source,
        via,
    }
}

fn saved_config(path: Option<&Path>, profile: Option<&str>, settings: &Settings) -> Option<Config> {
    let resolved =
        codewhale_runtime::config::resolve_load_config_path(path.map(Path::to_path_buf)).ok()?;
    let mut saved = match resolved
        .as_deref()
        .map(read_user_config_file)
        .transpose()
        .ok()?
        .flatten()
    {
        Some(contents) => Config::from_saved_document(&contents, profile).ok()?,
        None => Config::default(),
    };
    if profile.is_none() && path.is_none() {
        saved.apply_saved_selection(settings);
    }
    Some(saved)
}

fn max_subagents(config: &Config) -> usize {
    config.active_provider_identity().map_or_else(
        |_| config.max_subagents(),
        |identity| config.max_subagents_for_provider(&identity),
    )
}

fn configured_limit(config: &Config) -> Option<usize> {
    config
        .active_provider_identity()
        .ok()
        .and_then(|identity| config.subagent_provider_config(&identity))
        .and_then(|limits| limits.max_concurrent)
        .or_else(|| {
            config
                .subagents
                .as_ref()
                .and_then(|limits| limits.max_concurrent)
        })
        .or(config.max_subagents)
}

fn features(config: &Config) -> impl Iterator<Item = (&'static str, bool)> {
    let enabled = config.features();
    codewhale_runtime::features::FEATURES
        .iter()
        .map(move |feature| (feature.key, enabled.enabled(feature.id)))
}

pub(crate) fn apply_max_subagents(config: &mut Config, options: &RuntimeOptions) {
    let Some(limit) = options.max_subagents else {
        return;
    };
    config.set_max_subagents_override(limit);
    if let Some(providers) = config
        .subagents
        .as_mut()
        .and_then(|subagents| subagents.providers.as_mut())
    {
        for provider in providers.values_mut() {
            provider.max_concurrent = None;
        }
    }
}

pub(crate) async fn effective_runtime(
    options: &RuntimeOptions,
    profile: Option<String>,
    config: &Config,
    workspace: &Path,
) -> Result<(EffectiveRuntime, Config)> {
    let config_path = options.config.clone();
    let no_project_config = options.no_project_config;
    let workspace = workspace.to_owned();
    let mut effective = config.clone();
    let (mut effective, saved, settings, launch_conflict) =
        tokio::task::spawn_blocking(move || {
            let settings = Settings::load_persisted_read_only().unwrap_or_default();
            let saved = saved_config(config_path.as_deref(), profile.as_deref(), &settings)
                .unwrap_or_default();
            merge_user_workspace_config(&mut effective, config_path, &workspace);
            let resolve_path = || {
                let root = workspace.join(".codewhale");
                let primary = root.join("config.toml");
                let legacy = workspace.join(".deepseek");
                if std::fs::symlink_metadata(&root).is_ok_and(|meta| meta.is_symlink())
                    || !std::fs::symlink_metadata(&primary)
                        .is_err_and(|err| err.kind() == io::ErrorKind::NotFound)
                    || !std::fs::symlink_metadata(&legacy).is_ok_and(|meta| meta.is_dir())
                {
                    return primary;
                }
                legacy.join("config.toml")
            };
            let mut conflict = None;
            if !no_project_config
                && let Err(error) = merge_project_config_from(
                    &mut effective,
                    &workspace,
                    settings.permission_posture.as_deref(),
                    resolve_path,
                )
            {
                conflict = Some(error.to_string());
            }
            (effective, saved, settings, conflict)
        })
        .await?;
    apply_max_subagents(&mut effective, options);
    let project = [
        (
            "max_subagents",
            max_subagents(&effective) != max_subagents(config),
        ),
        (
            "sandbox_mode",
            effective.sandbox_mode != config.sandbox_mode,
        ),
        (
            "approval_policy",
            effective.approval_policy != config.approval_policy,
        ),
        (
            "model",
            effective.default_text_model != config.default_text_model,
        ),
    ];
    let config = &effective;
    let layers = Layers {
        flags: &options.launch_flags,
        project: &project,
        managed: config.managed_config_path.is_some() || config.requirements_path.is_some(),
    };
    let provider = |config: &Config| {
        config
            .active_provider_identity()
            .ok()
            .map(|identity| identity.key.as_str().to_string())
            .or_else(|| config.provider.clone())
    };
    let model = |config: &Config| Some(config.default_model()).filter(|model| !model.is_empty());
    let endpoint = |config: &Config| {
        Some(config.active_route_base_url())
            .filter(|url| !url.is_empty())
            .map(|url| codewhale_config::structural_url_authority(&url))
    };

    let mut rows = vec![
        layers
            .row(
                "provider",
                "--provider",
                &["CODEWHALE_PROVIDER", "DEEPSEEK_PROVIDER"],
                provider(&saved),
                provider(config),
                Some(!config.route_provenance.provider_from_managed),
            )
            .saved_if(saved.provider.is_some()),
        layers
            .row(
                "model",
                "--model",
                &["CODEWHALE_MODEL", "DEEPSEEK_MODEL"],
                model(&saved),
                model(config),
                Some(!config.route_provenance.model_from_managed),
            )
            .saved_if(
                saved.default_text_model.is_some()
                    || saved.legacy_model.is_some()
                    || saved
                        .provider_config()
                        .is_some_and(|entry| entry.model.is_some()),
            ),
        layers
            .row(
                "base_url",
                "--base-url",
                &["CODEWHALE_BASE_URL", "DEEPSEEK_BASE_URL"],
                endpoint(&saved),
                endpoint(config),
                Some(true),
            )
            .saved_if(
                saved
                    .provider_config()
                    .is_some_and(|entry| entry.base_url.is_some()),
            ),
        permission_row(options, &saved, config, &settings),
        layers.row(
            "approval_policy",
            "--approval-policy",
            &["CODEWHALE_APPROVAL_POLICY", "DEEPSEEK_APPROVAL_POLICY"],
            saved.approval_policy.clone(),
            config.approval_policy.clone(),
            None,
        ),
        layers.row(
            "sandbox_mode",
            "--sandbox-mode",
            &["CODEWHALE_SANDBOX_MODE", "DEEPSEEK_SANDBOX_MODE"],
            saved.sandbox_mode.clone(),
            config.sandbox_mode.clone(),
            None,
        ),
        layers.row(
            "verbosity",
            "--verbosity",
            &["CODEWHALE_VERBOSITY", "DEEPSEEK_VERBOSITY"],
            saved.verbosity.clone(),
            config.verbosity.clone(),
            None,
        ),
    ];
    let saved_limit = configured_limit(&saved);
    let limit = max_subagents(config);
    let exported = std::env::var("CODEWHALE_MAX_SUBAGENTS")
        .or_else(|_| std::env::var("DEEPSEEK_MAX_SUBAGENTS"))
        .ok()
        .and_then(|value| value.trim().parse::<usize>().ok());
    let mut limit_row = if options.max_subagents.is_some() {
        EffectiveSetting {
            setting: "max_subagents",
            saved: saved_limit.map(|value| value.to_string()),
            effective: Some(limit.to_string()),
            source: "flag",
            via: Some("--max-subagents".to_string()),
        }
    } else {
        layers
            .row(
                "max_subagents",
                "--max-subagents",
                &["CODEWHALE_MAX_SUBAGENTS", "DEEPSEEK_MAX_SUBAGENTS"],
                Some(max_subagents(&saved).to_string()),
                Some(limit.to_string()),
                Some(exported.is_some_and(|value| {
                    value.clamp(1, codewhale_runtime::config::MAX_SUBAGENTS) == limit
                })),
            )
            .saved_if(saved_limit.is_some())
    };
    let requested = match limit_row.source {
        "environment" => exported,
        "saved" => saved_limit,
        _ => None,
    };
    if let Some(requested) = requested.filter(|value| *value != limit) {
        let via = limit_row.via.as_deref().unwrap_or("saved config");
        limit_row.via = Some(format!("{via}, clamped from {requested}"));
        if limit_row.source == "saved" {
            limit_row.saved = Some(requested.to_string());
        }
    }
    rows.push(limit_row);
    for ((key, was), (_, now)) in features(&saved).zip(features(config)) {
        let flag = if options.enable.iter().any(|name| name == key) {
            "--enable"
        } else if options.disable.iter().any(|name| name == key) {
            "--disable"
        } else {
            continue;
        };
        let state = |on: bool| Some(if on { "on" } else { "off" }.to_string());
        rows.push(EffectiveSetting {
            setting: key,
            saved: state(was),
            effective: state(now),
            source: "flag",
            via: Some(flag.to_string()),
        });
    }

    let launch_conflict = launch_conflict.or_else(|| {
        validate_cli_permission_mode(
            options.permission_mode,
            config,
            options.yolo || config.yolo.unwrap_or(false),
            "--permission-mode cannot be combined with --full-access or --yolo",
        )
        .err()
        .map(|error| error.to_string())
    });
    let runtime = EffectiveRuntime {
        settings: rows,
        launch_flags: options.launch_flags.clone(),
        launch_conflict,
    };
    Ok((runtime, effective))
}

pub(crate) fn effective_runtime_lines(runtime: &EffectiveRuntime) -> Vec<String> {
    runtime
        .settings
        .iter()
        .filter(|row| row.overridden())
        .map(EffectiveSetting::line)
        .collect()
}
