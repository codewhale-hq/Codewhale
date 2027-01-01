//! Structural, offline-by-default diagnostics shared by doctor renderers.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result};
use codewhale_release::InstallMethod;
use serde::Serialize;

use codewhale_runtime::config::Config;

/// Canonical user-scoped paths reported by both human and JSON doctor output.
///
/// Resolution is read-only: this type does not construct managers, create
/// directories, or trigger legacy migration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct DoctorPathReport {
    pub(crate) home: PathBuf,
    pub(crate) config: PathBuf,
    pub(crate) settings: PathBuf,
    pub(crate) sessions: PathBuf,
    pub(crate) logs: PathBuf,
    pub(crate) automations: PathBuf,
    pub(crate) task_manager_root: PathBuf,
    pub(crate) task_manager_tasks: PathBuf,
    pub(crate) task_manager_artifacts: PathBuf,
    pub(crate) runtime_store: PathBuf,
    pub(crate) runtime_events: PathBuf,
    pub(crate) personal_fleet_definitions: PathBuf,
    pub(crate) personal_fleet_agents: PathBuf,
    pub(crate) secrets: PathBuf,
}

impl DoctorPathReport {
    pub(crate) fn resolve(config_override: Option<&Path>) -> Result<Self> {
        let home = codewhale_paths::codewhale_home()
            .map_err(anyhow::Error::new)?
            .context("could not resolve the canonical Codewhale state root")?;
        let config = match config_override {
            Some(path) => codewhale_config::resolve_config_path(Some(path.to_path_buf()))
                .context("could not normalize the explicit config path")?,
            None => codewhale_config::resolve_config_path(None)
                .unwrap_or_else(|_| home.join(codewhale_config::CONFIG_FILE_NAME)),
        };
        let settings = codewhale_runtime::settings::Settings::path()
            .context("could not resolve the canonical settings path")?;
        let sessions = codewhale_config::resolve_state_dir("sessions")
            .context("could not resolve the sessions path")?;
        let logs = codewhale_runtime::runtime_log::log_directory()
            .context("could not resolve the runtime log directory")?;
        let automations = codewhale_engine::automation_manager::default_automations_dir();
        let task_manager_root = codewhale_engine::task_manager::default_tasks_dir();
        let task_manager_tasks = task_manager_root.join("tasks");
        let task_manager_artifacts = task_manager_root.join("artifacts");
        let runtime_config =
            codewhale_engine::runtime_threads::manager::RuntimeThreadManagerConfig::from_task_data_dir(
                task_manager_root.clone(),
            );
        let runtime_store = runtime_config.data_dir;
        let runtime_events = runtime_store.join("events");
        let personal_fleet_definitions =
            codewhale_engine::fleet::exact::personal_fleet_definitions_dir()
                .context("could not resolve the personal Fleet definitions directory")?;
        let personal_fleet_agents = codewhale_engine::fleet::profile::personal_agent_profile_dir()
            .context("could not resolve the personal Fleet agent directory")?;
        let (secrets, _) = codewhale_secrets::FileKeyringStore::default_paths_read_only()
            .context("could not resolve the file secret backend path")?;
        Ok(Self {
            home,
            config,
            settings,
            sessions,
            logs,
            automations,
            task_manager_root,
            task_manager_tasks,
            task_manager_artifacts,
            runtime_store,
            runtime_events,
            personal_fleet_definitions,
            personal_fleet_agents,
            secrets,
        })
    }

    pub(crate) fn entries(&self) -> [(&'static str, &Path); 14] {
        [
            ("home", self.home.as_path()),
            ("config", self.config.as_path()),
            ("settings", self.settings.as_path()),
            ("sessions", self.sessions.as_path()),
            ("logs", self.logs.as_path()),
            ("automations", self.automations.as_path()),
            ("task_manager_root", self.task_manager_root.as_path()),
            ("task_manager_tasks", self.task_manager_tasks.as_path()),
            (
                "task_manager_artifacts",
                self.task_manager_artifacts.as_path(),
            ),
            ("runtime_store", self.runtime_store.as_path()),
            ("runtime_events", self.runtime_events.as_path()),
            (
                "personal_fleet_definitions",
                self.personal_fleet_definitions.as_path(),
            ),
            (
                "personal_fleet_agents",
                self.personal_fleet_agents.as_path(),
            ),
            ("secrets", self.secrets.as_path()),
        ]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub(crate) struct SessionStoreCounts {
    pub(crate) saved: usize,
    pub(crate) checkpoints: usize,
}

pub(crate) fn latest_session_route_line(
    sessions: &Path,
    configured_provider: &str,
    configured_model: &str,
) -> Option<String> {
    let mut candidates: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(sessions)
        .ok()?
        .flatten()
        .filter(|entry| {
            let path = entry.path();
            path.extension().is_some_and(|ext| ext == "json")
                && path
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    .is_some_and(|stem| {
                        stem != "session_boot_owners"
                            && codewhale_runtime::artifacts::is_valid_session_id(stem)
                    })
                && entry.file_type().is_ok_and(|kind| kind.is_file())
        })
        .filter_map(|entry| Some((entry.metadata().ok()?.modified().ok()?, entry.path())))
        .collect();
    candidates.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));

    let metadata = candidates
        .into_iter()
        .take(32)
        .filter_map(|(_, path)| {
            codewhale_engine::session_manager::SessionManager::load_session_metadata(&path).ok()
        })
        .filter(|meta| {
            let provider = meta
                .model_provider_id
                .as_deref()
                .unwrap_or(meta.model_provider.as_str());
            !provider.trim().is_empty() && !meta.model.trim().is_empty()
        })
        .max_by_key(|meta| meta.updated_at)?;

    let clean = |value: &str| -> String { value.chars().filter(|ch| !ch.is_control()).collect() };
    let provider = clean(
        metadata
            .model_provider_id
            .as_deref()
            .unwrap_or(metadata.model_provider.as_str()),
    );
    let model = clean(&metadata.model);
    let short_id: String = clean(&metadata.id).chars().take(8).collect();
    let relation = if provider == configured_provider
        && model.trim_start_matches("models/") == configured_model.trim_start_matches("models/")
    {
        "same as the configured default"
    } else {
        "differs from the configured default; each session keeps the route it ran with, and /provider or /model without saving as default changes only that session"
    };
    Some(format!(
        "most recent saved session route: {provider} / {model} (session {short_id}, updated {}; {relation})",
        metadata.updated_at.format("%Y-%m-%d %H:%M UTC"),
    ))
}

pub(crate) fn session_store_counts(sessions: &Path) -> Result<Option<SessionStoreCounts>, String> {
    let Some(manager) =
        codewhale_engine::session_manager::SessionManager::open_read_only(sessions.to_path_buf())
            .map_err(|error| error.to_string())?
    else {
        return Ok(None);
    };
    Ok(Some(SessionStoreCounts {
        saved: manager
            .saved_session_count()
            .map_err(|error| error.to_string())?,
        checkpoints: manager
            .list_checkpoints()
            .map_err(|error| error.to_string())?
            .len(),
    }))
}

/// Render structural secret-backend facts for the human doctor report.
///
/// The input type cannot carry secret values, keeping this renderer safe by
/// construction.
pub(crate) fn secret_backend_human_lines(
    diagnostic: &codewhale_secrets::SecretBackendDiagnostic,
) -> Vec<String> {
    use codewhale_secrets::{
        SecretBackendDiagnosticKind, SecretBackendInspection, SecretBackendPresence,
    };

    let presence = |value| match value {
        SecretBackendPresence::Present => "present",
        SecretBackendPresence::Absent => "absent",
        SecretBackendPresence::Unknown => "unknown",
    };
    let inspection = match diagnostic.inspection {
        SecretBackendInspection::MetadataOnly => "metadata_only",
        SecretBackendInspection::NotProbed => "not_probed",
    };
    let mut lines = match diagnostic.backend {
        SecretBackendDiagnosticKind::File => vec![
            "backend: file".to_string(),
            format!("presence: {} ({inspection})", presence(diagnostic.presence)),
        ],
        SecretBackendDiagnosticKind::System => vec![
            "backend: system".to_string(),
            "status: unknown (not_probed)".to_string(),
        ],
        SecretBackendDiagnosticKind::Unknown => vec![
            "backend: unknown".to_string(),
            "status: unknown (not_probed; unsupported configuration)".to_string(),
        ],
    };
    if let Some(path) = diagnostic.path.as_deref() {
        lines.push(format!("path: {}", path.display()));
    }
    if let Some(path) = diagnostic.legacy_path.as_deref() {
        lines.push(format!(
            "legacy_path: {} ({}, {inspection})",
            path.display(),
            presence(diagnostic.legacy_presence)
        ));
    }
    lines.push("No credential-store values were read or printed by this check.".to_string());
    lines
}

/// Report key names — never values — for config entries whose value is
/// shaped like a bearer credential. `config.toml` is plain text, not a
/// secret store; doctor warns so tokens migrate to the secret backend
/// (morning-report issue: a plaintext OAuth token sat beside a `[redacted]`
/// sibling entry).
pub(crate) fn config_credential_shaped_keys(raw: &str) -> Vec<String> {
    fn strong_shape(value: &str) -> bool {
        const PREFIXES: [&str; 9] = [
            "sk-",
            "sk_",
            "xai-",
            "ghp_",
            "gho_",
            "github_pat_",
            "xoxb-",
            "xoxp-",
            "eyJ",
        ];
        value.len() >= 20 && PREFIXES.iter().any(|prefix| value.starts_with(prefix))
    }
    fn suspect_key(key: &str) -> bool {
        if key == "oauth_credential_generation" {
            return false;
        }
        let key = key.to_ascii_lowercase();
        [
            "token",
            "secret",
            "password",
            "credential",
            "api_key",
            "apikey",
            "access_key",
        ]
        .iter()
        .any(|needle| key.contains(needle))
    }
    fn random_shape(value: &str) -> bool {
        value.len() >= 24
            && value
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.'))
            && value.chars().any(|ch| ch.is_ascii_digit())
            && value.chars().any(|ch| ch.is_ascii_alphabetic())
    }

    let mut flagged: Vec<String> = Vec::new();
    for line in raw.lines() {
        let line = line.trim();
        if line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim().trim_matches('"');
        let value = value.trim();
        let Some(value) = value
            .strip_prefix('"')
            .and_then(|value| value.strip_suffix('"'))
        else {
            continue;
        };
        if value.is_empty() || value.eq_ignore_ascii_case("[redacted]") {
            continue;
        }
        if (strong_shape(value) || (suspect_key(key) && random_shape(value)))
            && !flagged.iter().any(|existing| existing == key)
        {
            flagged.push(key.to_string());
        }
    }
    flagged
}

pub(crate) fn active_env_override_names() -> Vec<String> {
    active_env_override_names_from(std::env::vars_os())
}

pub(crate) fn active_env_override_names_from<I, K, V>(vars: I) -> Vec<String>
where
    I: IntoIterator<Item = (K, V)>,
    K: AsRef<OsStr>,
    V: AsRef<OsStr>,
{
    use codewhale_config::{
        DEFAULT_TELEMETRY_ENDPOINT, TELEMETRY_FLOOR_ENV, TELEMETRY_SOURCE_ENV, TelemetrySource,
    };
    let vars: Vec<(K, V)> = vars.into_iter().collect();
    let is = |name: &str, expected: &str| {
        vars.iter()
            .any(|(key, value)| key.as_ref() == name && value.as_ref() == expected)
    };
    let telemetry_was_forwarded = vars
        .iter()
        .any(|(key, _)| key.as_ref() == TELEMETRY_FLOOR_ENV)
        && !is(TELEMETRY_SOURCE_ENV, TelemetrySource::Env.as_str());
    let default_endpoint = is("CODEWHALE_TELEMETRY_ENDPOINT", DEFAULT_TELEMETRY_ENDPOINT);
    let mut names: Vec<String> = vars
        .iter()
        .filter_map(|(key, value)| {
            let key = key.as_ref().to_str()?;
            if key == TELEMETRY_FLOOR_ENV
                || key == TELEMETRY_SOURCE_ENV
                || (key == "CODEWHALE_TELEMETRY" && telemetry_was_forwarded)
                || (key == "CODEWHALE_TELEMETRY_ENDPOINT" && default_endpoint)
            {
                return None;
            }
            let matches_prefix = (key.starts_with("CODEWHALE_") && key.len() > "CODEWHALE_".len())
                || (key.starts_with("DEEPSEEK_") && key.len() > "DEEPSEEK_".len());
            if !matches_prefix {
                return None;
            }
            let value = value.as_ref();
            let non_blank = value
                .to_str()
                .map_or(!value.is_empty(), |raw| !raw.trim().is_empty());
            non_blank.then(|| key.to_string())
        })
        .collect();
    names.sort();
    names.dedup();
    names
}

pub(crate) fn env_override_human_line(names: &[String]) -> Option<String> {
    (!names.is_empty()).then(|| format!("active env overrides (names only): {}", names.join(", ")))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct DoctorPermissionWarning {
    pub(crate) rule_index: usize,
    pub(crate) tool: String,
    pub(crate) message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct DoctorPermissionsReport {
    pub(crate) path: PathBuf,
    pub(crate) present: bool,
    pub(crate) rule_count: usize,
    pub(crate) warnings: Vec<DoctorPermissionWarning>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) error: Option<String>,
}

impl DoctorPermissionsReport {
    pub(crate) fn inspect(config_path: &Path) -> Self {
        match codewhale_config::load_permissions_snapshot(Some(config_path.to_path_buf())) {
            Ok(snapshot) => Self {
                path: snapshot.path().to_path_buf(),
                present: snapshot.file_exists(),
                rule_count: snapshot.rules().len(),
                warnings: snapshot
                    .warnings()
                    .iter()
                    .map(|warning| DoctorPermissionWarning {
                        rule_index: warning.rule_index + 1,
                        tool: warning.tool.clone(),
                        message: warning.message.clone(),
                    })
                    .collect(),
                error: None,
            },
            Err(error) => {
                let path = codewhale_config::permissions_path_for_config_path(config_path);
                let present = path.exists();
                Self {
                    path,
                    present,
                    rule_count: 0,
                    warnings: Vec::new(),
                    error: Some(format!("{error:#}")),
                }
            }
        }
    }
}

pub(crate) fn permissions_human_lines(report: &DoctorPermissionsReport) -> Vec<String> {
    if let Some(error) = &report.error {
        return vec![format!("permissions.toml could not be read: {error}")];
    }
    report
        .warnings
        .iter()
        .map(|warning| {
            format!(
                "permissions.toml rule #{} ({}): {}",
                warning.rule_index, warning.tool, warning.message
            )
        })
        .collect()
}

pub(crate) fn permissions_short_attention(report: &DoctorPermissionsReport) -> Option<String> {
    if let Some(error) = &report.error {
        return Some(format!("permissions.toml could not be read: {error}"));
    }
    (!report.warnings.is_empty()).then(|| {
        format!(
            "permissions.toml has {} unreachable rule(s): `codewhale doctor --full` or `/permissions` shows them",
            report.warnings.len()
        )
    })
}

/// Explicit live operations requested for one doctor invocation.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct DoctorProbeRequest {
    pub(crate) check_updates: bool,
    pub(crate) probe_api: bool,
    pub(crate) probe_local: bool,
    pub(crate) probe_mcp: bool,
    pub(crate) probe_search: bool,
}

impl DoctorProbeRequest {
    /// Whether a release service may be contacted.
    pub(crate) fn should_check_updates(self) -> bool {
        self.check_updates
    }

    /// Whether the configured provider endpoint may be contacted.
    ///
    /// Hosted and local endpoints have separate opt-ins because a local probe
    /// can wake a desktop-managed daemon.
    pub(crate) fn should_probe_api(self, endpoint_is_local: bool) -> bool {
        if endpoint_is_local {
            self.probe_local
        } else {
            self.probe_api
        }
    }

    /// Whether configured MCP processes may be started and contacted.
    pub(crate) fn should_probe_mcp(self) -> bool {
        self.probe_mcp
    }

    /// Whether the selected web-search provider authority may be contacted.
    pub(crate) fn should_probe_search(self) -> bool {
        self.probe_search
    }
}

const SEARCH_PROBE_TIMEOUT: Duration = Duration::from_secs(5);

/// Bounded, credential-free reachability result for the configured search
/// provider. This intentionally cannot represent a successful search or valid
/// authentication: a HEAD response proves transport reachability only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DoctorSearchProbeReport {
    NotChecked,
    FeatureDisabled,
    ConfigurationError(codewhale_engine::tools::web_search::SearchProbeTargetError),
    PolicyDenied {
        authority: String,
    },
    PolicyApprovalRequired {
        authority: String,
    },
    Reachable {
        authority: String,
        status: u16,
    },
    Unreachable {
        authority: String,
        failure: DoctorSearchProbeFailure,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DoctorSearchProbeFailure {
    Timeout,
    Connection,
    Request,
}

/// Probe the selected search provider without reading credentials, issuing a
/// query, following redirects, or writing a network-policy audit receipt.
pub(crate) async fn doctor_search_probe(
    config: &codewhale_runtime::config::Config,
    probes: DoctorProbeRequest,
) -> DoctorSearchProbeReport {
    use codewhale_net::network_policy::{Decision, NetworkPolicyDecider};

    if !probes.should_probe_search() {
        return DoctorSearchProbeReport::NotChecked;
    }
    if !config
        .features()
        .enabled(codewhale_runtime::features::Feature::WebSearch)
    {
        return DoctorSearchProbeReport::FeatureDisabled;
    }

    let provider = config.search_provider();
    let base_url = config
        .search
        .as_ref()
        .and_then(|search| search.base_url.as_deref());
    let target = match codewhale_engine::tools::web_search::search_probe_target(provider, base_url)
    {
        Ok(target) => target,
        Err(error) => return DoctorSearchProbeReport::ConfigurationError(error),
    };
    let authority = codewhale_config::structural_url_authority(target.url.as_str());

    if let Some(policy) = config.network.clone().map(|network| {
        // Doctor is a read-only diagnostic. Evaluate the same typed policy as
        // web_search, but do not attach the runtime audit writer.
        NetworkPolicyDecider::new(
            codewhale_net::network_policy::NetworkPolicy::from(network),
            None,
        )
    }) {
        match policy.evaluate(&target.host, "web_search") {
            Decision::Allow => {}
            Decision::Deny => return DoctorSearchProbeReport::PolicyDenied { authority },
            Decision::Prompt => {
                return DoctorSearchProbeReport::PolicyApprovalRequired { authority };
            }
        }
    }

    let client = match codewhale_release::tls::reqwest_client_builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(SEARCH_PROBE_TIMEOUT)
        .timeout(SEARCH_PROBE_TIMEOUT)
        .user_agent(concat!("codewhale-doctor/", env!("CARGO_PKG_VERSION")))
        .build()
    {
        Ok(client) => client,
        Err(_) => {
            return DoctorSearchProbeReport::Unreachable {
                authority,
                failure: DoctorSearchProbeFailure::Request,
            };
        }
    };

    match client.head(target.url).send().await {
        Ok(response) => DoctorSearchProbeReport::Reachable {
            authority,
            status: response.status().as_u16(),
        },
        Err(error) => {
            let failure = if error.is_timeout() {
                DoctorSearchProbeFailure::Timeout
            } else if error.is_connect() {
                DoctorSearchProbeFailure::Connection
            } else {
                DoctorSearchProbeFailure::Request
            };
            DoctorSearchProbeReport::Unreachable { authority, failure }
        }
    }
}

/// Plain, bounded doctor copy for a search reachability result.
pub(crate) fn doctor_search_probe_lines(report: &DoctorSearchProbeReport) -> Vec<String> {
    use codewhale_engine::tools::web_search::SearchProbeTargetError;

    match report {
        DoctorSearchProbeReport::NotChecked => vec![
            "· not checked (offline default)".to_string(),
            "Run `codewhale doctor --probe-search` to test the selected provider authority."
                .to_string(),
        ],
        DoctorSearchProbeReport::FeatureDisabled => vec![
            "· not checked because the web_search feature is disabled".to_string(),
            "Enable web_search before probing its provider.".to_string(),
        ],
        DoctorSearchProbeReport::ConfigurationError(error) => {
            let detail = match error {
                SearchProbeTargetError::Missing => {
                    "SearXNG requires an explicit [search] base_url"
                }
                SearchProbeTargetError::Unsupported => {
                    "[search] base_url is supported only for DuckDuckGo-compatible or SearXNG providers"
                }
                SearchProbeTargetError::Invalid => {
                    "the configured [search] base_url is not a valid HTTP(S) authority"
                }
            };
            vec![format!("! not probed: {detail}")]
        }
        DoctorSearchProbeReport::PolicyDenied { authority } => vec![
            format!("! {authority} blocked by configured network policy"),
            "The same policy blocks web_search; update /network only if this authority should be allowed."
                .to_string(),
        ],
        DoctorSearchProbeReport::PolicyApprovalRequired { authority } => vec![
            format!("! {authority} requires network approval"),
            "Allow the authority with /network, then rerun this probe.".to_string(),
        ],
        DoctorSearchProbeReport::Reachable { authority, status } => vec![
            format!("✓ {authority} responded (HTTP {status})"),
            "Transport only; authentication and search results were not tested.".to_string(),
        ],
        DoctorSearchProbeReport::Unreachable { authority, failure } => {
            let detail = match failure {
                DoctorSearchProbeFailure::Timeout => "timed out",
                DoctorSearchProbeFailure::Connection => "connection, DNS, or TLS setup failed",
                DoctorSearchProbeFailure::Request => "request failed",
            };
            vec![
                format!("✗ {authority} {detail}"),
                "No search API key or query was sent; provider error details were omitted."
                    .to_string(),
            ]
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum DoctorUpdateReport {
    NotChecked,
    UpdateAvailable { latest: String },
    UpToDate { latest: String },
    CurrentNewer { latest: String },
    ReleaseMetadataInvalid,
    ReleaseCheckFailed,
}

fn doctor_update_report<E>(
    current_version: &str,
    latest_result: Result<String, E>,
) -> DoctorUpdateReport {
    let Ok(raw_latest) = latest_result else {
        return DoctorUpdateReport::ReleaseCheckFailed;
    };
    let Some(latest) = doctor_safe_release_tag(&raw_latest) else {
        return DoctorUpdateReport::ReleaseMetadataInvalid;
    };
    match codewhale_release::compare_release_versions(current_version, &latest) {
        Ok(std::cmp::Ordering::Less) => DoctorUpdateReport::UpdateAvailable { latest },
        Ok(std::cmp::Ordering::Equal) => DoctorUpdateReport::UpToDate { latest },
        Ok(std::cmp::Ordering::Greater) => DoctorUpdateReport::CurrentNewer { latest },
        Err(_) => DoctorUpdateReport::ReleaseMetadataInvalid,
    }
}

/// Canonicalize a release tag before any doctor renderer sees it. A release
/// server response is untrusted input: it may not become an error echo or a
/// terminal control sequence merely because the user opted into an update
/// check.
fn doctor_safe_release_tag(raw: &str) -> Option<String> {
    let version = raw.trim().strip_prefix('v').unwrap_or(raw.trim());
    semver::Version::parse(version)
        .ok()
        .map(|version| format!("v{version}"))
}

/// `update_command` is the install-method-aware upgrade command
/// ([`codewhale_release::InstallMethod::update_command`]): an npm, Homebrew,
/// cargo or Omarchy install must be upgraded by its package manager, never by
/// `codewhale update`, which refuses to replace a managed binary.
fn doctor_update_report_lines(report: &DoctorUpdateReport, update_command: &str) -> Vec<String> {
    match report {
        DoctorUpdateReport::NotChecked => vec![
            "latest: unknown (not checked; offline default)".to_string(),
            "Run `codewhale doctor --check-updates` to opt in.".to_string(),
        ],
        DoctorUpdateReport::UpdateAvailable { latest } => vec![
            format!("latest: {latest}"),
            format!("Update available. Run `{update_command}` to install."),
        ],
        DoctorUpdateReport::UpToDate { latest } => {
            vec![
                format!("latest: {latest}"),
                "Already up to date.".to_string(),
            ]
        }
        DoctorUpdateReport::CurrentNewer { latest } => vec![
            format!("latest: {latest}"),
            "Current build is newer than the latest published release.".to_string(),
        ],
        DoctorUpdateReport::ReleaseMetadataInvalid => vec![
            "latest: unknown (release metadata invalid; details omitted)".to_string(),
            "Run `codewhale update --check` to retry.".to_string(),
        ],
        DoctorUpdateReport::ReleaseCheckFailed => vec![
            "latest: unknown (release check failed; details omitted)".to_string(),
            "Run `codewhale update --check` to retry.".to_string(),
        ],
    }
}

/// Print the update portion of the human doctor report.
///
/// The release service is contacted only when `--check-updates` populated the
/// explicit request bit. The default branch returns before constructing an
/// HTTP request. Failure details are deliberately typed and generic because
/// transport errors and release metadata are untrusted strings.
pub(crate) async fn print_update_report(
    probes: DoctorProbeRequest,
    update: &codewhale_runtime::config::UpdateConfig,
) {
    let current_version = env!("CARGO_PKG_VERSION");
    println!("  · current: v{current_version}");
    for line in update_mode_lines(update) {
        println!("  · {line}");
    }
    let cached = (!probes.should_check_updates())
        .then(codewhale_config::codewhale_home)
        .and_then(Result::ok)
        .and_then(|home| {
            codewhale_release::UpdateCheckCache::load(&codewhale_release::check::cache_path_in(
                &home,
            ))
        })
        .and_then(|entry| entry.latest_tag);
    let report = if probes.should_check_updates() {
        doctor_update_report(
            current_version,
            codewhale_release::latest_release_tag_async(codewhale_release::ReleaseChannel::Stable)
                .await,
        )
    } else if let Some(tag) = cached.as_deref() {
        doctor_update_report(current_version, Ok::<_, ()>(tag.to_string()))
    } else {
        DoctorUpdateReport::NotChecked
    };
    let update_command = std::env::current_exe().map_or_else(
        |_| "codewhale update".to_string(),
        |exe| {
            codewhale_release::installs::manager_update_command(InstallMethod::detect(&exe), &exe)
        },
    );
    for (index, line) in doctor_update_report_lines(&report, &update_command)
        .into_iter()
        .enumerate()
    {
        let indent = if index == 0 { "  ·" } else { "   " };
        println!("{indent} {line}");
    }
    if cached.is_some() {
        println!(
            "    (latest is from the last automatic check; `codewhale doctor --check-updates` asks again)"
        );
    }
}

pub(crate) fn is_keyless_ds4_route(config: &codewhale_runtime::config::Config) -> bool {
    config
        .provider
        .as_deref()
        .is_some_and(|provider| provider.eq_ignore_ascii_case("ds4"))
        && codewhale_runtime::config::base_url_uses_local_host(&config.active_route_base_url())
        && codewhale_config::auth_mode_disables_api_key(
            config
                .active_provider_identity()
                .ok()
                .and_then(|identity| config.auth_mode_for_provider(&identity))
                .as_deref(),
        )
}

/// Probe DS4 through its cheap `/v1/models` contract instead of waking the
/// model for a completion. The selected model must be advertised.
pub(crate) async fn probe_ds4_models(
    config: &codewhale_runtime::config::Config,
) -> anyhow::Result<()> {
    use codewhale_engine::client::CodewhaleClient;
    use codewhale_engine::core::model_client::ModelClient;

    let endpoint =
        codewhale_sanitize::sanitize::redact_url_for_display(&config.active_route_base_url());
    let client = CodewhaleClient::new(config)?;
    let configured_alias = client.model().to_string();
    let models = match tokio::time::timeout(
        std::time::Duration::from_secs(15),
        client.list_models(),
    )
    .await
    {
        Ok(Ok(models)) => models,
        Ok(Err(error)) => anyhow::bail!(ds4_probe_error(config, &error.to_string())),
        Err(_) => anyhow::bail!("DS4 /v1/models timed out after 15 seconds at {}", endpoint),
    };
    if !models
        .iter()
        .any(|available| available.id == configured_alias)
    {
        let advertised = models
            .iter()
            .take(8)
            .map(|available| available.id.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        anyhow::bail!(
            "DS4 /v1/models at {} did not list configured alias '{configured_alias}' (advertised: {})",
            endpoint,
            if advertised.is_empty() {
                "none"
            } else {
                advertised.as_str()
            }
        );
    }
    Ok(())
}

fn ds4_probe_error(config: &codewhale_runtime::config::Config, error: &str) -> String {
    let endpoint =
        codewhale_sanitize::sanitize::redact_url_for_display(&config.active_route_base_url());
    let status = error
        .split_whitespace()
        .collect::<Vec<_>>()
        .windows(2)
        .find_map(|pair| {
            (pair[0].eq_ignore_ascii_case("HTTP")
                && pair[1].trim_matches(|ch: char| !ch.is_ascii_digit()).len() == 3)
                .then(|| {
                    pair[1]
                        .trim_matches(|ch: char| !ch.is_ascii_digit())
                        .to_string()
                })
        });
    match status {
        Some(status) => format!("DS4 /v1/models returned HTTP {status} at {}", endpoint),
        None => format!(
            "DS4 /v1/models could not be reached at {} (is ds4-server running?)",
            endpoint
        ),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DoctorDetail {
    Short,
    Full,
    All,
}

impl DoctorDetail {
    pub(crate) fn from_flags(full: bool, all: bool, needs_sections: bool) -> Self {
        if all {
            Self::All
        } else if full || needs_sections {
            Self::Full
        } else {
            Self::Short
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DoctorShortCheck {
    Works(String),
    Note(String),
    NeedsAttention(String),
}

const SHORT_REPORT_READY_STEP: &str = "Run `codewhale` in the folder you want to work in.";
const SHORT_REPORT_DETAIL_STEP: &str = "Run `codewhale doctor --full` to see every check.";
pub(crate) const SHORT_REPORT_FOOTER: &str = "`codewhale doctor --full` prints every check.";

pub(crate) fn short_report_lines(verdict: &str, checks: &[DoctorShortCheck]) -> Vec<String> {
    let (head, step) = match verdict.split_once(" → ") {
        Some((head, step)) => (head.trim(), Some(step.trim())),
        None => (verdict.trim(), None),
    };
    let mut lines = vec![if head.ends_with(['.', '!', '?']) {
        head.to_string()
    } else {
        format!("{head}.")
    }];
    lines.push(String::new());
    lines.push("Works:".to_string());
    let before = lines.len();
    for check in checks {
        match check {
            DoctorShortCheck::Works(text) => lines.push(format!("  ✓ {text}")),
            DoctorShortCheck::Note(text) => lines.push(format!("  · {text}")),
            DoctorShortCheck::NeedsAttention(_) => {}
        }
    }
    if lines.len() == before {
        lines.push("  nothing was confirmed".to_string());
    }
    lines.push("Needs attention:".to_string());
    let before = lines.len();
    for check in checks {
        if let DoctorShortCheck::NeedsAttention(text) = check {
            lines.push(format!("  ! {text}"));
        }
    }
    if lines.len() == before {
        lines.push("  nothing".to_string());
    }
    lines.push("Next step:".to_string());
    let step = match step {
        Some(step) => {
            let step = step
                .replace("see API Connectivity below; ", "")
                .replace("; see API Connectivity below", "");
            let mut chars = step.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().chain(chars).collect(),
                None => SHORT_REPORT_DETAIL_STEP.to_string(),
            }
        }
        None if head.starts_with("Ready") => SHORT_REPORT_READY_STEP.to_string(),
        None => SHORT_REPORT_DETAIL_STEP.to_string(),
    };
    lines.push(format!("  {step}"));
    lines.push(String::new());
    lines.push(SHORT_REPORT_FOOTER.to_string());
    lines
}

mod endpoint;
mod legacy_state;
mod report;
mod setup_state;

#[cfg(test)]
pub(crate) use endpoint::{
    doctor_api_key_source_label, doctor_api_target, doctor_auth_scheme, doctor_route_report,
    provider_capability_report,
};
#[cfg(test)]
pub(crate) use report::{doctor_api_key_providers, doctor_should_probe_api};
pub(crate) use report::{
    doctor_config_error_text, run_doctor, run_doctor_context_json, run_doctor_json,
    run_doctor_json_config_error, run_doctor_repair_sessions,
};
#[cfg(test)]
pub(crate) use setup_state::{
    doctor_has_credentials_or_local_runtime, doctor_operate_fleet_report_json,
    doctor_provider_model_report_json, doctor_setup_report_json,
};
pub(crate) use setup_state::{doctor_runtime_default_mode, doctor_runtime_telemetry};

#[cfg(test)]
#[path = "doctor/detail_tests.rs"]
mod doctor_detail_tests;
#[cfg(test)]
#[path = "doctor/endpoint_tests.rs"]
mod doctor_endpoint_tests;
#[cfg(test)]
#[path = "doctor/legacy_state_tests.rs"]
mod doctor_legacy_state_tests;
#[cfg(test)]
#[path = "doctor/live_probe_tests.rs"]
mod doctor_live_probe_tests;
#[cfg(test)]
#[path = "doctor/setup_state_tests.rs"]
mod doctor_setup_state_tests;
#[cfg(test)]
#[path = "doctor/verdict_tests.rs"]
mod doctor_verdict_tests;
#[cfg(test)]
#[path = "doctor/tests.rs"]
mod tests;

pub(crate) fn update_mode_lines(update: &codewhale_runtime::config::UpdateConfig) -> Vec<String> {
    use codewhale_release::autoupdate;
    let exe = std::env::current_exe().unwrap_or_default();
    let method = InstallMethod::detect(&exe);
    let resolved = autoupdate::resolve_mode(update.mode.as_deref(), update.check_for_updates);
    let mut lines = vec![codewhale_release::installs::update_answer(method, &exe)];
    if method.supports_self_update() {
        lines.push(format!("automatic updates: {}", resolved.describe()));
    }
    if let Ok(home) = codewhale_config::codewhale_home() {
        if let Some(staged) = autoupdate::load_staged(&home) {
            lines.push(format!(
                "staged: v{} ({}){}",
                staged.version,
                if staged.signed {
                    "signed; applies at next start"
                } else {
                    "checksum verified; waits for your OK"
                },
                if staged.declined {
                    "; you declined it, run `codewhale update` to install"
                } else {
                    ""
                }
            ));
        }
        if let Some(previous) = autoupdate::load_previous(&home) {
            lines.push(
                match autoupdate::rollback_blocker(&previous.version, env!("CARGO_PKG_VERSION")) {
                    None => format!(
                        "rollback: v{} is kept (`codewhale update --rollback`)",
                        previous.version
                    ),
                    Some(blocker) => {
                        format!("rollback: v{} is kept, but {blocker}", previous.version)
                    }
                },
            );
        }
        let state = autoupdate::load_state(&home);
        if let Some(skip) = state.skip_version {
            lines.push(format!(
                "skipped: v{skip} was rolled back and is not reinstalled automatically"
            ));
        }
        if let Some(reason) = state.last_failure {
            lines.push(format!(
                "last automatic update failed: {reason}. Run `codewhale update` to retry and see the full error."
            ));
        }
    }
    lines
}

pub(crate) fn installation_lines(brief: bool) -> Vec<String> {
    let mut lines = install_summary_lines(brief);
    lines.extend(recovery_lines());
    lines
}

pub(crate) fn install_summary_lines(brief: bool) -> Vec<String> {
    let running = std::env::current_exe().ok();
    let inventory = codewhale_release::installs::inventory(running.as_deref());
    inventory.summary_lines(brief, env!("CARGO_PKG_VERSION"))
}

pub(crate) fn recovery_lines() -> Vec<String> {
    let mut lines = Vec::new();
    if let Ok(home) = codewhale_config::codewhale_home() {
        let now = codewhale_release::check::now_unix();
        for folder in codewhale_release::installs::recovery_folders(&home) {
            if folder.records.is_empty() {
                continue;
            }
            lines.push(format!(
                "Recovery {}: {} item(s), {}, deleted in {} day(s). Undo: codewhale doctor --restore {}",
                folder.stamp,
                folder.records.len(),
                codewhale_release::installs::human_bytes(folder.bytes()),
                folder.expires_in_days(now).unwrap_or(0),
                folder.stamp
            ));
        }
    }
    lines
}

/// `update` is set for the installers' brief report, so their closing lines
/// come from the installed binary's own update state rather than a guess.
pub(crate) fn run_installs_report(
    json: bool,
    brief: bool,
    update: Option<&codewhale_runtime::config::UpdateConfig>,
) -> Result<()> {
    if !json {
        for line in installation_lines(brief) {
            println!("{line}");
        }
        // The installers already print the update command with its full path.
        if let Some(update) = update {
            for line in update_mode_lines(update).into_iter().skip(1) {
                println!("{line}");
            }
            println!("Change it with: codewhale config set update.mode auto|notify|off");
        }
        return Ok(());
    }
    let running = std::env::current_exe().ok();
    let inventory = codewhale_release::installs::inventory(running.as_deref());
    let rows: Vec<_> = inventory
        .entries
        .iter()
        .map(|entry| {
            serde_json::json!({
                "path": entry.path,
                "class": entry.class.label(),
                "reason": match &entry.class {
                    codewhale_release::installs::InstallClass::NotOurs(reason) => Some(*reason),
                    _ => None,
                },
                "owner": match &entry.class {
                    codewhale_release::installs::InstallClass::PackageManaged(method) => Some(method.label()),
                    _ => None,
                },
                "owner_command": entry.owner_command(),
                "is_dir": entry.is_dir,
                "bytes": entry.bytes,
                "active": entry.active,
                "running": Some(entry.path.as_path()) == running.as_deref(),
                "same_as_running": entry.same_as_running,
            })
        })
        .collect();
    let recovery: Vec<_> = codewhale_config::codewhale_home()
        .map(|home| codewhale_release::installs::recovery_folders(&home))
        .unwrap_or_default()
        .into_iter()
        .map(|folder| {
            serde_json::json!({
                "stamp": folder.stamp,
                "path": folder.dir,
                "items": folder.records.len(),
                "bytes": folder.bytes(),
                "expires_in_days": folder.expires_in_days(codewhale_release::check::now_unix()),
            })
        })
        .collect();
    println!(
        "{}",
        serde_json::to_string_pretty(&serde_json::json!({
            "version": env!("CARGO_PKG_VERSION"),
            "installations": rows,
            "leftover_bytes": inventory.leftover_bytes(),
            "summary": inventory.summary_lines(brief, env!("CARGO_PKG_VERSION")),
            "recovery": recovery,
        }))?
    );
    Ok(())
}

pub(crate) fn run_restore(stamp: &str) -> Result<()> {
    let home = codewhale_config::codewhale_home()?;
    let stamp = (stamp != "latest").then_some(stamp);
    let (stamp, report) = codewhale_release::installs::restore(&home, stamp)?;
    for path in &report.restored {
        println!("Restored {}", path.display());
    }
    for (path, reason) in &report.skipped {
        println!("Kept in recovery: {} ({reason})", path.display());
    }
    if let Some(displaced) = &report.displaced {
        println!(
            "The files that were in those places are kept in recovery {displaced}. Undo: codewhale doctor --restore {displaced}"
        );
    }
    println!(
        "Restored {} of {} item(s) from recovery {stamp}.",
        report.restored.len(),
        report.restored.len() + report.skipped.len()
    );
    if !report.skipped.is_empty() {
        anyhow::bail!("some items could not be restored; they stay in the recovery folder");
    }
    Ok(())
}

/// Test API connectivity by making a minimal request
pub(crate) async fn test_api_connectivity(config: &Config) -> Result<()> {
    use codewhale_engine::client::CodewhaleClient;
    use codewhale_engine::llm_client::LlmClient;
    use codewhale_models::{ContentBlock, Message, MessageRequest};

    doctor_refresh_account_listing(config).await?;
    let client = CodewhaleClient::new(config)?;
    let model = client.model().to_string();

    if crate::doctor::is_keyless_ds4_route(config) {
        return crate::doctor::probe_ds4_models(config).await;
    }

    // Minimal request: single word prompt, 1 max token
    let request = MessageRequest {
        model: model.clone(),
        messages: vec![Message {
            role: codewhale_models::Role::User,
            content: vec![ContentBlock::Text {
                text: "hi".to_string(),
                cache_control: None,
            }],
        }],
        max_tokens: 1,
        system: None,
        tools: None,
        tool_choice: None,
        metadata: None,
        thinking: None,
        // This is a one-token transport probe, not a reasoning task.
        reasoning_effort: Some("off".to_string()),
        stream: Some(false),
        temperature: None,
        top_p: None,
        safety_check: None,
        title: None,
    };

    // Use tokio timeout to catch hanging requests. The timeout is typed so
    // the report can tell "no answer yet" from a refusal (#6889).
    match tokio::time::timeout(DOCTOR_PROBE_TIMEOUT, client.create_message(request)).await {
        Ok(Ok(_response)) => Ok(()),
        Ok(Err(e)) => Err(e),
        Err(_) => Err(anyhow::Error::new(
            codewhale_engine::llm_client::LlmError::Timeout(DOCTOR_PROBE_TIMEOUT),
        )),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DoctorAccountListingError(
    pub(crate) Option<codewhale_config::catalog::CatalogRefreshError>,
);

impl DoctorAccountListingError {
    fn label(self) -> &'static str {
        self.0.map_or("refresh failed", |reason| reason.label())
    }

    pub(crate) fn verdict(self, provider: &str) -> String {
        if self.key_refused() {
            format!(
                "Not ready: the {provider} account model listing refused the key ({}) → `codewhale auth set --provider {provider}` replaces a rejected key.",
                self.label()
            )
        } else {
            format!(
                "Not ready: Codewhale could not read the {provider} account model listing ({}) → see API Connectivity below.",
                self.label()
            )
        }
    }

    fn key_refused(self) -> bool {
        matches!(
            self.0,
            Some(
                codewhale_config::catalog::CatalogRefreshError::Unauthorized
                    | codewhale_config::catalog::CatalogRefreshError::Forbidden
            )
        )
    }
}

impl std::fmt::Display for DoctorAccountListingError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "account model listing unavailable ({})", self.label())
    }
}

impl std::error::Error for DoctorAccountListingError {}

async fn doctor_refresh_account_listing(config: &Config) -> Result<()> {
    let Ok(identity) = config.active_provider_identity() else {
        return Ok(());
    };
    if !codewhale_engine::provider_catalog_live::route_is_account_scoped(config, &identity)
        || codewhale_engine::provider_lake::live_catalog_unavailable(config, &identity)
    {
        return Ok(());
    }
    codewhale_engine::provider_lake::update_provider_catalog(config, &identity).await;
    if identity.provider != codewhale_config::ProviderKind::OpencodeGo {
        return Ok(());
    }
    match codewhale_engine::provider_catalog_live::status_for_route(
        identity.provider,
        identity.key.as_str(),
        &config.active_route_base_url(),
    ) {
        codewhale_config::catalog::CatalogStatus::Fresh => Ok(()),
        codewhale_config::catalog::CatalogStatus::Failed { reason } => {
            Err(DoctorAccountListingError(Some(reason)).into())
        }
        _ => Err(DoctorAccountListingError(None).into()),
    }
}

/// How long the opt-in live check waits for its one-token answer.
pub(crate) const DOCTOR_PROBE_TIMEOUT: Duration = Duration::from_secs(15);

/// Whether the live check ran out of time instead of being refused (#6889).
/// A provider that loads a model on its first call can take longer than the
/// check waits, so this means "no answer yet", not a rejected key or a route
/// that does not work.
pub(crate) fn doctor_probe_timed_out(error: &anyhow::Error) -> bool {
    error.chain().any(|cause| {
        matches!(
            cause.downcast_ref::<codewhale_engine::llm_client::LlmError>(),
            Some(codewhale_engine::llm_client::LlmError::Timeout(_))
        )
    })
}

pub(crate) fn doctor_live_probe_failure(
    config: &Config,
    error: &anyhow::Error,
) -> (&'static str, Vec<String>) {
    if let Some(listing) = error.downcast_ref::<DoctorAccountListingError>() {
        let provider = config
            .active_provider_identity()
            .ok()
            .map(|identity| identity.provider)
            .unwrap_or(codewhale_config::ProviderKind::OpencodeGo);
        let reason = if listing.key_refused() {
            format!(
                "The account model listing refused the key ({}). Check `codewhale auth status`, {}, or config.toml",
                listing.label(),
                report::doctor_provider_key_place(provider)
            )
        } else {
            format!(
                "Codewhale could not read the {} account model listing ({}), so no model on this connection is proven yet.",
                provider.provider().display_name(),
                listing.label()
            )
        };
        return ("Account model listing unavailable", vec![reason]);
    }
    let error_msg = error.to_string();
    let timed_out = doctor_probe_timed_out(error);
    let headline = if timed_out {
        "API check got no answer in time"
    } else {
        "API connection failed"
    };
    let names_status =
        |status| codewhale_engine::mcp::oauth::text_names_http_status(&error_msg, status);
    let provider = config
        .active_provider_identity()
        .ok()
        .map(|identity| identity.provider)
        .unwrap_or(codewhale_config::ProviderKind::Deepseek);
    let reasons = if names_status("401") || error_msg.contains("Unauthorized") {
        vec![format!(
            "Invalid API key. Check `codewhale auth status`, {}, or config.toml",
            report::doctor_provider_key_place(provider)
        )]
    } else if names_status("403") || error_msg.contains("Forbidden") {
        vec![format!(
            "API key lacks permissions. Verify the {} key is active.",
            provider.provider().display_name()
        )]
    } else if timed_out || error_msg.contains("timeout") || error_msg.contains("Timeout") {
        endpoint::doctor_timeout_recovery_lines(config)
    } else if error_msg.contains("dns") || error_msg.contains("resolve") {
        vec!["DNS resolution failed. Check your network connection".to_string()]
    } else if error_msg.contains("connect") {
        vec!["Connection failed. Check firewall settings or try again".to_string()]
    } else if crate::doctor::is_keyless_ds4_route(config) {
        vec![error_msg.clone()]
    } else {
        vec![
            "Error details omitted because provider failures can contain credential material."
                .to_string(),
        ]
    };
    (headline, reasons)
}
