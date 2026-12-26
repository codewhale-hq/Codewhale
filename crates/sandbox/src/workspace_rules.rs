use crate::policy::{SandboxOverlay, SandboxPolicy, canonical_or_self};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RuleRoots {
    workspace: PathBuf,
    nested: Vec<PathBuf>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct WorkspaceRules {
    pub(crate) policy: SandboxPolicy,
    pub(crate) read_only_paths: Vec<PathBuf>,
    pub(crate) deny_globs: Vec<(PathBuf, Vec<String>)>,
}

impl RuleRoots {
    pub(crate) fn of(spec: &crate::CommandSpec) -> Self {
        let mut roots = Self::find(spec.workspace_root.as_deref(), &spec.cwd);
        if let Some(session) = spec.session_root.as_deref().map(canonical_or_self)
            && session != roots.workspace
            && !roots.nested.contains(&session)
        {
            roots.nested.push(session);
        }
        roots
    }

    pub(crate) fn find(workspace: Option<&Path>, cwd: &Path) -> Self {
        Self::find_below(workspace, cwd, dirs::home_dir().as_deref())
    }

    fn find_below(workspace: Option<&Path>, cwd: &Path, home: Option<&Path>) -> Self {
        let cwd = canonical_or_self(cwd);
        let workspace = workspace.map(canonical_or_self);
        let home = home.map(canonical_or_self);
        let exists = |path: PathBuf| std::fs::symlink_metadata(path).is_ok();
        let mut nested = Vec::new();
        let mut is_bounded = false;
        for folder in cwd.ancestors() {
            if workspace.as_deref() == Some(folder) {
                is_bounded = true;
                break;
            }
            if folder != cwd && home.as_deref() == Some(folder) {
                break;
            }
            let is_repository = exists(folder.join(".git"));
            if is_repository || exists(folder.join(".codewhale/sandbox.toml")) {
                nested.push(folder.to_path_buf());
            }
            if is_repository {
                is_bounded = true;
                break;
            }
        }
        if !is_bounded {
            nested.truncate(1);
        }
        let workspace = match workspace {
            Some(workspace) => {
                if nested.is_empty() && !cwd.starts_with(&workspace) {
                    nested.push(cwd);
                }
                workspace
            }
            None => nested.pop().unwrap_or(cwd),
        };
        Self { workspace, nested }
    }

    pub(crate) fn load(&self, policy: &SandboxPolicy) -> Result<WorkspaceRules, String> {
        let mut rules = WorkspaceRules {
            policy: policy.clone(),
            read_only_paths: Vec::new(),
            deny_globs: Vec::new(),
        };
        for root in std::iter::once(&self.workspace).chain(&self.nested) {
            let mut overlay = SandboxOverlay::load_from_workspace(root)
                .map_err(|error| {
                    format!(
                        "Codewhale could not use the sandbox settings of {} ({error}), so nothing was run. Fix or remove .codewhale/sandbox.toml in that folder and try again.",
                        root.display()
                    )
                })?
                .unwrap_or_default();
            if *root != self.workspace {
                overlay.read_write.clear();
            }
            let resolved = rules.policy.apply_workspace_overlay(&overlay, root);
            rules.policy = resolved.policy;
            rules.read_only_paths.extend(resolved.read_only_paths);
            rules.deny_globs.push((root.clone(), resolved.deny_globs));
        }
        Ok(rules)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (tempfile::TempDir, PathBuf) {
        let temp = tempfile::tempdir().expect("tempdir");
        let root = temp.path().canonicalize().expect("canonical");
        (temp, root)
    }

    fn folder(path: PathBuf) -> PathBuf {
        std::fs::create_dir_all(&path).expect("folder");
        path
    }

    fn overlay(root: &Path, text: &str) {
        folder(root.join(".codewhale"));
        std::fs::write(root.join(".codewhale/sandbox.toml"), text).expect("overlay");
    }

    #[test]
    fn rules_come_from_the_workspace_and_the_projects_on_the_way() {
        let (_temp, base) = fixture();
        let workspace = folder(base.join("home/work"));
        let deep = folder(workspace.join("apps/web/src"));
        let home = base.join("home");
        let find = |workspace: Option<&Path>, cwd: &Path| {
            let roots = RuleRoots::find_below(workspace, cwd, Some(&home));
            (roots.workspace, roots.nested)
        };

        assert_eq!(find(Some(&workspace), &deep), (workspace.clone(), vec![]));
        assert_eq!(find(None, &deep), (deep.clone(), vec![]));

        folder(workspace.join(".git"));
        folder(home.join(".git"));
        assert_eq!(find(None, &deep), (workspace.clone(), vec![]));

        let web = workspace.join("apps/web");
        overlay(&web, "");
        assert_eq!(
            find(Some(&workspace), &deep),
            (workspace.clone(), vec![web.clone()])
        );
        assert_eq!(find(None, &deep), (workspace.clone(), vec![web.clone()]));

        let other = folder(home.join("other/sub"));
        assert_eq!(
            find(Some(&workspace), &other),
            (workspace.clone(), vec![other.clone()])
        );
        assert_eq!(find(None, &other), (other, vec![]));
        assert_eq!(find(None, &home), (home.clone(), vec![]));
    }

    #[test]
    fn overlays_only_add_limits_and_an_unusable_one_is_an_error() {
        let (_temp, workspace) = fixture();
        let inner = folder(workspace.join("inner/src"));
        let inner = inner.parent().expect("parent").to_path_buf();
        overlay(
            &workspace,
            "restrict_network = true\nread_write = [\"out\"]\ndeny = [\"keys/*\"]\n",
        );
        overlay(&inner, "read_write = [\"out\"]\nread_only = [\"docs\"]\n");
        let roots = RuleRoots::find(Some(&workspace), &inner.join("src"));
        let rules = roots
            .load(&SandboxPolicy::workspace_with_network())
            .expect("rules");
        assert_eq!(
            rules.policy,
            SandboxPolicy::WorkspaceWrite {
                writable_roots: vec![workspace.join("out")],
                network_access: false,
                exclude_tmpdir: false,
                exclude_slash_tmp: false,
            }
        );
        assert_eq!(rules.read_only_paths, [inner.join("docs")]);
        assert_eq!(rules.deny_globs[0].0, workspace);
        assert!(rules.deny_globs[0].1.contains(&"keys/*".to_string()));
        assert_eq!(rules.deny_globs[1].0, inner);

        overlay(&workspace, "deny = [\"keys/*\"\nnetwork = no\n");
        let error = roots
            .load(&SandboxPolicy::read_only())
            .expect_err("unusable overlay");
        assert!(error.contains("nothing was run"), "{error}");
        assert!(error.contains(&*workspace.to_string_lossy()), "{error}");
    }

    #[test]
    fn the_session_folder_adds_limits_to_a_workspace_beside_it() {
        let (_temp, base) = fixture();
        let session = folder(base.join("project"));
        let workspace = folder(base.join("side"));
        let inner = folder(workspace.join("inner"));
        folder(inner.join(".git"));
        overlay(&session, "read_write = [\"out\"]\ndeny = [\"keys/*\"]\n");
        overlay(&workspace, "read_write = [\"out\"]\n");
        let of = |session: &Path| {
            let spec = crate::CommandSpec::program(
                "true",
                Vec::new(),
                inner.clone(),
                std::time::Duration::from_secs(5),
            )
            .with_workspace_root(workspace.clone())
            .with_session_root(session.to_path_buf());
            RuleRoots::of(&spec)
        };
        assert_eq!(of(&workspace).nested, std::slice::from_ref(&inner));
        let roots = of(&session);
        assert_eq!(roots.workspace, workspace);
        assert_eq!(roots.nested, [inner.clone(), session.clone()]);
        let rules = roots.load(&SandboxPolicy::default()).expect("rules");
        let SandboxPolicy::WorkspaceWrite { writable_roots, .. } = &rules.policy else {
            panic!("{:?}", rules.policy);
        };
        assert_eq!(*writable_roots, [workspace.join("out")]);
        assert!(
            rules
                .deny_globs
                .iter()
                .any(|(root, globs)| *root == session && globs.contains(&"keys/*".to_string()))
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_settings_folder_matters_only_when_it_holds_an_overlay() {
        let (_temp, base) = fixture();
        let workspace = folder(base.join("work"));
        let shared = folder(base.join("shared"));
        std::os::unix::fs::symlink(&shared, workspace.join(".codewhale")).expect("link");
        let load = || RuleRoots::find(Some(&workspace), &workspace).load(&SandboxPolicy::default());
        assert!(load().is_ok());
        std::fs::write(shared.join("sandbox.toml"), "").expect("overlay");
        assert!(load().is_err());
    }
}
