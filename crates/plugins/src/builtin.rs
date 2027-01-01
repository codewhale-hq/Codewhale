use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};

use sha2::{Digest, Sha256};

use super::types::PluginScope;
use codewhale_util::path_identity::metadata_is_link_or_reparse;

pub const STAMP_NAME: &str = ".stamp";
pub const AGENT_TEAMS_BUNDLE_NAME: &str = "agent-teams";
pub const DISABLE_BUNDLED_AGENT_TEAMS_ENV: &str = "CODEWHALE_DISABLE_BUNDLED_AGENT_TEAMS";

const BUILTIN_DIR_NAME: &str = "builtin-plugins";
const SNAPSHOTS_DIR_NAME: &str = "snapshots";

macro_rules! agent_teams_file {
    ($relative:literal) => {
        (
            $relative,
            include_bytes!(concat!("../assets/agent-teams/", $relative)),
        )
    };
}

const AGENT_TEAMS_FILES: &[(&str, &[u8])] = &[
    agent_teams_file!("CONVERSION.json"),
    agent_teams_file!("LICENSE"),
    agent_teams_file!("package.json"),
    agent_teams_file!("plugin.json"),
    agent_teams_file!("cordis.patch.yml"),
    agent_teams_file!("compatibility.json"),
    agent_teams_file!("lib/artifacts.js"),
    agent_teams_file!("lib/capabilities.js"),
    agent_teams_file!("lib/client.js"),
    agent_teams_file!("lib/command.js"),
    agent_teams_file!("lib/event-types.js"),
    agent_teams_file!("lib/events.js"),
    agent_teams_file!("lib/git-artifact-stamp.json"),
    agent_teams_file!("lib/harness-compat.js"),
    agent_teams_file!("lib/index.js"),
    agent_teams_file!("lib/lineage.js"),
    agent_teams_file!("lib/mailbox.js"),
    agent_teams_file!("lib/members.js"),
    agent_teams_file!("lib/profiles.js"),
    agent_teams_file!("lib/quality-gates.js"),
    agent_teams_file!("lib/scheduler.js"),
    agent_teams_file!("lib/snapshot.js"),
    agent_teams_file!("lib/state.js"),
    agent_teams_file!("lib/tool-names.js"),
    agent_teams_file!("lib/tool-policies.js"),
    agent_teams_file!("lib/tools.js"),
    agent_teams_file!("lib/types.js"),
    agent_teams_file!("lib/web-routes.js"),
    agent_teams_file!("lib/workspace-audit-service.js"),
    agent_teams_file!("lib/workspace-audit-worker.js"),
    agent_teams_file!("lib/workspace-audit.js"),
    agent_teams_file!("assets/agent-teams/action-celebrating-v2.png"),
    agent_teams_file!("assets/agent-teams/action-reporting-v2.png"),
    agent_teams_file!("assets/agent-teams/action-sending-v2.png"),
    agent_teams_file!("assets/agent-teams/action-sleeping-v2.png"),
    agent_teams_file!("assets/agent-teams/action-thinking-v2.png"),
    agent_teams_file!("assets/agent-teams/action-working-v2.png"),
    agent_teams_file!("assets/agent-teams/member-data-v2.png"),
    agent_teams_file!("assets/agent-teams/member-designer-v2.png"),
    agent_teams_file!("assets/agent-teams/member-docs-v2.png"),
    agent_teams_file!("assets/agent-teams/member-engineer-v2.png"),
    agent_teams_file!("assets/agent-teams/member-operator-v2.png"),
    agent_teams_file!("assets/agent-teams/member-qa-v2.png"),
    agent_teams_file!("assets/agent-teams/member-researcher-v2.png"),
    agent_teams_file!("assets/agent-teams/member-security-v2.png"),
    agent_teams_file!("assets/agent-teams/team-lead-v2.png"),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmbeddedBundle {
    pub name: &'static str,
    pub digest: String,
}

impl EmbeddedBundle {
    pub fn snapshot_dir_name(&self) -> String {
        format!("{}-{}", self.name, self.digest)
    }
}

#[must_use]
pub fn is_bundled_agent_teams(scope: PluginScope, name: &str) -> bool {
    scope == PluginScope::Builtin && name == AGENT_TEAMS_BUNDLE_NAME
}

#[must_use]
pub fn is_bundled_agent_teams_id(plugin_id: &str, name: &str) -> bool {
    plugin_id.starts_with("builtin/") && name == AGENT_TEAMS_BUNDLE_NAME
}

#[must_use]
pub fn bundled_agent_teams_default_enabled() -> bool {
    !matches!(
        std::env::var(DISABLE_BUNDLED_AGENT_TEAMS_ENV)
            .ok()
            .as_deref()
            .map(str::trim),
        Some("1" | "true" | "TRUE" | "yes" | "YES")
    )
}

#[must_use]
pub fn embedded_bundles() -> Vec<EmbeddedBundle> {
    vec![EmbeddedBundle {
        name: AGENT_TEAMS_BUNDLE_NAME,
        digest: digest(AGENT_TEAMS_FILES),
    }]
}

pub fn snapshots_dir(home: &Path) -> PathBuf {
    home.join(BUILTIN_DIR_NAME).join(SNAPSHOTS_DIR_NAME)
}

#[must_use]
pub fn materialized_dirs() -> Vec<PathBuf> {
    match materialize() {
        Ok(Some(root)) => vec![root],
        Ok(None) => Vec::new(),
        Err(error) => {
            tracing::warn!(
                target: "plugins",
                %error,
                "built-in plugin bundles could not be written; they will not be discovered"
            );
            Vec::new()
        }
    }
}

fn materialize() -> io::Result<Option<PathBuf>> {
    let home = codewhale_config::codewhale_home().map_err(io::Error::other)?;
    materialize_at_home(&home)
}

fn canonical_home(home: &Path) -> io::Result<Option<PathBuf>> {
    let home = match home.canonicalize() {
        Ok(home) => home,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    match fs::symlink_metadata(&home) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
        Ok(metadata) if !metadata.is_dir() || metadata_is_link_or_reparse(&metadata) => {
            return Err(invalid_bundle("Codewhale home must be a real directory"));
        }
        Ok(_) => {}
    }
    Ok(Some(home))
}

pub fn materialize_at_home(home: &Path) -> io::Result<Option<PathBuf>> {
    let Some(home) = canonical_home(home)? else {
        return Ok(None);
    };
    let root = home.join(BUILTIN_DIR_NAME);
    reject_symlink(&root)?;
    match fs::create_dir(&root) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error),
    }
    reject_symlink(&root)?;
    let snapshots = root.join(SNAPSHOTS_DIR_NAME);
    reject_symlink(&snapshots)?;
    super::registry::ensure_private_plugin_state_directory(&snapshots).map_err(io::Error::other)?;
    write_bundle(&snapshots, AGENT_TEAMS_BUNDLE_NAME, AGENT_TEAMS_FILES).map(Some)
}

fn digest(files: &[(&str, &[u8])]) -> String {
    let mut hasher = Sha256::new();
    for (relative, contents) in files {
        hasher.update(relative.as_bytes());
        hasher.update([0]);
        hasher.update((contents.len() as u64).to_le_bytes());
        hasher.update(contents);
    }
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{byte:02x}");
    }
    hex
}

fn invalid_bundle(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn reject_symlink(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata_is_link_or_reparse(&metadata) => {
            Err(invalid_bundle("built-in plugin path must not be a symlink"))
        }
        Ok(_) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

fn mark_snapshot_used(snapshot: &Path) {
    if let Ok(Some(stamp)) =
        super::registry::open_existing_regular_file(&snapshot.join(STAMP_NAME), true)
    {
        let _ = stamp.set_modified(std::time::SystemTime::now());
    }
}

pub(super) fn existing_dirs() -> Vec<PathBuf> {
    let Some(home) = codewhale_config::codewhale_home()
        .ok()
        .and_then(|path| canonical_home(&path).ok().flatten())
    else {
        return Vec::new();
    };
    if reject_symlink(&home.join(BUILTIN_DIR_NAME)).is_err() {
        return Vec::new();
    }
    bundle_at(
        &snapshots_dir(&home),
        AGENT_TEAMS_BUNDLE_NAME,
        AGENT_TEAMS_FILES,
        BundleAccess::Inspect,
    )
    .into_iter()
    .collect()
}

enum BundleAccess {
    Inspect,
    Materialize,
}

pub(crate) fn write_bundle(
    root: &Path,
    name: &str,
    files: &[(&str, &[u8])],
) -> io::Result<PathBuf> {
    bundle_at(root, name, files, BundleAccess::Materialize)
}

fn bundle_at(
    root: &Path,
    name: &str,
    files: &[(&str, &[u8])],
    access: BundleAccess,
) -> io::Result<PathBuf> {
    reject_symlink(root)?;
    if !super::agent_plugin::is_standard_plugin_name(name) || files.is_empty() {
        return Err(invalid_bundle(
            "invalid embedded plugin name or empty bundle",
        ));
    }
    let want = digest(files);
    let destination = root.join(format!("{name}-{want}"));
    let mut expected = BTreeMap::from([(PathBuf::from(STAMP_NAME), want.as_bytes())]);
    for (relative, contents) in files {
        let path = Path::new(relative);
        if path.as_os_str().is_empty()
            || path
                .components()
                .any(|part| !matches!(part, Component::Normal(_)))
            || expected
                .insert(Path::new(name).join(path), *contents)
                .is_some()
        {
            return Err(invalid_bundle("invalid or duplicate embedded bundle path"));
        }
    }
    let mut directories = BTreeSet::from([PathBuf::new()]);
    for path in expected.keys() {
        let mut cursor = path.parent();
        while let Some(dir) = cursor {
            if !directories.insert(dir.to_path_buf()) {
                break;
            }
            cursor = dir.parent();
        }
    }
    let bundle_root = destination.join(name);
    if matches!(access, BundleAccess::Inspect) {
        verify_snapshot(&destination, &directories, &expected)?;
        super::registry::verify_finalized_stage_root(&bundle_root, None)
            .map_err(io::Error::other)?;
        return Ok(destination);
    }
    if verify_snapshot(&destination, &directories, &expected).is_ok() {
        if super::registry::verify_finalized_stage_root(&bundle_root, None).is_err() {
            super::registry::harden_staged_tree(&bundle_root).map_err(io::Error::other)?;
        }
        mark_snapshot_used(&destination);
        return Ok(destination);
    }
    let stage = tempfile::Builder::new()
        .prefix(&format!(".stage-{name}-"))
        .tempdir_in(root)?;
    for dir in &directories {
        if !dir.as_os_str().is_empty() {
            fs::create_dir_all(stage.path().join(dir))?;
        }
    }
    for (relative, contents) in &expected {
        fs::write(stage.path().join(relative), contents)?;
    }
    let stage_path = stage.keep();
    match publish_snapshot(&stage_path, &destination) {
        Ok(()) => {
            verify_snapshot(&destination, &directories, &expected)?;
            super::registry::harden_staged_tree(&bundle_root).map_err(io::Error::other)?;
            mark_snapshot_used(&destination);
            Ok(destination)
        }
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            let _ = fs::remove_dir_all(&stage_path);
            verify_snapshot(&destination, &directories, &expected)?;
            if super::registry::verify_finalized_stage_root(&bundle_root, None).is_err() {
                super::registry::harden_staged_tree(&bundle_root).map_err(io::Error::other)?;
            }
            mark_snapshot_used(&destination);
            Ok(destination)
        }
        Err(error) => {
            let _ = fs::remove_dir_all(&stage_path);
            Err(error)
        }
    }
}

fn verify_snapshot(
    root: &Path,
    directories: &BTreeSet<PathBuf>,
    files: &BTreeMap<PathBuf, &[u8]>,
) -> io::Result<()> {
    for relative in directories {
        let directory = if relative.as_os_str().is_empty() {
            root.to_path_buf()
        } else {
            root.join(relative)
        };
        let metadata = fs::symlink_metadata(&directory)?;
        if !metadata.is_dir() || metadata_is_link_or_reparse(&metadata) {
            return Err(invalid_bundle(
                "built-in snapshot directory is not a real directory",
            ));
        }
        for entry in fs::read_dir(&directory)? {
            let entry = entry?;
            let child = relative.join(entry.file_name());
            if !files.contains_key(&child) && !directories.contains(&child) {
                return Err(invalid_bundle(
                    "built-in snapshot contains unexpected content",
                ));
            }
        }
    }
    for (relative, contents) in files {
        let path = root.join(relative);
        let mut file = super::registry::open_existing_regular_file(&path, false)
            .map_err(io::Error::other)?
            .ok_or_else(|| invalid_bundle("built-in snapshot file is missing"))?;
        let metadata = file.metadata()?;
        if metadata.len() != contents.len() as u64 {
            return Err(invalid_bundle("built-in snapshot content changed"));
        }
        let mut buffer = vec![0; 64 * 1024];
        for chunk in contents.chunks(buffer.len()) {
            file.read_exact(&mut buffer[..chunk.len()])?;
            if &buffer[..chunk.len()] != chunk {
                return Err(invalid_bundle("built-in snapshot content changed"));
            }
        }
        if file.read(&mut buffer[..1])? != 0 {
            return Err(invalid_bundle(
                "built-in snapshot content changed during verification",
            ));
        }
    }
    Ok(())
}

pub fn parse_snapshot_dir_name(
    dir_name: &str,
    bundles: &[EmbeddedBundle],
) -> Option<(&'static str, String)> {
    bundles.iter().find_map(|bundle| {
        let digest = dir_name.strip_prefix(bundle.name)?.strip_prefix('-')?;
        (digest.len() == 64
            && digest
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
        .then(|| (bundle.name, digest.to_string()))
    })
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "android"))]
pub fn publish_snapshot(source: &Path, destination: &Path) -> io::Result<()> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt as _;

    let source = CString::new(source.as_os_str().as_bytes())?;
    let destination = CString::new(destination.as_os_str().as_bytes())?;
    #[cfg(target_os = "macos")]
    let result =
        unsafe { libc::renamex_np(source.as_ptr(), destination.as_ptr(), libc::RENAME_EXCL) };
    #[cfg(any(target_os = "linux", target_os = "android"))]
    let result = unsafe {
        libc::syscall(
            libc::SYS_renameat2,
            libc::AT_FDCWD,
            source.as_ptr(),
            libc::AT_FDCWD,
            destination.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(windows)]
pub fn publish_snapshot(source: &Path, destination: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt as _;
    use windows::Win32::Storage::FileSystem::{MOVEFILE_WRITE_THROUGH, MoveFileExW};
    use windows::core::PCWSTR;

    let source: Vec<u16> = source.as_os_str().encode_wide().chain(Some(0)).collect();
    let destination: Vec<u16> = destination
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect();
    let mut attempt = 0;
    loop {
        let error = match unsafe {
            MoveFileExW(
                PCWSTR(source.as_ptr()),
                PCWSTR(destination.as_ptr()),
                MOVEFILE_WRITE_THROUGH,
            )
        } {
            Ok(()) => return Ok(()),
            Err(_) => io::Error::last_os_error(),
        };
        let Some(backoff) = codewhale_util::utils::windows_publish_retry_delay(&error, attempt)
        else {
            return Err(error);
        };
        std::thread::sleep(backoff);
        attempt += 1;
    }
}

#[cfg(not(any(
    target_os = "macos",
    target_os = "linux",
    target_os = "android",
    windows
)))]
pub fn publish_snapshot(_source: &Path, _destination: &Path) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "atomic built-in snapshot publication is unsupported on this platform",
    ))
}

#[cfg(test)]
#[path = "builtin_tests.rs"]
mod snapshot_tests;
