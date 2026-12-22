use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};

use crate::PermissionAction;

const MAX_LINK_HOPS: usize = 40;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PathTarget {
    Location { path: PathBuf, redirected: bool },
    Unresolvable,
}

#[must_use]
pub fn resolve_path_target(raw: &str, workspace: &Path) -> Option<PathTarget> {
    if raw.trim().is_empty() || !workspace.is_absolute() {
        return None;
    }
    let expanded = match home_suffix(raw) {
        Some(suffix) => match codewhale_paths::user_home() {
            Some(home) => home.join(suffix),
            None => return Some(PathTarget::Unresolvable),
        },
        None => PathBuf::from(raw),
    };
    let Some((workspace_root, _)) = walk(PathBuf::new(), workspace, false) else {
        return Some(PathTarget::Unresolvable);
    };
    let workspace_root = on_disk_spelling(workspace_root);
    let inside = if expanded.is_absolute() {
        expanded
            .strip_prefix(workspace)
            .or_else(|_| expanded.strip_prefix(&workspace_root))
            .ok()
    } else {
        Some(expanded.as_path())
    };
    let walked = match inside {
        Some(relative) => walk(workspace_root, relative, false),
        None => walk(PathBuf::new(), &expanded, true),
    };
    Some(match walked {
        Some((path, _)) if is_system_alias(&path) => PathTarget::Unresolvable,
        Some((path, redirected)) => PathTarget::Location {
            path: on_disk_spelling(path),
            redirected,
        },
        None => PathTarget::Unresolvable,
    })
}

#[must_use]
pub fn directory_folds_case(directory: &Path) -> bool {
    if crate::platform_paths_are_case_insensitive() {
        return true;
    }
    directory
        .ancestors()
        .filter(|ancestor| ancestor.exists())
        .find_map(|ancestor| {
            let name = ancestor.file_name()?.to_str()?;
            let swapped: String = name
                .chars()
                .map(|ch| {
                    if ch.is_ascii_lowercase() {
                        ch.to_ascii_uppercase()
                    } else {
                        ch.to_ascii_lowercase()
                    }
                })
                .collect();
            (swapped != name).then(|| same_file(ancestor, &ancestor.with_file_name(swapped)))
        })
        .unwrap_or(false)
}

#[must_use]
pub fn same_file(left: &Path, right: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        matches!(
            (std::fs::metadata(left), std::fs::metadata(right)),
            (Ok(left), Ok(right)) if left.dev() == right.dev() && left.ino() == right.ino()
        )
    }
    #[cfg(not(unix))]
    {
        matches!(
            (left.canonicalize(), right.canonicalize()),
            (Ok(left), Ok(right)) if left == right
        )
    }
}

fn home_suffix(raw: &str) -> Option<&str> {
    if raw == "~" {
        return Some("");
    }
    raw.strip_prefix("~/")
        .or_else(|| raw.strip_prefix("~\\").filter(|_| cfg!(windows)))
        .map(|rest| rest.trim_start_matches(|ch| ch == '/' || (cfg!(windows) && ch == '\\')))
}

fn walk(
    mut location: PathBuf,
    path: &Path,
    system_links_are_plain: bool,
) -> Option<(PathBuf, bool)> {
    let mut pending = path.to_path_buf();
    let mut redirected = false;
    let mut hops = 0;
    loop {
        let mut components = pending.components();
        let Some(component) = components.next() else {
            return Some((location, redirected));
        };
        let rest = components.as_path().to_path_buf();
        match component {
            Component::Prefix(_) | Component::RootDir => location.push(component.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                location.pop();
            }
            Component::Normal(name) => {
                location.push(name);
                match std::fs::symlink_metadata(&location) {
                    Ok(metadata) if metadata.file_type().is_symlink() => {
                        hops += 1;
                        if hops > MAX_LINK_HOPS {
                            return None;
                        }
                        let target = std::fs::read_link(&location).ok()?;
                        redirected |= !(system_links_are_plain && owned_by_root(&metadata));
                        location.pop();
                        pending = target.join(rest);
                        continue;
                    }
                    Ok(_) => {}
                    Err(error)
                        if matches!(
                            error.kind(),
                            ErrorKind::NotFound | ErrorKind::NotADirectory
                        ) => {}
                    Err(_) => return None,
                }
            }
        }
        pending = rest;
    }
}

#[cfg(unix)]
fn owned_by_root(metadata: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt as _;
    metadata.uid() == 0
}

#[cfg(not(unix))]
fn owned_by_root(_metadata: &std::fs::Metadata) -> bool {
    false
}

fn on_disk_spelling(path: PathBuf) -> PathBuf {
    for ancestor in path.ancestors() {
        let Ok(canonical) = ancestor.canonicalize() else {
            continue;
        };
        let canonical = without_data_volume(without_verbatim_prefix(canonical));
        return match path.strip_prefix(ancestor) {
            Ok(tail) if !tail.as_os_str().is_empty() => canonical.join(tail),
            _ => canonical,
        };
    }
    path
}

fn is_system_alias(path: &Path) -> bool {
    cfg!(target_os = "macos")
        && path
            .components()
            .nth(1)
            .and_then(|name| name.as_os_str().to_str())
            .is_some_and(|name| {
                [".vol", ".nofollow", ".resolve"]
                    .iter()
                    .any(|alias| name.eq_ignore_ascii_case(alias))
            })
}

fn without_data_volume(path: PathBuf) -> PathBuf {
    if !cfg!(target_os = "macos") {
        return path;
    }
    let Ok(rest) = path.strip_prefix("/System/Volumes/Data") else {
        return path;
    };
    let merged = Path::new("/").join(rest);
    if same_file(&path, &merged) {
        merged
    } else {
        path
    }
}

fn without_verbatim_prefix(path: PathBuf) -> PathBuf {
    if !cfg!(windows) {
        return path;
    }
    let text = path.to_string_lossy();
    if let Some(share) = text.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{share}"));
    }
    match text.strip_prefix(r"\\?\") {
        Some(plain) => PathBuf::from(plain),
        None => path,
    }
}

pub(crate) struct CallPath<'a> {
    raw: &'a str,
    workspace: &'a str,
    normalized: Option<String>,
    target: Option<PathTarget>,
    folds_case: bool,
}

impl<'a> CallPath<'a> {
    pub(crate) fn new(raw: &'a str, workspace: &'a str) -> Self {
        Self {
            raw,
            workspace,
            normalized: crate::normalize_workspace_relative_path(raw, workspace),
            target: resolve_path_target(raw, Path::new(workspace)),
            folds_case: directory_folds_case(Path::new(workspace)),
        }
    }

    pub(crate) fn matched_by(&self, action: PermissionAction, pattern: &str) -> bool {
        let traverses = self
            .raw
            .replace('\\', "/")
            .split('/')
            .any(|part| part == "..");
        if action == PermissionAction::Allow {
            return !traverses && self.allowed_by(pattern);
        }
        traverses || self.spelled_as(pattern) || self.lands_on(pattern)
    }

    fn spelled_as(&self, pattern: &str) -> bool {
        if crate::absolute_path_rule_matches(pattern, self.raw) {
            return true;
        }
        !pattern.trim().replace('\\', "/").starts_with("~/")
            && matches!(
                (crate::normalize_workspace_relative_path(pattern, self.workspace), &self.normalized),
                (Some(rule), Some(path)) if rule == *path
            )
    }

    fn allowed_by(&self, pattern: &str) -> bool {
        match &self.target {
            None => self.spelled_as(pattern),
            Some(PathTarget::Unresolvable) => false,
            Some(PathTarget::Location { path, redirected }) => {
                (!redirected && self.spelled_as(pattern))
                    || matches!(
                        resolve_path_target(pattern.trim(), Path::new(self.workspace)),
                        Some(PathTarget::Location { path: rule, redirected: false }) if rule == *path
                    )
            }
        }
    }

    fn lands_on(&self, pattern: &str) -> bool {
        let path = match &self.target {
            None => return false,
            Some(PathTarget::Unresolvable) => return true,
            Some(PathTarget::Location { path, .. }) => path,
        };
        let Some(PathTarget::Location { path: rule, .. }) =
            resolve_path_target(pattern.trim(), Path::new(self.workspace))
        else {
            return false;
        };
        rule == *path
            || (self.folds_case
                && rule.to_string_lossy().to_lowercase() == path.to_string_lossy().to_lowercase())
            || same_file(&rule, path)
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::{AskForApproval, ExecPolicyContext, ExecPolicyEngine, Ruleset, ToolAskRule};
    use std::fs;
    use std::os::unix::fs::symlink;

    const FILE_TOOLS: [&str; 7] = [
        "read_file",
        "write_file",
        "edit_file",
        "apply_patch",
        "file_search",
        "grep_files",
        "list_dir",
    ];

    fn matched(
        workspace: &Path,
        tool: &str,
        action: PermissionAction,
        rule: &str,
        call: &str,
    ) -> bool {
        let mut typed = ToolAskRule::file_path(tool, rule);
        typed.action = action;
        let engine = ExecPolicyEngine::with_rulesets(vec![
            Ruleset::user(vec![], vec![]).with_ask_rules(vec![typed]),
        ]);
        let cwd = workspace.to_string_lossy();
        engine
            .check(ExecPolicyContext {
                command: "",
                cwd: &cwd,
                tool: Some(tool),
                path: Some(call),
                ask_for_approval: AskForApproval::OnFailure,
                sandbox_mode: None,
            })
            .unwrap()
            .matched_action
            == Some(action)
    }

    fn fixture() -> (tempfile::TempDir, PathBuf) {
        let root = tempfile::tempdir().unwrap();
        let workspace = root.path().join("work");
        fs::create_dir_all(workspace.join("private/keys")).unwrap();
        fs::create_dir_all(workspace.join("docs")).unwrap();
        fs::write(workspace.join("private/token.txt"), "x").unwrap();
        fs::write(workspace.join("docs/open.txt"), "x").unwrap();
        symlink("private", workspace.join("shortcut")).unwrap();
        symlink("../private/token.txt", workspace.join("docs/note.txt")).unwrap();
        symlink("private/later.txt", workspace.join("pending.txt")).unwrap();
        symlink("loop-b", workspace.join("loop-a")).unwrap();
        symlink("loop-a", workspace.join("loop-b")).unwrap();
        (root, workspace)
    }

    #[test]
    fn deny_and_ask_follow_a_link_to_the_file_the_rule_names() {
        let (_root, workspace) = fixture();
        for tool in FILE_TOOLS {
            for action in [PermissionAction::Deny, PermissionAction::Ask] {
                for (rule, call) in [
                    ("private/token.txt", "shortcut/token.txt"),
                    ("private/token.txt", "docs/note.txt"),
                    ("private/later.txt", "shortcut/later.txt"),
                    ("private/later.txt", "pending.txt"),
                    ("private/keys/new/id.pem", "shortcut/keys/new/id.pem"),
                    ("private", "shortcut"),
                    ("shortcut/token.txt", "private/token.txt"),
                    ("private/token.txt", "loop-a/token.txt"),
                ] {
                    assert!(
                        matched(&workspace, tool, action, rule, call),
                        "{tool} {action:?} {rule} {call}"
                    );
                }
                assert!(!matched(
                    &workspace,
                    tool,
                    action,
                    "private/token.txt",
                    "docs/open.txt"
                ));
            }
        }
    }

    #[test]
    fn rules_see_the_same_workspace_under_either_spelling_and_hard_links() {
        let (root, workspace) = fixture();
        let alias = root.path().join("alias");
        symlink(&workspace, &alias).unwrap();
        fs::hard_link(
            workspace.join("private/token.txt"),
            workspace.join("docs/twin.txt"),
        )
        .unwrap();
        let real = workspace.canonicalize().unwrap().join("private/token.txt");
        let through_alias = alias.join("private/token.txt");
        for (cwd, call) in [
            (&alias, real.to_str().unwrap()),
            (&workspace, through_alias.to_str().unwrap()),
            (&workspace, "docs/twin.txt"),
        ] {
            assert!(
                matched(
                    cwd,
                    "write_file",
                    PermissionAction::Deny,
                    "private/token.txt",
                    call
                ),
                "{call}"
            );
        }
    }

    #[test]
    fn allow_is_not_widened_by_a_link() {
        let (_root, workspace) = fixture();
        let allow = PermissionAction::Allow;
        for (rule, call, expected) in [
            ("docs/open.txt", "docs/open.txt", true),
            ("docs/new.txt", "docs/new.txt", true),
            ("docs/note.txt", "docs/note.txt", false),
            ("pending.txt", "pending.txt", false),
            ("shortcut/token.txt", "shortcut/token.txt", false),
            ("loop-a", "loop-a", false),
            ("private/token.txt", "shortcut/token.txt", true),
        ] {
            assert_eq!(
                matched(&workspace, "write_file", allow, rule, call),
                expected,
                "{rule} {call}"
            );
        }
    }

    #[test]
    fn a_name_that_looks_like_a_drive_is_a_relative_path() {
        let (_root, workspace) = fixture();
        symlink("private", workspace.join("n:")).unwrap();
        fs::create_dir(workspace.join("m:")).unwrap();
        for tool in FILE_TOOLS {
            for action in [PermissionAction::Deny, PermissionAction::Ask] {
                for (rule, call) in [
                    ("private/token.txt", "n:/token.txt"),
                    ("private/token.txt", "./n:/token.txt"),
                    ("private/later.txt", "n:/later.txt"),
                    ("private", "n:"),
                    ("n:/token.txt", "private/token.txt"),
                    ("m:/open.txt", "./m:/open.txt"),
                    ("m:open.txt", "m:open.txt"),
                ] {
                    assert!(
                        matched(&workspace, tool, action, rule, call),
                        "{tool} {action:?} {rule} {call}"
                    );
                }
                assert!(!matched(
                    &workspace,
                    tool,
                    action,
                    "private/token.txt",
                    "m:/token.txt"
                ));
            }
        }
        let allow = PermissionAction::Allow;
        assert!(matched(
            &workspace,
            "write_file",
            allow,
            "m:/open.txt",
            "m:/open.txt"
        ));
        assert!(!matched(
            &workspace,
            "write_file",
            allow,
            "n:/token.txt",
            "n:/token.txt"
        ));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn system_aliases_do_not_avoid_a_rule() {
        let (_root, workspace) = fixture();
        let real = workspace.canonicalize().unwrap();
        let file = real.strip_prefix("/").unwrap().join("private/later.txt");
        let held = |call: &Path| {
            matched(
                &workspace,
                "write_file",
                PermissionAction::Deny,
                "private/later.txt",
                call.to_str().unwrap(),
            )
        };
        let data = Path::new("/System/Volumes/Data");
        if same_file(&data.join(real.strip_prefix("/").unwrap()), &real) {
            assert!(held(&data.join(&file)));
            assert!(!held(
                &data
                    .join(real.strip_prefix("/").unwrap())
                    .join("docs/open.txt")
            ));
        }
        assert!(held(&Path::new("/.nofollow").join(&file)));
    }

    #[test]
    fn home_paths_match_their_expanded_spelling() {
        let (_root, workspace) = fixture();
        let home = codewhale_paths::user_home().unwrap();
        let expanded = home.join(".ssh/config");
        assert!(matched(
            &workspace,
            "read_file",
            PermissionAction::Deny,
            "~/.ssh/config",
            expanded.to_str().unwrap(),
        ));
    }

    #[test]
    fn letter_case_follows_the_mounted_filesystem() {
        let (_root, workspace) = fixture();
        let folds = same_file(&workspace.join("private"), &workspace.join("PRIVATE"));
        assert_eq!(
            matched(
                &workspace,
                "write_file",
                PermissionAction::Deny,
                "private/token.txt",
                "SHORTCUT/TOKEN.TXT",
            ),
            folds
        );
        if folds {
            assert!(directory_folds_case(&workspace));
        }
    }

    #[test]
    fn a_path_in_a_folder_that_cannot_be_opened_is_denied_and_never_allowed() {
        use std::os::unix::fs::PermissionsExt as _;
        let (_root, workspace) = fixture();
        let private = workspace.join("private");
        fs::set_permissions(&private, fs::Permissions::from_mode(0o000)).unwrap();
        let locked = fs::symlink_metadata(private.join("token.txt")).is_err();
        let denied = matched(
            &workspace,
            "read_file",
            PermissionAction::Deny,
            "docs/open.txt",
            "private/token.txt",
        );
        let allowed = matched(
            &workspace,
            "read_file",
            PermissionAction::Allow,
            "private/token.txt",
            "private/token.txt",
        );
        fs::set_permissions(&private, fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!((denied, allowed), (locked, !locked));
    }

    #[test]
    fn narrow_allow_is_kept_for_a_plain_path_only() {
        let (_root, workspace) = fixture();
        let cwd = workspace.to_string_lossy();
        let engine = ExecPolicyEngine::with_rulesets(vec![
            Ruleset::user(vec![], vec![]).with_ask_rules(
                ["docs/open.txt", "docs/note.txt"]
                    .map(|path| {
                        ToolAskRule::file_path("write_file", path)
                            .into_exact_workspace_allow(cwd.to_string())
                    })
                    .to_vec(),
            ),
        ]);
        for (path, expected) in [
            ("docs/open.txt", crate::TypedAllowKind::Narrow),
            ("docs/note.txt", crate::TypedAllowKind::None),
        ] {
            let outcome = engine
                .check_with_narrow_allow(
                    ExecPolicyContext {
                        command: "",
                        cwd: &cwd,
                        tool: Some("write_file"),
                        path: Some(path),
                        ask_for_approval: AskForApproval::OnFailure,
                        sandbox_mode: None,
                    },
                    true,
                )
                .unwrap();
            assert_eq!(outcome.allow_kind, expected, "{path}");
        }
    }
}
