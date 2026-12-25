use std::fs;
use std::path::{Component, Path, PathBuf};

use anyhow::{Result, anyhow};

use super::{SUBAGENT_STATE_FILE, normalize_subagent_workspace};

pub(super) fn default_state_path(state_root: &Path) -> Result<PathBuf> {
    let state_root = normalize_subagent_workspace(state_root);
    // Canonical delegated state path. Store admission creates its parents and
    // imports legacy state before allowing durable writes.
    checked_subagent_state_path(
        &state_root,
        &Path::new(".codewhale")
            .join("state")
            .join(SUBAGENT_STATE_FILE),
    )
}

pub(super) fn checked_subagent_state_path(state_root: &Path, path: &Path) -> Result<PathBuf> {
    let state_root = normalize_subagent_workspace(state_root);
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        state_root.join(path)
    };
    let file_name = absolute
        .file_name()
        .ok_or_else(|| anyhow!("sub-agent state path must include a file name"))?;
    let parent = absolute
        .parent()
        .ok_or_else(|| anyhow!("sub-agent state path must include a parent directory"))?;
    // Resolve through the deepest existing ancestor so Windows short/long names
    // and verbatim (`\\?\`) spellings match the already-canonical state root.
    // A missing parent used to fall back to lexical normalization and could keep
    // an 8.3 component (for example `RUNNER~1`) that no longer prefixes the root.
    let parent = resolve_path_for_containment(parent)?;
    let state_path = parent.join(file_name);
    // The state root may itself sit behind a link the user created: see
    // `effective_state_root`. Both checks below must use the same root, or a
    // relocated state directory fails containment and then fails the walk.
    let state_root = effective_state_root(&state_root, &state_path);
    if !path_is_within_state_root(&state_path, &state_root) {
        return Err(anyhow!(
            "sub-agent state path must stay within state root: {}",
            state_path.display()
        ));
    }
    reject_root_relative_symlinks(&state_root, &state_path)?;
    Ok(state_path)
}

/// The state root in effect for an already-resolved child path.
///
/// `default_state_path` and the transcript artifact writer both build
/// `.codewhale/state/...` under the state root. A user who keeps application
/// state on another volume makes `<state_root>/.codewhale` a Windows junction,
/// which resolves the child outside the state root while landing
/// exactly where that user put the state. When the link exists and the child
/// resolves inside its target, the target is the root the containment check
/// and the link walk must use; otherwise the state root is returned unchanged.
///
/// A child that resolves anywhere else keeps the stricter state root, so this
/// re-roots one known, user-owned link and does not widen the boundary.
#[cfg(windows)]
fn effective_state_root(state_root: &Path, state_path: &Path) -> PathBuf {
    let linked = state_root.join(codewhale_config::CODEWHALE_APP_DIR);
    let Ok(metadata) = fs::symlink_metadata(&linked) else {
        return state_root.to_path_buf();
    };
    // Windows junctions are reparse points without the symlink tag, so the
    // shared predicate is required here; `FileType::is_symlink` alone would
    // miss exactly the case this exists for.
    if !codewhale_util::path_identity::metadata_is_link_or_reparse(&metadata) {
        return state_root.to_path_buf();
    }
    match resolve_path_for_containment(&linked) {
        Ok(resolved) if path_is_within_state_root(state_path, &resolved) => resolved,
        _ => state_root.to_path_buf(),
    }
}

#[cfg(not(windows))]
fn effective_state_root(state_root: &Path, _state_path: &Path) -> PathBuf {
    state_root.to_path_buf()
}

/// [`reject_root_relative_symlinks`] for a path that may sit under a state
/// root the user relocated behind a link. Every guard that runs after
/// `checked_subagent_state_path` must reach the same root decision it did, or
/// a relocated root passes that check and fails the write; roots outside this
/// module's state layout come back unchanged from [`effective_state_root`].
pub(super) fn reject_state_path_symlinks(state_root: &Path, path: &Path) -> Result<()> {
    let root = effective_state_root(state_root, path);
    reject_root_relative_symlinks(&root, path)
}

/// Canonicalize `path` when it exists; otherwise canonicalize the deepest
/// existing ancestor and re-append the missing tail. Keeps containment checks
/// on the same identity spelling as [`normalize_subagent_workspace`].
pub(super) fn resolve_path_for_containment(path: &Path) -> Result<PathBuf> {
    let mut missing = Vec::new();
    let mut current = path.to_path_buf();
    loop {
        match current.canonicalize() {
            Ok(canonical) => {
                let mut resolved = canonical;
                for component in missing.iter().rev() {
                    resolved.push(component);
                }
                return Ok(resolved);
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                let Some(name) = current.file_name() else {
                    return Ok(normalize_path_components(path));
                };
                missing.push(name.to_os_string());
                let Some(parent) = current.parent() else {
                    return Ok(normalize_path_components(path));
                };
                if parent.as_os_str().is_empty() || parent == current.as_path() {
                    return Ok(normalize_path_components(path));
                }
                current = parent.to_path_buf();
            }
            Err(err) => return Err(err.into()),
        }
    }
}

fn path_is_within_state_root(candidate: &Path, root: &Path) -> bool {
    if candidate.starts_with(root) {
        return true;
    }

    // Align both sides onto the same identity spelling before the containment
    // walk. Deepest-existing-ancestor resolve expands Windows 8.3 aliases
    // (`RUNNER~1` → `runneradmin`) and adds a `\\?\` prefix on both the state
    // root and the checked child. Compare after that; still a real containment
    // check (no loose string prefix / no skipped gate).
    let candidate = match resolve_path_for_containment(candidate) {
        Ok(path) => path,
        Err(_) => candidate.to_path_buf(),
    };
    let root = match resolve_path_for_containment(root) {
        Ok(path) => path,
        Err(_) => root.to_path_buf(),
    };
    if candidate.starts_with(&root) {
        return true;
    }

    // Residual alias pairs after resolve are mainly a Windows concern; skip the
    // extra canonicalize walk on Unix so containment stays cheap on hot paths.
    #[cfg(windows)]
    if let Ok(root_canon) = root.canonicalize() {
        let mut cursor = candidate.clone();
        loop {
            if let Ok(canon) = cursor.canonicalize()
                && (canon == root_canon || canon.starts_with(&root_canon))
            {
                return true;
            }
            if !cursor.pop() {
                break;
            }
        }
    }

    #[cfg(windows)]
    {
        windows_components_within(
            &strip_windows_verbatim_prefix(&candidate),
            &strip_windows_verbatim_prefix(&root),
        )
    }
    #[cfg(not(windows))]
    {
        let _ = (candidate, root);
        false
    }
}

#[cfg(windows)]
fn windows_components_within(candidate: &Path, root: &Path) -> bool {
    let mut root_components = root.components();
    let mut candidate_components = candidate.components();
    loop {
        match (root_components.next(), candidate_components.next()) {
            (None, _) => return true,
            (Some(_), None) => return false,
            (Some(r), Some(c)) => {
                use std::os::windows::ffi::OsStrExt as _;
                let fold = |value: &std::ffi::OsStr| {
                    value
                        .encode_wide()
                        .map(|unit| {
                            if (u32::from(b'A')..=u32::from(b'Z')).contains(&(unit as u32)) {
                                unit + (u32::from(b'a') - u32::from(b'A')) as u16
                            } else {
                                unit
                            }
                        })
                        .collect::<Vec<_>>()
                };
                if fold(r.as_os_str()) != fold(c.as_os_str()) {
                    return false;
                }
            }
        }
    }
}

#[cfg(windows)]
fn strip_windows_verbatim_prefix(path: &Path) -> PathBuf {
    let raw = path.as_os_str().to_string_lossy();
    let stripped = raw
        .strip_prefix(r"\\?\")
        .or_else(|| raw.strip_prefix("//?/"))
        .unwrap_or(raw.as_ref());
    PathBuf::from(stripped)
}

pub(super) fn normalize_path_components(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(_) | Component::RootDir => normalized.push(component.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            Component::Normal(part) => normalized.push(part),
        }
    }
    if normalized.as_os_str().is_empty() {
        PathBuf::from(".")
    } else {
        normalized
    }
}

fn reject_root_relative_symlinks(root: &Path, path: &Path) -> Result<()> {
    // Walk the caller-supplied spellings with symlink_metadata. Do not
    // canonicalize `path` first — canonicalize follows symlinks and would
    // erase the components this check exists to reject (including a symlink
    // leaf that still resolves inside the state root).
    //
    // Windows `\\?\` / 8.3 identity is aligned by callers
    // (`normalize_subagent_workspace`, `checked_subagent_state_path`, etc.)
    // before they invoke us. If strip_prefix still fails, fall back to
    // resolving the *root* and the path *parent* only, then rejoin the leaf
    // so a symlink leaf stays visible to the walk.
    let (walk_root, relative) = match path.strip_prefix(root) {
        Ok(relative) => (root.to_path_buf(), relative.to_path_buf()),
        Err(_) => {
            let resolved_root = match resolve_path_for_containment(root) {
                Ok(resolved) => resolved,
                Err(_) => root.to_path_buf(),
            };
            let aligned_path = match (path.parent(), path.file_name()) {
                (Some(parent), Some(name)) => {
                    let parent = match resolve_path_for_containment(parent) {
                        Ok(resolved) => resolved,
                        Err(_) => parent.to_path_buf(),
                    };
                    parent.join(name)
                }
                _ => path.to_path_buf(),
            };
            let relative = match aligned_path.strip_prefix(&resolved_root) {
                Ok(relative) => relative.to_path_buf(),
                Err(_) => {
                    #[cfg(windows)]
                    {
                        let path_cmp = strip_windows_verbatim_prefix(&aligned_path);
                        let root_cmp = strip_windows_verbatim_prefix(&resolved_root);
                        path_cmp
                            .strip_prefix(&root_cmp)
                            .map(|relative| relative.to_path_buf())
                            .map_err(|_| {
                                anyhow!(
                                    "sub-agent state path must stay within state root: {}",
                                    path.display()
                                )
                            })?
                    }
                    #[cfg(not(windows))]
                    {
                        return Err(anyhow!(
                            "sub-agent state path must stay within state root: {}",
                            path.display()
                        ));
                    }
                }
            };
            (resolved_root, relative)
        }
    };
    let mut current = walk_root;
    for component in relative.components() {
        current.push(component.as_os_str());
        let Ok(metadata) = fs::symlink_metadata(&current) else {
            continue;
        };
        if codewhale_util::path_identity::metadata_is_link_or_reparse(&metadata) {
            return Err(anyhow!(
                "sub-agent state path must not traverse symlinks: {}",
                current.display()
            ));
        }
    }
    Ok(())
}
