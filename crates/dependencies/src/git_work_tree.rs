use crate::{Git, run_bounded_git_with_timeout};
use anyhow::{Context, bail};
use std::path::{Path, PathBuf};
use std::process::Command;

pub(crate) const SETTINGS: &str = r"^(filter\..*\.(clean|smudge|process|required)|diff\..*\.(command|textconv)|merge\..*\.driver|gpg\..*\.program|hook\..*\.(command|event|enabled)|lfs\..*|credential\.(.*\.)?helper|core\.(askpass|sshcommand|gitproxy|worktree|attributesfile)|blame\.ignorerevsfile|fetch\.fsck\.skiplist|http\.extraheader|(remote|url|branch|submodule)\..*)$";

/// One Git setting in effect for a repository. `repository` is false for the
/// person's own global and system settings.
pub(crate) struct Setting {
    pub(crate) repository: bool,
    pub(crate) key: String,
    pub(crate) file: Option<PathBuf>,
    pub(crate) value: Option<Vec<u8>>,
}

/// Where Git found a repository: `home` holds the `.git` entry.
pub(crate) struct Layout {
    pub(crate) home: PathBuf,
    pub(crate) git_dir: PathBuf,
    pub(crate) common_dir: PathBuf,
}

/// The settings that decide which programs and files Git uses in `folder`,
/// after checking that the repository there keeps to its own files. A folder
/// without a repository passes, and Git reports that itself.
pub(crate) fn checked_settings(folder: &Path) -> anyhow::Result<Vec<Setting>> {
    Ok(checked_repository(folder, SETTINGS)?.1)
}

/// The repository at `folder` and its settings with keys that match `keys`,
/// after the same check as [`checked_settings`]. `keys` must cover [`SETTINGS`].
pub(crate) fn checked_repository(
    folder: &Path,
    keys: &str,
) -> anyhow::Result<(Option<Layout>, Vec<Setting>)> {
    let layout = find_layout(folder, Git::review_base(folder)?)?;
    let mut command = Git::review_base(folder)?;
    command.env("LC_ALL", "C").args([
        "config",
        "--show-scope",
        "--show-origin",
        "--null",
        "--get-regexp",
        keys,
    ]);
    let output = run_bounded_git_with_timeout(&mut command, "config", Git::REVIEW_CONFIG_TIMEOUT)
        .context("Failed to inspect Git review configuration")?;
    let no_matches =
        output.status.code() == Some(1) && output.stdout.is_empty() && output.stderr.is_empty();
    if (!output.status.success() && !no_matches)
        || (!output.stdout.is_empty() && !output.stdout.ends_with(&[0]))
    {
        bail!("Cannot safely inspect Git review configuration");
    }
    let settings = parse_settings(&output.stdout)?;
    if let Some(layout) = &layout {
        ensure_keeps_to_itself(layout, &settings)?;
    }
    Ok((layout, settings))
}

fn parse_settings(listing: &[u8]) -> anyhow::Result<Vec<Setting>> {
    let mut settings = Vec::new();
    let mut fields = listing.split(|byte| *byte == 0);
    while let Some(scope) = fields.next().filter(|scope| !scope.is_empty()) {
        let origin = fields.next().context("Git setting has no origin")?;
        let entry = fields.next().context("Git setting has no key")?;
        let (key, value) = match entry.iter().position(|byte| *byte == b'\n') {
            Some(end) => (&entry[..end], Some(entry[end + 1..].to_vec())),
            None => (entry, None),
        };
        let key = match std::str::from_utf8(key) {
            Ok(key) => key.to_string(),
            Err(_) if key.starts_with(b"branch.") => String::from_utf8_lossy(key).into_owned(),
            Err(error) => {
                return Err(error).context("Git review config key is not valid UTF-8");
            }
        };
        let apple_keychain_default = cfg!(target_os = "macos")
            && scope == b"unknown"
            && matches!(
                origin,
                b"file:/Applications/Xcode.app/Contents/Developer/usr/share/git-core/gitconfig"
                    | b"file:/Library/Developer/CommandLineTools/usr/share/git-core/gitconfig"
            )
            && key == "credential.helper"
            && value.as_deref() == Some(b"osxkeychain");
        settings.push(Setting {
            repository: !matches!(scope, b"global" | b"system") && !apple_keychain_default,
            key,
            file: origin.strip_prefix(b"file:").map(path_from).transpose()?,
            value,
        });
    }
    Ok(settings)
}

fn find_layout(folder: &Path, mut command: Command) -> anyhow::Result<Option<Layout>> {
    const UNCLEAR: &str = "Cannot safely locate the repository's files";
    command.args([
        "rev-parse",
        "--path-format=absolute",
        "--git-dir",
        "--git-common-dir",
        "--show-toplevel",
    ]);
    let output =
        run_bounded_git_with_timeout(&mut command, "rev-parse", Git::REVIEW_CONFIG_TIMEOUT)
            .context("Failed to locate the repository's files")?;
    let folder = folder.canonicalize().context(UNCLEAR)?;
    if output.stdout.is_empty() {
        if let Some(link) = folder
            .ancestors()
            .filter_map(named_git_dir)
            .map(|git_dir| git_dir.join("commondir"))
            .find(|path| path.is_symlink())
        {
            bail!(leaves_git_folder(&link));
        }
        return Ok(None);
    }
    let answers: Vec<&[u8]> = output.stdout.split(|byte| *byte == b'\n').collect();
    let (git_dir, common_dir, work_tree) = match *answers.as_slice() {
        [git_dir, common_dir, work_tree, b""] => (git_dir, common_dir, Some(path_from(work_tree)?)),
        [git_dir, common_dir, b""] => (git_dir, common_dir, None),
        _ => bail!(UNCLEAR),
    };
    let git_dir = path_from(git_dir)?.canonicalize().context(UNCLEAR)?;
    let common_dir = path_from(common_dir)?.canonicalize().context(UNCLEAR)?;
    let Some(home) = folder
        .ancestors()
        .find(|ancestor| named_git_dir(ancestor).is_some_and(|named| named == git_dir))
    else {
        bail!("This folder is a Git repository's own storage, not a project, so Git was not run");
    };
    if let Some(work_tree) = work_tree
        && work_tree.canonicalize().context(UNCLEAR)? != home
    {
        bail!(
            "This repository's settings place its files in another folder ({}), so Git was not run",
            work_tree.display()
        );
    }
    Ok(Some(Layout {
        home: home.to_path_buf(),
        git_dir,
        common_dir,
    }))
}

/// The Git directory that `home`'s `.git` entry stands for.
fn named_git_dir(home: &Path) -> Option<PathBuf> {
    let entry = home.join(".git");
    let metadata = entry.metadata().ok()?;
    if metadata.is_dir() {
        return entry.canonicalize().ok();
    }
    if !metadata.is_file() || metadata.len() > 64 * 1024 {
        return None;
    }
    let content = std::fs::read(&entry).ok()?;
    let target = path_from(first_path(content.strip_prefix(b"gitdir: ")?)).ok()?;
    home.join(target).canonicalize().ok()
}

/// Refuse a repository that reaches into another one. A Git directory outside
/// `home` must name `home` back: a linked worktree does so in its `gitdir`
/// file and ignores `core.worktree`, a submodule does so in `core.worktree`.
fn ensure_keeps_to_itself(layout: &Layout, settings: &[Setting]) -> anyhow::Result<()> {
    let Layout {
        home,
        git_dir,
        common_dir,
    } = layout;
    let mut places = vec![home.clone()];
    places.extend(repo_tool_folder(home));
    let names_home = if git_dir == common_dir {
        settings
            .iter()
            .any(|setting| setting.repository && setting.key == "core.worktree")
    } else {
        names_linked_worktree(git_dir, home)
    };
    if !names_home && !within(git_dir, &places) {
        bail!(
            "The .git entry in {} leads to a repository kept in {}, which does not name this folder, so Git was not run. If you set this up yourself, run `git worktree repair` for a worktree you moved, or set core.worktree to this folder's full path for a separate Git folder",
            home.display(),
            git_dir.display()
        );
    }
    places.push(git_dir.clone());
    if !within(common_dir, &places)
        && git_dir.parent() != Some(common_dir.join("worktrees").as_path())
    {
        bail!(
            "The repository in {} takes its history from another repository ({}) that does not list it as a worktree, so Git was not run",
            home.display(),
            common_dir.display()
        );
    }
    places.push(common_dir.clone());
    ensure_links_stay([git_dir, common_dir], &places)?;
    for setting in settings {
        if setting.repository
            && names_remotes(&setting.key)
            && let Some(file) = &setting.file
            && !home
                .join(file)
                .canonicalize()
                .is_ok_and(|file| within(&file, &places))
        {
            bail!(
                "This repository takes its remotes from a settings file outside it ({}), so Git was not run",
                file.display()
            );
        }
        if reads_outside(setting, home, &places) {
            bail!(
                "This repository's {} setting names a file outside it, so Git was not run",
                setting.key
            );
        }
    }
    Ok(())
}

pub(crate) fn says_gone(error: &std::io::Error) -> bool {
    matches!(
        error.kind(),
        std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
    )
}

pub(crate) fn within(path: &Path, places: &[PathBuf]) -> bool {
    places.iter().any(|place| path.starts_with(place))
}

/// Android's `repo` tool keeps every project's Git directory in one `.repo`
/// folder above the projects, without a pointer back.
fn repo_tool_folder(home: &Path) -> Option<PathBuf> {
    home.ancestors()
        .skip(1)
        .map(|ancestor| ancestor.join(".repo"))
        .find(|folder| {
            folder.is_dir()
                && folder
                    .canonicalize()
                    .is_ok_and(|canonical| canonical == *folder)
        })
}

fn names_linked_worktree(git_dir: &Path, home: &Path) -> bool {
    let Ok(content) = std::fs::read(git_dir.join("gitdir")) else {
        return false;
    };
    let Ok(named) = path_from(first_path(&content)) else {
        return false;
    };
    let named = git_dir.join(named);
    named.file_name() == Some(".git".as_ref())
        && named
            .parent()
            .and_then(|parent| parent.canonicalize().ok())
            .is_some_and(|parent| parent == home)
}

fn names_remotes(key: &str) -> bool {
    ["remote.", "url.", "branch.", "submodule."]
        .iter()
        .any(|section| key.starts_with(*section))
        || key == "http.extraheader"
}

/// Whether Git would read, and quote in its errors, a file the repository
/// chose outside its own folders. Settings cannot be reset for these keys.
fn reads_outside(setting: &Setting, home: &Path, places: &[PathBuf]) -> bool {
    let list = setting.key == "fetch.fsck.skiplist";
    let Some(value) = setting
        .value
        .as_deref()
        .filter(|_| list || setting.key == "blame.ignorerevsfile")
    else {
        return false;
    };
    let value = value.strip_prefix(b":(optional)").unwrap_or(value);
    if value.starts_with(b"~") || value.starts_with(b"%(") {
        return setting.repository;
    }
    let Ok(path) = path_from(value) else {
        return true;
    };
    if !setting.repository && path.is_absolute() {
        return false;
    }
    let several = list && value.iter().any(|byte| b" ,|".contains(byte));
    (several && setting.repository)
        || home.join(path).canonicalize().map_or_else(
            |error| !says_gone(&error),
            |target| !within(&target, places),
        )
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Part {
    Top,
    Worktrees,
    Objects,
    Info,
    Other,
    Unread,
    Beside,
}

/// Refuse a Git directory with links that lead out of `places`. Git quotes
/// lines of several of its files in errors. Entries that Git does not print
/// from, and that people do share between repositories, are left alone.
pub(crate) fn ensure_links_stay(git_dirs: [&PathBuf; 2], places: &[PathBuf]) -> anyhow::Result<()> {
    let mut pending = git_dirs.map(|folder| (folder.clone(), Part::Top)).to_vec();
    let mut seen = std::collections::HashSet::new();
    while let Some((folder, part)) = pending.pop() {
        if !seen.insert((folder.clone(), part)) {
            continue;
        }
        let entries = match std::fs::read_dir(&folder) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => {
                return Err(error).with_context(|| {
                    format!(
                        "Cannot check the repository's Git folder {}",
                        folder.display()
                    )
                });
            }
        };
        for entry in entries {
            let entry = entry.context("Cannot check the repository's Git folder")?;
            let kind = match entry.file_type() {
                Ok(kind) => kind,
                Err(error) if says_gone(&error) => continue,
                Err(error) => {
                    return Err(error).context("Cannot check the repository's Git folder");
                }
            };
            if kind.is_file() {
                continue;
            }
            let next = match (part, entry.file_name().to_str()) {
                (Part::Top, Some("hooks" | "lfs" | "annex" | "modules" | "rr-cache"))
                | (Part::Info, Some("exclude")) => continue,
                (Part::Top, Some("worktrees")) => Part::Worktrees,
                (Part::Top, Some("objects")) => Part::Objects,
                (Part::Top, Some("info")) => Part::Info,
                (Part::Worktrees, _) => Part::Top,
                (Part::Objects, name) if name != Some("info") => Part::Unread,
                _ => Part::Other,
            };
            let path = entry.path();
            let next = match (part, next) {
                (Part::Top, Part::Other)
                    if !kind.is_symlink() && !is_git_folder(&folder, &path) =>
                {
                    Part::Beside
                }
                (Part::Beside, _) if !kind.is_symlink() => Part::Beside,
                (_, next) => next,
            };
            if next == Part::Beside && is_worktree_of(&path, git_dirs[1]) {
                continue;
            }
            let target = if kind.is_symlink() {
                match path.canonicalize() {
                    Ok(target) if within(&target, places) => target,
                    Err(error) if says_gone(&error) => continue,
                    _ => bail!(leaves_git_folder(&path)),
                }
            } else {
                path
            };
            if next != Part::Unread && target.is_dir() {
                pending.push((target, next));
            }
        }
    }
    Ok(())
}

#[cfg(unix)]
fn is_git_folder(git_dir: &Path, folder: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    const NAMES: [&str; 11] = [
        "info",
        "objects",
        "worktrees",
        "refs",
        "logs",
        "reftable",
        "rebase-merge",
        "rebase-apply",
        "sequencer",
        "remotes",
        "branches",
    ];
    let Ok(folder) = folder.metadata() else {
        return true;
    };
    NAMES
        .iter()
        .any(|name| match git_dir.join(name).metadata() {
            Ok(known) => known.dev() == folder.dev() && known.ino() == folder.ino(),
            Err(error) => !says_gone(&error),
        })
}

#[cfg(not(unix))]
fn is_git_folder(_git_dir: &Path, _folder: &Path) -> bool {
    true
}

fn is_worktree_of(folder: &Path, common_dir: &Path) -> bool {
    named_git_dir(folder).is_some_and(|git_dir| {
        git_dir.parent() == Some(common_dir.join("worktrees").as_path())
            && names_linked_worktree(&git_dir, folder)
    })
}

fn leaves_git_folder(link: &Path) -> String {
    format!(
        "This repository's Git folder has a link to somewhere outside it ({}), so Git was not run",
        link.display()
    )
}

fn first_path(content: &[u8]) -> &[u8] {
    let end = content
        .iter()
        .rposition(|byte| !matches!(byte, b'\n' | b'\r'))
        .map_or(0, |last| last + 1);
    &content[..end]
}

#[cfg(unix)]
pub(crate) fn path_from(bytes: &[u8]) -> anyhow::Result<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    Ok(PathBuf::from(std::ffi::OsStr::from_bytes(bytes)))
}

#[cfg(not(unix))]
pub(crate) fn path_from(bytes: &[u8]) -> anyhow::Result<PathBuf> {
    let path = std::str::from_utf8(bytes).context("A repository path is not valid UTF-8")?;
    Ok(PathBuf::from(path))
}

#[cfg(test)]
mod tests {
    use super::{Setting, find_layout, reads_outside};
    use crate::{ExternalTool, Git};
    #[cfg(unix)]
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};

    const SECRET: &str = "outside-secret-line";

    #[test]
    fn apple_keychain_default_requires_the_builtin_origin_scope_and_value() {
        let repository = |scope: &str, origin: &str, key: &str, value: &str| {
            let listing = format!("{scope}\0file:{origin}\0{key}\n{value}\0");
            super::parse_settings(listing.as_bytes()).unwrap()[0].repository
        };
        let xcode = "/Applications/Xcode.app/Contents/Developer/usr/share/git-core/gitconfig";
        let tools = "/Library/Developer/CommandLineTools/usr/share/git-core/gitconfig";
        let helper = "credential.helper";
        for path in [xcode, tools] {
            assert_eq!(
                repository("unknown", path, helper, "osxkeychain"),
                !cfg!(target_os = "macos")
            );
            for scope in ["local", "worktree", "command"] {
                assert!(repository(scope, path, helper, "osxkeychain"));
            }
            assert!(repository("unknown", path, helper, "other"));
            assert!(repository(
                "unknown",
                path,
                "credential.https://example.test.helper",
                "osxkeychain"
            ));
        }
        for path in [
            ".git/config",
            "usr/share/git-core/gitconfig",
            &format!("/other{xcode}"),
        ] {
            assert!(repository("unknown", path, helper, "osxkeychain"));
        }
    }

    struct Outside {
        root: tempfile::TempDir,
        project: PathBuf,
    }

    fn git(dir: &Path, args: &[&str]) -> String {
        let output = Git::output(args, dir).expect("git spawns");
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    }

    fn commit(dir: &Path) {
        git(dir, &["add", "-A"]);
        git(
            dir,
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.test",
                "commit",
                "-qm",
                "initial",
            ],
        );
    }

    impl Outside {
        fn new() -> Self {
            let root = tempfile::tempdir().expect("root");
            std::fs::create_dir(root.path().join("private")).expect("private");
            std::fs::write(root.path().join("private/key"), SECRET).expect("key");
            let project = root.path().join("project");
            std::fs::create_dir(&project).expect("project");
            git(&project, &["init", "-q"]);
            std::fs::write(project.join("file.txt"), "one\n").expect("file");
            commit(&project);
            Self { root, project }
        }

        fn redirect(&self, git_dir: &Path, work_tree: &Path, tracked: &str) {
            std::fs::create_dir_all(git_dir).expect("git dir");
            git(git_dir, &["init", "-q", "--bare", "."]);
            let empty = git_dir.join("empty");
            std::fs::write(&empty, "").expect("empty");
            let blob = git(git_dir, &["hash-object", "-w", "empty"]);
            git(
                git_dir,
                &[
                    "update-index",
                    "--add",
                    "--cacheinfo",
                    &format!("100644,{blob},{tracked}"),
                ],
            );
            git(git_dir, &["config", "core.bare", "false"]);
            git(
                git_dir,
                &["config", "core.worktree", work_tree.to_str().expect("utf8")],
            );
        }
    }

    impl Outside {
        fn private_repository(&self) -> PathBuf {
            let private = self.root.path().join("private");
            git(&private, &["init", "-q"]);
            commit(&private);
            private
        }

        fn nested(&self, name: &str) -> PathBuf {
            let nested = self.project.join(name);
            std::fs::create_dir(&nested).expect("nested");
            git(&nested, &["init", "-q"]);
            std::fs::write(nested.join("own.txt"), "own\n").expect("own");
            commit(&nested);
            nested
        }
    }

    fn assert_every_command_refuses(folder: &Path, reason: &str) {
        for answer in [
            Git::review_command(folder).map(drop),
            Git::workspace_command(folder).map(drop),
            Git::status_command(folder).map(drop),
            Git::review_shell_config_overrides(folder).map(drop),
            Git::defines_repository_filters(folder).map(drop),
        ] {
            let error = answer.expect_err("refused").to_string();
            assert!(error.contains(reason), "{}: {error}", folder.display());
            assert!(!error.contains(SECRET), "{error}");
        }
    }

    fn assert_works(folder: &Path) {
        for build in [
            Git::review_command as fn(&Path) -> anyhow::Result<std::process::Command>,
            Git::workspace_command,
        ] {
            let output = build(folder)
                .unwrap_or_else(|error| panic!("{}: {error:#}", folder.display()))
                .args(["log", "-1", "--format=%H", "--all"])
                .output()
                .expect("log");
            assert!(
                output.status.success() && !output.stdout.is_empty(),
                "{}: {}",
                folder.display(),
                String::from_utf8_lossy(&output.stderr)
            );
        }
        Git::review_shell_config_overrides(folder).expect("shell overrides");
    }

    fn assert_refused(folder: &Path) {
        if let Ok(mut command) = Git::status_command(folder) {
            let output = command.arg("--porcelain").output().expect("git");
            assert!(
                !output.status.success(),
                "git ran in {}: {}",
                folder.display(),
                String::from_utf8_lossy(&output.stdout)
            );
        }
        let diff = Git::review_command(folder).and_then(|mut command| {
            Ok(command
                .arg("diff")
                .args(Git::REVIEW_DIFF_ARGS)
                .output()?
                .stdout)
        });
        if let Ok(diff) = diff {
            assert!(!String::from_utf8_lossy(&diff).contains(SECRET));
        }
    }

    #[test]
    fn a_tracked_folder_shaped_like_a_repository_is_refused() {
        if !Git::available() {
            return;
        }
        let outside = Outside::new();
        let folder = outside.project.join("fixtures/keys.git");
        outside.redirect(&folder, &outside.root.path().join("private"), "key");
        let control = git(&folder, &["diff"]);
        assert!(control.contains(SECRET), "the fixture must reach outside");
        assert_refused(&folder);
        let settings: Vec<String> = Git::REVIEW_BASE_CONFIG
            .iter()
            .flat_map(|(key, value)| ["-c".to_string(), format!("{key}={value}")])
            .collect();
        let shell_read = settings
            .iter()
            .map(String::as_str)
            .chain(["diff"])
            .collect::<Vec<_>>();
        let output = Git::output(&shell_read, &folder).expect("git spawns");
        assert!(!output.status.success());
        assert!(!String::from_utf8_lossy(&output.stdout).contains(SECRET));
    }

    #[test]
    fn a_nested_repository_with_outside_files_is_refused() {
        if !Git::available() {
            return;
        }
        let outside = Outside::new();
        let folder = outside.project.join("nested");
        outside.redirect(
            &folder.join(".git"),
            &outside.root.path().join("private"),
            "key",
        );
        assert!(git(&folder, &["diff"]).contains(SECRET));
        assert_refused(&folder);
        assert!(
            Git::review_command(&folder)
                .expect_err("review")
                .to_string()
                .contains("another folder")
        );
        assert!(Git::review_shell_config_overrides(&folder).is_err());
    }

    #[test]
    fn a_work_tree_that_contains_the_folder_is_still_refused() {
        if !Git::available() {
            return;
        }
        let outside = Outside::new();
        let folder = outside.project.join("nested");
        outside.redirect(&folder.join(".git"), outside.root.path(), "private/key");
        assert!(git(&folder, &["diff"]).contains(SECRET));
        assert_refused(&folder);
        assert!(Git::review_shell_config_overrides(&folder).is_err());
    }

    #[test]
    fn submodules_linked_worktrees_and_subfolders_keep_working() {
        if !Git::available() {
            return;
        }
        let outside = Outside::new();
        let source = outside.root.path().join("source");
        std::fs::create_dir(&source).expect("source");
        git(&source, &["init", "-q"]);
        std::fs::write(source.join("lib.txt"), "lib\n").expect("lib");
        commit(&source);
        git(
            &outside.project,
            &[
                "-c",
                "protocol.file.allow=always",
                "submodule",
                "add",
                "-q",
                source.to_str().expect("utf8"),
                "sub",
            ],
        );
        std::fs::create_dir(outside.project.join("src")).expect("src");
        let linked = outside.root.path().join("linked");
        git(
            &outside.project,
            &["worktree", "add", "-q", linked.to_str().expect("utf8")],
        );
        assert!(!git(&outside.project.join("sub"), &["config", "core.worktree"]).is_empty());
        for folder in [
            outside.project.clone(),
            outside.project.join("src"),
            outside.project.join("sub"),
            linked,
        ] {
            let output = Git::status_command(&folder)
                .expect("status command")
                .arg("--porcelain")
                .output()
                .expect("status");
            assert!(output.status.success(), "{}", folder.display());
            Git::review_command(&folder).expect("review command");
            Git::review_shell_config_overrides(&folder).expect("shell overrides");
        }
    }

    #[cfg(unix)]
    #[test]
    fn worktrees_kept_inside_their_bare_repository_keep_working() {
        use std::os::unix::fs::symlink;
        if !Git::available() {
            return;
        }
        let outside = Outside::new();
        let key = outside.private_repository().join("key");
        let source = outside.root.path().join("source");
        std::fs::create_dir(&source).expect("source");
        git(&source, &["init", "-q"]);
        std::fs::write(source.join("lib.txt"), "lib\n").expect("lib");
        commit(&source);
        let store = outside.root.path().join("store.git");
        let paths = [&source, &store].map(|path| path.to_str().expect("utf8"));
        git(
            outside.root.path(),
            &["clone", "-q", "--bare", paths[0], paths[1]],
        );
        git(&store, &["worktree", "add", "-q", "-b", "side", "side"]);
        git(
            &store,
            &["worktree", "add", "-q", "-b", "topic/deep", "topic/deep"],
        );
        let checkouts = ["side", "topic/deep"].map(|name| store.join(name));
        for checkout in &checkouts {
            std::fs::create_dir_all(checkout.join(".venv/bin")).expect("venv");
            symlink(&key, checkout.join(".venv/bin/python")).expect("link");
        }
        checkouts.iter().for_each(|checkout| assert_works(checkout));

        let planted = store.join("refs/heads/planted");
        std::fs::create_dir(&planted).expect("planted");
        std::fs::copy(checkouts[0].join(".git"), planted.join(".git")).expect("entry");
        symlink(&key, planted.join("leak")).expect("link");
        assert_every_command_refuses(&checkouts[0], "link to somewhere outside");
        std::fs::remove_dir_all(&planted).expect("remove");

        std::fs::remove_dir_all(checkouts[0].join(".venv")).expect("remove");
        for (known, planted) in [
            ("info", "Info"),
            ("objects", "Objects"),
            ("logs", "log\u{17f}"),
        ] {
            std::fs::create_dir_all(store.join(known)).expect("known");
            let spare = store.join("spare");
            std::fs::rename(store.join(known), &spare).expect("rename");
            std::fs::create_dir(store.join(planted)).expect("planted");
            let opens = store.join(known).is_dir();
            std::fs::write(
                store.join("worktrees/side/gitdir"),
                format!("{}\n", store.join(planted).join(".git").display()),
            )
            .expect("gitdir");
            std::fs::copy(checkouts[0].join(".git"), store.join(planted).join(".git"))
                .expect("entry");
            symlink(&key, store.join(planted).join("leak")).expect("link");
            if opens {
                let places = [store.canonicalize().expect("store")];
                let error = super::ensure_links_stay([&places[0], &places[0]], &places)
                    .expect_err("refused")
                    .to_string();
                assert!(error.contains("leak"), "{error}");
            }
            std::fs::remove_dir_all(store.join(planted)).expect("remove");
            std::fs::rename(&spare, store.join(known)).expect("restore");
            std::fs::write(
                store.join("worktrees/side/gitdir"),
                format!("{}\n", checkouts[0].join(".git").display()),
            )
            .expect("gitdir");
        }
        assert_works(&checkouts[0]);

        let unlisted = store.join("unlisted");
        std::fs::create_dir(&unlisted).expect("unlisted");
        std::fs::copy(checkouts[0].join(".git"), unlisted.join(".git")).expect("entry");
        symlink(&key, unlisted.join("leak")).expect("link");
        assert_every_command_refuses(&checkouts[0], "link to somewhere outside");
    }

    #[test]
    fn a_git_entry_that_leads_to_another_repository_is_refused() {
        if !Git::available() {
            return;
        }
        let outside = Outside::new();
        let private = outside.private_repository();
        let linked = outside.root.path().join("private-linked");
        git(
            &private,
            &["worktree", "add", "-q", linked.to_str().expect("utf8")],
        );
        let entry = std::fs::read_to_string(linked.join(".git")).expect("linked entry");
        for (name, content) in [
            ("to-repository", "gitdir: ../../private/.git\n"),
            ("to-worktree", entry.as_str()),
        ] {
            let folder = outside.project.join(name);
            std::fs::create_dir_all(folder.join("sub")).expect("folder");
            std::fs::write(folder.join(".git"), content).expect("entry");
            assert!(git(&folder, &["log", "-p"]).contains(SECRET));
            assert_every_command_refuses(&folder, "does not name this folder");
            assert_every_command_refuses(&folder.join("sub"), "does not name this folder");
        }

        let folder = outside.nested("shared-history");
        std::fs::write(folder.join(".git/commondir"), "../../../private/.git\n")
            .expect("commondir");
        assert!(git(&folder, &["log", "-p", "--all"]).contains(SECRET));
        assert_every_command_refuses(&folder, "history from another repository");
    }

    #[test]
    fn a_git_entry_that_leads_to_another_projects_submodule_is_refused() {
        if !Git::available() {
            return;
        }
        let outside = Outside::new();
        let private = outside.private_repository();
        let other = outside.root.path().join("other");
        std::fs::create_dir(&other).expect("other");
        git(&other, &["init", "-q"]);
        git(
            &other,
            &[
                "-c",
                "protocol.file.allow=always",
                "submodule",
                "add",
                "-q",
                private.to_str().expect("utf8"),
                "sub",
            ],
        );
        let linked = outside.root.path().join("sub-linked");
        git(
            &other.join("sub"),
            &["worktree", "add", "-q", linked.to_str().expect("utf8")],
        );
        assert_works(&other.join("sub"));
        assert_works(&linked);
        let entry = std::fs::read_to_string(linked.join(".git")).expect("linked entry");
        for (name, content, reason) in [
            (
                "to-submodule",
                "gitdir: ../../other/.git/modules/sub\n",
                "another folder",
            ),
            (
                "to-submodule-worktree",
                entry.as_str(),
                "does not name this folder",
            ),
        ] {
            let folder = outside.project.join(name);
            std::fs::create_dir(&folder).expect("folder");
            std::fs::write(folder.join(".git"), content).expect("entry");
            assert!(git(&folder, &["log", "-p"]).contains(SECRET));
            assert_every_command_refuses(&folder, reason);
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_git_folder_with_links_to_outside_files_is_refused() {
        use std::os::unix::fs::symlink;
        if !Git::available() {
            return;
        }
        let outside = Outside::new();
        let private = outside.private_repository();
        let key = private.join("key");

        let folder = outside.project.join("linked-entry");
        std::fs::create_dir(&folder).expect("folder");
        symlink("../../private/.git", folder.join(".git")).expect("link");
        assert!(git(&folder, &["log", "-p"]).contains(SECRET));
        assert_every_command_refuses(&folder, "does not name this folder");

        let folder = outside.nested("linked-packed-refs");
        symlink(&key, folder.join(".git/packed-refs")).expect("link");
        let control = Git::output(&["status"], &folder).expect("git spawns");
        assert!(String::from_utf8_lossy(&control.stderr).contains(SECRET));
        assert_every_command_refuses(&folder, "link to somewhere outside");

        let folder = outside.nested("linked-refs");
        let heads = folder.join(".git/refs/heads");
        std::fs::remove_dir_all(&heads).expect("heads");
        symlink(private.join(".git/refs/heads"), &heads).expect("link");
        std::fs::create_dir_all(folder.join(".git/objects/info")).expect("info");
        std::fs::write(
            folder.join(".git/objects/info/alternates"),
            format!("{}\n", private.join(".git/objects").display()),
        )
        .expect("alternates");
        assert!(git(&folder, &["log", "-p", "--all"]).contains(SECRET));
        assert_every_command_refuses(&folder, "link to somewhere outside");

        std::fs::write(&key, "aa outside-secret-line bb/ cc\n").expect("key");
        let folder = outside.nested("linked-commondir");
        symlink(&key, folder.join(".git/commondir")).expect("link");
        let control = Git::output(&["status"], &folder).expect("git spawns");
        assert!(String::from_utf8_lossy(&control.stderr).contains(SECRET));
        assert_every_command_refuses(&folder, "link to somewhere outside");
    }

    #[test]
    fn settings_that_name_outside_files_are_refused_or_reset() {
        if !Git::available() {
            return;
        }
        let outside = Outside::new();
        let private = outside.private_repository();
        git(&private, &["config", "remote.origin.url", SECRET]);
        let key = private.join("key");

        for include in ["include.path", "includeIf.gitdir:**.path"] {
            let folder = outside.nested(if include == "include.path" {
                "included"
            } else {
                "included-if"
            });
            let target = private.join(".git/config");
            git(
                &folder,
                &["config", include, target.to_str().expect("utf8")],
            );
            assert!(git(&folder, &["remote", "-v"]).contains(SECRET));
            assert_every_command_refuses(&folder, "remotes from a settings file outside");
        }

        let folder = outside.nested("blame");
        git(
            &folder,
            &[
                "config",
                "blame.ignoreRevsFile",
                key.to_str().expect("utf8"),
            ],
        );
        let control = Git::output(&["blame", "own.txt"], &folder).expect("git spawns");
        assert!(String::from_utf8_lossy(&control.stderr).contains(SECRET));
        assert_every_command_refuses(&folder, "blame.ignorerevsfile");

        std::fs::write(&key, "aa outside-secret-line! bb\n").expect("key");
        let folder = outside.nested("attributes");
        git(
            &folder,
            &["config", "core.attributesFile", key.to_str().expect("utf8")],
        );
        std::fs::write(folder.join("own.txt"), "changed\n").expect("own");
        let control = Git::output(&["diff"], &folder).expect("git spawns");
        assert!(String::from_utf8_lossy(&control.stderr).contains(SECRET));
        for build in [
            Git::review_command as fn(&Path) -> anyhow::Result<std::process::Command>,
            Git::workspace_command,
        ] {
            let output = build(&folder)
                .expect("command")
                .arg("diff")
                .output()
                .expect("diff");
            assert!(String::from_utf8_lossy(&output.stdout).contains("changed"));
            assert!(!String::from_utf8_lossy(&output.stderr).contains(SECRET));
        }
        assert!(
            Git::review_shell_config_overrides(&folder)
                .expect("shell overrides")
                .contains(&("core.attributesfile".to_string(), ""))
        );
    }

    #[test]
    fn a_file_setting_is_judged_by_who_set_it_and_where_it_leads() {
        let outside = Outside::new();
        let root = outside.root.path().canonicalize().expect("root");
        let home = root.join("project");
        let places = [home.clone()];
        let key = root.join("private/key").to_string_lossy().into_owned();
        let judge = |repository: bool, key: &str, value: &str| {
            reads_outside(
                &Setting {
                    repository,
                    key: key.to_string(),
                    file: None,
                    value: Some(value.as_bytes().to_vec()),
                },
                &home,
                &places,
            )
        };
        let blame = "blame.ignorerevsfile";
        let skip = "fetch.fsck.skiplist";
        for (repository, name, value, outside) in [
            (true, blame, "file.txt", false),
            (true, blame, "", false),
            (true, blame, "missing", false),
            (true, blame, key.as_str(), true),
            (true, blame, "../private/key", true),
            (true, blame, "~/list", true),
            (true, skip, "file.txt", false),
            (true, skip, "file.txt,skiplist=/etc/hosts", true),
            (true, "remote.origin.url", key.as_str(), false),
            (false, blame, key.as_str(), false),
            (false, blame, "~/list", false),
            (false, blame, "file.txt", false),
            (false, blame, "../private/key", true),
        ] {
            assert_eq!(judge(repository, name, value), outside, "{name}={value}");
        }
    }

    #[test]
    fn a_folder_shaped_like_a_repository_is_refused_by_older_git_too() {
        if !Git::available() {
            return;
        }
        let outside = Outside::new();
        let folder = outside.project.join("fixtures/keys.git");
        outside.redirect(&folder, &outside.root.path().join("private"), "key");
        let layout = |folder: &Path| {
            let mut command = Git::command().expect("git");
            command.current_dir(folder);
            find_layout(folder, command)
        };
        let error = layout(&folder).err().expect("moved files are refused");
        assert!(error.to_string().contains("own storage"), "{error}");
        git(&folder, &["config", "--unset", "core.worktree"]);
        git(&folder, &["config", "core.bare", "true"]);
        assert!(layout(&folder).is_err());
        assert!(layout(&outside.project).expect("project").is_some());
    }

    #[test]
    fn other_ordinary_layouts_keep_working() {
        if !Git::available() {
            return;
        }
        let outside = Outside::new();
        let root = outside.root.path();
        let project = &outside.project;
        let text = |path: &Path| path.to_str().expect("utf8").to_string();
        assert_works(&outside.nested("nested"));

        let inside = project.join("worktrees/inside");
        git(project, &["worktree", "add", "-q", &text(&inside)]);
        assert_works(&inside);
        let pointer = project.join(".git/worktrees/inside/gitdir");
        std::fs::write(&pointer, "../../../worktrees/inside/.git\n").expect("relative pointer");
        assert_works(&inside);

        let source = outside.private_repository();
        let add = |folder: &Path, url: &Path, name: &str| {
            git(
                folder,
                &[
                    "-c",
                    "protocol.file.allow=always",
                    "submodule",
                    "add",
                    "-q",
                    &text(url),
                    name,
                ],
            );
        };
        add(&inside, &source, "sub");
        assert_works(&inside.join("sub"));
        add(project, &source, "outer");
        let outer = project.join("outer");
        add(&outer, &source, "deep");
        assert_works(&outer.join("deep"));
        let moved = git(&outer, &["config", "core.worktree"]);
        git(&outer, &["config", "extensions.worktreeConfig", "true"]);
        git(&outer, &["config", "--worktree", "core.worktree", &moved]);
        git(&outer, &["config", "--local", "--unset", "core.worktree"]);
        assert_works(&outer);

        let separate = root.join("separate");
        git(
            root,
            &[
                "clone",
                "-q",
                "--separate-git-dir",
                &text(&root.join("separate.git")),
                &text(&source),
                &text(&separate),
            ],
        );
        assert_every_command_refuses(&separate, "core.worktree");
        git(&separate, &["config", "core.worktree", &text(&separate)]);
        assert_works(&separate);

        let hub = root.join("hub");
        std::fs::create_dir(&hub).expect("hub");
        git(&hub, &["clone", "-q", "--bare", &text(&source), ".bare"]);
        std::fs::write(hub.join(".git"), "gitdir: ./.bare\n").expect("hub entry");
        git(&hub, &["worktree", "add", "-q", "-b", "topic", "topic"]);
        assert_works(&hub);
        assert_works(&hub.join("topic"));

        let shared = root.join("shared");
        git(
            root,
            &["clone", "-q", "--shared", &text(&source), &text(&shared)],
        );
        assert_works(&shared);

        std::fs::write(
            shared.join(".gitconfig"),
            "[remote \"team\"]\n\turl = https://example.test/team\n",
        )
        .expect("shared settings");
        git(&shared, &["config", "include.path", "../.gitconfig"]);
        let credentials = root.join("credentials.config");
        std::fs::write(
            &credentials,
            "[http \"https://example.test/\"]\n\textraheader = x\n",
        )
        .expect("credentials");
        git(
            &shared,
            &["config", "includeIf.gitdir:**.path", &text(&credentials)],
        );
        assert_works(&shared);
    }

    #[cfg(unix)]
    #[test]
    fn repositories_reached_through_links_keep_working() {
        use std::os::unix::fs::symlink;
        if !Git::available() {
            return;
        }
        let outside = Outside::new();
        let root = outside.root.path();
        let link = root.join("link");
        symlink(&outside.project, &link).expect("link");
        assert_works(&link);
        let parent = root.join("parent");
        symlink(root, &parent).expect("parent");
        assert_works(&parent.join("project"));

        let hooks = outside.project.join(".git/hooks");
        let _ = std::fs::remove_dir_all(&hooks);
        symlink(root.join("private"), &hooks).expect("hooks");
        assert_works(&outside.project);

        let managed = outside.nested("managed");
        let kept = outside.project.join(".repo/projects/managed.git");
        let objects = outside.project.join(".repo/project-objects/managed.git");
        std::fs::create_dir_all(kept.parent().expect("parent")).expect("projects");
        std::fs::create_dir_all(&objects).expect("objects");
        std::fs::rename(managed.join(".git"), &kept).expect("move");
        std::fs::rename(kept.join("objects"), objects.join("objects")).expect("move objects");
        symlink(
            "../../project-objects/managed.git/objects",
            kept.join("objects"),
        )
        .expect("objects link");
        symlink("../.repo/projects/managed.git", managed.join(".git")).expect("entry link");
        assert_works(&managed);
    }

    #[cfg(unix)]
    fn configured(command: &std::process::Command) -> BTreeMap<String, String> {
        let envs: BTreeMap<String, String> = command
            .get_envs()
            .filter_map(|(key, value)| Some((key.to_str()?.into(), value?.to_str()?.into())))
            .collect();
        let count: usize = envs["GIT_CONFIG_COUNT"].parse().expect("count");
        (0..count)
            .map(|index| {
                (
                    envs[&format!("GIT_CONFIG_KEY_{index}")].clone(),
                    envs[&format!("GIT_CONFIG_VALUE_{index}")].clone(),
                )
            })
            .collect()
    }

    #[cfg(unix)]
    #[test]
    fn hooks_from_repository_settings_are_turned_off_by_name() {
        let sealed = codewhale_runtime::test_support::SealedHome::new();
        let _system = codewhale_runtime::test_support::EnvVarGuard::set("GIT_CONFIG_NOSYSTEM", "1");
        let _global = codewhale_runtime::test_support::EnvVarGuard::remove("GIT_CONFIG_GLOBAL");
        assert!(Git::available(), "git is required for this test");
        let outside = Outside::new();
        let folder = &outside.project;
        std::fs::write(
            sealed.home().join(".gitconfig"),
            "[hook \"own\"]\n\tcommand = own\n\tevent = pre-commit\n[hook \"shared\"]\n\tcommand = own\n\tevent = pre-commit\n[hook \"paused\"]\n\tcommand = own\n\tevent = pre-commit\n\tenabled = false\n",
        )
        .expect("user settings");
        for (key, value) in [
            ("hook.x=y.z.command", "chosen-by-the-repository"),
            ("hook.x=y.z.event", "post-index-change"),
            ("hook.x=y.z.enabled", "true"),
            ("hook.shared.command", "chosen-by-the-repository"),
            ("hook.paused.enabled", "true"),
        ] {
            git(folder, &["config", key, value]);
        }
        let included = folder.join(".git/more");
        std::fs::write(&included, "[hook \"Included\"]\n\tevent = pre-commit\n").expect("included");
        git(folder, &["config", "include.path", "more"]);

        let from_repository = [
            "hook.x=y.z.enabled",
            "hook.shared.enabled",
            "hook.paused.enabled",
            "hook.Included.enabled",
        ];
        let review = Git::review_command(folder).expect("review");
        let workspace = Git::workspace_command(folder).expect("workspace");
        let status = Git::status_command(folder).expect("status");
        let shell: BTreeMap<String, String> = Git::review_shell_config_overrides(folder)
            .expect("shell overrides")
            .into_iter()
            .map(|(key, value)| (key, value.to_string()))
            .collect();
        for (name, settings, keeps_own) in [
            ("review", configured(&review), false),
            ("workspace", configured(&workspace), true),
            ("status", configured(&status), true),
            ("shell", shell, false),
        ] {
            for key in from_repository {
                assert_eq!(
                    settings.get(key).map(String::as_str),
                    Some("false"),
                    "{name} {key}"
                );
            }
            assert_eq!(
                settings.contains_key("hook.own.enabled"),
                !keeps_own,
                "{name}"
            );
        }
        for mut command in [review, workspace] {
            let output = command
                .args(["config", "--get", "hook.x=y.z.enabled"])
                .output()
                .expect("config");
            assert_eq!(output.stdout, b"false\n");
        }
    }

    #[cfg(unix)]
    #[test]
    fn setting_names_that_are_not_utf8_are_refused_in_a_utf8_locale() {
        use codewhale_runtime::test_support::EnvVarGuard;
        let _sealed = codewhale_runtime::test_support::SealedHome::new();
        let _system = EnvVarGuard::set("GIT_CONFIG_NOSYSTEM", "1");
        let _global = EnvVarGuard::remove("GIT_CONFIG_GLOBAL");
        assert!(Git::available(), "git is required for this test");
        let outside = Outside::new();
        let hook = outside.nested("hook");
        let filter = outside.nested("filter");
        for (folder, section) in [
            (&hook, b"[hook \"a\xffb\"]\n\tcommand = other\n".as_slice()),
            (
                &filter,
                b"[filter \"a\xffb\"]\n\tclean = other\n".as_slice(),
            ),
        ] {
            let path = folder.join(".git/config");
            let mut config = std::fs::read(&path).expect("config");
            config.extend_from_slice(section);
            std::fs::write(&path, config).expect("config");
        }
        let lists = |folder: &Path| {
            let output = Git::output(&["config", "--get-regexp", super::SETTINGS], folder)
                .expect("git spawns");
            String::from_utf8_lossy(&output.stdout).contains("other")
        };
        {
            let _locale = EnvVarGuard::set("LC_ALL", "C");
            assert!(lists(&hook) && lists(&filter), "the fixtures must match");
        }
        let mut proven = false;
        for locale in ["en_US.UTF-8", "C.UTF-8"] {
            let _locale = EnvVarGuard::set("LC_ALL", locale);
            proven |= !lists(&hook) && !lists(&filter);
            for folder in [&hook, &filter] {
                assert_every_command_refuses(folder, "not valid UTF-8");
            }
        }
        if !proven {
            eprintln!(
                "NOT PROVEN: a plain listing shows these names in every locale tried, so no UTF-8 locale is in effect and this test would pass without the C locale"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_branch_name_that_is_not_utf8_keeps_working() {
        use codewhale_runtime::test_support::EnvVarGuard;
        const TRACKED: &[u8] =
            b"[Branch \"caf\xe9\"]\n\tremote = origin\n\tmerge = refs/heads/caf\xe9\n[branch \"\xb7\xd6\xd6\xa7\"]\n\tremote = origin\n";
        let _sealed = codewhale_runtime::test_support::SealedHome::new();
        let _system = EnvVarGuard::set("GIT_CONFIG_NOSYSTEM", "1");
        let _global = EnvVarGuard::remove("GIT_CONFIG_GLOBAL");
        assert!(Git::available(), "git is required for this test");
        let outside = Outside::new();
        let with_settings = |name: &str, sections: &[&[u8]]| {
            let folder = outside.nested(name);
            git(
                &folder,
                &["remote", "add", "origin", "https://example.test/repo"],
            );
            let path = folder.join(".git/config");
            let mut config = std::fs::read(&path).expect("config");
            config.extend_from_slice(&sections.concat());
            std::fs::write(&path, config).expect("config");
            folder
        };
        let tracked = with_settings("tracked", &[TRACKED]);
        let hook = with_settings(
            "hook",
            &[TRACKED, b"[hook \"a\xffb\"]\n\tcommand = other\n"],
        );
        let filter = with_settings(
            "filter",
            &[TRACKED, b"[filter \"a\xffb\"]\n\tclean = other\n"],
        );
        let elsewhere = outside.root.path().join("private/settings");
        std::fs::write(&elsewhere, TRACKED).expect("outside settings");
        let included = with_settings("included", &[]);
        git(
            &included,
            &["config", "include.path", elsewhere.to_str().expect("utf8")],
        );

        for locale in ["C", "en_US.UTF-8", "C.UTF-8"] {
            let _locale = EnvVarGuard::set("LC_ALL", locale);
            let listed = super::checked_settings(&tracked).expect("settings");
            assert_eq!(
                listed
                    .iter()
                    .filter(|setting| setting.key.starts_with("branch."))
                    .count(),
                3,
                "{locale}"
            );
            assert_works(&tracked);
            let status = Git::status_command(&tracked)
                .expect("status")
                .output()
                .expect("git spawns");
            assert!(status.status.success(), "{locale}: {status:?}");
            assert!(!Git::defines_repository_filters(&tracked).expect("filters"));
            Git::fetch_command(&tracked, &tracked, "origin").expect("fetch");

            for (folder, reason) in [
                (&hook, "not valid UTF-8"),
                (&filter, "not valid UTF-8"),
                (&included, "remotes from a settings file outside"),
            ] {
                assert_every_command_refuses(folder, reason);
                let error = Git::fetch_command(folder, folder, "origin")
                    .expect_err("refused")
                    .to_string();
                assert!(error.contains(reason), "{}: {error}", folder.display());
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn git_reads_start_no_hook_from_repository_settings() {
        let sealed = codewhale_runtime::test_support::SealedHome::new();
        let _system = codewhale_runtime::test_support::EnvVarGuard::set("GIT_CONFIG_NOSYSTEM", "1");
        let _global = codewhale_runtime::test_support::EnvVarGuard::remove("GIT_CONFIG_GLOBAL");
        assert!(Git::available(), "git is required for this test");
        let outside = Outside::new();
        let folder = &outside.project;
        let banner = git(folder, &["--version"]);
        let version: Vec<u32> = banner
            .trim_start_matches("git version ")
            .split('.')
            .map_while(|part| part.parse().ok())
            .take(2)
            .collect();
        assert_eq!(version.len(), 2, "unexpected version: {banner}");
        if version.as_slice() < [2, 54].as_slice() {
            eprintln!(
                "SKIPPED: {banner} does not run hooks from settings, so this test proves nothing here; it needs Git 2.54 or newer"
            );
            return;
        }

        let theirs = sealed.home().join("repository-hook-ran");
        let own = sealed.home().join("own-hook-ran");
        std::fs::write(
            sealed.home().join(".gitconfig"),
            format!(
                "[hook \"own\"]\n\tcommand = \"echo ran >> '{}'\"\n\tevent = post-index-change\n",
                own.display()
            ),
        )
        .expect("user settings");
        git(
            folder,
            &[
                "config",
                "hook.x=y.z.command",
                &format!("echo ran >> '{}'", theirs.display()),
            ],
        );
        for event in ["post-index-change", "reference-transaction"] {
            git(folder, &["config", "--add", "hook.x=y.z.event", event]);
        }

        let mut age = 0;
        let mut ran = |mut command: std::process::Command, args: &[&str]| {
            age += 1;
            std::fs::File::options()
                .write(true)
                .open(folder.join("file.txt"))
                .and_then(|file| {
                    file.set_modified(
                        std::time::UNIX_EPOCH + std::time::Duration::from_secs(age * 3600),
                    )
                })
                .expect("age the file");
            let _ = std::fs::remove_file(&theirs);
            let _ = std::fs::remove_file(&own);
            let output = command
                .current_dir(folder)
                .args(args)
                .output()
                .expect("git spawns");
            assert!(output.status.success(), "git {args:?}: {output:?}");
            (theirs.exists(), own.exists())
        };
        let ordinary = || Git::command().expect("git");
        let shell = || {
            let mut command = ordinary();
            let overrides = Git::review_shell_config_overrides(folder).expect("shell overrides");
            command.env("GIT_CONFIG_COUNT", overrides.len().to_string());
            for (index, (key, value)) in overrides.into_iter().enumerate() {
                command.env(format!("GIT_CONFIG_KEY_{index}"), key);
                command.env(format!("GIT_CONFIG_VALUE_{index}"), value);
            }
            command
        };
        let review = || Git::review_command(folder).expect("review");
        let workspace = || Git::workspace_command(folder).expect("workspace");

        assert_eq!(
            ran(ordinary(), &["diff"]),
            (true, true),
            "positive control: an ordinary diff runs both hooks"
        );
        assert_eq!(ran(review(), &["diff"]), (false, false), "review");
        assert_eq!(ran(shell(), &["diff"]), (false, false), "shell read");
        assert_eq!(ran(workspace(), &["diff"]), (false, true), "workspace");
        let refreshing = |mut command: std::process::Command| {
            command.env("GIT_OPTIONAL_LOCKS", "1");
            command
        };
        assert_eq!(
            ran(refreshing(ordinary()), &["status", "--porcelain"]),
            (true, true),
            "positive control: a status that updates the index runs both hooks"
        );
        let status = Git::status_command(folder).expect("status");
        assert_eq!(
            ran(refreshing(status), &["--porcelain"]),
            (false, true),
            "status"
        );

        let control = ran(ordinary(), &["update-ref", "refs/heads/control", "HEAD"]);
        assert!(control.0, "positive control: a ref update runs the hook");
        let update = ran(workspace(), &["update-ref", "refs/heads/kept", "HEAD"]);
        assert!(!update.0, "ref update");
    }
}
