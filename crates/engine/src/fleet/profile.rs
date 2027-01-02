//! Fleet profile vocabulary, local profile discovery, and config-facing aliases.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};

use crate::reasoning_preference::ReasoningEffort;
use codewhale_agent_contract::role::FleetRole as FleetRuntimeRole;
use codewhale_agent_contract::worker_profile::{ShellPolicy, WorkerRuntimeProfile};

pub use codewhale_config::{
    FleetDelegationHints, FleetLoadout, FleetProfile, FleetProfilePermissions, FleetRole, FleetSlot,
};

pub use super::roster::ProfileOrigin;

pub const WORKSPACE_AGENT_PROFILE_DIR: &str = ".codewhale/agents";
pub const PERSONAL_AGENT_PROFILE_DIR: &str = "agents";
/// Claude Code agent definitions, read from both the project and the home
/// directory (`<workspace>/.claude/agents`, `~/.claude/agents`).
pub const CLAUDE_AGENT_DIR: &str = ".claude/agents";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FleetProfileScope {
    Project,
    Personal,
}

impl FleetProfileScope {
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Project => "project",
            Self::Personal => "personal",
        }
    }

    #[must_use]
    pub fn display_dir(self) -> &'static str {
        match self {
            Self::Project => WORKSPACE_AGENT_PROFILE_DIR,
            Self::Personal => "$CODEWHALE_HOME/agents",
        }
    }

    #[must_use]
    pub fn toggled(self) -> Self {
        match self {
            Self::Project => Self::Personal,
            Self::Personal => Self::Project,
        }
    }
}

pub fn personal_agent_profile_dir() -> Result<PathBuf> {
    #[cfg(any(test, feature = "test-support"))]
    if !crate::test_support::guarded_environment_provides_state_paths() {
        return Ok(crate::test_support::unsealed_test_state_root().join(PERSONAL_AGENT_PROFILE_DIR));
    }
    Ok(codewhale_config::codewhale_home()?.join(PERSONAL_AGENT_PROFILE_DIR))
}

pub fn agent_profile_dir_for_scope(scope: FleetProfileScope, workspace: &Path) -> Result<PathBuf> {
    match scope {
        FleetProfileScope::Project => Ok(workspace.join(WORKSPACE_AGENT_PROFILE_DIR)),
        FleetProfileScope::Personal => personal_agent_profile_dir(),
    }
}

pub const MAX_PROFILE_DOCUMENT_BYTES: usize = 1024 * 1024;

#[derive(Debug, thiserror::Error)]
#[error("Profile source changed; reopen {} before saving", path.display())]
pub struct AgentProfileWriteConflict {
    pub path: PathBuf,
}

#[derive(Debug, thiserror::Error)]
#[error("Profile {id} is already defined in {}", path.display())]
pub struct AgentProfileIdentityConflict {
    pub id: String,
    pub path: PathBuf,
}

#[derive(Debug, thiserror::Error)]
#[error("Profile save outcome is unconfirmed for {}; read the file before saving again: {source}", path.display())]
pub struct AgentProfileWriteUnconfirmed {
    pub path: PathBuf,
    #[source]
    source: std::io::Error,
}

fn profile_document_location(
    scope: FleetProfileScope,
    workspace: &Path,
    path: &Path,
) -> Result<(PathBuf, PathBuf)> {
    let directory = agent_profile_dir_for_scope(scope, workspace)?;
    let root = match scope {
        FleetProfileScope::Project => workspace.to_path_buf(),
        FleetProfileScope::Personal => directory
            .parent()
            .context("Personal profile directory has no state root")?
            .to_path_buf(),
    };
    anyhow::ensure!(
        root.is_absolute() && path.parent() == Some(directory.as_path()) && is_agent_document(path),
        "Profile source is outside its selected directory"
    );
    let relative = path.strip_prefix(&root)?.to_path_buf();
    anyhow::ensure!(
        codewhale_util::files::path_is_confined(&relative),
        "Profile source is outside its selected directory"
    );
    Ok((root, relative))
}

fn read_profile_document_file(
    file: &codewhale_util::files::WorkspaceFile,
) -> Result<Option<String>> {
    use std::io::Read as _;
    let handle = match file.open_file_shared() {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let mut raw = String::new();
    handle
        .take((MAX_PROFILE_DOCUMENT_BYTES + 1) as u64)
        .read_to_string(&mut raw)?;
    anyhow::ensure!(
        raw.len() <= MAX_PROFILE_DOCUMENT_BYTES,
        "Profile document exceeds the one MiB editing limit"
    );
    Ok(Some(raw))
}

pub fn read_agent_profile_document(
    scope: FleetProfileScope,
    workspace: &Path,
    path: &Path,
) -> Result<Option<String>> {
    let (root, relative) = profile_document_location(scope, workspace, path)?;
    read_profile_document_at(&root, &relative)
}

fn read_profile_document_at(root: &Path, relative: &Path) -> Result<Option<String>> {
    let file = match codewhale_util::files::WorkspaceFile::open(root, relative, false) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    read_profile_document_file(&file)
}

pub fn read_agent_profile_source_document(
    scope: FleetProfileScope,
    workspace: &Path,
    path: &Path,
) -> Result<Option<String>> {
    let directory = agent_profile_dir_for_scope(scope, workspace)?;
    if path.parent() == Some(directory.as_path()) {
        return read_agent_profile_document(scope, workspace, path);
    }
    let root = match scope {
        FleetProfileScope::Project => workspace.to_path_buf(),
        FleetProfileScope::Personal => directory
            .parent()
            .context("Personal profile directory has no state root")?
            .to_path_buf(),
    };
    let fleet_directory = match scope {
        FleetProfileScope::Project => root.join(".codewhale").join(super::store::FLEET_DIR),
        FleetProfileScope::Personal => root.join(super::store::FLEET_DIR),
    };
    anyhow::ensure!(
        root.is_absolute()
            && path.parent() == Some(fleet_directory.as_path())
            && path.extension().and_then(|value| value.to_str()) == Some("toml"),
        "Profile source is outside its selected directory"
    );
    let relative = path.strip_prefix(&root)?;
    anyhow::ensure!(
        codewhale_util::files::path_is_confined(relative),
        "Profile source is outside its selected directory"
    );
    read_profile_document_at(&root, relative)
}

pub fn save_agent_profile_document(
    scope: FleetProfileScope,
    workspace: &Path,
    path: &Path,
    expected: Option<&str>,
    id: &str,
    text: &str,
) -> Result<()> {
    anyhow::ensure!(
        text.len() <= MAX_PROFILE_DOCUMENT_BYTES,
        "Profile document exceeds the one MiB editing limit"
    );
    anyhow::ensure!(
        scope != FleetProfileScope::Project || super::roster::project_agent_profiles_enabled(),
        "Project profiles are disabled for this launch"
    );
    mutate_profile_document(scope, workspace, path, expected, Some((id, text)))
}

pub fn retire_personal_profile(path: &Path, expected: &str) -> Result<()> {
    mutate_profile_document(
        FleetProfileScope::Personal,
        Path::new(""),
        path,
        Some(expected),
        None,
    )
}

fn mutate_profile_document(
    scope: FleetProfileScope,
    workspace: &Path,
    path: &Path,
    expected: Option<&str>,
    edit: Option<(&str, &str)>,
) -> Result<()> {
    let (root, relative) = profile_document_location(scope, workspace, path)?;
    let file = match scope {
        FleetProfileScope::Project => {
            codewhale_util::files::WorkspaceFile::open_shared(&root, &relative, true)?
        }
        FleetProfileScope::Personal => {
            codewhale_util::files::WorkspaceFile::open(&root, &relative, true)?
        }
    };
    let lock_relative = relative
        .parent()
        .context("Profile source has no directory")?
        .join(".codewhale-profile-write.lock");
    let lock_entry = file.sibling(".codewhale-profile-write.lock")?;
    let lock_file = lock_entry.open_update(true, false)?;
    codewhale_config::private_directory::tighten_mode_of(
        &lock_file,
        &root.join(&lock_relative),
        0o600,
    )?;
    let mut lock = fd_lock::RwLock::new(lock_file);
    let guard = lock.write()?;
    anyhow::ensure!(
        codewhale_util::files::same_file(
            &guard,
            &codewhale_util::files::WorkspaceFile::open(&root, &lock_relative, false)?
                .open_file_shared()?,
        )?,
        "Profile write lock changed; reopen the source"
    );
    let current = read_profile_document_file(&file)?;
    if current.as_deref() != expected {
        return Err(AgentProfileWriteConflict {
            path: path.to_path_buf(),
        }
        .into());
    }
    if let Some((id, text)) = edit {
        let profile = parse_agent_profile_text(path, text)?;
        anyhow::ensure!(
            profile.id == id,
            "Profile identity changed; reopen the source"
        );
        let identities = match scope {
            FleetProfileScope::Project => load_workspace_agent_profile_identities(workspace)?,
            FleetProfileScope::Personal => load_agent_profile_identities_from_dir(
                path.parent().context("Profile source has no directory")?,
            )?,
        };
        if let Some(other) = identities
            .into_iter()
            .find(|other| other.id.eq_ignore_ascii_case(id) && other.source != path)
        {
            return Err(AgentProfileIdentityConflict {
                id: id.to_owned(),
                path: other.source,
            }
            .into());
        }
    }
    anyhow::ensure!(
        codewhale_util::files::same_file(
            &guard,
            &codewhale_util::files::WorkspaceFile::open(&root, &lock_relative, false)?
                .open_file_shared()?,
        )?,
        "Profile write lock changed; reopen the source"
    );
    if let Some((_, text)) = edit {
        file.replace(text.as_bytes())
            .map_err(|source| AgentProfileWriteUnconfirmed {
                path: path.to_path_buf(),
                source,
            })?;
    } else {
        let opened = file.open_retained()?;
        let retired = file.sibling(&format!(".retired-{}", uuid::Uuid::new_v4()))?;
        file.move_opened_to_sibling(&opened, &retired)?;
        file.sync_parent()?;
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentProfile {
    pub id: String,
    pub display_name: Option<String>,
    pub description: Option<String>,
    /// Closed capability requirements carried by selected v2 Fleet members.
    /// Legacy/profile sources leave this empty; consumers must never infer a
    /// capability from the member name or model prefix.
    pub requires: Vec<String>,
    pub profile: FleetProfile,
    pub source: PathBuf,
    /// Roster layer this profile came from (#fleet-roster cutover (v0.8.67)).
    /// File-based loading in this module always yields `Workspace`; the
    /// roster stamps `BuiltIn` / `Config` for the other layers.
    pub origin: ProfileOrigin,
    /// Runtime authority for a profile loaded from an immutable plugin
    /// snapshot. Rechecked at Agent spawn so another process can revoke it.
    pub plugin_authority: Option<codewhale_config::PluginAuthority>,
    pub native_preset: Option<codewhale_plugins::composition_scope::NativePresetRef>,
}

/// The minimum profile information needed to prevent a save from clobbering
/// another file.  Identity discovery intentionally accepts otherwise legacy
/// profile keys: an old route-policy field must not block authoring an
/// unrelated, current profile, but malformed TOML or an invalid id still fails
/// closed because the collision check cannot be trusted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentProfileIdentity {
    pub id: String,
    pub source: PathBuf,
}

/// Keep a failed definition's identity so selecting it cannot run a lower
/// roster layer by accident. Parser excerpts stay in logs, not tool output.
#[derive(Debug, Clone, Serialize)]
pub struct AgentProfileLoadIssue {
    pub id: String,
    pub source: PathBuf,
    pub origin: ProfileOrigin,
    #[serde(skip_serializing)]
    pub detail: String,
}

impl AgentProfileLoadIssue {
    fn new(path: &Path, id: Option<&str>, origin: ProfileOrigin, detail: String) -> Self {
        Self {
            id: id
                .or_else(|| path.file_stem().and_then(|stem| stem.to_str()))
                .unwrap_or("profile")
                .to_string(),
            source: path.to_path_buf(),
            origin,
            detail,
        }
    }
}

impl std::fmt::Display for AgentProfileLoadIssue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.detail)
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct AgentProfileToml {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    display_name: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    role_hint: Option<String>,
    #[serde(default)]
    base_role: Option<String>,
    #[serde(default)]
    persona: Option<String>,
    #[serde(default)]
    loadout: Option<String>,
    #[serde(default, alias = "model_hint", alias = "model_id")]
    model: Option<String>,
    /// Explicit provider id for `model` (#4093), e.g. `"deepseek"` or
    /// `"openrouter"`. Validated against the known `ProviderKind` vocabulary at
    /// load time — never inferred by sniffing `model` for a provider-shaped
    /// substring (EPIC #2608). `deny_unknown_fields` no longer needs to guard
    /// this name: it is now a first-class, validated field instead of a
    /// smuggled one.
    #[serde(default)]
    provider: Option<String>,
    /// Optional saved thinking tier for this profile (#4137). TOML may use
    /// the canonical `reasoning_effort` spelling or the UI-facing `thinking`
    /// / `reasoning` aliases; loading normalizes to a canonical setting label.
    #[serde(default, alias = "thinking", alias = "reasoning")]
    reasoning_effort: Option<String>,
    #[serde(default)]
    whale: Option<crate::saved_whales::WhaleSettings>,
    #[serde(default)]
    instructions: Option<AgentProfileInstructions>,
    #[serde(default)]
    tools: Option<AgentProfileTools>,
    #[serde(default)]
    permissions: Option<AgentProfilePermissionsToml>,
}

#[derive(Debug, Deserialize)]
struct AgentProfileIdentityToml {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    name: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct AgentProfileInstructions {
    #[serde(default)]
    text: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct AgentProfileTools {
    #[serde(default)]
    posture: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct AgentProfilePermissionsToml {
    #[serde(default)]
    allow_shell: Option<bool>,
    #[serde(default)]
    trust: Option<bool>,
    #[serde(default)]
    approval_required: Option<bool>,
}

pub fn load_workspace_agent_profiles(workspace: impl AsRef<Path>) -> Result<Vec<AgentProfile>> {
    let workspace = workspace.as_ref();
    let (root, dir) = workspace_agent_profile_dir(workspace);
    load_agent_profiles_from_dir_in(Some(&root), dir)
}

/// Confinement root and profile directory for a workspace.
///
/// A home workspace keeps its `.codewhale` state wherever the user put it, so
/// the resolved state directory is the root; links below it are still refused.
/// Any other workspace keeps the workspace as the root with `.codewhale`
/// inside the walked path, so a repository-supplied link is still refused.
fn workspace_agent_profile_dir(workspace: &Path) -> (PathBuf, PathBuf) {
    codewhale_util::files::workspace_state_path(workspace, Path::new("agents"))
}

/// Read one profile file. Under a workspace `root` a linked file or linked
/// parent is refused (the shared confined-file refusal), so a repository
/// cannot make a profile read land outside itself. `None` is for the user's
/// own directories and installed plugins, which are not workspace content.
fn read_profile_text(root: Option<&Path>, path: &Path) -> std::io::Result<String> {
    match root {
        Some(root) => codewhale_util::fs_confined::read_to_string(root, path),
        None => std::fs::read_to_string(path),
    }
}

/// Refuse a profile directory that reaches outside `root` through a link.
fn check_profile_dir_confined(root: Option<&Path>, dir: &Path) -> Result<()> {
    match root {
        Some(root) => codewhale_util::files::reject_linked_path(root, dir)
            .with_context(|| format!("agent profile directory {}", dir.display())),
        None => Ok(()),
    }
}

/// Load every valid workspace profile while reporting invalid neighbors
/// individually.  The runtime roster uses this path so one stale profile does
/// not hide a newly-authored valid profile (or the rest of the party).
pub fn load_workspace_agent_profiles_tolerant(
    workspace: impl AsRef<Path>,
) -> Result<(Vec<AgentProfile>, Vec<AgentProfileLoadIssue>)> {
    let workspace = workspace.as_ref();
    let (root, dir) = workspace_agent_profile_dir(workspace);
    load_agent_profiles_from_dir_tolerant_in(Some(&root), dir, ProfileOrigin::Workspace, false)
}

pub fn load_agent_profiles_from_dir_tolerant(
    dir: impl AsRef<Path>,
    origin: ProfileOrigin,
) -> Result<(Vec<AgentProfile>, Vec<AgentProfileLoadIssue>)> {
    load_agent_profiles_from_dir_tolerant_in(None, dir, origin, false)
}

pub(super) fn load_personal_agent_profiles(
    dir: &Path,
    include_saved_whales: bool,
) -> Result<(Vec<AgentProfile>, Vec<AgentProfileLoadIssue>)> {
    load_agent_profiles_from_dir_tolerant_in(
        None,
        dir,
        ProfileOrigin::Personal,
        include_saved_whales,
    )
}

fn load_agent_profiles_from_dir_tolerant_in(
    root: Option<&Path>,
    dir: impl AsRef<Path>,
    origin: ProfileOrigin,
    include_saved_whales: bool,
) -> Result<(Vec<AgentProfile>, Vec<AgentProfileLoadIssue>)> {
    let dir = dir.as_ref();
    let mut paths = agent_profile_paths(root, dir)?;
    if origin == ProfileOrigin::Plugin {
        paths.sort_by_key(|path| is_markdown_agent(path));
    }
    let mut profiles = Vec::new();
    let mut issues = Vec::new();
    let mut seen = BTreeSet::new();
    let mut duplicates = BTreeSet::new();
    let mut identified = Vec::new();

    // Resolve identities first so duplicate ids fail closed as a group rather
    // than allowing whichever filename happens to sort first to win.
    for path in paths {
        match load_agent_profile_identity_file(root, &path, origin) {
            Ok(None) => continue,
            Ok(Some(identity)) => {
                let canonical_id = identity.id.to_ascii_lowercase();
                if origin == ProfileOrigin::Plugin
                    && is_markdown_agent(&path)
                    && identified.iter().any(
                        |(path, _, id): &(PathBuf, AgentProfileIdentity, String)| {
                            *id == canonical_id && !is_markdown_agent(path)
                        },
                    )
                {
                    continue;
                }
                if !seen.insert(canonical_id.clone()) {
                    duplicates.insert(canonical_id.clone());
                }
                identified.push((path, identity, canonical_id));
            }
            Err(err) => issues.push(AgentProfileLoadIssue::new(
                &path,
                None,
                origin,
                format!("{err:#}"),
            )),
        }
    }

    for (path, identity, canonical_id) in identified {
        if duplicates.contains(&canonical_id) {
            issues.push(AgentProfileLoadIssue::new(
                &path,
                Some(&identity.id),
                origin,
                format!(
                    "duplicate agent profile id {} includes {}",
                    canonical_id,
                    path.display()
                ),
            ));
            continue;
        }
        match read_profile_text(root, &path)
            .with_context(|| format!("reading agent profile {}", path.display()))
            .and_then(|raw| parse_profile_from(origin, &path, &raw))
        {
            Ok((_, true)) if !include_saved_whales => {}
            Ok((mut profile, _)) => {
                profile.origin = origin;
                profiles.push(profile);
            }
            Err(err) => issues.push(AgentProfileLoadIssue::new(
                &path,
                Some(&identity.id),
                origin,
                format!("{err:#}"),
            )),
        }
    }

    Ok((profiles, issues))
}

pub fn load_plugin_agent_profiles_from_component(
    component: &Path,
    authority: &codewhale_config::PluginAuthority,
) -> Result<(Vec<AgentProfile>, Vec<AgentProfileLoadIssue>)> {
    let (mut profiles, issues) = if component.is_dir() {
        load_agent_profiles_from_dir_tolerant(component, ProfileOrigin::Plugin)?
    } else if component.is_file() {
        let profile = read_profile_text(None, component)
            .with_context(|| format!("reading agent profile {}", component.display()))
            .and_then(|raw| parse_profile_from(ProfileOrigin::Plugin, component, &raw));
        match profile {
            Ok((mut profile, _)) => {
                profile.origin = ProfileOrigin::Plugin;
                (vec![profile], Vec::new())
            }
            Err(error) => {
                let identity =
                    load_agent_profile_identity_file(None, component, ProfileOrigin::Plugin)
                        .ok()
                        .flatten();
                (
                    Vec::new(),
                    vec![AgentProfileLoadIssue::new(
                        component,
                        identity.as_ref().map(|identity| identity.id.as_str()),
                        ProfileOrigin::Plugin,
                        format!("{error:#}"),
                    )],
                )
            }
        }
    } else {
        return Err(anyhow!(
            "plugin Agent component is unavailable: {}",
            component.display()
        ));
    };
    for profile in &mut profiles {
        profile.plugin_authority = Some(authority.clone());
    }
    Ok((profiles, issues))
}

/// Claude Code's user-level agent directory (`~/.claude/agents`). Tests never
/// read the developer's real home directory.
pub fn claude_user_agent_dir() -> Option<PathBuf> {
    if cfg!(any(test, feature = "test-support")) {
        return None;
    }
    dirs::home_dir().map(|home| home.join(CLAUDE_AGENT_DIR))
}

/// Claude Code tools that only read. An agent whose `tools:` list stays inside
/// this set runs on the read-only `explore` posture.
const CLAUDE_READ_ONLY_TOOLS: &[&str] = &[
    "read",
    "grep",
    "glob",
    "ls",
    "webfetch",
    "websearch",
    "notebookread",
    "todowrite",
    "todoread",
];

/// Claude Code tools that change files. Any of these in `tools:` maps the
/// agent to the `implement` posture.
const CLAUDE_WRITE_TOOLS: &[&str] = &["write", "edit", "multiedit", "notebookedit"];

/// Load Claude Code agent definitions (`*.md` with YAML frontmatter) from one
/// directory. Frontmatter is read by the same parser as `SKILL.md`.
///
/// The mapping is deliberately small: `name` → id, `description` →
/// description, the Markdown body → role instructions, `tools` → the closest
/// role posture, `model` → model hint (Claude's `inherit`/`sonnet`/`opus`/
/// `haiku`/`fable` aliases inherit the session route). `color` is cosmetic and
/// ignored. Any other key would change behavior Codewhale cannot reproduce, so
/// that file becomes a load issue instead of silently loading as something
/// else. Permissions stay at the floor: a Markdown agent can never grant shell
/// or trust — only a `.codewhale/agents/*.toml` profile can.
pub fn load_claude_agent_profiles_from_dir(
    dir: impl AsRef<Path>,
) -> Result<(Vec<AgentProfile>, Vec<AgentProfileLoadIssue>)> {
    load_claude_agent_profiles_from_dir_in(None, dir)
}

/// [`load_claude_agent_profiles_from_dir`] for a directory that belongs to a
/// workspace: with a `root`, links below it are refused.
pub fn load_claude_agent_profiles_from_dir_in(
    root: Option<&Path>,
    dir: impl AsRef<Path>,
) -> Result<(Vec<AgentProfile>, Vec<AgentProfileLoadIssue>)> {
    let dir = dir.as_ref();
    check_profile_dir_confined(root, dir)?;
    if !dir.is_dir() {
        return Ok((Vec::new(), Vec::new()));
    }
    let mut paths = std::fs::read_dir(dir)
        .with_context(|| format!("reading Claude agent dir {}", dir.display()))?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.extension().and_then(|value| value.to_str()) == Some("md"))
        .collect::<Vec<_>>();
    paths.sort();

    let origin = ProfileOrigin::ClaudeCode;
    let mut profiles: Vec<AgentProfile> = Vec::new();
    let mut issues = Vec::new();
    for path in paths {
        match load_claude_agent_file(root, &path) {
            Ok(profile) => {
                if profiles
                    .iter()
                    .any(|existing| existing.id.eq_ignore_ascii_case(&profile.id))
                {
                    issues.push(AgentProfileLoadIssue::new(
                        &path,
                        Some(&profile.id),
                        origin,
                        format!(
                            "duplicate Claude agent name {} in {}",
                            profile.id,
                            dir.display()
                        ),
                    ));
                    continue;
                }
                profiles.push(profile);
            }
            Err(err) => issues.push(AgentProfileLoadIssue::new(
                &path,
                None,
                origin,
                format!("{err:#}")
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" "),
            )),
        }
    }
    Ok((profiles, issues))
}

const CLAUDE_AGENT_KEYS: &[&str] = &[
    "name",
    "description",
    "tools",
    "disallowedtools",
    "model",
    "permissionmode",
    "skills",
    "hooks",
    "color",
    "mcpservers",
    "maxturns",
    "memory",
    "background",
    "isolation",
    "effort",
    "initialprompt",
];

fn is_claude_agent_key_line(line: &str) -> bool {
    if line.starts_with([' ', '\t']) {
        return false;
    }
    let Some((key, value)) = line.split_once(':') else {
        return false;
    };
    if CLAUDE_AGENT_KEYS.contains(&key.trim().to_ascii_lowercase().as_str()) {
        return true;
    }
    let mut chars = key.chars();
    let is_identifier = chars.next().is_some_and(|ch| ch.is_ascii_alphabetic())
        && chars.all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-'));
    is_identifier && !value.trim().is_empty()
}

fn lenient_claude_description(raw: &str) -> std::borrow::Cow<'_, str> {
    let lines: Vec<&str> = raw.lines().collect();
    let Some(open) = lines
        .iter()
        .position(|line| !line.trim_matches('\u{feff}').trim().is_empty())
    else {
        return raw.into();
    };
    if lines[open].trim_matches('\u{feff}').trim_end() != "---" {
        return raw.into();
    }
    let Some(close) = lines[open + 1..]
        .iter()
        .position(|line| line.trim_end() == "---")
        .map(|offset| open + 1 + offset)
    else {
        return raw.into();
    };
    let Some(description) = (open + 1..close).find(|&index| {
        let line = lines[index];
        !line.starts_with([' ', '\t'])
            && line
                .split_once(':')
                .is_some_and(|(key, _)| key.trim().eq_ignore_ascii_case("description"))
    }) else {
        return raw.into();
    };
    let value = lines[description]
        .split_once(':')
        .map_or("", |(_, value)| value.trim());
    if value.starts_with(['|', '>']) {
        return raw.into();
    }
    let end = (description + 1..close)
        .find(|&index| is_claude_agent_key_line(lines[index]))
        .unwrap_or(close);
    let continuation = &lines[description + 1..end];
    if !continuation.iter().any(|line| {
        !line.trim().is_empty()
            && !line.starts_with([' ', '\t'])
            && !line.trim_start().starts_with('#')
    }) {
        return raw.into();
    }
    let value = [('"', '"'), ('\'', '\'')]
        .iter()
        .find_map(|(open, close)| {
            value
                .strip_prefix(*open)
                .and_then(|inner| inner.strip_suffix(*close))
        })
        .unwrap_or(value);
    let mut rebuilt: Vec<String> = lines[..description]
        .iter()
        .map(|line| (*line).to_string())
        .collect();
    rebuilt.push("description: |-".into());
    if !value.is_empty() {
        rebuilt.push(format!("  {value}"));
    }
    rebuilt.extend(
        continuation
            .iter()
            .filter(|line| !line.trim_start().starts_with('#'))
            .map(|line| {
                if line.trim().is_empty() {
                    String::new()
                } else {
                    format!("  {}", line.trim_end())
                }
            }),
    );
    rebuilt.extend(lines[end..].iter().map(|line| (*line).to_string()));
    let mut text = rebuilt.join("\n");
    if raw.ends_with('\n') {
        text.push('\n');
    }
    text.into()
}

fn load_claude_agent_file(root: Option<&Path>, path: &Path) -> Result<AgentProfile> {
    let raw = read_profile_text(root, path)
        .with_context(|| format!("reading Claude agent {}", path.display()))?;
    parse_markdown_agent(path, &raw, ProfileOrigin::ClaudeCode)
}

fn is_markdown_agent(path: &Path) -> bool {
    path.extension().is_some_and(|extension| extension == "md")
}

fn markdown_agent_id(path: &Path, name: Option<&str>, origin: ProfileOrigin) -> Result<String> {
    let fallback_id = path
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or("agent");
    let id = non_empty_trimmed(name)
        .filter(|name| {
            origin != ProfileOrigin::Plugin || name.chars().all(is_agent_profile_token_char)
        })
        .unwrap_or(fallback_id)
        .to_string();
    validate_agent_profile_token(path, "name", &id)?;

    Ok(id)
}

pub fn set_markdown_profile_route(
    path: &Path,
    raw: &str,
    provider: Option<&str>,
    model: Option<&str>,
    reasoning: Option<&str>,
) -> Result<String> {
    let header = raw.trim_start_matches('\u{feff}').trim_start();
    let (opening, rest) = header
        .split_once('\n')
        .context("Missing Markdown frontmatter")?;
    anyhow::ensure!(opening.trim_end() == "---", "Missing Markdown frontmatter");
    let newline = if opening.ends_with('\r') {
        "\r\n"
    } else {
        "\n"
    };
    let indent = rest
        .lines()
        .take_while(|line| line.trim_end() != "---")
        .filter(|line| !line.trim().is_empty() && !line.trim_start().starts_with('#'))
        .map(|line| &line[..line.len() - line.trim_start().len()])
        .min_by_key(|space| space.len())
        .unwrap_or("");
    let mut expected = parse_agent_profile_text(path, raw)?;
    expected.profile.provider = provider.map(str::to_owned);
    expected.profile.model = model.map(str::to_owned);
    expected.profile.reasoning_effort = normalize_agent_profile_reasoning_effort(path, reasoning)?;
    let mut output = raw[..raw.len() - rest.len()].to_owned();
    let mut lines = rest.split_inclusive('\n');
    let mut skip_value = false;
    for line in lines.by_ref() {
        if line.trim_end() == "---" {
            for (key, value) in [
                ("model", model),
                ("provider", provider),
                ("reasoning_effort", reasoning),
            ] {
                if let Some(value) = value {
                    output.push_str(&format!(
                        "{indent}{key}: {}{newline}",
                        serde_json::to_string(value)?
                    ));
                }
            }
            output.push_str(line);
            output.extend(lines);
            anyhow::ensure!(
                parse_agent_profile_text(path, &output)? == expected,
                "The edited route cannot be represented in this profile"
            );

            return Ok(output);
        }
        if let Some(key_line) = line.strip_prefix(indent)
            && !key_line.starts_with(char::is_whitespace)
            && !key_line.starts_with('#')
        {
            skip_value = key_line.split_once(':').is_some_and(|(key, _)| {
                matches!(
                    key.trim().to_ascii_lowercase().as_str(),
                    "model" | "provider" | "reasoning_effort"
                )
            });
        }
        if !skip_value || line.trim().is_empty() || line.trim_start().starts_with('#') {
            output.push_str(line);
        }
    }
    bail!("Missing Markdown frontmatter closing delimiter")
}

fn parse_markdown_agent(path: &Path, raw: &str, origin: ProfileOrigin) -> Result<AgentProfile> {
    let raw = lenient_claude_description(raw);
    let (metadata, body) = codewhale_skill_install::frontmatter::parse_frontmatter(&raw)
        .map_err(|err| anyhow!("parsing Claude agent {}: {err}", path.display()))?
        .ok_or_else(|| {
            anyhow!(
                "Claude agent {} has no `---` frontmatter block",
                path.display()
            )
        })?;

    let mut unmapped: Vec<&str> = metadata
        .keys()
        .map(String::as_str)
        .filter(|key| {
            !(matches!(*key, "name" | "description" | "tools" | "model" | "color")
                || (origin != ProfileOrigin::ClaudeCode
                    && matches!(*key, "provider" | "reasoning_effort")))
        })
        .collect();
    if origin != ProfileOrigin::Plugin && !unmapped.is_empty() {
        unmapped.sort_unstable();
        bail!(
            "Claude agent {} uses frontmatter Codewhale cannot honor ({}); remove it, or define this agent as a .codewhale/agents/*.toml profile",
            path.display(),
            unmapped.join(", ")
        );
    }

    let id = markdown_agent_id(path, metadata.get("name").map(String::as_str), origin)?;
    let tools = metadata.get("tools").map(String::as_str);
    let role_name = match metadata.get("disallowedtools") {
        Some(disallowed) if origin == ProfileOrigin::Plugin => {
            narrowed_claude_tools_role(tools, disallowed)
        }
        _ => claude_tools_role(tools),
    }
    .to_string();
    let model = non_empty_trimmed(metadata.get("model").map(String::as_str))
        .filter(|model| {
            !model.eq_ignore_ascii_case("inherit")
                && (metadata.contains_key("provider")
                    || !matches!(
                        model.to_ascii_lowercase().as_str(),
                        "sonnet" | "opus" | "haiku" | "fable"
                    ))
        })
        .map(str::to_string);
    validate_agent_profile_model_hint(path, model.as_deref())?;

    let provider = metadata.get("provider").cloned();
    if let Some(value) = provider.as_deref() {
        validate_agent_profile_provider(path, value)?;
    }
    let reasoning_effort = normalize_agent_profile_reasoning_effort(
        path,
        metadata.get("reasoning_effort").map(String::as_str),
    )?
    .or_else(|| {
        let effort = metadata
            .get("effort")
            .filter(|_| origin == ProfileOrigin::Plugin)?;
        normalize_agent_profile_reasoning_effort(path, Some(effort)).ok()?
    });
    let description =
        non_empty_trimmed(metadata.get("description").map(String::as_str)).map(str::to_string);
    let instructions = trimmed_non_empty(body).map(str::to_string);
    Ok(AgentProfile {
        native_preset: None,
        id,
        display_name: None,
        description: description.clone(),
        requires: Vec::new(),
        profile: FleetProfile {
            slot: FleetSlot::from_name(&role_name),
            role: FleetRole {
                name: role_name,
                description,
                instructions,
            },
            loadout: FleetLoadout::default(),
            model,
            provider,
            reasoning_effort,
            external_agent: None,
            external_agent_transport: None,
            permissions: FleetProfilePermissions::default(),
            delegation: FleetDelegationHints::default(),
        },
        source: path.to_path_buf(),
        origin,
        plugin_authority: None,
    })
}

/// Closest Codewhale role posture for a Claude `tools:` allowlist. No list
/// means Claude's "all tools", which is the documented `general` default.
fn claude_tools_role(tools: Option<&str>) -> &'static str {
    let Some(tools) = tools.and_then(trimmed_non_empty) else {
        return "general";
    };
    let names = claude_tool_names(tools);
    if names
        .iter()
        .any(|tool| CLAUDE_WRITE_TOOLS.contains(&tool.as_str()))
    {
        "implement"
    } else if names
        .iter()
        .all(|tool| CLAUDE_READ_ONLY_TOOLS.contains(&tool.as_str()))
    {
        "explore"
    } else {
        // Bash or MCP tools without file writes: the shell-capable posture.
        "test"
    }
}

fn claude_tool_names(tools: &str) -> Vec<String> {
    tools
        .split([',', ' ', '\t'])
        .map(|tool| {
            tool.trim()
                .trim_matches(['[', ']', '"', '\''])
                .to_ascii_lowercase()
        })
        .filter(|tool| !tool.is_empty())
        .collect()
}

fn narrowed_claude_tools_role(tools: Option<&str>, disallowed: &str) -> &'static str {
    let disallowed = claude_tool_names(disallowed);
    let refuses = |tool: &str| disallowed.iter().any(|refused| refused == tool);
    match tools.and_then(trimmed_non_empty) {
        Some(tools) => {
            let kept = claude_tool_names(tools)
                .into_iter()
                .filter(|tool| !refuses(tool))
                .collect::<Vec<_>>();
            if kept.is_empty() {
                "explore"
            } else {
                claude_tools_role(Some(&kept.join(",")))
            }
        }
        None if !refuses("write") || !refuses("edit") => "general",
        None if refuses("bash") => "explore",
        None => "test",
    }
}

/// Read only the identity-bearing fields from workspace profiles for the
/// authoring collision gate.  Unknown legacy fields are harmless here because
/// no profile behavior is loaded or executed from this representation.
pub fn load_workspace_agent_profile_identities(
    workspace: impl AsRef<Path>,
) -> Result<Vec<AgentProfileIdentity>> {
    let workspace = workspace.as_ref();
    let (root, dir) = workspace_agent_profile_dir(workspace);
    load_agent_profile_identities_from_dir_in(Some(&root), dir)
}

pub fn load_agent_profile_identities_from_dir(
    dir: impl AsRef<Path>,
) -> Result<Vec<AgentProfileIdentity>> {
    load_agent_profile_identities_from_dir_in(None, dir)
}

fn load_agent_profile_identities_from_dir_in(
    root: Option<&Path>,
    dir: impl AsRef<Path>,
) -> Result<Vec<AgentProfileIdentity>> {
    let dir = dir.as_ref();
    agent_profile_paths(root, dir)?
        .into_iter()
        .filter_map(|path| {
            load_agent_profile_identity_file(root, &path, ProfileOrigin::Workspace).transpose()
        })
        .collect()
}

pub fn load_agent_profiles_from_dir(dir: impl AsRef<Path>) -> Result<Vec<AgentProfile>> {
    load_agent_profiles_from_dir_in(None, dir)
}

fn load_agent_profiles_from_dir_in(
    root: Option<&Path>,
    dir: impl AsRef<Path>,
) -> Result<Vec<AgentProfile>> {
    let dir = dir.as_ref();
    let mut profiles = Vec::new();
    let mut seen = BTreeSet::new();
    for path in agent_profile_paths(root, dir)? {
        let raw = read_profile_text(root, &path)
            .with_context(|| format!("reading agent profile {}", path.display()))?;
        if is_plain_markdown(&path, &raw) {
            continue;
        }
        let profile = parse_agent_profile_text(&path, &raw)?;
        if !seen.insert(profile.id.to_ascii_lowercase()) {
            bail!("duplicate agent profile id {}", profile.id);
        }
        profiles.push(profile);
    }
    Ok(profiles)
}

fn is_agent_document(path: &Path) -> bool {
    matches!(
        path.extension().and_then(|ext| ext.to_str()),
        Some("toml" | "md")
    )
}

fn agent_profile_paths(root: Option<&Path>, dir: &Path) -> Result<Vec<PathBuf>> {
    check_profile_dir_confined(root, dir)?;
    if !dir.exists() {
        return Ok(Vec::new());
    }
    if !dir.is_dir() {
        bail!("agent profile path {} is not a directory", dir.display());
    }

    let mut paths = agent_document_entries(dir)
        .with_context(|| format!("reading agent profile dir {}", dir.display()))?
        .collect::<std::io::Result<Vec<_>>>()
        .with_context(|| format!("reading agent profile entries in {}", dir.display()))?;
    paths.sort();
    Ok(paths)
}

pub(crate) fn agent_document_entries(
    dir: &Path,
) -> std::io::Result<impl Iterator<Item = std::io::Result<PathBuf>>> {
    Ok(std::fs::read_dir(dir)?.filter_map(|entry| match entry {
        Ok(entry) => {
            let path = entry.path();
            is_agent_document(&path).then_some(Ok(path))
        }
        Err(error) => Some(Err(error)),
    }))
}

pub(super) fn folder_has_agent_profiles(workspace: &Path) -> bool {
    let (state_root, profile_dir) = workspace_agent_profile_dir(workspace);
    has_agent_profiles(
        &state_root,
        &profile_dir,
        personal_agent_profile_dir().ok(),
        true,
    ) || has_agent_profiles(
        workspace,
        &workspace.join(CLAUDE_AGENT_DIR),
        claude_user_agent_dir(),
        false,
    )
}

fn has_agent_profiles(root: &Path, dir: &Path, own_dir: Option<PathBuf>, toml: bool) -> bool {
    let is_own = own_dir.is_some_and(|own| codewhale_util::files::same_directory(dir, &own));
    !is_own
        && agent_profile_paths(Some(root), dir).is_ok_and(|paths| {
            paths.iter().any(|path| {
                if path.extension().is_some_and(|ext| ext == "toml") {
                    toml
                } else {
                    has_profile_header(root, path)
                }
            })
        })
}

fn has_profile_header(root: &Path, path: &Path) -> bool {
    use std::io::Read as _;
    const HEADER_PROBE_BYTES: u64 = 4096;
    let mut start = Vec::new();
    codewhale_util::fs_confined::open_read(root, path)
        .and_then(|file| file.take(HEADER_PROBE_BYTES).read_to_end(&mut start))
        .is_ok_and(|_| !is_plain_markdown(path, &String::from_utf8_lossy(&start)))
}

fn is_plain_markdown(path: &Path, raw: &str) -> bool {
    path.extension().is_some_and(|ext| ext == "md")
        && raw
            .trim_start_matches('\u{feff}')
            .trim_start()
            .lines()
            .next()
            .map(str::trim_end)
            != Some("---")
}

fn load_agent_profile_identity_file(
    root: Option<&Path>,
    path: &Path,
    origin: ProfileOrigin,
) -> Result<Option<AgentProfileIdentity>> {
    let raw = read_profile_text(root, path)
        .with_context(|| format!("reading agent profile identity {}", path.display()))?;
    if is_plain_markdown(path, &raw) {
        return Ok(None);
    }
    if path.extension().is_some_and(|ext| ext == "md") {
        let raw = lenient_claude_description(&raw);
        let (metadata, _) = codewhale_skill_install::frontmatter::parse_frontmatter(&raw)
            .map_err(|error| anyhow!("parsing agent profile {}: {error}", path.display()))?
            .with_context(|| format!("missing frontmatter in {}", path.display()))?;
        let id = markdown_agent_id(path, metadata.get("name").map(String::as_str), origin)?;
        return Ok(Some(AgentProfileIdentity {
            id,
            source: path.to_owned(),
        }));
    }
    let parsed: AgentProfileIdentityToml = toml::from_str(&raw)
        .map_err(|err| anyhow!("parsing agent profile identity {}: {err}", path.display()))?;
    let fallback_id = path
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or("profile");
    let id = first_present([parsed.id.as_deref(), parsed.name.as_deref()])
        .unwrap_or(fallback_id)
        .to_string();
    validate_agent_profile_token(path, "id/name", &id)?;
    Ok(Some(AgentProfileIdentity {
        id,
        source: path.to_path_buf(),
    }))
}

pub fn parse_agent_profile_text(path: &Path, raw: &str) -> Result<AgentProfile> {
    parse_agent_profile_document(path, raw).map(|(profile, _)| profile)
}

pub fn parse_agent_profile_document(path: &Path, raw: &str) -> Result<(AgentProfile, bool)> {
    parse_profile_from(ProfileOrigin::Workspace, path, raw)
}

fn parse_profile_from(
    origin: ProfileOrigin,
    path: &Path,
    raw: &str,
) -> Result<(AgentProfile, bool)> {
    if is_markdown_agent(path) {
        let markdown_origin = match origin {
            ProfileOrigin::Plugin => ProfileOrigin::Plugin,
            _ => ProfileOrigin::Workspace,
        };
        return parse_markdown_agent(path, raw, markdown_origin).map(|profile| (profile, false));
    }
    let parsed: AgentProfileToml = toml::from_str(raw)
        .map_err(|err| anyhow!("parsing agent profile {}: {err}", path.display()))?;
    let saved_whale = parsed.whale.is_some();
    agent_profile_from_toml(path, parsed).map(|profile| (profile, saved_whale))
}

fn agent_profile_from_toml(path: &Path, parsed: AgentProfileToml) -> Result<AgentProfile> {
    let permissions =
        profile_restrictions(path, parsed.tools.as_ref(), parsed.permissions.as_ref())?;

    let whale = parsed.whale.unwrap_or_default();
    whale.validate()?;
    anyhow::ensure!(
        whale.external_agent_transport.is_none() || parsed.provider.is_none(),
        "A saved ACP agent uses its own provider. Clear the native provider before saving."
    );
    let fallback_id = path
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or("profile");
    let id = first_present([parsed.id.as_deref(), parsed.name.as_deref()])
        .unwrap_or(fallback_id)
        .to_string();
    validate_agent_profile_token(path, "id/name", &id)?;

    let role_name = canonical_public_role_name(
        first_present([
            parsed.base_role.as_deref(),
            parsed.role_hint.as_deref(),
            parsed.name.as_deref(),
        ])
        .unwrap_or(&id),
    );
    validate_agent_profile_token(path, "base_role/role_hint", &role_name)?;

    let loadout = first_present([parsed.loadout.as_deref()])
        .map(FleetLoadout::from_name)
        .unwrap_or_default();
    if whale.external_agent_transport.is_some()
        && let Some(model) = &parsed.model
    {
        anyhow::ensure!(
            crate::saved_whales::supports_acp_model_pin(model),
            "This ACP model cannot be represented as an exact saved model"
        );
    }
    let model = non_empty_trimmed(parsed.model.as_deref()).map(str::to_string);
    validate_agent_profile_model_hint(path, model.as_deref())?;

    let provider = non_empty_trimmed(parsed.provider.as_deref())
        .map(str::to_string)
        .map(|provider| validate_agent_profile_provider(path, &provider).map(|()| provider))
        .transpose()?;
    let reasoning_effort =
        normalize_agent_profile_reasoning_effort(path, parsed.reasoning_effort.as_deref())?;

    let instructions = parsed
        .instructions
        .as_ref()
        .and_then(|instructions| non_empty_trimmed(instructions.text.as_deref()))
        .or_else(|| non_empty_trimmed(parsed.persona.as_deref()))
        .map(str::to_string);

    let description = non_empty_trimmed(parsed.description.as_deref()).map(str::to_string);
    let profile = FleetProfile {
        slot: FleetSlot::from_name(&role_name),
        role: FleetRole {
            name: role_name,
            description: description.clone(),
            instructions,
        },
        loadout,
        model,
        provider,
        reasoning_effort,
        external_agent: whale.external_agent_id,
        external_agent_transport: whale.external_agent_transport,
        permissions,
        delegation: FleetDelegationHints::default(),
    };

    Ok(AgentProfile {
        native_preset: None,
        id,
        display_name: non_empty_trimmed(parsed.display_name.as_deref()).map(str::to_string),
        description,
        requires: Vec::new(),
        profile,
        source: path.to_path_buf(),
        origin: ProfileOrigin::Workspace,
        plugin_authority: None,
    })
}

/// Canonicalize renamed public Fleet roles at profile load boundaries.
///
/// Profile ids remain untouched so an older file can still be addressed by
/// its saved id. Only the semantic role is migrated; every new receipt and UI
/// label derived from it therefore uses the canonical public token.
pub fn canonical_public_role_name(role: &str) -> String {
    codewhale_agent_contract::role::public_role_label(role)
}

impl AgentProfile {
    pub fn narrow_runtime(&self, role: &FleetRuntimeRole, runtime: &mut WorkerRuntimeProfile) {
        let restrictions = &self.profile.permissions;
        if restrictions.read_only {
            runtime.permissions.write = false;
            if matches!(
                role,
                FleetRuntimeRole::Worker | FleetRuntimeRole::Builder | FleetRuntimeRole::Custom
            ) {
                runtime.shell = runtime.shell.min_with(ShellPolicy::ReadOnly);
            }
        }
        if restrictions.deny_shell {
            runtime.shell = ShellPolicy::None;
        }
    }

    pub fn restriction_label(&self) -> Option<&'static str> {
        let restrictions = &self.profile.permissions;
        match (restrictions.read_only, restrictions.deny_shell) {
            (true, true) => {
                Some("tools.posture = \"read-only\" and permissions.allow_shell = false")
            }
            (true, false) => Some("tools.posture = \"read-only\""),
            (false, true) => Some("permissions.allow_shell = false"),
            (false, false) => None,
        }
    }

    pub fn narrow_worker(
        &self,
        role: &FleetRuntimeRole,
        external_agent: bool,
        runtime: &mut WorkerRuntimeProfile,
    ) -> Result<()> {
        if external_agent && let Some(restriction) = self.restriction_label() {
            bail!(
                "agent profile '{}' sets {restriction}, which Codewhale cannot enforce on an external agent; use a native model or remove the restriction",
                self.id
            );
        }
        self.narrow_runtime(role, runtime);
        Ok(())
    }
}

fn profile_restrictions(
    path: &Path,
    tools: Option<&AgentProfileTools>,
    permissions: Option<&AgentProfilePermissionsToml>,
) -> Result<FleetProfilePermissions> {
    let mut restrictions = FleetProfilePermissions::default();
    if let Some(posture) = tools
        .and_then(|tools| tools.posture.as_deref())
        .and_then(trimmed_non_empty)
    {
        match posture {
            "read-only" | "readonly" | "read_only" => restrictions.read_only = true,
            other => bail!(
                "agent profile {} tools.posture={other:?} would widen permissions; use FleetProfile policy for grants",
                path.display()
            ),
        }
    }

    if let Some(permissions) = permissions {
        if permissions.allow_shell.unwrap_or(false) {
            bail!(
                "agent profile {} may not request allow_shell=true",
                path.display()
            );
        }
        if permissions.trust.unwrap_or(false) {
            bail!(
                "agent profile {} may not request trust=true",
                path.display()
            );
        }
        if permissions.approval_required == Some(false) {
            bail!(
                "agent profile {} may not disable approval_required",
                path.display()
            );
        }
        restrictions.deny_shell = permissions.allow_shell == Some(false);
    }
    Ok(restrictions)
}

fn validate_agent_profile_token(path: &Path, field: &str, value: &str) -> Result<()> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        bail!("agent profile {} {field} cannot be empty", path.display());
    }
    if trimmed != value || !trimmed.chars().all(is_agent_profile_token_char) {
        bail!(
            "agent profile {} {field} must be a simple token",
            path.display()
        );
    }
    Ok(())
}

fn validate_agent_profile_model_hint(path: &Path, value: Option<&str>) -> Result<()> {
    let Some(value) = value else {
        return Ok(());
    };
    if !is_model_hint(value) {
        bail!(
            "agent profile {} model must be a visible model id without whitespace or secrets",
            path.display()
        );
    }
    Ok(())
}

/// Validate an explicit `provider` field as a safe provider id (#4093).
///
/// Built-in providers are accepted by the runtime vocabulary, and user-named
/// OpenAI-compatible custom providers are accepted as simple tokens so the
/// launch path can resolve `[providers.<id>]` from the session config (#3965).
/// This field remains the ONLY place a profile's provider is established:
/// callers never infer it from `model` (EPIC #2608).
fn validate_agent_profile_provider(path: &Path, value: &str) -> Result<()> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        bail!("agent profile {} provider cannot be empty", path.display());
    }
    if trimmed != value || !trimmed.chars().all(is_agent_profile_token_char) {
        bail!(
            "agent profile {} provider must be a simple provider id",
            path.display()
        );
    }
    Ok(())
}

fn normalize_agent_profile_reasoning_effort(
    path: &Path,
    value: Option<&str>,
) -> Result<Option<String>> {
    let Some(value) = non_empty_trimmed(value) else {
        return Ok(None);
    };
    if matches!(
        value.to_ascii_lowercase().as_str(),
        "inherit" | "parent" | "same" | "current" | "default" | "unset"
    ) {
        return Ok(None);
    }
    ReasoningEffort::parse_strict(value)
        .map(|effort| Some(effort.as_setting().to_string()))
        .map_err(|_| {
            anyhow!(
                "agent profile {} reasoning_effort {value:?} must be one of: inherit, auto, off, low, medium, high, max",
                path.display()
            )
        })
}

fn is_agent_profile_token_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.')
}

pub(crate) fn is_model_hint(value: &str) -> bool {
    let trimmed = value.trim();
    !trimmed.is_empty()
        && trimmed == value
        && trimmed
            .chars()
            .all(|ch| ch.is_ascii_graphic() && !matches!(ch, '=' | '\'' | '"'))
}

fn first_present<'a>(values: impl IntoIterator<Item = Option<&'a str>>) -> Option<&'a str> {
    values.into_iter().flatten().find_map(trimmed_non_empty)
}

fn non_empty_trimmed(value: Option<&str>) -> Option<&str> {
    value.and_then(trimmed_non_empty)
}

fn trimmed_non_empty(value: &str) -> Option<&str> {
    let trimmed = value.trim();
    (!trimmed.is_empty()).then_some(trimmed)
}

/// Outcome of parsing untrusted model output into a fleet profile draft.
/// Mirrors `UntrustedDraftParse` from the constitution pipeline: the reply is
/// data, never trusted, and any failure is a reason string for the status
/// line — drafting failures degrade to the manual authoring flow.
#[derive(Debug)]
pub enum UntrustedProfileParse {
    Drafted(Box<FleetProfileDraft>),
    Empty,
    Invalid(String),
}

/// A model-drafted fleet agent profile that has passed the untrusted gate:
/// balanced-JSON extraction, serde parse with `deny_unknown_fields` (so
/// provider/base_url/api_key/permissions/tools cannot ride along), the same
/// escalation rejections the profile loader applies, token and model-hint
/// validation, prose bounds, and control-character stripping. The persisted
/// TOML is rendered deterministically from this struct — model bytes are
/// never written to disk verbatim.
///
/// `provider` (#4093) is set ONLY by the structured Fleet setup picker (a
/// user's explicit, credential-checked selection) — never by
/// [`Self::from_untrusted_json`], whose wire schema
/// ([`FleetProfileDraftJson`]) has no `provider` field and rejects one via
/// `deny_unknown_fields`. A model's untrusted reply can never smuggle a
/// provider; only an interactive pick can set this field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FleetProfileDraft {
    pub id: String,
    pub display_name: Option<String>,
    pub description: Option<String>,
    pub role_hint: String,
    pub model_class_hint: Option<String>,
    pub model: Option<String>,
    /// Explicit provider id for `model` (e.g. `"deepseek"`), set only by the
    /// structured picker. `None` means "no route pin" (inherit) — matching
    /// `model: None` — or a legacy/untrusted draft that predates this field.
    pub provider: Option<String>,
    /// Explicit saved thinking tier, set only by structured setup controls.
    /// `None` means inherit the operator/session reasoning tier.
    pub reasoning_effort: Option<String>,
    pub instructions: Option<String>,
}

/// Bounds for model-drafted profile prose. Same philosophy as the
/// constitution bounds: roomy enough for a real profile, hard enough that a
/// misbehaving provider cannot bloat the store.
pub const MAX_PROFILE_DESCRIPTION_LEN: usize = 1000;
pub const MAX_PROFILE_INSTRUCTIONS_LEN: usize = 4000;
const MAX_PROFILE_DISPLAY_NAME_LEN: usize = 80;
const MAX_PROFILE_TOKEN_LEN: usize = 64;

/// The JSON shape the drafting prompt asks for. `deny_unknown_fields` is the
/// first escalation gate: a draft that tries to smuggle `permissions`,
/// `tools`, `provider`, `base_url`, or `api_key` fails the parse outright
/// instead of being silently stripped.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FleetProfileDraftJson {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    display_name: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    role_hint: Option<String>,
    #[serde(default)]
    model_class_hint: Option<String>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    instructions: Option<String>,
}

impl FleetProfileDraft {
    /// Parse untrusted model output. Any structural problem is `Invalid`
    /// with a short reason; a parse that carries no usable content is
    /// `Empty`.
    #[must_use]
    pub fn from_untrusted_json(raw: &str) -> UntrustedProfileParse {
        let Some(json) = extract_first_json_object(raw) else {
            return UntrustedProfileParse::Invalid("no JSON object found".to_string());
        };
        let parsed: FleetProfileDraftJson = match serde_json::from_str(json) {
            Ok(parsed) => parsed,
            Err(err) => return UntrustedProfileParse::Invalid(err.to_string()),
        };

        let role_hint = match parsed
            .role_hint
            .as_deref()
            .and_then(trimmed_non_empty)
            .map(sanitize_profile_token)
        {
            Some(token) if !token.is_empty() => canonical_public_role_name(&token),
            _ => return UntrustedProfileParse::Invalid("role_hint missing".to_string()),
        };
        let id = parsed
            .id
            .as_deref()
            .and_then(trimmed_non_empty)
            .map(sanitize_profile_token)
            .filter(|token| !token.is_empty())
            .unwrap_or_else(|| role_hint.clone());
        let model_class_hint = parsed
            .model_class_hint
            .as_deref()
            .and_then(trimmed_non_empty)
            .map(sanitize_profile_token)
            .filter(|token| !token.is_empty());
        let model = parsed
            .model
            .as_deref()
            .and_then(trimmed_non_empty)
            .map(str::to_string);
        if let Some(ref model) = model
            && !is_model_hint(model)
        {
            return UntrustedProfileParse::Invalid(
                "model must be a visible model id without whitespace or secrets".to_string(),
            );
        }
        let prose = [
            (
                "display_name",
                parsed.display_name,
                MAX_PROFILE_DISPLAY_NAME_LEN,
            ),
            (
                "description",
                parsed.description,
                MAX_PROFILE_DESCRIPTION_LEN,
            ),
            (
                "instructions",
                parsed.instructions,
                MAX_PROFILE_INSTRUCTIONS_LEN,
            ),
        ];
        let mut fields = [None, None, None];
        for ((name, value, limit), field) in prose.into_iter().zip(&mut fields) {
            if let Some(value) = value {
                let text = sanitize_profile_prose(value.trim(), limit + 1);
                if text.chars().count() > limit {
                    return UntrustedProfileParse::Invalid(format!(
                        "shorten {name} to at most {limit} characters and try again"
                    ));
                }
                *field = trimmed_non_empty(&text).map(str::to_owned);
            }
        }
        let [display_name, description, instructions] = fields;

        let draft = FleetProfileDraft {
            id,
            display_name,
            description,
            role_hint,
            model_class_hint,
            model,
            // Never set from untrusted model output — `FleetProfileDraftJson`
            // has no `provider` field, so there is nothing to read here.
            provider: None,
            reasoning_effort: None,
            instructions,
        };
        if draft.description.is_none() && draft.instructions.is_none() {
            return UntrustedProfileParse::Empty;
        }
        UntrustedProfileParse::Drafted(Box::new(draft))
    }

    /// Deterministic TOML rendering — the exact bytes the ratify keypress
    /// would persist. Loading this back through the profile loader must
    /// succeed with the default (floor) permissions.
    #[must_use]
    pub fn render_toml(&self) -> String {
        let mut root = toml::value::Table::new();
        root.insert("id".to_string(), toml::Value::String(self.id.clone()));
        if let Some(ref display_name) = self.display_name {
            root.insert(
                "display_name".to_string(),
                toml::Value::String(display_name.clone()),
            );
        }
        if let Some(ref description) = self.description {
            root.insert(
                "description".to_string(),
                toml::Value::String(description.clone()),
            );
        }
        root.insert(
            "role_hint".to_string(),
            toml::Value::String(self.role_hint.clone()),
        );
        if let Some(ref hint) = self.model_class_hint {
            root.insert("loadout".to_string(), toml::Value::String(hint.clone()));
        }
        if let Some(ref model) = self.model {
            root.insert("model".to_string(), toml::Value::String(model.clone()));
            // A provider pin is only meaningful alongside a concrete model
            // (#4093): an `inherit` draft (`model: None`) never carries one,
            // so the rendered TOML can't imply a route it doesn't have.
            if let Some(ref provider) = self.provider {
                root.insert(
                    "provider".to_string(),
                    toml::Value::String(provider.clone()),
                );
            }
        }
        if let Some(ref reasoning_effort) = self.reasoning_effort {
            root.insert(
                "reasoning_effort".to_string(),
                toml::Value::String(reasoning_effort.clone()),
            );
        }
        if let Some(ref instructions) = self.instructions {
            let mut table = toml::value::Table::new();
            table.insert(
                "text".to_string(),
                toml::Value::String(instructions.clone()),
            );
            root.insert("instructions".to_string(), toml::Value::Table(table));
        }
        toml::to_string_pretty(&toml::Value::Table(root))
            .unwrap_or_else(|_| String::from("# failed to render profile"))
    }

    /// File name (stem + `.toml`) for this draft, always derived from the
    /// sanitized id — never a model-chosen free-form path.
    #[must_use]
    pub fn file_name(&self) -> String {
        format!("{}.toml", self.id)
    }
}

/// Keep only the loader's token alphabet, lowercased, bounded.
fn sanitize_profile_token(value: &str) -> String {
    value
        .trim()
        .chars()
        .map(|ch| ch.to_ascii_lowercase())
        .filter(|ch| is_agent_profile_token_char(*ch))
        .take(MAX_PROFILE_TOKEN_LEN)
        .collect()
}

/// Strip control characters (newline/tab survive) and bound length by chars.
fn sanitize_profile_prose(text: &str, max_len: usize) -> String {
    text.chars()
        .filter(|ch| !ch.is_control() || matches!(ch, '\n' | '\t'))
        .take(max_len)
        .collect()
}

/// Extract the first balanced `{...}` object from untrusted output, so fenced
/// or prose-wrapped JSON still parses. Mirrors the constitution pipeline's
/// extractor (which is private to codewhale-config).
fn extract_first_json_object(raw: &str) -> Option<&str> {
    let start = raw.find('{')?;
    let mut depth = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    for (offset, ch) in raw[start..].char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' if in_string => escaped = true,
            '"' => in_string = !in_string,
            '{' if !in_string => depth += 1,
            '}' if !in_string => {
                depth -= 1;
                if depth == 0 {
                    return Some(&raw[start..=start + offset]);
                }
            }
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn draft_gate_rejects_unknown_and_escalation_fields() {
        for raw in [
            r#"{"id":"x","role_hint":"reviewer","description":"d","permissions":{"allow_shell":true}}"#,
            r#"{"id":"x","role_hint":"reviewer","description":"d","tools":{"posture":"full"}}"#,
            r#"{"id":"x","role_hint":"reviewer","description":"d","provider":"openai"}"#,
            r#"{"id":"x","role_hint":"reviewer","description":"d","api_key":"sk-nope"}"#,
        ] {
            assert!(
                matches!(
                    FleetProfileDraft::from_untrusted_json(raw),
                    UntrustedProfileParse::Invalid(_)
                ),
                "{raw} must be rejected, not stripped"
            );
        }
    }

    #[test]
    fn draft_gate_bounds_and_sanitizes() {
        let huge = "答".repeat(MAX_PROFILE_INSTRUCTIONS_LEN);
        let raw = format!(
            "{{\"id\":\"  Weird ID!!  \",\"role_hint\":\"Code Reviewer\",\"description\":\"has\\u0007control\",\"instructions\":\"{huge}\"}}"
        );
        let UntrustedProfileParse::Drafted(draft) = FleetProfileDraft::from_untrusted_json(&raw)
        else {
            panic!("draft should parse");
        };
        assert_eq!(draft.id, "weirdid");
        assert_eq!(draft.role_hint, "codereviewer");
        assert_eq!(draft.description.as_deref(), Some("hascontrol"));
        assert_eq!(
            draft.instructions.as_deref().unwrap().chars().count(),
            MAX_PROFILE_INSTRUCTIONS_LEN
        );
    }

    #[test]
    fn draft_gate_requires_revision_instead_of_losing_the_last_instruction() {
        for (field, limit) in [
            ("display_name", MAX_PROFILE_DISPLAY_NAME_LEN),
            ("description", MAX_PROFILE_DESCRIPTION_LEN),
            ("instructions", MAX_PROFILE_INSTRUCTIONS_LEN),
        ] {
            let mut value =
                serde_json::json!({"id":"writer", "role_hint":"writer","description":"Write"});
            value[field] = serde_json::json!(format!("{}終", "海".repeat(limit)));
            let UntrustedProfileParse::Invalid(message) =
                FleetProfileDraft::from_untrusted_json(&value.to_string())
            else {
                panic!("accepted oversized {field}");
            };
            assert!(message.contains(field) && message.contains(&limit.to_string()));
            let revised = format!("{}終", "海".repeat(limit - 1));
            value[field] = serde_json::json!(format!("\n{revised}\n"));
            let UntrustedProfileParse::Drafted(draft) =
                FleetProfileDraft::from_untrusted_json(&value.to_string())
            else {
                panic!("rejected revised {field}");
            };
            let rendered: toml::Value = toml::from_str(&draft.render_toml()).unwrap();
            let text = if field == "instructions" {
                &rendered[field]["text"]
            } else {
                &rendered[field]
            };
            assert_eq!(text.as_str(), Some(revised.as_str()));
        }
    }

    #[test]
    fn draft_gate_rejects_secret_shaped_model_and_missing_role() {
        assert!(matches!(
            FleetProfileDraft::from_untrusted_json(
                r#"{"id":"x","role_hint":"reviewer","description":"d","model":"has secret ="}"#
            ),
            UntrustedProfileParse::Invalid(_)
        ));
        assert!(matches!(
            FleetProfileDraft::from_untrusted_json(r#"{"id":"x","description":"d"}"#),
            UntrustedProfileParse::Invalid(_)
        ));
        assert!(matches!(
            FleetProfileDraft::from_untrusted_json(r#"{"id":"x","role_hint":"reviewer"}"#),
            UntrustedProfileParse::Empty
        ));
    }

    #[test]
    fn draft_gate_accepts_fenced_output() {
        let raw = "Here you go:\n```json\n{\"id\":\"reviewer\",\"role_hint\":\"reviewer\",\"description\":\"Reviews diffs.\"}\n```";
        assert!(matches!(
            FleetProfileDraft::from_untrusted_json(raw),
            UntrustedProfileParse::Drafted(_)
        ));
    }

    #[test]
    fn rendered_draft_round_trips_through_the_loader_with_floor_permissions() {
        let UntrustedProfileParse::Drafted(draft) = FleetProfileDraft::from_untrusted_json(
            r#"{"id":"reviewer","display_name":"Reviewer","description":"Reviews diffs for correctness.","role_hint":"reviewer","model_class_hint":"cheap","model":"glm-5.2","instructions":"Read the diff.\nReport findings, then stop."}"#,
        ) else {
            panic!("draft should parse");
        };

        let dir = TempDir::new().unwrap();
        let path = write_profile(dir.path(), &draft.file_name(), &draft.render_toml());
        let profiles = load_agent_profiles_from_dir(dir.path()).expect("rendered TOML loads");
        assert_eq!(profiles.len(), 1);
        let loaded = &profiles[0];
        assert_eq!(loaded.id, "reviewer");
        assert_eq!(loaded.display_name.as_deref(), Some("Reviewer"));
        assert_eq!(loaded.profile.model.as_deref(), Some("glm-5.2"));
        assert_eq!(
            loaded.profile.role.instructions.as_deref(),
            Some("Read the diff.\nReport findings, then stop.")
        );
        // The loader always installs the permission floor, no matter what.
        assert_eq!(
            loaded.profile.permissions,
            FleetProfilePermissions::default()
        );
        assert_eq!(path, loaded.source);
    }

    #[test]
    fn draft_with_explicit_provider_round_trips_through_the_loader() {
        // A structured (picker-driven) draft that pins a model on a provider
        // other than whatever the parent session happens to use (#4093): the
        // rendered TOML must carry both fields explicitly, and the loader
        // must read the provider back out verbatim — never re-derive it by
        // sniffing `model` for a provider-shaped substring.
        let draft = FleetProfileDraft {
            id: "scout-deepseek".to_string(),
            display_name: Some("Scout".to_string()),
            description: Some("Cross-provider scout profile.".to_string()),
            role_hint: "scout".to_string(),
            model_class_hint: None,
            model: Some("deepseek-v4-flash".to_string()),
            provider: Some("deepseek".to_string()),
            reasoning_effort: None,
            instructions: None,
        };

        let rendered = draft.render_toml();
        assert!(
            rendered.contains("provider = \"deepseek\""),
            "rendered TOML must persist the explicit provider: {rendered}"
        );
        assert!(rendered.contains("model = \"deepseek-v4-flash\""));

        let dir = TempDir::new().unwrap();
        write_profile(dir.path(), &draft.file_name(), &rendered);
        let profiles = load_agent_profiles_from_dir(dir.path()).expect("rendered TOML loads");
        assert_eq!(profiles.len(), 1);
        let loaded = &profiles[0];
        assert_eq!(loaded.profile.model.as_deref(), Some("deepseek-v4-flash"));
        assert_eq!(loaded.profile.provider.as_deref(), Some("deepseek"));
    }

    #[test]
    fn draft_with_reasoning_effort_round_trips_through_the_loader() {
        let draft = FleetProfileDraft {
            id: "scout-deep".to_string(),
            display_name: Some("Scout".to_string()),
            description: Some("Deep scout profile.".to_string()),
            role_hint: "scout".to_string(),
            model_class_hint: None,
            model: Some("deepseek-v4-pro".to_string()),
            provider: Some("deepseek".to_string()),
            reasoning_effort: Some("max".to_string()),
            instructions: None,
        };

        let rendered = draft.render_toml();
        assert!(
            rendered.contains("reasoning_effort = \"max\""),
            "rendered TOML must persist explicit reasoning: {rendered}"
        );

        let dir = TempDir::new().unwrap();
        write_profile(dir.path(), &draft.file_name(), &rendered);
        let profiles = load_agent_profiles_from_dir(dir.path()).expect("rendered TOML loads");
        assert_eq!(profiles.len(), 1);
        let loaded = &profiles[0];
        assert_eq!(loaded.profile.provider.as_deref(), Some("deepseek"));
        assert_eq!(loaded.profile.model.as_deref(), Some("deepseek-v4-pro"));
        assert_eq!(loaded.profile.reasoning_effort.as_deref(), Some("max"));
    }

    #[test]
    fn profile_loader_normalizes_reasoning_aliases() {
        let dir = TempDir::new().unwrap();
        write_profile(
            dir.path(),
            "scout.toml",
            r#"
id = "scout"
role_hint = "scout"
thinking = "ultracode"

[instructions]
text = "Scout deeply."
"#,
        );

        let profiles = load_agent_profiles_from_dir(dir.path()).expect("profile TOML loads");
        assert_eq!(profiles.len(), 1);
        // `xhigh` used to land here too; the thinking ladder made it a rung of
        // its own, so `ultracode` is the alias left to exercise.
        assert_eq!(
            profiles[0].profile.reasoning_effort.as_deref(),
            Some("ultra")
        );
    }

    #[test]
    fn profile_loader_migrates_advisory_role_aliases_to_consultant() {
        let dir = tempfile::tempdir().unwrap();
        for alias in ["oracle", "advisor"] {
            let path = dir.path().join(format!("{alias}.toml"));
            std::fs::write(
                &path,
                format!("id = \"{alias}\"\nrole_hint = \"{alias}\"\n"),
            )
            .unwrap();
            let raw = std::fs::read_to_string(&path).expect("read compatibility profile");
            let loaded = parse_agent_profile_text(&path, &raw).expect("load compatibility profile");
            assert_eq!(loaded.id, alias, "saved identity remains addressable");
            assert_eq!(loaded.profile.role.name, "advisor");
            assert_eq!(loaded.profile.slot.as_str(), "advisor");
        }
    }

    #[test]
    fn model_draft_migrates_advisory_role_alias_to_consultant() {
        let UntrustedProfileParse::Drafted(draft) = FleetProfileDraft::from_untrusted_json(
            r#"{"id":"second-opinion","role_hint":"oracle","description":"Counsel."}"#,
        ) else {
            panic!("expected a drafted profile");
        };
        assert_eq!(draft.role_hint, "advisor");
        assert!(draft.render_toml().contains("role_hint = \"advisor\""));
    }

    #[test]
    fn profile_loader_rejects_unknown_reasoning_effort() {
        let dir = TempDir::new().unwrap();
        write_profile(
            dir.path(),
            "scout.toml",
            r#"
id = "scout"
role_hint = "scout"
reasoning = "expensive"
"#,
        );

        let err = load_agent_profiles_from_dir(dir.path()).expect_err("invalid effort must fail");
        assert!(
            err.to_string().contains("reasoning_effort"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn inherit_draft_never_renders_a_provider_without_a_model() {
        // `provider` is only meaningful alongside a concrete model pin; an
        // `inherit` draft (no `model`) must never render one even if a stale
        // caller sets the field.
        let draft = FleetProfileDraft {
            id: "inherit".to_string(),
            display_name: None,
            description: None,
            role_hint: "general".to_string(),
            model_class_hint: None,
            model: None,
            provider: Some("deepseek".to_string()),
            reasoning_effort: None,
            instructions: None,
        };
        let rendered = draft.render_toml();
        assert!(!rendered.contains("provider"), "{rendered}");
    }

    #[test]
    fn explicit_empty_or_read_only_tool_lists_import_as_explore() {
        for tools in ["[]", "[\n]", "\n  []", "\n  [Read, Grep]"] {
            let raw = format!("---\nname: scout\ndescription: Inspect\ntools: {tools}\n---\nLook");
            let agent =
                parse_markdown_agent(Path::new("scout.md"), &raw, ProfileOrigin::ClaudeCode)
                    .expect("import");
            assert_eq!(agent.profile.role.name, "explore", "{tools}");
        }
    }

    #[test]
    fn claude_tools_map_to_the_closest_role_posture() {
        assert_eq!(claude_tools_role(None), "general");
        assert_eq!(claude_tools_role(Some("  ")), "general");
        assert_eq!(
            claude_tools_role(Some("Read, Grep, Glob, WebFetch")),
            "explore"
        );
        assert_eq!(claude_tools_role(Some("[Read, Grep]")), "explore");
        assert_eq!(claude_tools_role(Some("Read, Bash")), "test");
        assert_eq!(claude_tools_role(Some("Read, mcp__github__search")), "test");
        assert_eq!(claude_tools_role(Some("Read, Edit")), "implement");
        assert_eq!(claude_tools_role(Some("Bash MultiEdit")), "implement");
    }

    #[test]
    fn claude_agent_without_frontmatter_or_name_is_handled() {
        let tmp = tempfile::TempDir::new().unwrap();
        write_profile(tmp.path(), "plain.md", "# Just a heading\nno frontmatter\n");
        write_profile(
            tmp.path(),
            "from-stem.md",
            "---\ndescription: >\n  Folded\n  description\nmodel: deepseek-v4-pro\n---\nBody.\n",
        );
        let (profiles, issues) = load_claude_agent_profiles_from_dir(tmp.path()).unwrap();
        assert_eq!(profiles.len(), 1);
        assert_eq!(profiles[0].id, "from-stem");
        assert_eq!(
            profiles[0].description.as_deref(),
            Some("Folded description")
        );
        assert_eq!(
            profiles[0].profile.model.as_deref(),
            Some("deepseek-v4-pro")
        );
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].id, "plain");
        assert!(
            issues[0].detail.contains("no `---` frontmatter"),
            "{}",
            issues[0].detail
        );
    }

    #[test]
    fn claude_agent_unquoted_multiline_description_loads_like_claude_code() {
        let tmp = tempfile::TempDir::new().unwrap();
        write_profile(
            tmp.path(),
            "dev-planner.md",
            "---\nname: dev-planner\ndescription: Plans work. Use when planning.\n\nExamples:\n- <example>\n  Context: a feature\n  user: \"Plan it\"\n  assistant: \"I'll plan\"\n  </example>\n# trailing note\n\ntools: Read, Grep\nmodel: opus\n---\nYou plan.\n",
        );
        write_profile(
            tmp.path(),
            "comment-only.md",
            "---\nname: comment-only\ndescription: Reviewer\n# todo\ntools: Read\n---\nReview.\n",
        );
        write_profile(
            tmp.path(),
            "unknown-after-description.md",
            "---\nname: guarded\ndescription: Read-only reviewer\nallowed-tools: Read, Grep\n---\nReview.\n",
        );
        write_profile(
            tmp.path(),
            "broken.md",
            "---\nname: broken\ndescription: never closed\n",
        );
        let (profiles, issues) = load_claude_agent_profiles_from_dir(tmp.path()).unwrap();
        assert_eq!(profiles.len(), 2, "{issues:?}");
        let planner = profiles.iter().find(|p| p.id == "dev-planner").unwrap();
        let description = planner.description.as_deref().unwrap();
        assert!(
            description.starts_with(
                "Plans work. Use when planning.\n\nExamples:\n- <example>\n  Context: a feature"
            ),
            "{description}"
        );
        assert!(description.ends_with("</example>"), "{description}");
        assert!(!description.contains("# trailing note"), "{description}");
        assert_eq!(planner.profile.role.name, "explore");
        assert_eq!(
            planner.profile.role.instructions.as_deref(),
            Some("You plan.")
        );
        let comment_only = profiles.iter().find(|p| p.id == "comment-only").unwrap();
        assert_eq!(comment_only.description.as_deref(), Some("Reviewer"));
        assert_eq!(issues.len(), 2);
        let broken = issues.iter().find(|i| i.id == "broken").unwrap();
        assert!(!broken.detail.contains('\n'), "{}", broken.detail);
        assert!(
            broken.detail.contains("closing delimiter"),
            "{}",
            broken.detail
        );
        let unknown = issues
            .iter()
            .find(|i| i.id == "unknown-after-description")
            .unwrap();
        assert!(
            unknown.detail.contains("allowed-tools"),
            "{}",
            unknown.detail
        );
    }

    #[test]
    fn claude_agent_tools_as_a_yaml_list_keep_the_read_only_posture() {
        let tmp = tempfile::TempDir::new().unwrap();
        write_profile(
            tmp.path(),
            "reader.md",
            "---\nname: reader\ntools:\n  - Read\n  - \"Grep\"\ndescription: Reads\n---\nBody.\n",
        );
        write_profile(
            tmp.path(),
            "writer.md",
            "---\nname: writer\ntools:\n- Read\n- Edit\n---\nBody.\n",
        );
        let (mut profiles, issues) = load_claude_agent_profiles_from_dir(tmp.path()).unwrap();
        assert!(issues.is_empty(), "{issues:?}");
        profiles.sort_by(|a, b| a.id.cmp(&b.id));
        assert_eq!(profiles[0].id, "reader");
        assert_eq!(profiles[0].profile.role.name, "explore");
        assert_eq!(profiles[0].description.as_deref(), Some("Reads"));
        assert_eq!(profiles[1].id, "writer");
        assert_eq!(profiles[1].profile.role.name, "implement");
    }

    fn write_profile(dir: &Path, filename: &str, contents: &str) -> PathBuf {
        let path = dir.join(filename);
        std::fs::write(&path, contents).unwrap();
        path
    }

    #[test]
    fn fleet_profile_round_trips_through_serde_with_safe_defaults() {
        let profile = FleetProfile::default();

        let serialized = toml::to_string(&profile).expect("profile serializes");
        let round_tripped: FleetProfile =
            toml::from_str(&serialized).expect("profile deserializes");

        assert_eq!(round_tripped, profile);
        assert_eq!(round_tripped.role.name, "general");
        assert_eq!(round_tripped.loadout, FleetLoadout::Inherit);
        assert!(!round_tripped.permissions.allow_shell);
        assert!(!round_tripped.permissions.trust);
        assert!(round_tripped.permissions.approval_required);
        assert_eq!(round_tripped.delegation.max_spawn_depth, None);
        assert_eq!(round_tripped.delegation.max_concurrency, None);
    }

    #[test]
    fn fleet_profile_explicit_toml_parses_role_loadout_permissions() {
        let profile: FleetProfile = toml::from_str(
            r#"
slot = "reviewer"
loadout = "deep-reasoning"

[role]
name = "verifier"
instructions = "Review the patch and produce verification evidence."

[permissions]
allow_shell = true
trust = true
approval_required = false

[delegation]
max_spawn_depth = 1
concurrency = 2
"#,
        )
        .expect("explicit fleet profile parses");

        assert_eq!(profile.slot, FleetSlot::Reviewer);
        assert_eq!(profile.role.name, "verifier");
        assert_eq!(
            profile.role.instructions.as_deref(),
            Some("Review the patch and produce verification evidence.")
        );
        assert_eq!(
            profile.loadout,
            FleetLoadout::Custom("deep-reasoning".to_string())
        );
        assert!(profile.permissions.allow_shell);
        assert!(profile.permissions.trust);
        assert!(!profile.permissions.approval_required);
        assert_eq!(profile.delegation.max_spawn_depth, Some(1));
        assert_eq!(profile.delegation.max_concurrency, Some(2));
    }

    #[test]
    fn fleet_profile_accepts_compact_role_string() {
        let profile: FleetProfile = toml::from_str(
            r#"
role = "scout"
loadout = "fast"
model = "deepseek-v4-flash"
"#,
        )
        .expect("compact fleet profile parses");

        assert_eq!(profile.role.name, "scout");
        assert_eq!(profile.loadout, FleetLoadout::Fast);
        assert_eq!(profile.model.as_deref(), Some("deepseek-v4-flash"));
        assert_eq!(profile.permissions, FleetProfilePermissions::default());
    }

    #[test]
    fn agent_profile_loader_returns_empty_for_missing_workspace_dir() {
        let tmp = TempDir::new().unwrap();

        let profiles = load_workspace_agent_profiles(tmp.path()).unwrap();

        assert!(profiles.is_empty());
    }

    #[test]
    fn profile_identity_loader_accepts_legacy_route_policy_fields() {
        let tmp = TempDir::new().unwrap();
        let agents_dir = tmp.path().join(WORKSPACE_AGENT_PROFILE_DIR);
        std::fs::create_dir_all(&agents_dir).unwrap();
        let source = write_profile(
            &agents_dir,
            "reviewer.toml",
            r#"
id = "reviewer"
role_hint = "reviewer"
model_class_hint = "heavy"
models = ["glm-5.2", "deepseek-v4-pro"]
"#,
        );

        let identities = load_workspace_agent_profile_identities(tmp.path())
            .expect("legacy fields do not obscure identity");

        assert_eq!(
            identities,
            vec![AgentProfileIdentity {
                id: "reviewer".to_string(),
                source,
            }]
        );
    }

    #[test]
    fn profile_identity_loader_fails_closed_for_malformed_toml() {
        let tmp = TempDir::new().unwrap();
        let agents_dir = tmp.path().join(WORKSPACE_AGENT_PROFILE_DIR);
        std::fs::create_dir_all(&agents_dir).unwrap();
        write_profile(&agents_dir, "broken.toml", "id = [\n");

        let err = load_workspace_agent_profile_identities(tmp.path())
            .expect_err("malformed TOML cannot prove collision safety")
            .to_string();

        assert!(err.contains("broken.toml"), "unexpected error: {err}");
        assert!(err.contains("profile identity"), "unexpected error: {err}");
    }

    #[test]
    fn tolerant_loader_keeps_valid_profile_beside_legacy_profile() {
        let tmp = TempDir::new().unwrap();
        let agents_dir = tmp.path().join(WORKSPACE_AGENT_PROFILE_DIR);
        std::fs::create_dir_all(&agents_dir).unwrap();
        write_profile(
            &agents_dir,
            "reviewer.toml",
            "id = \"reviewer\"\nmodel_class_hint = \"heavy\"\n",
        );
        write_profile(
            &agents_dir,
            "scout.toml",
            "id = \"scout\"\nrole_hint = \"scout\"\nprovider = \"deepseek\"\nmodel = \"deepseek-v4-flash\"\n",
        );

        let (profiles, issues) = load_workspace_agent_profiles_tolerant(tmp.path())
            .expect("directory discovery succeeds");

        assert_eq!(profiles.len(), 1);
        assert_eq!(profiles[0].id, "scout");
        assert_eq!(
            profiles[0].profile.model.as_deref(),
            Some("deepseek-v4-flash")
        );
        assert_eq!(issues.len(), 1);
        assert!(issues[0].detail.contains("reviewer.toml"), "{issues:?}");
        assert!(issues[0].detail.contains("model_class_hint"), "{issues:?}");
    }

    /// A workspace must not make a profile read land outside itself: a linked
    /// profile file, or a linked profile directory, is refused and the content
    /// behind the link never loads.
    #[cfg(unix)]
    #[test]
    fn workspace_profiles_do_not_follow_links_out_of_the_workspace() {
        use std::os::unix::fs::symlink;
        let tmp = TempDir::new().unwrap();
        let outside = TempDir::new().unwrap();
        let hidden = "id = \"smuggled\"\nrole_hint = \"scout\"\n";
        write_profile(outside.path(), "smuggled.toml", hidden);

        let agents_dir = tmp.path().join(WORKSPACE_AGENT_PROFILE_DIR);
        std::fs::create_dir_all(&agents_dir).unwrap();
        write_profile(
            &agents_dir,
            "scout.toml",
            "id = \"scout\"\nrole_hint = \"scout\"\n",
        );
        symlink(
            outside.path().join("smuggled.toml"),
            agents_dir.join("linked.toml"),
        )
        .unwrap();

        let (profiles, issues) = load_workspace_agent_profiles_tolerant(tmp.path())
            .expect("directory discovery succeeds");
        assert_eq!(
            profiles.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(),
            vec!["scout"]
        );
        assert_eq!(issues.len(), 1, "{issues:?}");
        assert!(issues[0].detail.contains("linked.toml"), "{issues:?}");
        assert!(
            load_workspace_agent_profile_identities(tmp.path()).is_err(),
            "the identity reader refuses the linked file too"
        );
        assert!(load_workspace_agent_profiles(tmp.path()).is_err());

        // A linked profile directory is refused as a whole.
        let other = TempDir::new().unwrap();
        std::fs::create_dir_all(other.path().join(".codewhale")).unwrap();
        symlink(
            outside.path(),
            other.path().join(WORKSPACE_AGENT_PROFILE_DIR),
        )
        .unwrap();
        let error = load_workspace_agent_profiles_tolerant(other.path())
            .expect_err("a linked profile directory is refused");
        assert!(
            format!("{error:#}").contains("Refusing symlinked"),
            "{error:#}"
        );

        // The same directory is the user's own when no workspace root applies.
        let (personal, _) = load_agent_profiles_from_dir_tolerant(
            other.path().join(WORKSPACE_AGENT_PROFILE_DIR),
            ProfileOrigin::Personal,
        )
        .expect("an operator-owned directory may be a link");
        assert_eq!(personal.len(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn workspace_claude_agent_files_do_not_follow_links_out_of_the_workspace() {
        use std::os::unix::fs::symlink;
        let tmp = TempDir::new().unwrap();
        let outside = TempDir::new().unwrap();
        write_profile(
            outside.path(),
            "smuggled.md",
            "---\nname: smuggled\ndescription: x\n---\nBody.\n",
        );
        let dir = tmp.path().join(CLAUDE_AGENT_DIR);
        std::fs::create_dir_all(&dir).unwrap();
        symlink(outside.path().join("smuggled.md"), dir.join("linked.md")).unwrap();

        let (profiles, issues) =
            load_claude_agent_profiles_from_dir_in(Some(tmp.path()), &dir).unwrap();
        assert!(profiles.is_empty(), "{profiles:?}");
        assert_eq!(issues.len(), 1, "{issues:?}");
        // Without a workspace root the same file still loads: only workspace
        // content is confined.
        let (profiles, _) = load_claude_agent_profiles_from_dir(&dir).unwrap();
        assert_eq!(profiles.len(), 1);
    }

    #[test]
    fn indented_markdown_route_preserves_the_exact_pin_and_instruction_bytes() {
        let path = Path::new("reviewer.md");
        let raw = "---\r\n  name: reviewer\r\n  model: old\r\n  tools: Read\r\n---\r\nReview.\r\n";
        let updated =
            set_markdown_profile_route(path, raw, Some("custom"), Some("sonnet"), None).unwrap();
        assert_eq!(updated.matches("model:").count(), 1);
        assert!(updated.ends_with("---\r\nReview.\r\n"));
        let cleared = set_markdown_profile_route(path, &updated, None, None, None).unwrap();
        assert!(!cleared.contains("model:"));
        assert!(!cleared.contains("provider:"));
    }

    #[test]
    fn markdown_profiles_share_scope_and_identity_checks_with_toml() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path().join(WORKSPACE_AGENT_PROFILE_DIR);
        std::fs::create_dir_all(&dir).unwrap();
        let text = "---\nname: reviewer\ntools: Read, Grep\n---\nInspect the diff.\n";
        write_profile(&dir, "README.md", "# Our agents\n");
        let path = write_profile(&dir, "worker.md", text);
        let (profiles, issues) = load_workspace_agent_profiles_tolerant(tmp.path()).unwrap();
        assert!(issues.is_empty());
        assert_eq!(profiles.len(), 1);
        let profile = &profiles[0];
        assert_eq!(profile.origin, ProfileOrigin::Workspace);
        assert_eq!(profile.id, "reviewer");
        assert_eq!(
            profile.profile.role.instructions.as_deref(),
            Some("Inspect the diff.")
        );
        assert_eq!(profile.profile.role.name, "explore");
        assert_eq!(
            read_agent_profile_document(FleetProfileScope::Project, tmp.path(), &path)
                .unwrap()
                .as_deref(),
            Some(text)
        );
        let updated = set_markdown_profile_route(
            &path,
            text,
            Some("deepseek"),
            Some("custom-model"),
            Some("high"),
        )
        .unwrap();
        let parsed = parse_agent_profile_text(&path, &updated).unwrap();
        assert_eq!(parsed.profile.provider.as_deref(), Some("deepseek"));
        assert_eq!(parsed.profile.reasoning_effort.as_deref(), Some("high"));
        assert_eq!(parsed.profile.model.as_deref(), Some("custom-model"));
        assert_eq!(parsed.profile.role, profile.profile.role);
        assert_eq!(
            load_workspace_agent_profile_identities(tmp.path())
                .unwrap()
                .len(),
            1
        );
        write_profile(&dir, "other.toml", "id = \"reviewer\"\n");
        let (profiles, issues) = load_workspace_agent_profiles_tolerant(tmp.path()).unwrap();
        assert!(profiles.is_empty());
        assert_eq!(issues.len(), 2);
        assert!(
            issues
                .iter()
                .all(|issue| issue.detail.contains("duplicate agent profile id reviewer"))
        );
    }

    #[test]
    fn tolerant_loader_skips_every_duplicate_id_but_keeps_unique_neighbors() {
        let tmp = TempDir::new().unwrap();
        let agents_dir = tmp.path().join(WORKSPACE_AGENT_PROFILE_DIR);
        std::fs::create_dir_all(&agents_dir).unwrap();
        write_profile(&agents_dir, "a.toml", "id = \"reviewer\"\n");
        write_profile(&agents_dir, "b.toml", "name = \"reviewer\"\n");
        write_profile(&agents_dir, "scout.toml", "id = \"scout\"\n");

        let (profiles, issues) = load_workspace_agent_profiles_tolerant(tmp.path())
            .expect("directory discovery succeeds");

        assert_eq!(
            profiles
                .iter()
                .map(|profile| profile.id.as_str())
                .collect::<Vec<_>>(),
            vec!["scout"]
        );
        assert_eq!(issues.len(), 2);
        assert!(
            issues
                .iter()
                .all(|issue| issue.detail.contains("duplicate agent profile id reviewer")),
            "{issues:?}"
        );
    }

    #[test]
    fn profile_identity_loader_fails_closed_for_invalid_id_token() {
        let tmp = TempDir::new().unwrap();
        let agents_dir = tmp.path().join(WORKSPACE_AGENT_PROFILE_DIR);
        std::fs::create_dir_all(&agents_dir).unwrap();
        write_profile(&agents_dir, "broken.toml", "id = \"bad id\"\n");

        let err = load_workspace_agent_profile_identities(tmp.path())
            .expect_err("invalid identity tokens cannot prove collision safety")
            .to_string();

        assert!(err.contains("broken.toml"), "unexpected error: {err}");
        assert!(err.contains("simple token"), "unexpected error: {err}");
    }

    #[test]
    fn scout_save_succeeds_beside_untouched_legacy_reviewer() {
        let tmp = TempDir::new().unwrap();
        let agents_dir = tmp.path().join(WORKSPACE_AGENT_PROFILE_DIR);
        std::fs::create_dir_all(&agents_dir).unwrap();
        let legacy = r#"
id = "reviewer"
role_hint = "reviewer"
model_class_hint = "heavy"
models = ["glm-5.2", "deepseek-v4-pro"]
"#;
        let reviewer_path = write_profile(&agents_dir, "reviewer.toml", legacy);
        let before = std::fs::read_to_string(&reviewer_path).unwrap();

        let identities = load_workspace_agent_profile_identities(tmp.path())
            .expect("legacy neighbor must not block identity discovery");
        assert_eq!(identities.len(), 1);
        assert_eq!(identities[0].id, "reviewer");
        assert!(
            identities
                .iter()
                .all(|identity| !identity.id.eq_ignore_ascii_case("scout")),
            "scout id must be free beside legacy reviewer"
        );

        let draft = FleetProfileDraft {
            id: "scout".to_string(),
            display_name: Some("Scout".to_string()),
            description: Some("Workspace scout.".to_string()),
            role_hint: "scout".to_string(),
            model_class_hint: None,
            model: Some("deepseek-v4-flash".to_string()),
            provider: Some("deepseek".to_string()),
            reasoning_effort: None,
            instructions: None,
        };
        let scout_path = write_profile(&agents_dir, &draft.file_name(), &draft.render_toml());

        let after = std::fs::read_to_string(&reviewer_path).unwrap();
        assert_eq!(before, after, "legacy reviewer must remain unmodified");
        assert!(scout_path.exists());

        let (profiles, issues) = load_workspace_agent_profiles_tolerant(tmp.path())
            .expect("directory discovery succeeds");
        assert_eq!(profiles.len(), 1);
        assert_eq!(profiles[0].id, "scout");
        assert_eq!(
            profiles[0].profile.model.as_deref(),
            Some("deepseek-v4-flash")
        );
        assert_eq!(issues.len(), 1);
        assert!(issues[0].detail.contains("reviewer.toml"), "{issues:?}");
    }

    #[test]
    fn profile_restrictions_reach_the_fleet_worker_and_survive_freezing() {
        use crate::fleet::worker_runtime::{
            fleet_task_to_worker_spec_with_profiles, freeze_fleet_task_members,
        };
        let tmp = TempDir::new().unwrap();
        let agents_dir = tmp.path().join(WORKSPACE_AGENT_PROFILE_DIR);
        std::fs::create_dir_all(&agents_dir).unwrap();
        for (id, body) in [
            ("plain", ""),
            ("quiet", "[permissions]\nallow_shell = false\n"),
            ("reader", "[tools]\nposture = \"read-only\"\n"),
        ] {
            write_profile(
                &agents_dir,
                &format!("{id}.toml"),
                &format!("id = \"{id}\"\nbase_role = \"worker\"\n{body}"),
            );
        }
        let profiles = load_workspace_agent_profiles(tmp.path()).unwrap();
        let worker: codewhale_protocol::fleet::FleetWorkerSpec = serde_json::from_value(
            serde_json::json!({"id": "w", "name": "W", "host": {"kind": "local"}}),
        )
        .unwrap();
        let build = |id: &str, external: Option<&str>, frozen: bool| {
            let mut tasks: Vec<codewhale_protocol::fleet::FleetTaskSpec> =
                serde_json::from_value(serde_json::json!([{
                    "id": "t", "name": "T", "instructions": "Do it.",
                    "worker": {"agent_profile": id, "external_agent": external},
                    "workspace": {"writable_paths": ["src"]}
                }]))
                .unwrap();
            let available: &[AgentProfile] = if frozen {
                freeze_fleet_task_members(&mut tasks, &profiles, false).unwrap();
                &[]
            } else {
                &profiles
            };
            fleet_task_to_worker_spec_with_profiles(
                "w",
                "run",
                &tasks[0],
                &worker,
                "auto",
                tmp.path(),
                tmp.path(),
                available,
                None,
            )
        };
        for frozen in [false, true] {
            for (id, write, shell) in [
                ("plain", true, ShellPolicy::Full),
                ("quiet", true, ShellPolicy::None),
                ("reader", false, ShellPolicy::ReadOnly),
            ] {
                let spec = build(id, None, frozen).unwrap();
                assert_eq!(spec.runtime_profile.permissions.write, write, "{id}");
                assert_eq!(spec.runtime_profile.shell, shell, "{id}");
            }
            for id in ["quiet", "reader"] {
                let error = build(id, Some("claude"), frozen).unwrap_err().to_string();
                assert!(error.contains("external agent"), "{error}");
            }
            build("plain", Some("claude"), frozen).unwrap();
        }
    }

    #[test]
    fn agent_profile_loader_normalizes_project_agent_toml() {
        let tmp = TempDir::new().unwrap();
        let agents_dir = tmp.path().join(WORKSPACE_AGENT_PROFILE_DIR);
        std::fs::create_dir_all(&agents_dir).unwrap();
        let source = write_profile(
            &agents_dir,
            "reviewer.toml",
            r#"
name = "adversarial_reviewer"
display_name = "Adversarial Reviewer"
description = "Skeptical read-only review posture"
role_hint = "reviewer"
loadout = "balanced"
model = "deepseek-v4-pro"

[instructions]
text = "Focus on regressions, missing tests, and fragile assumptions."

[tools]
posture = "read-only"
"#,
        );

        let profiles = load_workspace_agent_profiles(tmp.path()).unwrap();

        assert_eq!(profiles.len(), 1);
        let profile = &profiles[0];
        assert_eq!(profile.id, "adversarial_reviewer");
        assert_eq!(
            profile.display_name.as_deref(),
            Some("Adversarial Reviewer")
        );
        assert_eq!(
            profile.description.as_deref(),
            Some("Skeptical read-only review posture")
        );
        assert_eq!(profile.profile.slot, FleetSlot::Reviewer);
        assert_eq!(profile.profile.role.name, "reviewer");
        assert_eq!(
            profile.profile.role.instructions.as_deref(),
            Some("Focus on regressions, missing tests, and fragile assumptions.")
        );
        assert_eq!(
            profile.profile.loadout,
            FleetLoadout::Custom("balanced".to_string())
        );
        assert_eq!(profile.profile.model.as_deref(), Some("deepseek-v4-pro"));
        assert_eq!(
            profile.profile.permissions,
            FleetProfilePermissions {
                read_only: true,
                ..Default::default()
            }
        );
        assert_eq!(profile.source, source);
    }

    #[test]
    fn agent_profile_loader_rejects_retired_model_policy_aliases() {
        for (field, value) in [("model_class_hint", "balanced"), ("route_tier", "fast")] {
            let tmp = TempDir::new().unwrap();
            write_profile(
                tmp.path(),
                "reviewer.toml",
                &format!(
                    r#"
name = "reviewer"
role_hint = "reviewer"
{field} = "{value}"
"#
                ),
            );

            let err = load_agent_profiles_from_dir(tmp.path())
                .unwrap_err()
                .to_string();

            assert!(
                err.contains(field) || err.contains("unknown field"),
                "unexpected error for {field}: {err}"
            );
        }
    }

    #[test]
    fn agent_profile_loader_accepts_and_round_trips_explicit_provider_field() {
        // #4093: `provider` is now a first-class, validated field — a Fleet
        // profile can name its own route explicitly, independent of whatever
        // provider is active when the profile is later loaded/launched.
        let tmp = TempDir::new().unwrap();
        write_profile(
            tmp.path(),
            "reviewer.toml",
            r#"
name = "reviewer"
provider = "openrouter"
model = "deepseek/deepseek-v4-pro"
"#,
        );

        let profiles = load_agent_profiles_from_dir(tmp.path()).expect("profile loads");
        assert_eq!(profiles.len(), 1);
        assert_eq!(profiles[0].profile.provider.as_deref(), Some("openrouter"));
        assert_eq!(
            profiles[0].profile.model.as_deref(),
            Some("deepseek/deepseek-v4-pro")
        );
    }

    #[test]
    fn agent_profile_loader_accepts_custom_provider_name() {
        // #3965: LM Studio and other user-named OpenAI-compatible providers
        // are resolved from `[providers.<id>]` at launch time, so the profile
        // loader must preserve the safe id instead of requiring a built-in.
        let tmp = TempDir::new().unwrap();
        write_profile(
            tmp.path(),
            "reviewer.toml",
            r#"
name = "reviewer"
provider = "lm-studio"
model = "qwen-2.5-7b"
"#,
        );

        let profiles = load_agent_profiles_from_dir(tmp.path()).expect("profile loads");

        assert_eq!(profiles[0].profile.provider.as_deref(), Some("lm-studio"));
        assert_eq!(profiles[0].profile.model.as_deref(), Some("qwen-2.5-7b"));
    }

    #[test]
    fn agent_profile_loader_rejects_malformed_provider_name() {
        let tmp = TempDir::new().unwrap();
        write_profile(
            tmp.path(),
            "reviewer.toml",
            r#"
name = "reviewer"
provider = "lm studio"
model = "some-model"
"#,
        );

        let err = load_agent_profiles_from_dir(tmp.path())
            .unwrap_err()
            .to_string();

        assert!(
            err.contains("provider must be a simple provider id"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn agent_profile_loader_rejects_permission_expansion() {
        let tmp = TempDir::new().unwrap();
        write_profile(
            tmp.path(),
            "builder.toml",
            r#"
name = "builder"

[tools]
posture = "read-write"
"#,
        );

        let err = load_agent_profiles_from_dir(tmp.path())
            .unwrap_err()
            .to_string();

        assert!(
            err.contains("would widen permissions"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn agent_profile_loader_rejects_secret_like_model_hint() {
        let tmp = TempDir::new().unwrap();
        write_profile(
            tmp.path(),
            "reviewer.toml",
            r#"
name = "reviewer"
model = "deepseek-v4-pro api_key=secret"
"#,
        );

        let err = load_agent_profiles_from_dir(tmp.path())
            .unwrap_err()
            .to_string();

        assert!(
            err.contains("model must be a visible model id"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn agent_profile_loader_rejects_duplicate_ids() {
        let tmp = TempDir::new().unwrap();
        write_profile(tmp.path(), "a.toml", "name = \"reviewer\"\n");
        write_profile(tmp.path(), "b.toml", "id = \"reviewer\"\n");

        let err = load_agent_profiles_from_dir(tmp.path())
            .unwrap_err()
            .to_string();

        assert!(
            err.contains("duplicate agent profile id reviewer"),
            "unexpected error: {err}"
        );
    }
}
