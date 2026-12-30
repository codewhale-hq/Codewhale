//! One-time migration of legacy `~/.deepseek` state into `~/.codewhale`.
//!
//! Since 0.10.6 Codewhale reads state only from the canonical `.codewhale`
//! location. The first normal startup relocates every top-level entry from the
//! legacy root, preserving existing primary data and retrying incomplete moves
//! on the next launch instead of silently leaving user state behind.

use crate::path_io::normalize_project_workspace;
use crate::state_dirs::{
    codewhale_home, codewhale_home_is_explicit, copy_dir_into_place, ensure_safe_state_subdir,
    legacy_deepseek_home,
};
use anyhow::Context as _;
use anyhow::Result;
use codewhale_paths::{CODEWHALE_APP_DIR, LEGACY_APP_DIR};
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// What one startup migration relocated, copied or left for a later retry.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LegacyHomeMigration {
    pub legacy_root: PathBuf,
    pub primary_root: PathBuf,
    /// Top-level legacy entries moved directly into the primary root.
    pub relocated: Vec<String>,
    /// Top-level legacy entries copied into the primary root because a direct
    /// move was not possible. The legacy copy stays in place.
    pub copied: Vec<String>,
    /// Top-level legacy entries that could not be migrated yet; the next
    /// startup retries them.
    pub deferred: Vec<String>,
    /// Top-level legacy entries kept from replacing existing primary data
    /// (for example `state.db`); the legacy copy stays in place.
    pub kept_primary: Vec<String>,
}

impl LegacyHomeMigration {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.relocated.is_empty() && self.copied.is_empty() && self.deferred.is_empty()
    }

    #[must_use]
    pub fn user_notice(&self) -> String {
        let mut lines = vec![format!(
            "Codewhale migrated legacy state from {} to {}:",
            self.legacy_root.display(),
            self.primary_root.display()
        )];
        if !self.relocated.is_empty() {
            lines.push(format!("  moved: {}", self.relocated.join(", ")));
        }
        if !self.copied.is_empty() {
            lines.push(format!(
                "  copied (legacy copy kept because a direct move was not possible): {}",
                self.copied.join(", ")
            ));
        }
        if !self.deferred.is_empty() {
            lines.push(format!(
                "  could not be moved yet and will be retried next launch: {}",
                self.deferred.join(", ")
            ));
        }
        if !self.kept_primary.is_empty() {
            lines.push(format!(
                "  existing .codewhale data was kept; legacy copies remain under .deepseek: {}",
                self.kept_primary.join(", ")
            ));
        }
        lines.push(
            "Your data was preserved. Use .codewhale as the canonical location from now on; remove the legacy .deepseek tree once everything looks right."
                .to_string(),
        );
        lines.join("\n")
    }
}

/// Migrate every top-level entry of the legacy home into the canonical home
/// once. Returns `None` when an explicit `CODEWHALE_HOME` isolates this process,
/// when there is no legacy root, or when nothing was left to migrate.
pub fn migrate_legacy_home_once() -> Result<Option<LegacyHomeMigration>> {
    if codewhale_home_is_explicit() {
        return Ok(None);
    }
    let primary = codewhale_home()?;
    let Ok(legacy) = legacy_deepseek_home() else {
        return Ok(None);
    };
    migrate_legacy_home_between(&legacy, &primary)
}

/// Startup entry point: migrate legacy state and tell the user what moved.
/// Non-fatal; partial failures keep the primary absent for that entry so the
/// next launch retries without overwriting anything.
pub fn migrate_legacy_home_and_report() -> Option<LegacyHomeMigration> {
    match migrate_legacy_home_once() {
        Ok(Some(migration)) if !migration.is_empty() => {
            eprintln!("{}", migration.user_notice());
            Some(migration)
        }
        Ok(_) => None,
        Err(err) => {
            tracing::warn!(
                target: "config::migration",
                "Legacy .deepseek migration did not complete: {err:#}; it retries on the next launch"
            );
            eprintln!(
                "warning: Codewhale could not finish migrating legacy .deepseek state ({err:#}); it will retry on the next launch."
            );
            None
        }
    }
}

pub(crate) fn migrate_legacy_home_between(
    legacy: &Path,
    primary: &Path,
) -> Result<Option<LegacyHomeMigration>> {
    if legacy.as_os_str().is_empty() || primary.as_os_str().is_empty() {
        return Ok(None);
    }
    if same_path(legacy, primary) {
        return Ok(None);
    }
    let legacy_metadata = match fs::symlink_metadata(legacy) {
        Ok(metadata) => metadata,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => {
            return Err(err).with_context(|| format!("failed to inspect {}", legacy.display()));
        }
    };
    if legacy_metadata.file_type().is_symlink() {
        tracing::warn!(
            target: "config::migration",
            "Leaving linked legacy home {} for manual review",
            legacy.display()
        );
        return Ok(None);
    }
    if !legacy_metadata.is_dir() {
        return Ok(None);
    }

    let mut names: Vec<std::ffi::OsString> = fs::read_dir(legacy)
        .with_context(|| format!("failed to read {}", legacy.display()))?
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.file_name())
        .filter(|name| !is_ignored_entry(name))
        .filter(|name| name != OsStr::new("skills"))
        .collect();
    names.sort();

    let mut migration = LegacyHomeMigration {
        legacy_root: legacy.to_path_buf(),
        primary_root: primary.to_path_buf(),
        ..Default::default()
    };
    for name in names {
        let Some(name_str) = name.to_str().map(ToOwned::to_owned) else {
            tracing::warn!(
                target: "config::migration",
                "Skipping non-Unicode legacy entry {}",
                legacy.join(&name).display()
            );
            continue;
        };
        let source = legacy.join(&name);
        let destination = primary.join(&name);
        match migrate_entry(&source, &destination) {
            Ok(MigrateOutcome::Relocated) => migration.relocated.push(name_str),
            Ok(MigrateOutcome::Copied) => migration.copied.push(name_str),
            Ok(MigrateOutcome::KeptPrimary) => migration.kept_primary.push(name_str),
            Ok(MigrateOutcome::Skipped) => {}
            Err(err) => {
                tracing::warn!(
                    target: "config::migration",
                    "Could not migrate legacy entry {} -> {}: {err:#}; it stays authoritative and relocates on the next launch",
                    source.display(),
                    destination.display()
                );
                migration.deferred.push(name_str);
            }
        }
    }
    if migration.is_empty() {
        return Ok(None);
    }
    if migration.relocated.is_empty() && migration.copied.is_empty() {
        tracing::warn!(
            target: "config::migration",
            "Legacy state migration deferred for {}; nothing was moved",
            legacy.display()
        );
    }
    Ok(Some(migration))
}

fn is_ignored_entry(name: &OsStr) -> bool {
    matches!(name.to_str(), Some(".DS_Store" | "Thumbs.db"))
}

fn same_path(left: &Path, right: &Path) -> bool {
    if left == right {
        return true;
    }
    match (left.canonicalize(), right.canonicalize()) {
        (Ok(left), Ok(right)) => left == right,
        _ => false,
    }
}

enum MigrateOutcome {
    Relocated,
    Copied,
    KeptPrimary,
    Skipped,
}

fn migrate_entry(source: &Path, destination: &Path) -> Result<MigrateOutcome> {
    let source_link = fs::symlink_metadata(source)
        .with_context(|| format!("failed to inspect {}", source.display()))?;
    if source_link.file_type().is_symlink() {
        // Follow a link to a regular file so the primary receives real content
        // (a config loader refuses a linked primary); never transplant a
        // directory link into the primary root.
        let target = match fs::metadata(source) {
            Ok(metadata) if metadata.is_file() => metadata,
            _ => {
                tracing::warn!(
                    target: "config::migration",
                    "Leaving legacy symlink {} for manual review",
                    source.display()
                );
                return Ok(MigrateOutcome::Skipped);
            }
        };
        return migrate_file(source, destination, Some(&target), false);
    }

    if source_link.file_type().is_dir() {
        return migrate_directory(source, destination);
    }
    if source_link.file_type().is_file() {
        return migrate_file(source, destination, Some(&source_link), true);
    }
    tracing::warn!(
        target: "config::migration",
        "Skipping unsupported legacy entry {}",
        source.display()
    );
    Ok(MigrateOutcome::Skipped)
}

fn destination_present(destination: &Path) -> Result<Option<fs::FileType>> {
    match fs::symlink_metadata(destination) {
        Ok(metadata) => Ok(Some(metadata.file_type())),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => {
            Err(err).with_context(|| format!("failed to inspect {}", destination.display()))
        }
    }
}

fn migrate_file(
    source: &Path,
    destination: &Path,
    source_metadata: Option<&fs::Metadata>,
    direct_move: bool,
) -> Result<MigrateOutcome> {
    if let Some(kind) = destination_present(destination)? {
        if kind.is_symlink() {
            tracing::warn!(
                target: "config::migration",
                "Refusing to migrate over symlink {}",
                destination.display()
            );
        }
        return Ok(MigrateOutcome::KeptPrimary);
    }
    create_parent(destination)?;
    if direct_move {
        match fs::rename(source, destination) {
            Ok(()) => return Ok(MigrateOutcome::Relocated),
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                return Ok(MigrateOutcome::Skipped);
            }
            Err(err) => {
                tracing::debug!(
                    target: "config::migration",
                    "Direct rename of {} failed ({err}); copying instead",
                    source.display()
                );
            }
        }
    }
    if copy_file_if_absent(source, destination, source_metadata)? {
        Ok(MigrateOutcome::Copied)
    } else {
        Ok(MigrateOutcome::Skipped)
    }
}

fn migrate_directory(source: &Path, destination: &Path) -> Result<MigrateOutcome> {
    match destination_present(destination)? {
        None => {
            create_parent(destination)?;
            match fs::rename(source, destination) {
                Ok(()) => return Ok(MigrateOutcome::Relocated),
                Err(err) if err.kind() == io::ErrorKind::NotFound => {
                    return Ok(MigrateOutcome::Skipped);
                }
                Err(err) => {
                    tracing::debug!(
                        target: "config::migration",
                        "Direct rename of {} failed ({err}); copying instead",
                        source.display()
                    );
                }
            }
            copy_dir_into_place(source, destination).with_context(|| {
                format!(
                    "failed to copy directory {} -> {}",
                    source.display(),
                    destination.display()
                )
            })?;
            Ok(MigrateOutcome::Copied)
        }
        Some(kind) if kind.is_dir() && !kind.is_symlink() => {
            let copied = merge_missing_dir_entries(source, destination).with_context(|| {
                format!(
                    "failed to merge legacy directory {} into {}",
                    source.display(),
                    destination.display()
                )
            })?;
            if copied > 0 {
                Ok(MigrateOutcome::Copied)
            } else {
                Ok(MigrateOutcome::Skipped)
            }
        }
        Some(_) => {
            tracing::warn!(
                target: "config::migration",
                "Preserving existing {} and leaving legacy directory {} in place",
                destination.display(),
                source.display()
            );
            Ok(MigrateOutcome::KeptPrimary)
        }
    }
}

fn merge_missing_dir_entries(source: &Path, destination: &Path) -> Result<usize> {
    let mut names: Vec<std::ffi::OsString> = fs::read_dir(source)
        .with_context(|| format!("failed to read {}", source.display()))?
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.file_name())
        .filter(|name| !is_ignored_entry(name) && name != OsStr::new("checkpoints"))
        .collect();
    names.sort();
    let mut copied = 0usize;
    for name in names {
        let source_entry = source.join(&name);
        let destination_entry = destination.join(&name);
        let source_kind = match fs::symlink_metadata(&source_entry) {
            Ok(metadata) => metadata.file_type(),
            Err(err) if err.kind() == io::ErrorKind::NotFound => continue,
            Err(err) => {
                return Err(err)
                    .with_context(|| format!("failed to inspect {}", source_entry.display()));
            }
        };
        if source_kind.is_symlink() {
            continue;
        }
        let destination_kind = destination_present(&destination_entry)?;
        match destination_kind {
            None if source_kind.is_file() => {
                if copy_file_if_absent(&source_entry, &destination_entry, None)? {
                    copied += 1;
                }
            }
            None if source_kind.is_dir() => {
                copy_dir_into_place(&source_entry, &destination_entry).with_context(|| {
                    format!(
                        "failed to copy directory {} -> {}",
                        source_entry.display(),
                        destination_entry.display()
                    )
                })?;
                copied += 1;
            }
            Some(kind) if kind.is_dir() && !kind.is_symlink() && source_kind.is_dir() => {
                copied += merge_missing_dir_entries(&source_entry, &destination_entry)?;
            }
            Some(_) | None => {}
        }
    }
    Ok(copied)
}

fn create_parent(destination: &Path) -> Result<()> {
    if let Some(parent) = destination.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)
            .with_context(|| format!("failed to create {}", parent.display()))?;
    }
    Ok(())
}

fn copy_file_if_absent(
    source: &Path,
    destination: &Path,
    source_metadata: Option<&fs::Metadata>,
) -> Result<bool> {
    let parent = destination
        .parent()
        .context("migration destination has no parent")?;
    if let Ok(metadata) = fs::symlink_metadata(destination)
        && metadata.file_type().is_symlink()
    {
        tracing::warn!(
            target: "config::migration",
            "Refusing to migrate over symlink {}",
            destination.display()
        );
        return Ok(false);
    }
    fs::create_dir_all(parent).with_context(|| format!("failed to create {}", parent.display()))?;
    let owned_metadata;
    let metadata = match source_metadata {
        Some(metadata) => metadata,
        None => {
            owned_metadata = fs::metadata(source)
                .with_context(|| format!("failed to inspect {}", source.display()))?;
            &owned_metadata
        }
    };
    reject_symlink(destination)?;
    let staging = tempfile::Builder::new()
        .prefix(".codewhale-migrate-")
        .tempfile_in(parent)
        .with_context(|| format!("failed to stage migration in {}", parent.display()))?;
    fs::copy(source, staging.path()).with_context(|| {
        format!(
            "failed to copy {} into staging for {}",
            source.display(),
            destination.display()
        )
    })?;
    fs::set_permissions(staging.path(), metadata.permissions()).with_context(|| {
        format!(
            "failed to preserve permissions for {}",
            destination.display()
        )
    })?;
    match staging.persist_noclobber(destination) {
        Ok(_) => Ok(true),
        Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => Ok(false),
        Err(error) => {
            Err(error.error).with_context(|| format!("failed to publish {}", destination.display()))
        }
    }
}

fn reject_symlink(path: &Path) -> Result<()> {
    if let Ok(metadata) = fs::symlink_metadata(path)
        && metadata.file_type().is_symlink()
    {
        anyhow::bail!("refusing to write through symlink {}", path.display());
    }
    Ok(())
}

/// Resolve a project-local Codewhale state entry, migrating an existing
/// `.deepseek/<subdir>` copy into `.codewhale/<subdir>` when the primary is
/// absent. Never overwrites primary data, refuses symlinks and leaves the
/// workspace untouched when no legacy entry exists.
///
/// Returns the `<workspace>/.codewhale/<subdir>` path; callers write only there.
#[must_use]
pub fn migrate_project_legacy_entry(workspace: &Path, subdir: &str) -> PathBuf {
    let primary_path = workspace.join(CODEWHALE_APP_DIR).join(subdir);
    let normalized =
        normalize_project_workspace(workspace).unwrap_or_else(|_| workspace.to_path_buf());
    let primary_root = normalized.join(CODEWHALE_APP_DIR);
    let primary = primary_root.join(subdir);
    if ensure_safe_state_subdir(subdir).is_err() {
        return primary_path;
    }
    if fs::symlink_metadata(&primary_root).is_ok_and(|metadata| metadata.file_type().is_symlink()) {
        return primary_path;
    }
    if fs::symlink_metadata(&primary).is_ok() {
        return primary_path;
    }
    let legacy_root = normalized.join(LEGACY_APP_DIR);
    match fs::symlink_metadata(&legacy_root) {
        Ok(metadata) if metadata.file_type().is_dir() && !metadata.file_type().is_symlink() => {}
        _ => return primary_path,
    }
    let legacy = legacy_root.join(subdir);
    let Ok(metadata) = fs::symlink_metadata(&legacy) else {
        return primary_path;
    };
    let file_type = metadata.file_type();
    if file_type.is_symlink() {
        tracing::warn!(
            target: "config::migration",
            "Refusing to migrate project-local symlink {}",
            legacy.display()
        );
        return primary_path;
    }
    let outcome = if file_type.is_file() {
        copy_file_if_absent(&legacy, &primary, Some(&metadata))
            .map(|copied| copied.then_some(MigrateOutcome::Copied))
    } else if file_type.is_dir() {
        create_parent(&primary)
            .and_then(|()| copy_dir_into_place(&legacy, &primary))
            .map(|()| Some(MigrateOutcome::Copied))
    } else {
        Ok(None)
    };
    match outcome {
        Ok(Some(_)) => tracing::info!(
            target: "config::migration",
            "Migrated project-local legacy path {} -> {}",
            legacy.display(),
            primary.display()
        ),
        Ok(None) => {}
        Err(err) => tracing::warn!(
            target: "config::migration",
            "Could not migrate project-local legacy path {} -> {}: {err:#}",
            legacy.display(),
            primary.display()
        ),
    }
    primary_path
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, body: &[u8]) {
        fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        fs::write(path, body).expect("write");
    }

    #[test]
    fn migrates_all_top_level_entries_and_reports_notice_once() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let legacy = tmp.path().join(".deepseek");
        let primary = tmp.path().join(".codewhale");
        write(&legacy.join("config.toml"), b"provider = \"deepseek\"\n");
        write(&legacy.join("sessions").join("a.json"), b"{}");
        write(&legacy.join("secrets").join("secrets.json"), b"{}");
        write(&legacy.join("state.db"), b"db");

        let migration = migrate_legacy_home_between(&legacy, &primary)
            .expect("migration")
            .expect("legacy entries present");
        assert_eq!(
            migration.relocated,
            vec!["config.toml", "secrets", "sessions", "state.db"]
        );
        assert!(migration.copied.is_empty());
        assert!(migration.deferred.is_empty());
        assert!(primary.join("sessions").join("a.json").is_file());
        assert!(primary.join("secrets").join("secrets.json").is_file());
        assert!(primary.join("config.toml").is_file());
        assert!(primary.join("state.db").is_file());
        assert!(!legacy.join("sessions").exists());
        let notice = migration.user_notice();
        assert!(notice.contains(&legacy.display().to_string()));
        assert!(notice.contains(&primary.display().to_string()));
        assert!(notice.contains("sessions"));
        assert!(notice.contains("Your data was preserved"));
        assert!(
            migrate_legacy_home_between(&legacy, &primary)
                .expect("second run")
                .is_none()
        );
    }

    #[test]
    fn preserves_existing_primary_and_merges_missing_entries_without_overwriting() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let legacy = tmp.path().join(".deepseek");
        let primary = tmp.path().join(".codewhale");
        write(&primary.join("sessions").join("shared.json"), b"primary");
        write(&primary.join("sessions").join("new.json"), b"new");
        write(&primary.join("config.toml"), b"primary config");
        write(&legacy.join("sessions").join("shared.json"), b"legacy");
        write(&legacy.join("sessions").join("legacy.json"), b"legacy");
        write(
            &legacy
                .join("sessions")
                .join("checkpoints")
                .join("latest.json"),
            b"checkpoint",
        );
        write(&legacy.join("config.toml"), b"legacy config");

        let migration = migrate_legacy_home_between(&legacy, &primary)
            .expect("migration")
            .expect("entries to merge");
        assert_eq!(migration.copied, vec!["sessions"]);
        assert_eq!(migration.kept_primary, vec!["config.toml"]);
        assert_eq!(
            fs::read(primary.join("sessions").join("shared.json")).unwrap(),
            b"primary"
        );
        assert_eq!(
            fs::read(primary.join("sessions").join("legacy.json")).unwrap(),
            b"legacy"
        );
        assert!(!primary.join("sessions").join("checkpoints").exists());
        assert_eq!(
            fs::read(primary.join("config.toml")).unwrap(),
            b"primary config"
        );
        assert_eq!(
            fs::read(legacy.join("config.toml")).unwrap(),
            b"legacy config"
        );
        assert!(
            migrate_legacy_home_between(&legacy, &primary)
                .expect("second run")
                .is_none()
        );
    }

    #[test]
    fn skips_the_compatible_skills_root() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let legacy = tmp.path().join(".deepseek");
        let primary = tmp.path().join(".codewhale");
        write(
            &legacy.join("skills").join("demo").join("SKILL.md"),
            b"skill",
        );
        assert!(
            migrate_legacy_home_between(&legacy, &primary)
                .expect("migration")
                .is_none()
        );
        assert!(
            legacy
                .join("skills")
                .join("demo")
                .join("SKILL.md")
                .is_file()
        );
        assert!(!primary.join("skills").exists());
    }

    #[cfg(unix)]
    #[test]
    fn symlink_directories_are_not_transplanted_but_linked_files_copy_real_content() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let legacy = tmp.path().join(".deepseek");
        let primary = tmp.path().join(".codewhale");
        let outside = tmp.path().join("outside");
        fs::create_dir_all(&outside).expect("outside");
        fs::write(outside.join("secret"), b"outside").expect("outside file");
        fs::create_dir_all(&legacy).expect("legacy");
        std::os::unix::fs::symlink(&outside, legacy.join("secrets")).expect("dir symlink");
        let dotfile = tmp.path().join("real-config.toml");
        fs::write(&dotfile, b"provider = \"openai\"\n").expect("real config");
        std::os::unix::fs::symlink(&dotfile, legacy.join("config.toml")).expect("file symlink");

        let migration = migrate_legacy_home_between(&legacy, &primary)
            .expect("migration")
            .expect("linked config");
        assert_eq!(migration.copied, vec!["config.toml"]);
        assert!(primary.join("config.toml").is_file());
        assert!(
            !fs::symlink_metadata(primary.join("config.toml"))
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(
            fs::read(primary.join("config.toml")).unwrap(),
            b"provider = \"openai\"\n"
        );
        assert!(!primary.join("secrets").exists());
        assert!(outside.join("secret").is_file());
    }

    #[cfg(unix)]
    #[test]
    fn copied_secret_files_keep_owner_only_permissions_and_never_clobber() {
        use std::os::unix::fs::PermissionsExt as _;
        let tmp = tempfile::tempdir().expect("tempdir");
        let source = tmp.path().join("legacy-secret.json");
        let destination = tmp.path().join("primary").join("secrets.json");
        fs::write(&source, b"{}").expect("source");
        fs::set_permissions(&source, fs::Permissions::from_mode(0o600)).expect("chmod");
        assert!(copy_file_if_absent(&source, &destination, None).expect("copy"));
        let mode = fs::metadata(&destination).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        fs::write(&source, b"{\"new\":1}").expect("update source");
        assert!(!copy_file_if_absent(&source, &destination, None).expect("noclobber"));
        assert_eq!(fs::read(&destination).unwrap(), b"{}");
    }

    #[test]
    fn blocked_primary_defers_and_retries_without_losing_legacy_state() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let legacy = tmp.path().join(".deepseek");
        let primary = tmp.path().join(".codewhale");
        write(&legacy.join("config.toml"), b"provider = \"deepseek\"\n");
        fs::write(&primary, b"not a directory").expect("block primary");

        let first = migrate_legacy_home_between(&legacy, &primary)
            .expect("first attempt")
            .expect("deferred entry reported");
        assert_eq!(first.deferred, vec!["config.toml"]);
        assert!(first.relocated.is_empty() && first.copied.is_empty());
        assert!(legacy.join("config.toml").is_file());

        fs::remove_file(&primary).expect("unblock primary");
        let second = migrate_legacy_home_between(&legacy, &primary)
            .expect("retry")
            .expect("retry moved entry");
        assert_eq!(second.relocated, vec!["config.toml"]);
        assert!(primary.join("config.toml").is_file());
    }

    #[test]
    fn project_local_legacy_entry_migrates_once_without_overwriting_primary() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let workspace = tmp.path().join("repo");
        write(
            &workspace.join(".deepseek").join("notes.md"),
            b"legacy note",
        );
        let path = migrate_project_legacy_entry(&workspace, "notes.md");
        assert_eq!(path, workspace.join(".codewhale").join("notes.md"));
        assert_eq!(fs::read(&path).unwrap(), b"legacy note");

        write(
            &workspace.join(".codewhale").join("notes.md"),
            b"primary note",
        );
        write(
            &workspace.join(".deepseek").join("notes.md"),
            b"changed legacy",
        );
        let path = migrate_project_legacy_entry(&workspace, "notes.md");
        assert_eq!(fs::read(&path).unwrap(), b"primary note");
    }

    #[cfg(unix)]
    #[test]
    fn project_local_symlinked_legacy_root_is_ignored() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let workspace = tmp.path().join("repo");
        let outside = tmp.path().join("outside");
        fs::create_dir_all(&workspace).expect("workspace");
        fs::create_dir_all(&outside).expect("outside");
        fs::write(outside.join("notes.md"), b"outside").expect("notes");
        std::os::unix::fs::symlink(&outside, workspace.join(".deepseek")).expect("link");
        let path = migrate_project_legacy_entry(&workspace, "notes.md");
        assert!(!path.exists());
        assert_eq!(path, workspace.join(".codewhale").join("notes.md"));
    }

    #[cfg(unix)]
    #[test]
    fn linked_primary_file_is_kept_without_writing_through_it() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let legacy = tmp.path().join(".deepseek");
        let primary = tmp.path().join(".codewhale");
        write(&legacy.join("config.toml"), b"provider = \"deepseek\"\n");
        fs::create_dir_all(&primary).expect("primary root");
        let target = tmp.path().join("elsewhere").join("created-through-link");
        fs::create_dir_all(target.parent().expect("target parent")).expect("target dir");
        let link = primary.join("config.toml");
        std::os::unix::fs::symlink(&target, &link).expect("plant dangling link");

        assert!(
            migrate_legacy_home_between(&legacy, &primary)
                .expect("linked primary is kept")
                .is_none()
        );
        assert!(!target.exists(), "the link target must not be created");
        assert!(
            fs::symlink_metadata(&link)
                .expect("link metadata")
                .file_type()
                .is_symlink(),
            "the planted link is left as it was"
        );
        assert!(
            legacy.join("config.toml").is_file(),
            "legacy data stays available"
        );
    }
}
