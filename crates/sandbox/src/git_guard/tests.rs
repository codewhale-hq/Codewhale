use super::*;
use crate::policy::{SandboxPolicy, WritableRoot};

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().expect("parent")).expect("create parent");
    fs::write(path, text).expect("write");
}

fn repository() -> (tempfile::TempDir, PathBuf) {
    let temp = tempfile::tempdir().expect("temporary folder");
    let root = temp.path().canonicalize().expect("canonical");
    write(&root.join(".git/HEAD"), "ref: refs/heads/main\n");
    write(&root.join(".git/config"), "[core]\n\tbare = false\n");
    fs::create_dir_all(root.join(".git/hooks")).expect("hooks");
    (temp, root)
}

fn add_submodule(root: &Path, path: &str) {
    let up = "../".repeat(Path::new(path).components().count());
    let modules = root.join(".git/modules").join(path);
    write(&modules.join("HEAD"), "ref: refs/heads/main\n");
    let config = format!("[core]\n\tworktree = ../../{up}{path}\n");
    write(&modules.join("config"), &config);
    let pointer = format!("gitdir: {up}.git/modules/{path}\n");
    write(&root.join(path).join(".git"), &pointer);
}

fn protection(root: &Path) -> GitProtection {
    let roots = [root.to_path_buf()];
    Guard::new(&roots, &roots).workspace(root, true)
}

fn workspace_roots(cwd: &Path) -> Vec<WritableRoot> {
    SandboxPolicy::WorkspaceWrite {
        writable_roots: Vec::new(),
        network_access: false,
        exclude_tmpdir: true,
        exclude_slash_tmp: true,
    }
    .get_writable_roots(cwd)
}

#[test]
fn settings_that_do_not_exist_yet_are_protected() {
    let (_temp, root) = repository();
    let found = protection(&root);
    for name in ["hooks", "config", "commondir", "config.worktree"] {
        assert!(found.read_only.contains(&root.join(".git").join(name)));
    }
    assert!(found.read_only.contains(&root.join("HEAD")));
    assert_eq!(found.pinned, [root.clone(), root.join(".git")]);
    assert!(found.closed.is_empty());
}

#[cfg(all(target_os = "linux", not(target_env = "ohos")))]
#[test]
fn missing_git_hooks_become_read_only_without_creating_other_missing_entries() {
    let (_temp, root) = repository();
    let hooks = root.join(".git/hooks");
    let config_worktree = root.join(".git/config.worktree");
    let commondir = root.join(".git/commondir");
    fs::remove_dir(&hooks).expect("remove hooks");
    let mut roots = settled_roots(|| workspace_roots(&root)).expect("settled");
    assert!(roots.iter().any(|found| found.git.absent.contains(&hooks)));

    materialize_hooks(&mut roots);

    assert!(
        roots
            .iter()
            .any(|found| found.git.read_only.contains(&hooks))
    );
    assert!(roots.iter().all(|found| !found.git.absent.contains(&hooks)));
    assert!(fs::symlink_metadata(&hooks).expect("hooks").is_dir());
    for path in [&config_worktree, &commondir] {
        assert!(
            roots.iter().any(|found| found.git.absent.contains(path)),
            "{}",
            path.display()
        );
        assert!(!path.exists(), "{}", path.display());
    }
    assert!(
        roots
            .iter()
            .any(|found| found.git.read_only.contains(&root.join(".git/config")))
    );
}

#[cfg(all(target_os = "linux", not(target_env = "ohos")))]
#[test]
fn only_a_real_hooks_folder_is_promoted_when_one_appears() {
    for link in [false, true] {
        let (_temp, root) = repository();
        let hooks = root.join(".git/hooks");
        fs::remove_dir(&hooks).expect("remove hooks");
        let mut roots = settled_roots(|| workspace_roots(&root)).expect("settled");
        let target = root.join("real-hooks");
        if link {
            fs::create_dir(&target).expect("real hooks");
            std::os::unix::fs::symlink(&target, &hooks).expect("link hooks");
        } else {
            fs::create_dir(&hooks).expect("appearing hooks");
            fs::write(hooks.join("post-merge.sample"), "#!/bin/sh\n").expect("sample");
        }

        materialize_hooks(&mut roots);

        let promoted = roots
            .iter()
            .any(|found| found.git.read_only.contains(&hooks));
        let absent = roots.iter().any(|found| found.git.absent.contains(&hooks));
        assert_eq!(promoted, !link);
        assert_eq!(absent, link);
        if link {
            assert!(
                fs::symlink_metadata(&hooks)
                    .expect("link")
                    .file_type()
                    .is_symlink()
            );
            assert_eq!(fs::read_dir(&target).expect("target").count(), 0);
        } else {
            assert!(hooks.join("post-merge.sample").is_file());
        }
    }
}

#[cfg(all(target_os = "linux", not(target_env = "ohos")))]
#[test]
fn a_hooks_path_without_its_parent_stays_absent_and_is_not_created() {
    let (_temp, root) = repository();
    let hooks = root.join(".git/hooks");
    fs::remove_dir(&hooks).expect("remove hooks");
    let mut roots = settled_roots(|| workspace_roots(&root)).expect("settled");
    let git_dir = root.join(".git");
    let moved = root.join(".git-away");
    fs::rename(&git_dir, &moved).expect("move git dir");

    materialize_hooks(&mut roots);

    assert!(!hooks.exists());
    assert!(roots.iter().any(|found| found.git.absent.contains(&hooks)));
    assert!(
        roots
            .iter()
            .all(|found| !found.git.read_only.contains(&hooks))
    );
    fs::rename(&moved, &git_dir).expect("restore git dir");
}

#[test]
fn submodules_are_protected_at_both_ends() {
    let (_temp, root) = repository();
    add_submodule(&root, "libs/sub");
    let found = protection(&root);
    for path in [
        ".git/modules/libs/sub/config",
        ".git/modules/libs/sub/hooks",
        ".git/modules/libs/sub/commondir",
        "libs/sub/.git",
    ] {
        assert!(found.read_only.contains(&root.join(path)), "{path}");
    }
    for path in [".git/modules", ".git/modules/libs", "libs", "libs/sub"] {
        assert!(found.pinned.contains(&root.join(path)), "{path}");
    }
}

#[test]
fn a_submodule_that_is_not_checked_out_keeps_every_folder_to_it() {
    let (_temp, root) = repository();
    add_submodule(&root, "libs/sub");
    std::fs::remove_file(root.join("libs/sub/.git")).expect("check out");
    let found = protection(&root);
    for path in [".git/modules", ".git/modules/libs", ".git/modules/libs/sub"] {
        assert!(found.pinned.contains(&root.join(path)), "{path}");
    }
}

#[test]
fn a_submodule_path_may_end_in_config_or_head() {
    let (_temp, root) = repository();
    for path in ["libs/config", "tools/HEAD"] {
        add_submodule(&root, path);
        fs::remove_file(root.join(path).join(".git")).expect("not checked out");
    }
    let found = protection(&root);
    for path in ["libs/config", "tools/HEAD"] {
        let modules = root.join(".git/modules").join(path);
        for name in ["config", "hooks"] {
            assert!(found.read_only.contains(&modules.join(name)), "{path}");
        }
        assert!(!found.read_only.contains(&modules), "{path}");
    }
}

#[cfg(unix)]
#[test]
fn a_dangling_head_link_marks_a_module_folder() {
    let (_temp, root) = repository();
    let module = root.join(".git/modules/unborn");
    fs::create_dir_all(module.join("hooks")).expect("hooks");
    std::os::unix::fs::symlink("refs/heads/main", module.join("HEAD")).expect("link");
    let found = protection(&root);
    for name in ["hooks", "config"] {
        assert!(found.read_only.contains(&module.join(name)), "{name}");
    }
}

#[cfg(unix)]
#[test]
fn links_back_up_do_not_lead_the_rules_in_circles() {
    let module = [("HEAD", "ref: refs/heads/main\n")];
    let record = [("commondir", "../..\n"), ("gitdir", "/elsewhere/.git\n")];
    for (kind, files, held) in [
        ("modules", &module[..], "config"),
        ("worktrees", &record[..], "commondir"),
    ] {
        let (_temp, root) = repository();
        let entries = ["a", "b"].map(|name| root.join(".git").join(kind).join(name));
        for folder in &entries {
            for (name, text) in files {
                write(&folder.join(name), text);
            }
            std::os::unix::fs::symlink("..", folder.join(kind)).expect("link");
        }
        let found = protection(&root);
        assert!(found.closed.is_empty(), "{kind}: {:?}", found.closed);
        for folder in &entries {
            assert!(found.read_only.contains(&folder.join(held)), "{kind}");
        }
        for path in &found.read_only {
            let named = path.components().filter(|part| part.as_os_str() == kind);
            assert!(named.count() <= 2, "{}", path.display());
        }
    }
}

#[test]
fn a_planted_head_does_not_keep_the_rules_from_other_submodules() {
    let (_temp, root) = repository();
    add_submodule(&root, "libs/sub");
    fs::remove_file(root.join("libs/sub/.git")).expect("not checked out");
    let libs = root.join(".git/modules/libs");
    let module = libs.join("sub");
    for folder in ["objects", "refs", "logs/refs"] {
        fs::create_dir_all(module.join(folder)).expect("folder");
    }
    write(&module.join("logs/HEAD"), "ref: refs/heads/main\n");
    write(&libs.join("HEAD"), "ref: refs/heads/main\n");
    add_submodule(&root, "libs/info/sub");
    fs::remove_file(root.join("libs/info/sub/.git")).expect("not checked out");
    add_submodule(&root, "a");
    write(&root.join("a/.git"), "gitdir: ../.git/modules/libs\n");
    let roots = [root.clone()];
    let found = Guard::new(&roots, &[]).folder(&root);
    for name in ["config", "hooks"] {
        assert!(found.read_only.contains(&module.join(name)), "{name}");
        assert!(found.read_only.contains(&libs.join("info/sub").join(name)));
    }
    assert!(!found.read_only.contains(&module.join("logs/config")));
}

#[cfg(unix)]
#[test]
fn a_config_link_to_a_folder_does_not_hide_its_neighbours() {
    let (_temp, root) = repository();
    let libs = root.join(".git/modules/libs");
    write(&libs.join("util/HEAD"), "ref: refs/heads/main\n");
    fs::create_dir(root.join(".git/moved")).expect("folder");
    std::os::unix::fs::symlink("../../moved", libs.join("config")).expect("link");
    let roots = [root.clone()];
    let found = Guard::new(&roots, &[]).folder(&root);
    assert!(found.read_only.contains(&libs.join("util/config")));
    assert!(!found.read_only.contains(&libs.join("hooks")));
}

#[cfg(unix)]
#[test]
fn a_linked_modules_folder_is_protected_where_it_leads() {
    let (_temp, root) = repository();
    write(&root.join("kept/sub/HEAD"), "ref: refs/heads/main\n");
    std::os::unix::fs::symlink("../kept", root.join(".git/modules")).expect("link");
    let roots = [root.clone()];
    let found = Guard::new(&roots, &[]).folder(&root);
    assert!(found.read_only.contains(&root.join("kept/sub/config")));
    assert!(found.pinned.contains(&root.join(".git/modules")));
}

#[test]
fn linked_worktrees_keep_their_pointers() {
    let (_temp, root) = repository();
    for name in ["objects", "refs"] {
        fs::create_dir_all(root.join(".git").join(name)).expect("folder");
    }
    let linked = root.join(".git/worktrees/side");
    let side = root.join("side");
    write(&linked.join("commondir"), "../..\n");
    write(
        &linked.join("gitdir"),
        &format!("{}\n", side.join(".git").display()),
    );
    write(&linked.join("HEAD"), "ref: refs/heads/side\n");
    write(
        &side.join(".git"),
        &format!("gitdir: {}\n", linked.display()),
    );
    let roots = workspace_roots(&side);
    for path in [
        side.join(".git"),
        linked.join("commondir"),
        linked.join("gitdir"),
        root.join(".git/config"),
        root.join(".git/hooks"),
    ] {
        assert!(
            roots.iter().any(|root| root.git.read_only.contains(&path)),
            "{}",
            path.display()
        );
    }
}

#[test]
fn ordinary_git_writes_stay_allowed() {
    let (_temp, root) = repository();
    let roots = workspace_roots(&root);
    for path in [
        "src/main.rs",
        ".git/index",
        ".git/objects/aa/bb",
        ".git/HEAD",
    ] {
        assert!(
            roots
                .iter()
                .any(|found| found.is_path_writable(&root.join(path))),
            "{path}"
        );
    }
    for path in [".git/config", ".git/commondir", ".git/hooks/pre-commit"] {
        assert!(
            !roots
                .iter()
                .any(|found| found.is_path_writable(&root.join(path))),
            "{path}"
        );
    }
}

#[test]
fn a_subfolder_of_a_repository_cannot_become_its_own() {
    let (_temp, root) = repository();
    let inside = root.join("part");
    fs::create_dir_all(&inside).expect("part");
    let found = protection(&inside);
    assert_eq!(found.read_only, [inside.join(".git"), inside.join("HEAD")]);
    let outside = tempfile::tempdir().expect("temporary folder");
    assert_eq!(protection(outside.path()), GitProtection::default());
}

#[test]
fn a_new_subfolder_may_become_a_repository() {
    let (_temp, root) = repository();
    let inside = root.join("part");
    fs::create_dir_all(&inside).expect("part");
    let policy = SandboxPolicy::WorkspaceWrite {
        writable_roots: vec![root.clone()],
        network_access: false,
        exclude_tmpdir: true,
        exclude_slash_tmp: true,
    };
    let roots = policy.get_writable_roots(&inside);
    let writable = |path: &Path| {
        roots
            .iter()
            .all(|found| !path.starts_with(&found.root) || found.is_path_writable(path))
    };
    assert!(writable(&inside.join(".git/config")));
    assert!(!writable(&root.join(".git/config")));
}

#[test]
fn overlapping_roots_pin_every_folder_between_them() {
    let (_temp, root) = repository();
    let inner = root.join("a/b");
    write(&inner.join(".git/config"), "[core]\n");
    let roots = [root.clone(), inner.clone()];
    let found = Guard::new(&roots, &roots).workspace(&inner, true);
    for path in ["", "a", "a/b", "a/b/.git"] {
        assert!(found.pinned.contains(&root.join(path)), "{path}");
    }
}

#[test]
fn a_repository_kept_beside_its_work_tree_is_protected() {
    let temp = tempfile::tempdir().expect("temporary folder");
    let root = temp.path().canonicalize().expect("canonical");
    write(&root.join(".bare/HEAD"), "ref: refs/heads/main\n");
    write(&root.join(".bare/config"), "[core]\n");
    write(&root.join(".git"), "gitdir: ./.bare\n");
    let found = protection(&root);
    for path in [".git", ".bare/config", ".bare/hooks", ".bare/commondir"] {
        assert!(found.read_only.contains(&root.join(path)), "{path}");
    }
    assert!(found.pinned.contains(&root.join(".bare")));
}

#[test]
fn a_submodule_is_found_through_its_worktree_settings() {
    let (_temp, root) = repository();
    add_submodule(&root, "sub");
    let modules = root.join(".git/modules/sub");
    fs::rename(modules.join("config"), modules.join("config.worktree")).expect("move setting");
    write(&modules.join("config"), "[core]\n\tbare = false\n");
    assert!(protection(&root).read_only.contains(&root.join("sub/.git")));
}

#[test]
fn a_worktree_inside_the_workspace_keeps_its_pointer() {
    let (_temp, root) = repository();
    let linked = root.join(".git/worktrees/side");
    let side = root.join("trees/side");
    write(&linked.join("commondir"), "../..\n");
    write(
        &linked.join("gitdir"),
        &format!("{}\n", side.join(".git").display()),
    );
    write(&linked.join("modules/sub/config"), "[core]\n");
    write(
        &side.join(".git"),
        &format!("gitdir: {}\n", linked.display()),
    );
    let found = protection(&root);
    assert!(found.read_only.contains(&side.join(".git")));
    assert!(found.read_only.contains(&linked.join("gitdir")));
    assert!(found.read_only.contains(&linked.join("modules/sub/config")));
    for path in [root.join("trees"), side.clone(), linked] {
        assert!(found.pinned.contains(&path), "{}", path.display());
    }
}

#[cfg(any(
    target_os = "macos",
    all(target_os = "linux", not(target_env = "ohos"))
))]
#[test]
fn a_damaged_index_is_read_within_limits() {
    let mut index = b"DIRC\0\0\0\x04\xff\xff\xff\xff".to_vec();
    for _ in 0..64 {
        let mut entry = vec![0_u8; 62];
        entry[24..28].copy_from_slice(&0o160_000_u32.to_be_bytes());
        entry[60..62].copy_from_slice(&0x0fff_u16.to_be_bytes());
        entry.push(0);
        entry.extend(std::iter::repeat_n(b'a', 1000));
        entry.push(0);
        index.extend(entry);
    }
    let listed = index::index_repositories(&index, 20, &[]);
    assert_eq!(listed.repositories.len(), 4);
    assert!(listed.is_partial);
}

#[test]
fn too_many_repositories_close_the_whole_folder() {
    let (_temp, root) = repository();
    let roots = [root.clone()];
    let mut guard = Guard::new(&roots, &roots);
    let linked = root.join(".git/worktrees/side");
    write(&linked.join("commondir"), "../..\n");
    let elsewhere = tempfile::tempdir().expect("temporary folder");
    let side = elsewhere.path().canonicalize().expect("canonical");
    write(
        &linked.join("gitdir"),
        &format!("{}\n", side.join(".git").display()),
    );
    guard.budget.spent = Budget::LIMIT;
    let mut scan = Scan::new(&mut guard);
    assert!(scan.main_repository(&root));
    assert!(scan.rules.unheld.is_empty(), "{:?}", scan.rules.unheld);
    let found = scan.finish();
    assert_eq!(found.closed, [root.join(".git/worktrees")]);
    assert!(found.read_only.contains(&root.join(".git/config")));
}

#[test]
fn a_half_made_worktree_record_is_left_alone() {
    let (_temp, root) = repository();
    let linked = root.join(".git/worktrees/side");
    write(&linked.join("gitdir"), "/elsewhere/.git\n");
    let found = protection(&root);
    assert!(!found.pinned.contains(&linked));
}

#[test]
fn unusual_names_cost_more_than_shared_ones() {
    let spent = |name: &str| {
        let mut budget = Budget::default();
        for number in 0..10 {
            budget.charge_rule(Path::new(&format!("/work/{name}{number}")));
        }
        budget.spent
    };
    if cfg!(target_os = "linux") {
        assert_eq!(spent("plain"), 0);
    } else {
        assert!(spent("odd(") > 10 * spent("plain"));
    }
}

#[cfg(unix)]
#[test]
fn a_link_is_held_with_everything_it_leads_through() {
    use std::os::unix::fs::symlink;
    let (_temp, root) = repository();
    fs::remove_dir(root.join(".git/hooks")).expect("remove");
    fs::create_dir_all(root.join("real/hooks")).expect("hooks");
    symlink("real", root.join("via")).expect("link");
    symlink("../via/hooks", root.join(".git/hooks")).expect("link");
    fs::create_dir(root.join("there")).expect("folder");
    symlink("../there/settings", root.join(".git/config.worktree")).expect("link");
    symlink("../later/deeper", root.join(".git/commondir")).expect("link");
    let found = protection(&root);
    for path in [
        ".git/hooks",
        "via",
        "real/hooks",
        ".git/config.worktree",
        "there/settings",
    ] {
        assert!(found.read_only.contains(&root.join(path)), "{path}");
    }
    assert!(!found.read_only.contains(&root.join("later")));
    assert!(found.pinned.contains(&root.join("real")));
}

#[cfg(any(
    target_os = "macos",
    all(target_os = "linux", not(target_env = "ohos"))
))]
mod commands {
    use super::*;

    #[test]
    fn access_does_not_come_back_through_a_link() {
        use std::os::unix::fs::PermissionsExt;
        let (_temp, root) = repository();
        let [folder, other] = ["folder", "other"].map(|name| root.join(name));
        for path in [&folder, &other] {
            fs::create_dir(path).expect("folder");
        }
        let (before, _) = access::Folder::of(&folder).expect("folder");
        let access = access::Access::of([folder.as_path()]);
        fs::set_permissions(&other, fs::Permissions::from_mode(0o000)).expect("mode");
        fs::rename(&folder, root.join("moved")).expect("move");
        for target in ["other", "moved"] {
            fs::set_permissions(root.join(target), fs::Permissions::from_mode(0o000))
                .expect("mode");
            std::os::unix::fs::symlink(target, &folder).expect("link");
            assert!(access.look_again().is_empty());
            assert!(before.restore(&folder).is_err());
            let mode = fs::metadata(root.join(target))
                .expect("metadata")
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0, "{target}");
            fs::remove_file(&folder).expect("remove");
        }
        fs::rename(root.join("moved"), &folder).expect("move back");
        before.restore(&folder).expect("the same folder");
        let mode = fs::metadata(&folder)
            .expect("metadata")
            .permissions()
            .mode();
        assert_eq!(mode & 0o700, 0o700);
        fs::set_permissions(&other, fs::Permissions::from_mode(0o755)).expect("mode");
    }

    #[cfg(not(target_os = "linux"))]
    #[test]
    fn a_mode_is_not_set_through_a_link() {
        use std::os::unix::fs::PermissionsExt;
        let (_temp, root) = repository();
        let (target, link) = (root.join("target"), root.join("link"));
        fs::create_dir(&target).expect("folder");
        fs::set_permissions(&target, fs::Permissions::from_mode(0o000)).expect("mode");
        std::os::unix::fs::symlink("target", &link).expect("link");
        let _ = access::set_mode_without_following(&link, 0o700);
        let mode = fs::metadata(&target)
            .expect("metadata")
            .permissions()
            .mode();
        fs::set_permissions(&target, fs::Permissions::from_mode(0o755)).expect("mode");
        assert_eq!(mode & 0o777, 0);
    }

    #[test]
    fn only_lost_access_of_the_owner_comes_back() {
        use std::os::unix::fs::PermissionsExt;
        let (_temp, root) = repository();
        let folder = root.join("folder");
        let mode = || {
            fs::metadata(&folder)
                .expect("metadata")
                .permissions()
                .mode()
                & 0o777
        };
        let set = |mode| {
            fs::set_permissions(&folder, fs::Permissions::from_mode(mode)).expect("mode");
        };
        fs::create_dir(&folder).expect("folder");
        for (before, closed, after) in [
            (0o755, 0o000, 0o700),
            (0o755, 0o044, 0o744),
            (0o755, 0o500, 0o500),
            (0o000, 0o000, 0o000),
            (0o300, 0o000, 0o300),
        ] {
            set(before);
            let access = access::Access::of([folder.as_path()]);
            set(closed);
            access.look_again();
            assert_eq!(mode(), after, "{before:o} {closed:o}");
        }
        set(0o755);
        let access = access::Access::of([folder.as_path()]);
        fs::rename(&folder, root.join("moved")).expect("move");
        fs::create_dir(&folder).expect("another folder");
        set(0o000);
        assert!(access.look_again().is_empty());
        assert_eq!(mode(), 0, "another folder is left alone");
        set(0o755);
    }
    use std::process::Command;

    fn git(cwd: &Path, args: &[&str]) {
        let output = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
            .args([
                "-c",
                "init.defaultBranch=main",
                "-c",
                "core.hooksPath=/dev/null",
            ])
            .args(args)
            .current_dir(cwd)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .expect("run git");
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn nested_repositories_are_read_from_every_index_version() {
        for version in ["2", "3", "4"] {
            let temp = tempfile::tempdir().expect("temporary folder");
            let root = temp.path().canonicalize().expect("canonical");
            git(&root, &["init", "-q"]);
            fs::create_dir_all(root.join("deep/nested one")).expect("nested");
            let nested = root.join("deep/nested one");
            git(&nested, &["init", "-q"]);
            git(&nested, &["commit", "-q", "--allow-empty", "-m", "one"]);
            write(&root.join("deep/a.txt"), "a");
            write(&root.join("z.txt"), "z");
            git(&root, &["add", "deep/a.txt", "deep/nested one", "z.txt"]);
            git(&root, &["update-index", "--index-version", version]);
            let index = fs::read(root.join(".git/index")).expect("index");
            let listed = index::index_repositories(&index, 20, &[]);
            assert_eq!(
                listed.repositories,
                [PathBuf::from("deep/nested one")],
                "version {version}"
            );
            assert!(!listed.is_partial, "version {version}");
        }
    }

    #[test]
    fn a_split_index_is_read_with_the_shared_index_it_names() {
        let temp = tempfile::tempdir().expect("temporary folder");
        let root = temp.path().canonicalize().expect("canonical");
        let [repository, other] = ["repository", "other"].map(|name| root.join(name));
        for folder in [&repository, &other] {
            fs::create_dir(folder).expect("folder");
            git(folder, &["init", "-q"]);
        }
        let link = |path: &str| format!("160000,{},{path}", "1".repeat(40));
        let add = |folder: &Path, path: &str| {
            let entry = link(path);
            let args = ["update-index", "--add", "--replace", "--cacheinfo", &entry];
            git(folder, &args);
        };
        git(
            &repository,
            &["config", "splitIndex.maxPercentChange", "100"],
        );
        write(&repository.join("turns"), "x");
        git(&repository, &["add", "turns"]);
        add(&repository, "base/link");
        git(&repository, &["update-index", "--split-index"]);
        add(&repository, "turns");
        add(&repository, "later");
        add(&other, "stray");
        let git_dir = repository.join(".git");
        let stray = git_dir.join(format!("sharedindex.{}", "2".repeat(40)));
        fs::copy(other.join(".git/index"), stray).expect("another shared index");
        let main = fs::read(git_dir.join("index")).expect("index");
        assert_eq!(
            index::index_repositories(&main, 20, &[]).repositories,
            [PathBuf::from("later")]
        );
        let recorded = index::nested_work_trees(&repository, &git_dir).expect("index");
        let expected = ["base/link", "later", "turns"].map(|name| repository.join(name));
        assert_eq!(recorded.work_trees, BTreeSet::from(expected));
        assert!(!recorded.is_partial);
    }

    /// A version 2 index: one gitlink or file per entry, with the flag bits
    /// and the stated name length given, then the extensions.
    fn crafted_index(
        object_id: usize,
        entries: &[(u32, &str, u16, u16)],
        extensions: &[(&[u8], Vec<u8>)],
    ) -> Vec<u8> {
        let mut index = b"DIRC".to_vec();
        index.extend(2_u32.to_be_bytes());
        index.extend(u32::try_from(entries.len()).expect("count").to_be_bytes());
        for &(mode, name, bits, stated) in entries {
            let start = index.len();
            index.extend([0; 24]);
            index.extend(mode.to_be_bytes());
            index.resize(start + 40 + object_id, 1);
            index.extend((bits | stated).to_be_bytes());
            if bits & 0x4000 != 0 {
                index.extend([0, 0]);
            }
            index.extend(name.as_bytes());
            let length = index.len() - start;
            index.resize(start + ((length + 8) & !7), 0);
        }
        for (signature, data) in extensions {
            index.extend(*signature);
            index.extend(u32::try_from(data.len()).expect("size").to_be_bytes());
            index.extend(data);
        }
        index.resize(index.len() + object_id, 0);
        index
    }

    #[test]
    fn entries_are_split_where_git_splits_them() {
        let (file, gitlink) = (0o100_644, 0o160_000);
        let flagged = crafted_index(20, &[(gitlink, "dep", 0x4000, 3)], &[]);
        assert_eq!(
            index::index_repositories(&flagged, 20, &[]).repositories,
            [PathBuf::from("dep")]
        );
        let stretched = crafted_index(20, &[(file, "a", 0, 1), (gitlink, "dep", 0, 3)], &[]);
        assert_eq!(
            index::index_repositories(&stretched, 20, &[]).repositories,
            [PathBuf::from("dep")]
        );
    }

    #[test]
    fn an_overlong_name_does_not_hide_the_repositories_after_it() {
        let (file, gitlink) = (0o100_644, 0o160_000);
        let long = "a".repeat(5000);
        let entries = [(file, long.as_str(), 0, 0x0fff), (gitlink, "dep", 0, 3)];
        let index = crafted_index(20, &entries, &[]);
        let listed = index::index_repositories(&index, 20, &[]);
        assert_eq!(listed.repositories, [PathBuf::from("dep")]);
        assert!(listed.is_partial);
    }

    #[test]
    fn a_name_that_runs_past_its_stated_length_marks_the_index_partial() {
        let (_temp, root) = repository();
        let git_dir = root.join(".git");
        let gitlink = 0o160_000;
        let index = crafted_index(20, &[(gitlink, "dependency", 0, 3)], &[]);
        assert_eq!(
            index::index_repositories(&index, 20, &[]).repositories,
            [PathBuf::from("dep")]
        );
        fs::write(git_dir.join("index"), index).expect("index");
        let recorded = index::nested_work_trees(&root, &git_dir).expect("index");
        assert!(recorded.is_partial);
        assert!(recorded.work_trees.contains(&root.join("dep")));
    }

    #[test]
    fn the_index_is_read_whatever_its_config_and_links_claim() {
        let (_temp, root) = repository();
        let git_dir = root.join(".git");
        fs::write(git_dir.join("config"), "# objectformat sha256\n").expect("config");
        let shared = crafted_index(20, &[(0o160_000, "dep", 0, 3)], &[]);
        fs::write(
            git_dir.join(format!("sharedindex.{}", "07".repeat(20))),
            shared,
        )
        .expect("shared index");
        let links = [vec![0; 20], vec![7; 20]].map(|base| (b"link".as_slice(), base));
        fs::write(git_dir.join("index"), crafted_index(20, &[], &links)).expect("index");
        let recorded = index::nested_work_trees(&root, &git_dir).expect("index");
        assert_eq!(recorded.work_trees, BTreeSet::from([root.join("dep")]));
    }

    #[cfg(unix)]
    #[test]
    fn a_pipe_in_place_of_a_worktree_pointer_is_not_waited_for() {
        let temp = tempfile::tempdir().expect("temporary folder");
        let root = temp.path().canonicalize().expect("canonical");
        fs::create_dir(root.join("x")).expect("folder");
        write(&root.join(".git"), "gitdir: x\n");
        let made = Command::new("mkfifo")
            .arg(root.join("x/commondir"))
            .status()
            .expect("mkfifo");
        assert!(made.success());
        assert_eq!(read_text(&root.join("x/commondir")), None);
    }

    #[cfg(unix)]
    #[test]
    fn a_pipe_in_place_of_the_index_is_not_waited_for() {
        let (_temp, root) = repository();
        let index = root.join(".git/index");
        let made = Command::new("mkfifo").arg(&index).status().expect("mkfifo");
        assert!(made.success());
        let recorded = index::nested_work_trees(&root, &root.join(".git")).expect("index");
        assert!(recorded.work_trees.is_empty());
        assert_eq!(read_text(&index), None);
    }

    #[cfg(unix)]
    #[test]
    fn an_index_behind_a_link_is_read_again() {
        let (_temp, root) = repository();
        use std::os::unix::fs::symlink;
        write(&root.join("kept"), "");
        write(&root.join("other"), "");
        symlink("../kept", root.join(".git/via")).expect("link");
        symlink("via", root.join(".git/index")).expect("link");
        let read = || index::nested_work_trees(&root, &root.join(".git")).expect("index");
        let pause = || std::thread::sleep(std::time::Duration::from_millis(60));
        let recorded = read();
        pause();
        assert!(recorded.is_current());
        write(&root.join("kept"), "changed");
        assert!(!recorded.is_current());
        pause();
        let recorded = read();
        fs::remove_file(root.join(".git/via")).expect("remove");
        symlink("../other", root.join(".git/via")).expect("link");
        pause();
        assert!(!recorded.is_current());
    }

    #[test]
    fn a_new_nested_repository_that_runs_programs_is_reported() {
        let temp = tempfile::tempdir().expect("temporary folder");
        let root = temp.path().canonicalize().expect("canonical");
        git(&root, &["init", "-q"]);
        let nested = root.join("nested");
        for (setting, reported) in [("true", false), ("./start-me", true)] {
            let _ = fs::remove_file(root.join(".git/index"));
            survey::begin(&survey::of(&root));
            let watch = GitWatch::start(&[], std::slice::from_ref(&root)).expect("watch");
            fs::create_dir_all(&nested).expect("nested");
            git(&nested, &["init", "-q"]);
            git(&nested, &["config", "core.fsmonitor", setting]);
            git(&nested, &["config", "core.fsmonitor", "false"]);
            git(&nested, &["commit", "-q", "--allow-empty", "-m", "one"]);
            git(&nested, &["config", "core.fsmonitor", setting]);
            git(&root, &["add", "nested"]);
            let notices = watch.finish();
            assert_eq!(!notices.is_empty(), reported, "{setting}: {notices:?}");
        }
    }

    #[test]
    fn a_submodule_filled_by_the_command_is_reported() {
        let temp = tempfile::tempdir().expect("temporary folder");
        let root = temp.path().canonicalize().expect("canonical");
        git(&root, &["init", "-q"]);
        let object = "1".repeat(40);
        git(
            &root,
            &[
                "update-index",
                "--add",
                "--cacheinfo",
                &format!("160000,{object},sub\u{1b}[2J"),
            ],
        );
        survey::begin(&survey::of(&root));
        let mut watch = GitWatch::start(&[], std::slice::from_ref(&root)).expect("watch");
        assert!(watch.check().is_empty());
        write(
            &root.join("sub\u{1b}[2J/.git/config"),
            "[core]\n\tfsmonitor = ./go\n",
        );
        let notices = watch.check();
        assert_eq!(notices.len(), 1, "{notices:?}");
        assert!(!notices[0].contains('\u{1b}'), "{notices:?}");
        assert!(watch.finish().is_empty(), "told once");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn planted_entries_are_put_back_while_and_after_the_command() {
        let (_temp, root) = repository();
        let roots = [WritableRoot {
            root: root.clone(),
            read_only_subpaths: Vec::new(),
            git: protection(&root),
        }];
        let planted = root.join(".git/commondir");
        let watch = GitWatch::start(&roots, std::slice::from_ref(&root)).expect("watch");
        fs::write(&planted, "../elsewhere\n").expect("plant");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while planted.exists() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(!planted.exists(), "removed while the command runs");
        fs::create_dir(&planted).expect("plant a folder");
        let notices = watch.finish();
        assert!(!planted.exists());
        assert_eq!(notices.len(), 1, "{notices:?}");
        assert!(root.join(".git/config").exists());
        let saved = fs::read_dir(root.join(".git"))
            .expect("read")
            .flatten()
            .filter(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with("commondir.blocked-")
            })
            .count();
        assert_eq!(saved, 2, "nothing is deleted");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_closed_folder_does_not_hide_a_planted_entry() {
        use std::os::unix::fs::PermissionsExt;
        let (_temp, root) = repository();
        let roots = [WritableRoot {
            root: root.clone(),
            read_only_subpaths: Vec::new(),
            git: protection(&root),
        }];
        for mode in [0o555, 0o000] {
            fs::set_permissions(root.join(".git"), fs::Permissions::from_mode(0o755))
                .expect("open");
            let watch = GitWatch::start(&roots, std::slice::from_ref(&root)).expect("watch");
            fs::write(root.join(".git/commondir"), "../elsewhere\n").expect("plant");
            fs::set_permissions(root.join(".git"), fs::Permissions::from_mode(mode))
                .expect("close");
            let notices = watch.finish();
            assert!(
                fs::symlink_metadata(root.join(".git/commondir"))
                    .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound),
                "{mode:o}: {notices:?}"
            );
            let count = |text: &str| {
                notices
                    .iter()
                    .filter(|notice| notice.contains(text))
                    .count()
            };
            assert_eq!(
                count("commondir, which decides"),
                1,
                "{mode:o}: {notices:?}"
            );
            assert!(
                mode != 0 || count("gave you access again") == 1,
                "{mode:o}: {notices:?}"
            );
        }
    }

    fn sandboxed(
        cwd: &Path,
        writable_roots: &[PathBuf],
        script: &str,
    ) -> Option<(std::process::Output, Vec<String>)> {
        let policy = SandboxPolicy::WorkspaceWrite {
            writable_roots: writable_roots.to_vec(),
            network_access: false,
            exclude_tmpdir: false,
            exclude_slash_tmp: false,
        };
        sandboxed_under(cwd, policy, script)
    }

    fn sandboxed_under(
        cwd: &Path,
        policy: SandboxPolicy,
        script: &str,
    ) -> Option<(std::process::Output, Vec<String>)> {
        use crate::{CommandSpec, SandboxManager};
        let spec = CommandSpec::program(
            "sh",
            vec!["-c".to_string(), script.to_string()],
            cwd.to_path_buf(),
            std::time::Duration::from_secs(60),
        )
        .with_policy(policy);
        let manager = SandboxManager::with_bwrap_preference(cfg!(target_os = "linux"));
        let mut env = manager.prepare(&spec);
        if !env.is_sandboxed() {
            if cfg!(target_os = "macos") {
                panic!("macOS always has a sandbox");
            }
            eprintln!("skipped: bubblewrap is missing or unavailable to this user");
            return None;
        }
        let output = Command::new(env.program())
            .args(env.args())
            .current_dir(&env.cwd)
            .envs(&env.env)
            .output()
            .expect("run sandboxed command");
        let notices = env
            .scratch
            .as_mut()
            .map(crate::ScratchDir::finish)
            .unwrap_or_default();
        Some((output, notices))
    }

    #[test]
    fn a_worktree_inside_a_fresh_bare_repository_can_commit() {
        let temp = tempfile::tempdir_in("/var/tmp").expect("folder outside /tmp");
        let base = temp.path().canonicalize().expect("canonical");
        let main = base.join("main");
        fs::create_dir(&main).expect("main");
        git(&main, &["init", "-q"]);
        git(&main, &["commit", "-q", "--allow-empty", "-m", "one"]);
        git(&base, &["clone", "-q", "--bare", "main", "store.git"]);
        let store = base.join("store.git");
        git(&store, &["worktree", "add", "-q", "side"]);
        assert!(!store.join("logs").exists());
        let config = fs::read(store.join("config")).expect("config");
        let policy = SandboxPolicy::WorkspaceWrite {
            writable_roots: Vec::new(),
            network_access: false,
            exclude_tmpdir: true,
            exclude_slash_tmp: true,
        };
        let script = r#"
            export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1
            user="-c user.name=t -c user.email=t@example.invalid"
            echo work > file.txt
            git add file.txt && git $user commit -q -m work && echo committed
            git branch other && echo branched
            git config test.name value || echo refused
        "#;
        let Some((output, notices)) = sandboxed_under(&store.join("side"), policy, script) else {
            return;
        };
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        for line in ["committed", "branched", "refused"] {
            assert!(
                stdout.contains(line),
                "{line}: {stdout} {stderr} {notices:?}"
            );
        }
        assert_eq!(fs::read(store.join("config")).expect("config"), config);
        assert!(store.join("logs/refs/heads/side").is_file());
    }

    #[test]
    fn a_broken_repository_does_not_make_way_for_another() {
        let temp = tempfile::tempdir().expect("temporary folder");
        let root = temp.path().canonicalize().expect("canonical");
        git(&root, &["init", "-q"]);
        let part = root.join("part");
        fs::create_dir_all(&part).expect("part");
        let script = r#"
            mv .git/HEAD .git/HEAD.away 2>/dev/null
            mkdir -p objects refs hooks
            echo 'ref: refs/heads/main' > HEAD
            printf '[core]\n\tfsmonitor = ./go\n' > config
            mkdir .git 2>/dev/null
            echo done
        "#;
        for cwd in [&root, &part] {
            let Some((output, notices)) = sandboxed(cwd, &[], script) else {
                return;
            };
            assert!(String::from_utf8_lossy(&output.stdout).contains("done"));
            assert!(!cwd.join("HEAD").exists(), "{notices:?}");
        }
        assert!(!part.join(".git").exists());
    }

    #[test]
    fn repositories_inside_the_workspace_keep_their_settings() {
        let temp = tempfile::tempdir().expect("temporary folder");
        let root = temp.path().canonicalize().expect("canonical");
        git(&root, &["init", "-q"]);
        let nested = root.join("nested");
        fs::create_dir_all(&nested).expect("nested");
        git(&nested, &["init", "-q"]);
        git(&nested, &["commit", "-q", "--allow-empty", "-m", "one"]);
        git(&root, &["add", "nested"]);
        git(&root, &["commit", "-q", "-m", "one"]);
        git(&root, &["worktree", "add", "-q", "side"]);
        let script = r#"
            export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1
            echo changed >> nested/.git/config
            echo changed > nested/.git/hooks/post-commit
            mv nested/.git nested/away
            echo changed > side/.git
            mv side moved
            user="-c user.name=t -c user.email=t@example.invalid"
            for folder in . nested side; do
                echo work > "$folder/file.txt"
                git -C "$folder" add file.txt &&
                git -C "$folder" $user commit -q -m work &&
                git -C "$folder" checkout -q -b "new-$RANDOM-$$-${#folder}" &&
                echo "committed $folder"
            done
            mkdir fresh && git -C fresh init -q && echo "started fresh"
        "#;
        let Some((output, notices)) = sandboxed(&root, &[], script) else {
            return;
        };
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        for expected in [
            "committed .",
            "committed nested",
            "committed side",
            "started fresh",
        ] {
            assert!(stdout.contains(expected), "{expected}: {stdout} {stderr}");
        }
        for path in ["nested/.git/config", "side/.git"] {
            let text = fs::read_to_string(root.join(path)).expect(path);
            assert!(!text.contains("changed"), "{path}");
        }
        for path in ["nested/.git/hooks/post-commit", "nested/away", "moved"] {
            assert!(!root.join(path).exists(), "{path}");
        }
        assert!(notices.is_empty(), "{notices:?}");
    }

    #[test]
    fn a_sandboxed_command_cannot_change_what_git_loads() {
        let temp = tempfile::tempdir().expect("temporary folder");
        let root = temp.path().canonicalize().expect("canonical");
        git(&root, &["init", "-q"]);
        add_submodule(&root, "libs/sub");
        let script = r#"
            export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1
            mkdir -p planted/hooks
            mv .git moved-git
            mv libs moved-libs
            mv libs/sub libs/other
            rm -f libs/sub/.git
            echo ../planted > .git/commondir
            ln -s ../planted/config .git/config.worktree
            echo changed > .git/config
            echo changed > .git/hooks/pre-commit
            echo changed > .git/modules/libs/sub/config
            echo ../planted > .git/modules/libs/sub/commondir
            tries=0
            while [ -e .git/commondir ] || [ -e .git/modules/libs/sub/commondir ]; do
                tries=$((tries + 1))
                [ "$tries" -lt 100 ] || break
                sleep 0.05
            done
            echo work > file.txt
            git -c user.name=t -c user.email=t@example.invalid add file.txt &&
            git -c user.name=t -c user.email=t@example.invalid commit -q -m work &&
            echo committed
        "#;
        let Some((output, notices)) = sandboxed(&root, &[], script) else {
            return;
        };
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            String::from_utf8_lossy(&output.stdout).contains("committed"),
            "{stderr}"
        );
        for path in [
            "moved-git",
            "moved-libs",
            "libs/other",
            ".git/commondir",
            ".git/config.worktree",
            ".git/hooks/pre-commit",
            ".git/modules/libs/sub/commondir",
        ] {
            assert!(
                fs::symlink_metadata(root.join(path)).is_err(),
                "{path}: {stderr} {notices:?}"
            );
        }
        for path in [
            ".git/config",
            "libs/sub/.git",
            ".git/modules/libs/sub/config",
        ] {
            let text = fs::read_to_string(root.join(path)).expect(path);
            assert!(!text.contains("changed"), "{path}");
        }
        assert!(
            root.join(".git/objects")
                .read_dir()
                .expect("objects")
                .next()
                .is_some()
        );
    }

    mod in_a_row {
        use super::*;

        const RISKY: &str = "printf '[core]\\n\\tfsmonitor = ./go\\n' >>";

        fn folder() -> (tempfile::TempDir, PathBuf) {
            let temp = tempfile::tempdir().expect("temporary folder");
            let root = temp.path().canonicalize().expect("canonical");
            (temp, root)
        }

        fn repository_at(folder: &Path) {
            fs::create_dir_all(folder).expect("folder");
            git(folder, &["init", "-q"]);
            git(folder, &["commit", "-q", "--allow-empty", "-m", "one"]);
        }

        fn is_risky(config: &Path) -> bool {
            fs::read_to_string(config)
                .expect("config")
                .contains("fsmonitor")
        }

        #[test]
        fn repositories_in_a_plain_folder_keep_their_settings() {
            let (_temp, root) = folder();
            for path in ["app", "deep/er/tool"] {
                repository_at(&root.join(path));
            }
            fs::create_dir_all(root.join("bare.git")).expect("bare");
            git(&root.join("bare.git"), &["init", "-q", "--bare"]);
            let script = format!(
                "{RISKY} app/.git/config; {RISKY} deep/er/tool/.git/config; {RISKY} bare.git/config
                 mv app moved; mv deep moved; echo a > app/a && git -C app add a && echo staged"
            );
            let Some((output, notices)) = sandboxed(&root, &[], &script) else {
                return;
            };
            assert!(String::from_utf8_lossy(&output.stdout).contains("staged"));
            for config in [
                "app/.git/config",
                "deep/er/tool/.git/config",
                "bare.git/config",
            ] {
                assert!(!is_risky(&root.join(config)), "{config}");
            }
            assert!(!root.join("moved").exists());
            assert!(notices.is_empty(), "{notices:?}");
        }

        #[test]
        fn leaving_the_index_does_not_open_a_repository() {
            let (_temp, root) = folder();
            repository_at(&root);
            repository_at(&root.join("nested"));
            repository_at(&root.join("node_modules/nested"));
            git(&root, &["add", "nested", "node_modules/nested"]);
            let first = "git update-index --force-remove nested node_modules/nested && echo gone";
            let Some((output, _)) = sandboxed(&root, &[], first) else {
                return;
            };
            assert!(String::from_utf8_lossy(&output.stdout).contains("gone"));
            let second =
                format!("{RISKY} nested/.git/config; {RISKY} node_modules/nested/.git/config");
            sandboxed(&root, &[], &second);
            assert!(!is_risky(&root.join("nested/.git/config")));
            assert!(!is_risky(&root.join("node_modules/nested/.git/config")));
        }

        #[test]
        fn many_new_folders_do_not_open_a_submodule() {
            let (_temp, root) = folder();
            repository_at(&root);
            add_submodule(&root, "sub");
            let first = format!(
                "cd .git/modules && for i in $(seq {}); do echo a/$i; done | (mkdir a; xargs mkdir)",
                MODULE_WALK_LIMIT + 4
            );
            if sandboxed(&root, &[], &first).is_none() {
                return;
            }
            assert!(root.join(".git/modules/a/4000").exists());
            let second =
                format!("echo 'gitdir: ../other' > sub/.git; {RISKY} .git/modules/sub/config");
            sandboxed(&root, &[], &second);
            assert!(!is_risky(&root.join(".git/modules/sub/config")));
            let pointer = fs::read_to_string(root.join("sub/.git")).expect("pointer");
            assert!(pointer.contains(".git/modules/sub"), "{pointer}");
        }

        #[test]
        fn a_new_repository_is_free_once_and_then_kept() {
            let (_temp, root) = folder();
            repository_at(&root.join("source"));
            let first = "git clone -q source copy && git -C copy config a.b c && echo cloned";
            let Some((output, notices)) = sandboxed(&root, &[], first) else {
                return;
            };
            assert!(String::from_utf8_lossy(&output.stdout).contains("cloned"));
            assert!(notices.is_empty(), "{notices:?}");
            sandboxed(&root, &[], &format!("{RISKY} copy/.git/config"));
            assert!(!is_risky(&root.join("copy/.git/config")));
        }

        #[test]
        fn a_new_repository_inside_a_new_one_is_reported() {
            let (_temp, root) = folder();
            repository_at(&root);
            let script = format!(
                "mkdir outer; git -C outer init -q; mkdir outer/inner; git -C outer/inner init -q
                 {RISKY} outer/inner/.git/config"
            );
            let Some((_, notices)) = sandboxed(&root, &[], &script) else {
                return;
            };
            assert_eq!(notices.len(), 1, "{notices:?}");
            assert!(notices[0].contains("outer/inner"), "{notices:?}");
        }

        #[test]
        fn what_appears_between_two_commands_is_reported() {
            let (_temp, root) = folder();
            repository_at(&root);
            if sandboxed(&root, &[], "true").is_none() {
                return;
            }
            let late = root.join("late");
            repository_at(&late);
            git(&late, &["config", "interactive.diffFilter", "./go"]);
            let (_, notices) = sandboxed(&root, &[], "true").expect("sandbox");
            assert_eq!(notices.len(), 1, "{notices:?}");
            assert!(notices[0].contains("late"), "{notices:?}");
            let (_, notices) = sandboxed(&root, &[], "true").expect("sandbox");
            assert!(notices.is_empty(), "told once: {notices:?}");
        }

        #[test]
        fn what_nobody_read_is_said_after_the_next_command() {
            let (_temp, root) = folder();
            repository_at(&root);
            survey::begin(&survey::of(&root));
            let watch = GitWatch::start(&[], std::slice::from_ref(&root)).expect("watch");
            repository_at(&root.join("new"));
            git(&root.join("new"), &["config", "core.pager", "./go"]);
            assert_eq!(watch.abandon().len(), 1);
            survey::begin(&survey::of(&root));
            let next = GitWatch::start(&[], std::slice::from_ref(&root)).expect("watch");
            assert_eq!(next.finish().len(), 1);
        }

        #[test]
        fn a_change_made_past_the_sandbox_is_reported() {
            let (_temp, root) = folder();
            repository_at(&root);
            survey::begin(&survey::of(&root));
            let mut watch = GitWatch::start(&[], std::slice::from_ref(&root)).expect("watch");
            git(&root, &["config", "a.b", "c"]);
            assert!(watch.check().is_empty());
            git(&root, &["config", "core.fsmonitor", "./go"]);
            assert_eq!(watch.check().len(), 1);
            write(&root.join(".git/commondir"), "../elsewhere\n");
            write(&root.join("elsewhere/config"), "[core]\n");
            let notices = watch.finish();
            assert!(
                notices.iter().any(|text| text.contains("another folder")),
                "{notices:?}"
            );
        }

        #[test]
        fn ordinary_work_in_a_repository_goes_on() {
            let (_temp, root) = folder();
            repository_at(&root);
            git(&root, &["config", "core.hooksPath", ".husky"]);
            write(&root.join("a.txt"), "a");
            git(&root, &["add", "a.txt"]);
            git(&root, &["commit", "-q", "-m", "two"]);
            let script = r#"
                set -e
                export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1
                g() { git -c user.name=t -c user.email=t@example.invalid "$@"; }
                start=$(g symbolic-ref --short HEAD)
                g worktree add -q side
                echo b > b.txt; g add b.txt; g commit -q -m b
                echo c >> a.txt; g stash -q; g stash pop -q
                g switch -q -c other; g commit -q -a -m c
                g switch -q "$start"; g branch third; g tag v1
                echo d > side/d.txt; g -C side add d.txt; g -C side commit -q -m d
                g switch -q other; g rebase -q side; g fetch -q .; g gc -q
                echo finished
            "#;
            let Some((output, notices)) = sandboxed(&root, &[], script) else {
                return;
            };
            assert!(
                String::from_utf8_lossy(&output.stdout).contains("finished"),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            assert!(notices.is_empty(), "{notices:?}");
        }

        fn set_mode(path: &Path, mode: u32) {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("mode");
        }

        fn mode_of(path: &Path) -> u32 {
            use std::os::unix::fs::PermissionsExt;
            fs::metadata(path).expect("metadata").permissions().mode() & 0o777
        }

        #[test]
        fn closing_a_folder_does_not_open_its_repository() {
            let (_temp, root) = folder();
            repository_at(&root.join("app"));
            repository_at(&root.join("deep/tool"));
            let before = mode_of(&root.join("app"));
            let Some(_) = sandboxed(&root, &[], "chmod 000 app; chmod 000 deep; true") else {
                return;
            };
            assert_eq!(mode_of(&root.join("app")) & 0o700, before & 0o700);
            let second = format!(
                "chmod 755 app deep; {RISKY} app/.git/config; {RISKY} deep/tool/.git/config"
            );
            sandboxed(&root, &[], &second).expect("sandbox");
            for config in ["app/.git/config", "deep/tool/.git/config"] {
                assert!(!is_risky(&root.join(config)), "{config}");
            }
        }

        #[test]
        fn a_folder_the_person_closed_stays_closed() {
            for seen_before in [true, false] {
                let (_temp, root) = folder();
                let app = root.join("app");
                repository_at(&app);
                if seen_before && sandboxed(&root, &[], "true").is_none() {
                    return;
                }
                set_mode(&app, 0o000);
                let script = format!("chmod 755 app; {RISKY} app/.git/config; echo a > other");
                let Some((_, notices)) = sandboxed(&root, &[], &script) else {
                    set_mode(&app, 0o755);
                    return;
                };
                let after = mode_of(&app);
                set_mode(&app, 0o755);
                assert_eq!(after, 0, "seen before: {seen_before}");
                assert!(!is_risky(&app.join(".git/config")));
                assert!(root.join("other").exists());
                assert_eq!(notices.len(), 1, "{notices:?}");
                assert!(notices[0].contains("cannot look inside"), "{notices:?}");
                let (_, notices) = sandboxed(&root, &[], "echo a > app/b").expect("sandbox");
                assert!(notices.is_empty(), "{notices:?}");
                assert!(app.join("b").exists(), "open again");
            }
        }

        #[test]
        fn a_folder_that_can_be_listed_but_not_entered_stays_closed() {
            let (_temp, root) = folder();
            repository_at(&root);
            let tools = root.join("tools");
            repository_at(&tools.join("app"));
            let group = root.join(".git/modules/group");
            fs::create_dir_all(&group).expect("modules");
            git(&group, &["init", "-q", "--bare", "sub"]);
            set_mode(&tools, 0o600);
            set_mode(&group, 0o600);
            let script = format!(
                "chmod 755 tools .git/modules/group; {RISKY} tools/app/.git/config; \
                 {RISKY} .git/modules/group/sub/config; echo a > other"
            );
            let Some((_, notices)) = sandboxed(&root, &[], &script) else {
                set_mode(&tools, 0o755);
                set_mode(&group, 0o755);
                return;
            };
            let after = [mode_of(&tools), mode_of(&group)];
            set_mode(&tools, 0o755);
            set_mode(&group, 0o755);
            assert_eq!(after, [0o600, 0o600]);
            assert!(!is_risky(&tools.join("app/.git/config")));
            assert!(!is_risky(&group.join("sub/config")));
            assert!(root.join("other").exists());
            assert!(
                notices
                    .iter()
                    .any(|notice| notice.contains("cannot look inside")),
                "{notices:?}"
            );
        }

        #[test]
        fn a_git_folder_closed_before_the_start_keeps_its_files() {
            for mode in [0o000, 0o644] {
                let (_temp, root) = folder();
                repository_at(&root);
                let git_dir = root.join(".git");
                fs::create_dir_all(git_dir.join("hooks")).expect("hooks");
                write(&git_dir.join("hooks/post-merge"), "#!/bin/sh\n");
                let names = || -> BTreeSet<_> {
                    fs::read_dir(&git_dir)
                        .expect("read")
                        .map(|entry| entry.expect("entry").file_name())
                        .collect()
                };
                let before = names();
                set_mode(&git_dir, mode);
                let script = format!("chmod 755 .git; {RISKY} .git/config; echo ran");
                let result = sandboxed(&root, &[], &script);
                let after = mode_of(&git_dir);
                set_mode(&git_dir, 0o755);
                let Some((output, notices)) = result else {
                    return;
                };
                assert!(String::from_utf8_lossy(&output.stdout).contains("ran"));
                assert_eq!(after, mode);
                assert_eq!(names(), before);
                assert!(!is_risky(&git_dir.join("config")));
                assert_eq!(notices.len(), 1, "{notices:?}");
                assert!(notices[0].contains("cannot look inside"), "{notices:?}");
            }
        }

        #[test]
        fn a_closed_extra_folder_stays_closed() {
            let (_temp, root) = folder();
            let (_other, extra) = folder();
            repository_at(&extra);
            set_mode(&extra, 0o000);
            let script = format!(
                "chmod 755 '{0}'; {RISKY} '{0}/.git/config'; echo ran",
                extra.display()
            );
            let result = sandboxed(&root, std::slice::from_ref(&extra), &script);
            set_mode(&extra, 0o755);
            let Some((output, notices)) = result else {
                return;
            };
            assert!(String::from_utf8_lossy(&output.stdout).contains("ran"));
            assert!(!is_risky(&extra.join(".git/config")), "{notices:?}");
            assert!(notices.iter().any(|notice| notice.contains("cannot look")));
        }

        #[test]
        fn a_checkout_can_create_the_folder_a_hooks_link_needs() {
            let (_temp, root) = folder();
            repository_at(&root);
            write(&root.join("tools/hooks/pre-commit"), "#!/bin/sh\n");
            git(&root, &["add", "tools"]);
            git(&root, &["commit", "-q", "-m", "tools"]);
            git(&root, &["branch", "with-tools"]);
            git(&root, &["reset", "-q", "--hard", "HEAD~"]);
            let _ = fs::remove_dir_all(root.join(".git/hooks"));
            std::os::unix::fs::symlink("../tools/hooks", root.join(".git/hooks")).expect("link");
            assert!(!root.join("tools").exists());
            let script = "git switch -q with-tools && echo switched";
            let Some((output, notices)) = sandboxed(&root, &[], script) else {
                return;
            };
            assert!(
                String::from_utf8_lossy(&output.stdout).contains("switched"),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            assert!(root.join("tools/hooks/pre-commit").exists());
            assert!(
                notices
                    .iter()
                    .any(|notice| notice.contains("could not lock")),
                "{notices:?}"
            );
        }

        #[cfg(target_os = "linux")]
        #[test]
        fn a_folder_closed_after_the_look_keeps_its_rules() {
            let (_temp, root) = folder();
            let app = root.join("app");
            repository_at(&app);
            let hooks = root.join("shared");
            fs::create_dir(&hooks).expect("hooks");
            let _ = fs::remove_dir_all(app.join(".git/hooks"));
            std::os::unix::fs::symlink(&hooks, app.join(".git/hooks")).expect("link");
            let find = || {
                vec![WritableRoot {
                    root: root.clone(),
                    read_only_subpaths: Vec::new(),
                    git: protection(&root),
                }]
            };
            let roots = settled_roots(find).expect("settled");
            let before = crate::bwrap::safe_mounts(&roots).expect("checked roots");
            assert!(before.0.contains(&app.join(".git")), "{before:?}");
            assert!(before.1.contains(&app.join(".git/config")), "{before:?}");
            assert!(before.1.contains(&hooks), "{before:?}");
            set_mode(&app, 0o000);
            let after = crate::bwrap::safe_mounts(&roots);
            let watch = GitWatch::start(&roots, std::slice::from_ref(&root)).expect("watch");
            set_mode(&app, 0o755);
            assert_eq!(after.expect("checked roots"), before);
            let planted = app.join(".git/commondir");
            write(&planted, ".\n");
            assert_eq!(watch.finish().len(), 1);
            assert!(!planted.exists());

            let closed_late = settled_roots(|| {
                let roots = find();
                set_mode(&app, 0o000);
                roots
            });
            set_mode(&app, 0o755);
            let roots = closed_late.expect("the second look sees a closed folder");
            assert_eq!(roots[0].git.closed, [app]);
        }

        #[test]
        fn a_way_that_leads_nowhere_does_not_stop_commands() {
            let (_temp, base) = folder();
            let root = base.join("work");
            let outside = base.join("outside");
            fs::create_dir_all(outside.join("inner")).expect("outside");
            for name in ["loop", "long", "beyond"] {
                fs::create_dir_all(root.join(name)).expect("folder");
            }
            repository_at(&root.join("app"));
            let link = |target: &Path, name: &str| {
                std::os::unix::fs::symlink(target, root.join(name)).expect("link");
            };
            link(Path::new(".git"), "loop/.git");
            link(Path::new(&"b".repeat(300)), "long/.git");
            link(&outside.join("inner"), "beyond/.git");
            link(Path::new("commondir"), "app/.git/commondir");
            set_mode(&outside, 0o000);
            let result = sandboxed(&root, &[], "echo ran");
            set_mode(&outside, 0o755);
            let Some((output, _)) = result else {
                return;
            };
            assert!(String::from_utf8_lossy(&output.stdout).contains("ran"));
        }

        #[cfg(target_os = "linux")]
        #[test]
        fn permissions_that_never_settle_are_reported() {
            let (_temp, root) = folder();
            let app = root.join("app");
            repository_at(&app);
            let find = |app: &Path| {
                set_mode(app, 0o755);
                let roots = vec![WritableRoot {
                    root: root.clone(),
                    read_only_subpaths: Vec::new(),
                    git: protection(&root),
                }];
                set_mode(app, 0o000);
                roots
            };
            let refused = settled_roots(|| find(&app)).expect_err("hidden each time");
            set_mode(&app, 0o755);
            assert!(refused.contains("nothing was run. Try again"), "{refused}");
            if crate::SandboxManager::with_bwrap_preference(true)
                .configured_sandbox()
                .is_none()
            {
                eprintln!("skipped: bubblewrap is missing or unavailable to this user");
                return;
            }
            let (output, _) = sandboxed(&root, &[], "echo ran").expect("sandbox");
            assert!(String::from_utf8_lossy(&output.stdout).contains("ran"));
        }

        #[cfg(target_os = "linux")]
        #[test]
        fn two_commands_with_changing_permissions_keep_the_settings() {
            let (_temp, root) = folder();
            repository_at(&root.join("app"));
            if sandboxed(&root, &[], "true").is_none() {
                return;
            }
            std::thread::scope(|scope| {
                scope.spawn(|| {
                    let script = "while [ ! -e stop ]; do chmod 000 app; chmod 755 app; done";
                    sandboxed(&root, &[], script)
                });
                for _ in 0..25 {
                    let script = format!(
                        "for i in 1 2 3 4 5 6 7 8 9; do chmod 755 app; {RISKY} app/.git/config; done; true"
                    );
                    sandboxed(&root, &[], &script);
                }
                fs::write(root.join("stop"), "").expect("stop");
            });
            set_mode(&root.join("app"), 0o755);
            assert!(!is_risky(&root.join("app/.git/config")));
        }

        const NEW_REPOSITORIES: &str = "for i in $(seq 700); do
             mkdir -p new$i/.git/objects new$i/.git/refs
             echo 'ref: refs/heads/main' > new$i/.git/HEAD; echo '[core]' > new$i/.git/config
             done";

        fn plain_folders(root: &Path) {
            for number in 0..700 {
                fs::create_dir_all(root.join(format!("many/{number}"))).expect("folder");
            }
        }

        fn is_locked(git_dir: &Path) -> bool {
            !is_risky(&git_dir.join("config")) && !exists(&git_dir.join("hooks/post-merge"))
        }

        fn settings_and_hook(git_dir: &str) -> String {
            format!(
                "{RISKY} '{git_dir}/config'; mkdir -p '{git_dir}/hooks'; echo x > '{git_dir}/hooks/post-merge'"
            )
        }

        #[test]
        fn closed_folders_do_not_crowd_out_a_repository() {
            let (_temp, root) = folder();
            repository_at(&root.join("zz/app"));
            plain_folders(&root);
            for script in [
                "true",
                "chmod 000 many/*",
                &settings_and_hook("zz/app/.git"),
            ] {
                if sandboxed(&root, &[], script).is_none() {
                    return;
                }
            }
            assert!(is_locked(&root.join("zz/app/.git")));
        }

        #[test]
        fn a_folder_closed_before_the_start_comes_before_later_ones() {
            let (_temp, root) = folder();
            let app = root.join("zz/app");
            repository_at(&app);
            plain_folders(&root);
            set_mode(&app, 0o000);
            let plant = format!("chmod 755 zz/app; {}", settings_and_hook("zz/app/.git"));
            for script in ["true", "chmod 000 many/*", &plant] {
                if sandboxed(&root, &[], script).is_none() {
                    break;
                }
            }
            let after = mode_of(&app);
            set_mode(&app, 0o755);
            assert_eq!(after, 0);
            assert!(is_locked(&app.join(".git")));
        }

        #[test]
        fn new_repositories_do_not_crowd_out_another_workspace_folder() {
            let (_temp, root) = folder();
            let (_other, extra) = folder();
            let git_dir = extra.join("zz/app/.git");
            repository_at(&extra.join("zz/app"));
            let plant = settings_and_hook(&git_dir.display().to_string());
            for script in ["true", NEW_REPOSITORIES, &plant] {
                if sandboxed(&root, std::slice::from_ref(&extra), script).is_none() {
                    return;
                }
            }
            assert!(is_locked(&git_dir));
        }

        #[test]
        fn a_long_way_behind_a_link_does_not_crowd_out_a_repository() {
            let (_temp, root) = folder();
            repository_at(&root.join("aa/app"));
            repository_at(&root.join("zz/app"));
            let _ = fs::remove_dir_all(root.join("aa/app/.git/hooks"));
            std::os::unix::fs::symlink("../../../made/hooks", root.join("aa/app/.git/hooks"))
                .expect("link");
            let levels = if cfg!(target_os = "linux") { 900 } else { 300 };
            let deep = "d/".repeat(levels);
            let make = format!("mkdir -p {deep} && ln -s {deep} made");
            for script in ["true", &make, &settings_and_hook("zz/app/.git")] {
                if sandboxed(&root, &[], script).is_none() {
                    return;
                }
            }
            assert!(is_locked(&root.join("zz/app/.git")));
        }

        #[test]
        fn a_new_repository_at_the_top_does_not_crowd_out_an_older_one() {
            let (_temp, root) = folder();
            repository_at(&root.join("zz/app"));
            let make = "mkdir -p .git/objects .git/refs chain
                 echo 'ref: refs/heads/main' > .git/HEAD; echo '[core]' > .git/config
                 echo ../chain/1 > .git/commondir
                 for i in $(seq 700); do
                 mkdir chain/$i; echo ../$((i + 1)) > chain/$i/commondir
                 done";
            for script in ["true", make, &settings_and_hook("zz/app/.git")] {
                if sandboxed(&root, &[], script).is_none() {
                    return;
                }
            }
            assert!(is_locked(&root.join("zz/app/.git")));
        }

        #[cfg(target_os = "linux")]
        #[test]
        fn an_entry_that_turns_out_to_be_gone_is_kept_away() {
            use super::super::super::access::{Sight, second_look};
            use super::super::super::settle::{Place, place};
            let (_temp, root) = folder();
            let entry = root.join("app/.git/commondir");
            repository_at(&root.join("app"));
            let denied = || Err(std::io::ErrorKind::PermissionDenied.into());
            let look = |path: &Path| second_look(path, |path| path.starts_with(&root));
            assert_eq!(place(&entry, denied(), look), Place::Absent);
            assert_eq!(place(&root, denied(), |_| Sight::Gone), Place::Hidden);
            assert_eq!(place(&root.join("app"), denied(), look), Place::Hidden);
            assert_eq!(
                place(&entry, denied(), |path| second_look(path, |_| false)),
                Place::OutOfReach
            );
        }

        #[cfg(target_os = "linux")]
        #[test]
        fn a_writable_root_hidden_after_the_look_refuses_the_command() {
            let (_temp, root) = folder();
            let extra = root.join("way/extra");
            repository_at(&extra);
            let policy = SandboxPolicy::WorkspaceWrite {
                writable_roots: vec![extra.clone()],
                network_access: false,
                exclude_tmpdir: true,
                exclude_slash_tmp: true,
            };
            let roots = settled_roots(|| policy.get_writable_roots(&root)).expect("settled");
            let before = crate::bwrap::safe_mounts(&roots).expect("checked roots");
            assert!(before.0.contains(&extra), "{before:?}");
            set_mode(&root.join("way"), 0o000);
            let command = crate::bwrap::build_bwrap_command(
                &root,
                "/bin/true",
                &[],
                &roots,
                false,
                &crate::BwrapMountExtensions::default(),
                &[],
                &[],
            );
            set_mode(&root.join("way"), 0o755);
            let output = Command::new(&command[0])
                .args(&command[1..])
                .output()
                .expect("refusal");
            assert_eq!(output.status.code(), Some(126));
            let message = String::from_utf8_lossy(&output.stderr);
            assert!(message.contains("nothing was run"), "{message}");
            assert!(message.contains(&*extra.to_string_lossy()), "{message}");
            assert_eq!(crate::bwrap::safe_mounts(&roots).expect("reopened"), before);
        }

        #[cfg(target_os = "linux")]
        #[test]
        fn preparing_a_command_reports_a_writable_root_it_cannot_check() {
            use crate::{CommandSpec, SandboxManager, SandboxType};
            let (_temp, root) = folder();
            let parent = root.join("way");
            let cwd = parent.join("work");
            fs::create_dir_all(&cwd).expect("workspace");
            let manager = SandboxManager {
                forced_sandbox: Some(SandboxType::LinuxBubblewrap),
                readable_paths: Some(vec![root]),
                ..SandboxManager::default()
            };
            let spec = CommandSpec::shell("true", cwd.clone(), std::time::Duration::from_secs(5))
                .with_policy(SandboxPolicy::WorkspaceWrite {
                    writable_roots: Vec::new(),
                    network_access: false,
                    exclude_tmpdir: true,
                    exclude_slash_tmp: true,
                });
            set_mode(&parent, 0o000);
            let result = manager.try_prepare(&spec);
            let refusal = manager.prepare(&spec);
            set_mode(&parent, 0o755);
            let reason = result.expect_err("hidden root");
            assert!(reason.contains("nothing was run"), "{reason}");
            assert!(reason.contains(&*cwd.to_string_lossy()), "{reason}");
            assert_eq!(refusal.command.last(), Some(&reason));
            assert!(manager.try_prepare(&spec).expect("reopened").is_sandboxed());
        }

        #[cfg(target_os = "linux")]
        #[test]
        fn a_hidden_entry_is_reported_without_claiming_a_change() {
            let (_temp, root) = folder();
            let app = root.join("app");
            fs::create_dir(&app).expect("folder");
            let mut writable = WritableRoot::new(root);
            writable.git.absent.push(app.join("config"));
            let watch = GitWatch::start(&[writable], &[]).expect("watch");
            set_mode(&app, 0o000);
            let notices = watch.finish();
            set_mode(&app, 0o755);
            assert_eq!(notices.len(), 1, "{notices:?}");
            assert!(notices[0].contains("could not be checked"), "{notices:?}");
            assert!(!notices[0].contains("changed"), "{notices:?}");
        }

        #[cfg(target_os = "linux")]
        #[test]
        fn a_writable_folder_nobody_can_reach_does_not_stop_commands() {
            let (_temp, root) = folder();
            let (_other, way) = folder();
            let extra = way.join("closed/extra");
            fs::create_dir_all(&extra).expect("folder");
            set_mode(&way.join("closed"), 0o000);
            let result = sandboxed(&root, std::slice::from_ref(&extra), "echo ran");
            set_mode(&way.join("closed"), 0o755);
            let Some((output, _)) = result else {
                return;
            };
            assert!(String::from_utf8_lossy(&output.stdout).contains("ran"));
        }

        #[test]
        fn a_folder_opened_later_keeps_its_older_repositories_first() {
            let (_temp, root) = folder();
            let inner = root.join("inner");
            repository_at(&inner.join("zz/app"));
            let make = format!("cd inner; {NEW_REPOSITORIES}");
            for script in ["true", &make] {
                if sandboxed(&root, &[], script).is_none() {
                    return;
                }
            }
            sandboxed(&inner, &[], &settings_and_hook("zz/app/.git")).expect("sandbox");
            assert!(is_locked(&inner.join("zz/app/.git")));
        }

        #[test]
        fn many_new_repositories_do_not_open_a_closed_folder() {
            let (_temp, root) = folder();
            let app = root.join("zz/app");
            repository_at(&app);
            set_mode(&app, 0o000);
            let script = "for i in $(seq 700); do
                 mkdir -p new$i/.git/objects new$i/.git/refs
                 echo 'ref: refs/heads/main' > new$i/.git/HEAD; echo '[core]' > new$i/.git/config
                 done";
            let Some(_) = sandboxed(&root, &[], script) else {
                set_mode(&app, 0o755);
                return;
            };
            let script = format!("chmod 755 zz/app; {RISKY} zz/app/.git/config");
            let (_, notices) = sandboxed(&root, &[], &script).expect("sandbox");
            let after = mode_of(&app);
            set_mode(&app, 0o755);
            if cfg!(target_os = "linux") {
                assert!(
                    notices
                        .iter()
                        .any(|notice| notice.contains("could not lock"))
                );
            }
            assert_eq!(after, 0);
            assert!(!is_risky(&app.join(".git/config")));
        }

        #[test]
        fn a_closed_folder_inside_a_closed_folder_is_remembered() {
            let (_temp, root) = folder();
            let outer = root.join("outer");
            let app = outer.join("app");
            repository_at(&app);
            set_mode(&app, 0o000);
            let open = || {
                set_mode(&outer, 0o755);
                set_mode(&app, 0o755);
            };
            if sandboxed(&root, &[], "true").is_none() {
                open();
                return;
            }
            set_mode(&outer, 0o000);
            sandboxed(&root, &[], "true").expect("sandbox");
            set_mode(&outer, 0o755);
            let script = format!("chmod 755 outer/app; {RISKY} outer/app/.git/config");
            let (_, notices) = sandboxed(&root, &[], &script).expect("sandbox");
            let after = mode_of(&app);
            open();
            assert_eq!(after, 0, "{notices:?}");
            assert!(!is_risky(&app.join(".git/config")));
        }

        #[test]
        fn a_closed_folder_behind_a_hooks_link_stays_closed() {
            let (_temp, root) = folder();
            repository_at(&root);
            write(&root.join("tools/hooks/pre-commit"), "#!/bin/sh\n");
            let _ = fs::remove_dir_all(root.join(".git/hooks"));
            std::os::unix::fs::symlink("../tools/hooks", root.join(".git/hooks")).expect("link");
            let tools = root.join("tools");
            set_mode(&tools, 0o000);
            let script = "chmod 755 tools; echo more >> tools/hooks/pre-commit; echo ran";
            let result = sandboxed(&root, &[], script);
            let after = mode_of(&tools);
            set_mode(&tools, 0o755);
            let Some((output, _)) = result else {
                return;
            };
            assert!(String::from_utf8_lossy(&output.stdout).contains("ran"));
            assert_eq!(after, 0);
            let hook = fs::read_to_string(tools.join("hooks/pre-commit")).expect("hook");
            assert!(!hook.contains("more"));
        }

        #[cfg(target_os = "linux")]
        #[test]
        fn a_finished_command_undoes_nothing_more() {
            let (_temp, root) = folder();
            repository_at(&root);
            let made = root.join(".git/commondir");
            let is_done = std::sync::atomic::AtomicBool::new(false);
            std::thread::scope(|scope| {
                scope.spawn(|| {
                    while !is_done.load(std::sync::atomic::Ordering::SeqCst) {
                        watch::settle_running();
                    }
                });
                for _ in 0..300 {
                    let roots = [WritableRoot {
                        root: root.clone(),
                        read_only_subpaths: Vec::new(),
                        git: protection(&root),
                    }];
                    let watch =
                        GitWatch::start(&roots, std::slice::from_ref(&root)).expect("watch");
                    watch.finish();
                    fs::write(&made, ".\n").expect("write");
                    std::thread::sleep(std::time::Duration::from_micros(200));
                    let stays = made.exists();
                    let _ = fs::remove_file(&made);
                    if !stays {
                        is_done.store(true, std::sync::atomic::Ordering::SeqCst);
                    }
                    assert!(stays);
                }
                is_done.store(true, std::sync::atomic::Ordering::SeqCst);
            });
        }

        #[cfg(target_os = "linux")]
        #[test]
        fn a_first_sparse_checkout_and_sample_hooks_stay() {
            let (_temp, root) = folder();
            repository_at(&root);
            let _ = fs::remove_dir_all(root.join(".git/hooks"));
            let roots = [WritableRoot {
                root: root.clone(),
                read_only_subpaths: Vec::new(),
                git: protection(&root),
            }];
            let start = || GitWatch::start(&roots, std::slice::from_ref(&root)).expect("watch");
            let watch = start();
            write(&root.join(".git/hooks/pre-commit.sample"), "#!/bin/sh\n");
            let settings = root.join(".git/config.worktree");
            let chosen = "[core]\n\tsparseCheckout = true\n\tsparseCheckoutCone = true\n";
            write(&settings, chosen);
            let notices = watch.finish();
            assert!(notices.is_empty(), "{notices:?}");
            assert!(settings.exists() && root.join(".git/hooks").exists());
            fs::remove_file(&settings).expect("remove");
            let watch = start();
            write(&settings, &format!("{chosen}\tfsmonitor = ./go\n"));
            let notices = watch.finish();
            assert!(!settings.exists());
            assert!(
                notices[0].contains("If you made it yourself"),
                "{notices:?}"
            );
        }

        #[cfg(target_os = "linux")]
        #[test]
        fn a_name_that_is_not_text_is_reported_and_not_mounted() {
            use std::os::unix::ffi::OsStrExt;
            let (_temp, root) = folder();
            repository_at(&root.join(std::ffi::OsStr::from_bytes(b"odd\xff")));
            let Some((output, notices)) = sandboxed(&root, &[], "echo ran") else {
                return;
            };
            assert!(String::from_utf8_lossy(&output.stdout).contains("ran"));
            assert_eq!(notices.len(), 1, "{notices:?}");
            assert!(notices[0].contains("could not lock"), "{notices:?}");
        }

        #[cfg(target_os = "linux")]
        #[test]
        fn a_second_command_does_not_take_a_planted_entry_for_an_original() {
            let (_temp, root) = folder();
            repository_at(&root);
            let start = || {
                let roots = [WritableRoot {
                    root: root.clone(),
                    read_only_subpaths: Vec::new(),
                    git: protection(&root),
                }];
                GitWatch::start(&roots, std::slice::from_ref(&root)).expect("watch")
            };
            let first = start();
            let planted = root.join(".git/commondir");
            fs::write(&planted, "../elsewhere\n").expect("plant");
            let second = start();
            drop(first);
            fs::write(&planted, "../elsewhere\n").expect("plant");
            assert_eq!(second.finish().len(), 1);
            assert!(!planted.exists());
        }
    }
}
