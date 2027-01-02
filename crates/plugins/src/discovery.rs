use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use sha2::{Digest, Sha256};

use super::agent_plugin::resolve_manifest_path;
use super::import::{Folder, ImportNote, ImportNoteKind, fill_staged_text, mentions_folder};
use super::manifest::{PluginManifest, ValidatedManifest, bundle_file_digest};
use super::registry::PluginRegistry;
use super::types::{
    LoadedPlugin, PluginDiagnostic, PluginOrigin, PluginScope, PluginSkillSnapshot,
    PluginTrustStatus,
};
use codewhale_config::PluginId;
use codewhale_util::path_identity::metadata_is_link_or_reparse;

pub const MAX_SKILLS_PER_OWNER: usize = 128;
pub const MAX_BYTES_PER_OWNER: usize = 4 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct DiscoveryConfig {
    pub workspace: PathBuf,
    pub user_plugins_dir: PathBuf,
    pub workspace_plugins_dir: PathBuf,
    pub builtin_plugin_dirs: Vec<PathBuf>,
    pub state_path: PathBuf,
}

/// Cheap on-disk catalog fingerprint: plugin-bundle directories plus the
/// content of the plugin state file.
///
/// Used to apply or nudge a reload when a bundle appears, disappears, or is
/// rewritten, or when another process installs, enables or disables a plugin.
/// The state file is compared by content digest, never by mtime, so a rewrite
/// with identical bytes is not a change and a same-second rewrite is.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PluginCatalogStamp {
    entries: BTreeMap<PathBuf, Option<SystemTime>>,
    state: Option<[u8; 32]>,
}

const MAX_STAMPED_FILE_BYTES: u64 = 8 * 1024 * 1024;

/// SHA-256 of a small file's bytes, or `None` when it is absent, unreadable or
/// larger than the stamp bound.
#[must_use]
pub fn file_content_digest(path: &Path) -> Option<[u8; 32]> {
    use std::io::Read;
    let file = fs::File::open(path).ok()?;
    let mut bytes = Vec::new();
    file.take(MAX_STAMPED_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > MAX_STAMPED_FILE_BYTES {
        return None;
    }
    Some(Sha256::digest(&bytes).into())
}

impl PluginCatalogStamp {
    #[must_use]
    pub fn capture(roots: impl IntoIterator<Item = PathBuf>, state_path: &Path) -> Self {
        let mut entries = BTreeMap::new();
        for root in roots {
            let Ok(read) = fs::read_dir(&root) else {
                continue;
            };
            for entry in read.flatten() {
                let path = entry.path();
                let Ok(metadata) = fs::symlink_metadata(&path) else {
                    continue;
                };
                if metadata_is_link_or_reparse(&metadata) || !metadata.is_dir() {
                    continue;
                }
                entries.insert(path, metadata.modified().ok());
            }
        }
        Self {
            entries,
            state: file_content_digest(state_path),
        }
    }

    pub fn refresh_state(&mut self, state_path: &Path) {
        self.state = file_content_digest(state_path);
    }
}

#[must_use]
pub fn default_user_plugins_dir() -> PathBuf {
    codewhale_config::codewhale_home()
        .map(|path| path.join("plugins"))
        .unwrap_or_else(|error| {
            // Never fall back to a shared, predictable temporary directory:
            // that would turn a home-resolution failure into ambient plugin
            // discovery. A fresh nonexistent sentinel keeps startup read-only
            // and fail-closed on every supported platform.
            tracing::warn!(
                target: "plugins",
                %error,
                "Codewhale home could not be resolved; user plugin discovery is disabled"
            );
            std::env::temp_dir()
                .join(format!(
                    ".codewhale-home-unavailable-{}",
                    uuid::Uuid::new_v4().simple()
                ))
                .join("plugins")
        })
}

#[must_use]
pub fn default_workspace_plugins_dir(workspace: &Path) -> PathBuf {
    workspace.join(".codewhale").join("plugins")
}

#[cfg(any(test, feature = "test-support"))]
#[must_use]
pub fn discover_with_config(config: &DiscoveryConfig) -> PluginRegistry {
    let context = super::context::PluginDiscoveryContext::from_config_and_environment(
        config,
        super::context::HostEnvironment::capture(),
    );
    discover_with_context(config, context)
}

#[must_use]
pub fn discover_with_context(
    config: &DiscoveryConfig,
    context: std::sync::Arc<super::context::PluginDiscoveryContext>,
) -> PluginRegistry {
    let mut diagnostics = Vec::new();
    let mut candidates = Vec::new();

    for root in &config.builtin_plugin_dirs {
        scan_root(
            root,
            PluginScope::Builtin,
            PluginOrigin::Builtin,
            &mut candidates,
            &mut diagnostics,
        );
    }
    scan_root(
        &config.user_plugins_dir,
        PluginScope::User,
        PluginOrigin::CodeWhaleHome,
        &mut candidates,
        &mut diagnostics,
    );
    scan_root(
        &config.workspace_plugins_dir,
        PluginScope::Workspace,
        PluginOrigin::Workspace,
        &mut candidates,
        &mut diagnostics,
    );

    candidates.sort_by(|left, right| {
        left.scope
            .cmp(&right.scope)
            .then_with(|| left.name().cmp(right.name()))
            .then_with(|| left.canonical_root.cmp(&right.canonical_root))
    });

    let mut seen_roots = HashSet::new();
    let mut seen_names = BTreeSet::new();
    let mut plugins = Vec::new();
    for plugin in candidates {
        if !seen_roots.insert(plugin.canonical_root.clone()) {
            diagnostics.push(PluginDiagnostic::warning(
                "duplicate-root",
                format!(
                    "Ignoring duplicate plugin discovery at {}",
                    plugin.canonical_root.display()
                ),
                Some(plugin.canonical_root.clone()),
            ));
            continue;
        }
        if !seen_names.insert(plugin.name().to_string()) {
            diagnostics.push(PluginDiagnostic::warning(
                "name-conflict",
                format!(
                    "Plugin `{}` at {} is shadowed by the higher-precedence bundle with the same name",
                    plugin.name(),
                    plugin.canonical_root.display()
                ),
                Some(plugin.canonical_root.clone()),
            ));
            continue;
        }
        plugins.push(plugin);
    }

    PluginRegistry::from_discovery(
        plugins,
        diagnostics,
        config.state_path.clone(),
        config.workspace.clone(),
        Some(context),
    )
}

// These exact operation-name shapes are reserved by stage::fresh_staging_dir
// and place::finalize_install. Do not hide human paths such as demo.bak or
// .staging-not-a-uuid, which can legitimately contain reviewed bundles.
fn is_internal_publication_directory(name: &std::ffi::OsStr) -> bool {
    let Some(name) = name.to_str() else {
        return false;
    };
    name.strip_prefix(".staging-").is_some_and(|suffix| {
        suffix.len() == 32
            && suffix
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    }) || name.strip_prefix(".plugin-backup-").is_some_and(|suffix| {
        suffix.len() == 16 && suffix.bytes().all(|byte| byte.is_ascii_alphanumeric())
    })
}

fn scan_root(
    root: &Path,
    scope: PluginScope,
    origin: PluginOrigin,
    plugins: &mut Vec<LoadedPlugin>,
    diagnostics: &mut Vec<PluginDiagnostic>,
) {
    let Ok(metadata) = fs::symlink_metadata(root) else {
        return;
    };
    if metadata_is_link_or_reparse(&metadata) {
        diagnostics.push(PluginDiagnostic::error(
            "root-symlink",
            format!(
                "Plugin discovery root may not be a symbolic link or reparse point: {}",
                root.display()
            ),
            Some(root.to_path_buf()),
        ));
        return;
    }
    if !metadata.is_dir() {
        diagnostics.push(PluginDiagnostic::error(
            "root-not-directory",
            format!(
                "Plugin discovery root is not a directory: {}",
                root.display()
            ),
            Some(root.to_path_buf()),
        ));
        return;
    }
    let canonical_discovery_root = match root.canonicalize() {
        Ok(root) => root,
        Err(error) => {
            diagnostics.push(PluginDiagnostic::error(
                "root-canonicalize-failed",
                format!(
                    "Failed to canonicalize plugin root {}: {error}",
                    root.display()
                ),
                Some(root.to_path_buf()),
            ));
            return;
        }
    };

    let mut entries = match fs::read_dir(root) {
        Ok(entries) => match entries.collect::<Result<Vec<_>, _>>() {
            Ok(entries) => entries,
            Err(error) => {
                diagnostics.push(PluginDiagnostic::error(
                    "root-read-failed",
                    format!("Failed to read plugin root {}: {error}", root.display()),
                    Some(root.to_path_buf()),
                ));
                return;
            }
        },
        Err(error) => {
            diagnostics.push(PluginDiagnostic::error(
                "root-read-failed",
                format!("Failed to read plugin root {}: {error}", root.display()),
                Some(root.to_path_buf()),
            ));
            return;
        }
    };
    entries.sort_by_key(fs::DirEntry::file_name);

    for entry in entries {
        if is_internal_publication_directory(&entry.file_name()) {
            continue;
        }
        let plugin_root = entry.path();
        let Ok(metadata) = fs::symlink_metadata(&plugin_root) else {
            continue;
        };
        if metadata_is_link_or_reparse(&metadata) {
            diagnostics.push(PluginDiagnostic::error(
                "bundle-symlink",
                format!(
                    "Plugin bundle directory may not be a symbolic link or reparse point: {}",
                    plugin_root.display()
                ),
                Some(plugin_root),
            ));
            continue;
        }
        if !metadata.is_dir() {
            continue;
        }
        // Agent Plugins v1.0.0 `plugin.json` is preferred; a legacy
        // `plugin.toml` in the same bundle stays readable.
        let Some(manifest_path) = resolve_manifest_path(&plugin_root) else {
            continue;
        };
        match load_plugin(&manifest_path, &canonical_discovery_root, scope, origin) {
            Ok(plugin) => plugins.push(plugin),
            Err(error) => diagnostics.push(PluginDiagnostic::error(
                "manifest-invalid",
                error,
                Some(manifest_path),
            )),
        }
    }
}

fn load_plugin(
    manifest_path: &Path,
    canonical_discovery_root: &Path,
    scope: PluginScope,
    origin: PluginOrigin,
) -> Result<LoadedPlugin, String> {
    let validated = PluginManifest::validate_from_path(manifest_path)?;
    if validated.canonical_root.parent() != Some(canonical_discovery_root) {
        return Err(format!(
            "plugin bundle resolved outside its Codewhale-owned discovery root: {}",
            validated.canonical_root.display()
        ));
    }
    let id = plugin_id(
        scope,
        &validated.manifest.plugin.name,
        &validated.canonical_root,
    );
    let mut diagnostics = validated
        .warnings
        .iter()
        .map(|warning| {
            PluginDiagnostic::warning(
                "manifest-legacy",
                warning.clone(),
                Some(manifest_path.to_path_buf()),
            )
        })
        .collect::<Vec<_>>();

    let (skill_snapshots, skill_notes) = parse_skill_snapshots(&validated)?;
    let import_notes = validated
        .import_notes
        .iter()
        .cloned()
        .chain(skill_notes)
        .collect::<Vec<_>>();
    diagnostics.extend(import_notes.iter().map(|note| {
        PluginDiagnostic::warning(
            note.code(),
            note.message(),
            Some(manifest_path.to_path_buf()),
        )
    }));

    let unsupported = validated.inventory.unsupported_labels();
    if !unsupported.is_empty() {
        diagnostics.push(PluginDiagnostic::warning(
            "component-inactive",
            format!(
                "compatibility {}; inactive components remain inventoried but are not activated: {}",
                validated.inventory.compatibility().as_str(),
                unsupported.join(", ")
            ),
            Some(manifest_path.to_path_buf()),
        ));
    }
    // Under the extension-host policy a `native` entry is executable host
    // code. Report invalid entries during validation and review, before
    // activation refuses the bundle because it has an error diagnostic.
    if super::activation::PluginActivationPolicy::current()
        .is_supported(super::activation::PluginActivationCapability::Native)
    {
        for entry in &validated.components.native {
            // Every regular bundle file is hashed; a directory is not.
            let is_regular_file = entry
                .strip_prefix(&validated.canonical_root)
                .is_ok_and(|relative| validated.file_hashes.contains_key(relative));
            if let Some(problem) = super::runtime::native_entry_problem(entry, is_regular_file) {
                diagnostics.push(PluginDiagnostic::error(
                    "native-entry-invalid",
                    format!("native entry {}: {problem}", entry.display()),
                    Some(entry.clone()),
                ));
            }
        }
    }

    // Skill parsing happens after hashing. Revalidate once so a concurrent
    // bundle edit cannot pair a reviewed hash with different in-memory Skill
    // instructions or MCP configuration. Active Skill bodies are replaced by
    // snapshots parsed from the Codewhale-owned staged tree in `apply_state`.
    let refreshed = PluginManifest::validate_from_path(manifest_path)?;
    if refreshed.content_hash != validated.content_hash
        || refreshed.capability_hash != validated.capability_hash
    {
        return Err(format!(
            "plugin `{}` changed during discovery; reload and review the stable bundle",
            validated.manifest.plugin.name
        ));
    }
    let validated = refreshed;

    let install_nonce = match read_install_nonce(&validated.canonical_root) {
        Ok(nonce) => nonce,
        Err(error) => {
            diagnostics.push(PluginDiagnostic::warning(
                "install-record-invalid",
                error,
                Some(
                    validated
                        .canonical_root
                        .join(codewhale_skill_install::install::INSTALLED_FROM_MARKER),
                ),
            ));
            None
        }
    };

    Ok(LoadedPlugin {
        id,
        manifest: validated.manifest,
        base_path: validated.canonical_root.clone(),
        canonical_root: validated.canonical_root,
        staged_root: None,
        scope,
        origin,
        enabled: false,
        trust_status: PluginTrustStatus::NeverReviewed,
        applicable: validated.applicable,
        inventory: validated.inventory,
        components: validated.components,
        content_hash: validated.content_hash,
        capability_hash: validated.capability_hash,
        state_generation: 0,
        approved_by: None,
        enabled_by: None,
        host_services: Vec::new(),
        outside_reach: false,
        reviewed_at: None,
        review_history: Vec::new(),
        install_nonce,
        skill_snapshots,
        imported_hooks: validated.imported_hooks,
        reviewed_hooks: validated.reviewed_hooks,
        settings: validated.settings,
        import_notes,
        is_foreign: validated.is_foreign,
        diagnostics,
    })
}

pub(crate) fn read_install_nonce(root: &Path) -> Result<Option<String>, String> {
    use std::io::Read as _;

    let path = root.join(codewhale_skill_install::install::INSTALLED_FROM_MARKER);
    let metadata = match fs::symlink_metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(format!("failed to inspect {}: {error}", path.display()));
        }
    };
    if metadata_is_link_or_reparse(&metadata) || !metadata.file_type().is_file() {
        return Err(format!(
            "{} is not an ordinary regular file",
            path.display()
        ));
    }
    let file = codewhale_util::bundle_file::open_bundle_file(&path)
        .map_err(|error| format!("failed to open {}: {error}", path.display()))?;
    let mut raw = String::new();
    file.take(64 * 1024 + 1)
        .read_to_string(&mut raw)
        .map_err(|error| format!("failed to read {}: {error}", path.display()))?;
    if raw.len() > 64 * 1024 {
        return Err(format!("{} exceeds maximum marker size", path.display()));
    }
    Ok(
        serde_json::from_str::<codewhale_skill_install::install::InstalledFromMarker>(&raw)
            .ok()
            .and_then(|marker| marker.install_nonce().map(str::to_string)),
    )
}

fn parse_skill_snapshots(
    validated: &ValidatedManifest,
) -> Result<(Vec<PluginSkillSnapshot>, Vec<ImportNote>), String> {
    parse_skill_snapshots_for_roots(validated, &validated.components.skills, false)
}

/// One parser for declared and programmable roots. Only the byte inventory
/// that produced the reviewed bundle hash chooses files; discovery never
/// parses a mutable/unreviewed file before its receipt has been checked.
fn parse_skill_snapshots_for_roots(
    validated: &ValidatedManifest,
    roots: &[PathBuf],
    bounded_native: bool,
) -> Result<(Vec<PluginSkillSnapshot>, Vec<ImportNote>), String> {
    let mut notes = Vec::new();
    let mut skill_snapshots = Vec::<PluginSkillSnapshot>::new();
    let mut parsed_paths = BTreeSet::new();
    let mut parsed_files = 0usize;
    let mut parsed_bytes = 0usize;
    for root in roots {
        let root_relative = root
            .strip_prefix(&validated.canonical_root)
            .map_err(|_| "Skill root escaped the reviewed bundle".to_string())?;
        let mut candidates: Vec<_> = validated
            .file_hashes
            .iter()
            .filter(|(path, _)| {
                let Ok(relative) = path.strip_prefix(root_relative) else {
                    return false;
                };
                let components: Vec<_> = relative.components().collect();
                path.file_name().is_some_and(|name| name == "SKILL.md")
                    && components.len().saturating_sub(2)
                        <= codewhale_skill_install::skill_parse::MAX_DISCOVERY_DEPTH
                    && components[..components.len() - 1].iter().all(|component| {
                        !component
                            .as_os_str()
                            .to_str()
                            .is_some_and(|name| name.starts_with('.'))
                    })
            })
            .collect();
        candidates.sort_by(|(a, _), (b, _)| {
            a.components()
                .count()
                .cmp(&b.components().count())
                .then_with(|| a.cmp(b))
        });
        let is_root_skill = |path: &Path| path.parent() == Some(root_relative);
        if !root_relative.as_os_str().is_empty()
            && candidates.iter().any(|(path, _)| !is_root_skill(path))
        {
            candidates.retain(|(path, _)| !is_root_skill(path));
        }
        let mut claimed = BTreeSet::<PathBuf>::new();
        for (relative, expected_hash) in candidates {
            let directory = relative.parent().expect("SKILL.md has a parent");
            if claimed.iter().any(|parent| directory.starts_with(parent)) {
                continue;
            }
            // Even an invalid parent Skill claims its package, so nested
            // examples cannot become independent instructions.
            claimed.insert(directory.to_path_buf());
            if !parsed_paths.insert(relative.clone()) {
                continue;
            }
            if bounded_native && parsed_files >= crate::discovery::MAX_SKILLS_PER_OWNER {
                return Err("skill root exceeds the bounded candidate count".to_string());
            }
            parsed_files += 1;
            let path = validated.canonical_root.join(relative);
            let mut leave_out = |reason: &str| {
                notes.push(ImportNote::new(
                    ImportNoteKind::LeftOut,
                    &format!("skill `{}`", relative.display()),
                    reason,
                ));
            };
            let bytes = match read_skill_bytes(&validated.canonical_root, &path) {
                Ok(bytes) => bytes,
                Err(reason) => {
                    leave_out(&reason);
                    continue;
                }
            };
            parsed_bytes = parsed_bytes.saturating_add(bytes.len());
            if bounded_native && parsed_bytes > crate::discovery::MAX_BYTES_PER_OWNER {
                return Err("skill root exceeds the bounded instruction byte limit".to_string());
            }
            let actual_hash = bundle_file_digest(&bytes);
            if &actual_hash != expected_hash {
                return Err("plugin Skill changed between review hashing and parsing".to_string());
            }
            let Ok(content) = std::str::from_utf8(&bytes) else {
                leave_out("it is not UTF-8 text");
                continue;
            };
            let folder_name = directory
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or(&validated.manifest.plugin.name);
            let (skill, mut warnings) =
                match codewhale_skill_install::skill_parse::parse_packaged_content(
                    &Path::new(folder_name).join("SKILL.md"),
                    content,
                    folder_name,
                ) {
                    Ok(parsed) => parsed,
                    Err(reason) => {
                        leave_out(&reason);
                        continue;
                    }
                };
            if let Some(existing) = skill_snapshots
                .iter()
                .find(|existing| existing.name == skill.name)
            {
                let existing = existing
                    .path
                    .strip_prefix(&validated.canonical_root)
                    .unwrap_or(&existing.path);
                leave_out(&format!(
                    "`{}` already uses its name, `{}`",
                    existing.display(),
                    skill.name
                ));
                continue;
            }
            let receipt_path = directory.join("agents/openai.yaml");
            let mut invocation = skill.invocation;
            let mut dependencies = Default::default();
            if let Some(expected_policy_hash) = validated.file_hashes.get(&receipt_path) {
                let policy_path = validated.canonical_root.join(receipt_path);
                let policy =
                    read_skill_bytes(&validated.canonical_root, &policy_path).and_then(|bytes| {
                        if bundle_file_digest(&bytes) != *expected_policy_hash {
                            return Err("plugin Skill policy changed after review".to_string());
                        }
                        if bytes.len() > 16 * 1024 {
                            return Err("plugin Skill policy exceeds the parse limit".to_string());
                        }
                        let text =
                            std::str::from_utf8(&bytes).map_err(|error| error.to_string())?;
                        codewhale_skill_install::frontmatter::codex_skill_metadata(text)
                    });
                match policy {
                    Ok(metadata) => {
                        if !metadata.allows_implicit_invocation {
                            invocation = invocation.restrict_implicit();
                        }
                        dependencies = metadata.dependencies;
                    }
                    Err(error) => {
                        warnings.push(format!("its agents/openai.yaml was not used: {error}"));
                        invocation = invocation.restrict_implicit();
                    }
                }
            }
            if mentions_folder(&skill.body, Folder::Data) {
                warnings.push(
                    "its text names the plugin's data folder, which Codewhale does not fill in there"
                        .to_string(),
                );
            }
            if !warnings.is_empty() {
                notes.push(ImportNote::new(
                    ImportNoteKind::Notice,
                    &format!("skill `{}`", skill.name),
                    &warnings.join("; "),
                ));
            }
            skill_snapshots.push(PluginSkillSnapshot {
                name: skill.name,
                legacy_activation_name: skill.legacy_activation_name,
                description: skill.description,
                localized_descriptions: skill.localized_descriptions,
                invocation,
                dependencies,
                aliases: skill.aliases,
                argument_hint: skill.argument_hint,
                body: skill.body,
                path,
                source_hash: actual_hash,
            });
        }
    }
    skill_snapshots.sort_by(|left, right| {
        left.name
            .cmp(&right.name)
            .then_with(|| left.path.cmp(&right.path))
    });
    Ok((skill_snapshots, notes))
}

fn read_skill_bytes(root: &Path, path: &Path) -> Result<Vec<u8>, String> {
    use std::io::Read as _;
    let file = codewhale_util::fs_confined::open_read(root, path)
        .map_err(|e| format!("failed to open plugin Skill without following links: {e}"))?;
    let mut bytes = Vec::new();
    file.take(1024 * 1024 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("failed to read plugin Skill: {e}"))?;
    if bytes.len() > 1024 * 1024 {
        return Err("plugin Skill exceeds the one-megabyte parse limit".to_string());
    }
    Ok(bytes)
}

pub fn load_staged_skill_snapshots(
    staged_root: &Path,
    expected_content_hash: &str,
    expected_capability_hash: &str,
) -> Result<Vec<PluginSkillSnapshot>, String> {
    load_staged_skill_snapshots_with_roots(
        staged_root,
        expected_content_hash,
        expected_capability_hash,
        None,
    )
}

pub fn load_staged_skill_root_snapshots(
    authority: &codewhale_config::PluginAuthority,
    relative: &Path,
) -> Result<Vec<PluginSkillSnapshot>, String> {
    let staged_root = super::agent_plugin::plugin_root_for_manifest(&authority.staged_manifest)
        .ok_or_else(|| "reviewed plugin has no staged root".to_string())?;
    let root = staged_root.join(relative);
    codewhale_util::files::reject_linked_path(staged_root, &root).map_err(|e| e.to_string())?;
    if !root.is_dir() {
        return Err("skill root must be a directory inside the reviewed bundle".to_string());
    }
    let snapshots = load_staged_skill_snapshots_with_roots(
        staged_root,
        &authority.content_hash,
        &authority.capability_hash,
        Some(&[root]),
    )?;
    if snapshots.is_empty() {
        return Err("skill root contains no valid reviewed Skills".to_string());
    }
    Ok(snapshots)
}

fn load_staged_skill_snapshots_with_roots(
    staged_root: &Path,
    expected_content_hash: &str,
    expected_capability_hash: &str,
    roots: Option<&[PathBuf]>,
) -> Result<Vec<PluginSkillSnapshot>, String> {
    let finalized = super::registry::verify_finalized_stage_root(staged_root, None)?;
    let staged_manifest = resolve_manifest_path(staged_root)
        .ok_or_else(|| "staged plugin has no plugin.json, .claude-plugin/plugin.json, kimi.plugin.json, or plugin.toml".to_string())?;
    let validated = PluginManifest::validate_from_path(&staged_manifest)?;
    if validated.canonical_root != staged_root
        || validated.content_hash != expected_content_hash
        || validated.capability_hash != expected_capability_hash
    {
        return Err("staged plugin Skill snapshot no longer matches reviewed content".to_string());
    }
    let mut snapshots = match roots {
        Some(roots) => {
            let (snapshots, notes) = parse_skill_snapshots_for_roots(&validated, roots, true)?;
            if let Some(note) = notes.iter().find(|note| note.is_left_out()) {
                return Err(format!(
                    "staged plugin Skill snapshot is invalid: {}",
                    note.message()
                ));
            }
            snapshots
        }
        None => parse_skill_snapshots(&validated)?.0,
    };
    // Parsing is explicitly bound to the first validation's file inventory;
    // a final whole-bundle pass also rejects additions/removals/config drift
    // that occurred during directory traversal.
    let refreshed = PluginManifest::validate_from_path(&staged_manifest)?;
    if refreshed.content_hash != validated.content_hash
        || refreshed.capability_hash != validated.capability_hash
        || refreshed.file_hashes != validated.file_hashes
    {
        return Err("staged plugin changed while its Skill snapshots were parsed".to_string());
    }
    super::registry::verify_finalized_stage_root(staged_root, Some(&finalized))?;
    for skill in &mut snapshots {
        skill.body = fill_staged_text(&skill.body, staged_root, skill.path.parent());
    }
    Ok(snapshots)
}

pub(super) fn plugin_id(scope: PluginScope, name: &str, canonical_root: &Path) -> PluginId {
    PluginId(format!(
        "{}/{}/{name}",
        scope.as_str(),
        plugin_root_hash(scope, canonical_root)
    ))
}

/// The path-derived middle segment of a plugin id. It depends only on the
/// scope and canonical root, never the manifest name, so a persisted record
/// can be matched to a directory on disk even when its manifest no longer parses.
pub(super) fn plugin_root_hash(scope: PluginScope, canonical_root: &Path) -> String {
    let mut hasher = Sha256::new();
    // v2 intentionally invalidates receipts produced by the former lossy
    // Unicode path identity.
    hasher.update(b"codewhale-plugin-id-v2\0");
    hasher.update(scope.as_str().as_bytes());
    hasher.update(b"\0");
    codewhale_util::path_identity::hash_os_path(
        &mut hasher,
        b"canonical-plugin-root",
        canonical_root,
    );
    let digest = hasher.finalize();
    digest[..6]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_plugin(root: &Path, dir: &str, name: &str) -> PathBuf {
        let plugin = root.join(dir);
        fs::create_dir_all(&plugin).unwrap();
        fs::write(
            plugin.join("plugin.toml"),
            format!("schema_version = 1\n[plugin]\nname = {name:?}\nversion = \"1.0.0\"\n"),
        )
        .unwrap();
        plugin
    }

    fn config(tmp: &Path) -> DiscoveryConfig {
        DiscoveryConfig {
            workspace: tmp.join("project"),
            user_plugins_dir: tmp.join("user"),
            workspace_plugins_dir: tmp.join("workspace"),
            builtin_plugin_dirs: vec![tmp.join("builtin")],
            state_path: tmp.join("state.json"),
        }
    }

    #[test]
    fn user_and_workspace_bundles_are_disabled_and_untrusted_by_default() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = config(tmp.path());
        write_plugin(&cfg.user_plugins_dir, "a", "user-plugin");
        write_plugin(&cfg.workspace_plugins_dir, "b", "workspace-plugin");

        let registry = discover_with_config(&cfg);
        assert_eq!(registry.len(), 2);
        assert!(registry.list().iter().all(|plugin| !plugin.enabled));
        assert!(registry.list().iter().all(|plugin| !plugin.trusted()));
        assert!(!cfg.state_path.exists(), "discovery must be read-only");
    }

    #[test]
    fn precedence_is_builtin_then_user_then_workspace() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = config(tmp.path());
        write_plugin(&cfg.builtin_plugin_dirs[0], "z", "same");
        write_plugin(&cfg.user_plugins_dir, "a", "same");
        write_plugin(&cfg.workspace_plugins_dir, "b", "same");

        let registry = discover_with_config(&cfg);
        assert_eq!(registry.len(), 1);
        assert_eq!(registry.get("same").unwrap().scope, PluginScope::Builtin);
        assert_eq!(
            registry
                .diagnostics()
                .iter()
                .filter(|diagnostic| diagnostic.code == "name-conflict")
                .count(),
            2
        );
    }

    #[test]
    fn discovery_is_sorted_and_plugin_ids_are_deterministic() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = config(tmp.path());
        write_plugin(&cfg.user_plugins_dir, "z", "zulu");
        write_plugin(&cfg.user_plugins_dir, "a", "alpha");

        let first = discover_with_config(&cfg);
        let second = discover_with_config(&cfg);
        let names = first
            .list()
            .iter()
            .map(|plugin| plugin.name())
            .collect::<Vec<_>>();
        assert_eq!(names, vec!["alpha", "zulu"]);
        assert_eq!(
            first.get("alpha").unwrap().id,
            second.get("alpha").unwrap().id
        );
    }

    #[cfg(unix)]
    #[test]
    fn plugin_ids_distinguish_lossy_colliding_native_roots() {
        use std::ffi::OsString;
        use std::os::unix::ffi::OsStringExt as _;

        let tmp = tempfile::tempdir().unwrap();
        let left_name = OsString::from_vec(vec![b'p', 0xff]);
        let right_name = OsString::from_vec(vec![b'p', 0xfe]);
        assert_eq!(left_name.to_string_lossy(), right_name.to_string_lossy());
        let left = tmp.path().join(left_name);
        let right = tmp.path().join(right_name);
        assert_ne!(
            plugin_id(PluginScope::User, "same", &left),
            plugin_id(PluginScope::User, "same", &right)
        );
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_discovery_root_fails_closed() {
        use std::os::unix::fs::symlink;

        let tmp = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        write_plugin(outside.path(), "a", "outside");
        let cfg = config(tmp.path());
        symlink(outside.path(), &cfg.workspace_plugins_dir).unwrap();

        let registry = discover_with_config(&cfg);
        assert!(registry.is_empty());
        assert!(
            registry
                .diagnostics()
                .iter()
                .any(|diagnostic| diagnostic.code == "root-symlink")
        );
    }

    #[cfg(windows)]
    fn create_junction(link: &Path, target: &Path) {
        let output = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .output()
            .expect("invoke Windows junction creation");
        assert!(
            output.status.success(),
            "failed to create junction: stdout={} stderr={}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[cfg(windows)]
    #[test]
    fn junction_discovery_root_fails_closed() {
        let tmp = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        write_plugin(outside.path(), "a", "outside");
        let cfg = config(tmp.path());
        create_junction(&cfg.workspace_plugins_dir, outside.path());

        let registry = discover_with_config(&cfg);
        assert!(registry.is_empty());
        assert!(
            registry
                .diagnostics()
                .iter()
                .any(|diagnostic| diagnostic.code == "root-symlink")
        );
    }

    #[cfg(windows)]
    #[test]
    fn junction_bundle_entry_fails_closed() {
        let tmp = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let target = write_plugin(outside.path(), "actual", "outside");
        let cfg = config(tmp.path());
        fs::create_dir_all(&cfg.workspace_plugins_dir).unwrap();
        create_junction(&cfg.workspace_plugins_dir.join("linked"), &target);

        let registry = discover_with_config(&cfg);
        assert!(registry.is_empty());
        assert!(
            registry
                .diagnostics()
                .iter()
                .any(|diagnostic| diagnostic.code == "bundle-symlink")
        );
    }

    #[test]
    fn discovery_ignores_ambient_compatibility_roots() {
        let _lock = codewhale_runtime::test_support::lock_test_env();
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        let workspace = tmp.path().join("workspace");
        let _home = codewhale_runtime::test_support::EnvVarGuard::set("CODEWHALE_HOME", &home);
        write_plugin(
            &workspace.join(".claude/plugins"),
            "ambient",
            "ambient-plugin",
        );
        write_plugin(
            &workspace.join(".cursor/plugins"),
            "ambient",
            "cursor-plugin",
        );

        let discovery = crate::PluginDiscoveryContext::capture_pre_dotenv();
        let registry = discovery.registry_for_workspace(&workspace);
        assert!(registry.get("ambient-plugin").is_none());
        assert!(registry.get("cursor-plugin").is_none());
        // Only what Codewhale itself ships is present: no ambient root loaded.
        assert_eq!(
            registry
                .list()
                .iter()
                .filter(|plugin| plugin.scope != PluginScope::Builtin)
                .count(),
            0
        );
        assert!(!home.join("plugins/state.json").exists());
    }
}

#[cfg(test)]
#[path = "discovery_internal_paths_tests.rs"]
mod internal_publication_tests;
