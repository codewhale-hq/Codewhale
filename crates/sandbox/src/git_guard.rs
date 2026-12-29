#[cfg(any(
    target_os = "macos",
    all(target_os = "linux", not(target_env = "ohos"))
))]
use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

#[cfg(any(
    target_os = "macos",
    all(target_os = "linux", not(target_env = "ohos"))
))]
mod access;
#[cfg(any(
    target_os = "macos",
    all(target_os = "linux", not(target_env = "ohos"))
))]
mod index;
#[cfg(any(
    target_os = "macos",
    all(target_os = "linux", not(target_env = "ohos"))
))]
mod settings;
#[cfg(all(target_os = "linux", not(target_env = "ohos")))]
mod settle;
#[cfg(any(
    target_os = "macos",
    all(target_os = "linux", not(target_env = "ohos"))
))]
mod survey;
#[cfg(any(
    target_os = "macos",
    all(target_os = "linux", not(target_env = "ohos"))
))]
mod watch;

#[cfg(any(
    target_os = "macos",
    all(target_os = "linux", not(target_env = "ohos"))
))]
pub(crate) use watch::GitWatch;

#[cfg(all(target_os = "linux", not(target_env = "ohos")))]
pub(crate) use settle::{materialize_hooks, settled_roots};

const MODULE_WALK_LIMIT: usize = 4096;
const CONFIG_LIMIT: u64 = 1024 * 1024;
const LINK_LIMIT: usize = 40;
const GIT_FOLDERS: [&str; 19] = [
    "annex",
    "branches",
    "filter-repo",
    "fsmonitor--daemon",
    "hooks",
    "info",
    "lfs",
    "logs",
    "lost-found",
    "objects",
    "rebase-apply",
    "rebase-merge",
    "refs",
    "reftable",
    "remotes",
    "rr-cache",
    "sequencer",
    "svn",
    "worktrees",
];

/// Git metadata inside a writable root that decides which settings and hooks
/// a later Git command outside the sandbox loads.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GitProtection {
    /// Entries a command may not create, change, replace or remove.
    pub read_only: Vec<PathBuf>,
    /// Folders that stay writable inside but may not be renamed, replaced or
    /// removed, so no protected entry can move out of the way.
    pub pinned: Vec<PathBuf>,
    /// Folders closed whole because they hold too many repositories to list, or
    /// because nobody can look inside them now.
    /// A writable root beneath one stays writable.
    pub closed: Vec<PathBuf>,
    #[cfg_attr(
        not(all(target_os = "linux", not(target_env = "ohos"))),
        allow(dead_code)
    )]
    pub(crate) absent: Vec<PathBuf>,
    #[cfg_attr(
        not(all(target_os = "linux", not(target_env = "ohos"))),
        allow(dead_code)
    )]
    pub(crate) links: Vec<(PathBuf, PathBuf)>,
    #[cfg_attr(
        not(all(target_os = "linux", not(target_env = "ohos"))),
        allow(dead_code)
    )]
    pub(crate) unclear: Vec<PathBuf>,
}

/// Works out the protection for the writable roots of one command. The roots
/// share what the operating system can take in rules or mounts.
pub(crate) struct Guard {
    writable: Vec<PathBuf>,
    budget: Budget,
    #[cfg(any(
        target_os = "macos",
        all(target_os = "linux", not(target_env = "ohos"))
    ))]
    open: BTreeSet<PathBuf>,
    #[cfg(any(
        target_os = "macos",
        all(target_os = "linux", not(target_env = "ohos"))
    ))]
    surveys: survey::Surveys,
    /// Workspace folders whose existing repositories have no rules yet.
    #[cfg(any(
        target_os = "macos",
        all(target_os = "linux", not(target_env = "ohos"))
    ))]
    waiting: Vec<PathBuf>,
    #[cfg(any(
        target_os = "macos",
        all(target_os = "linux", not(target_env = "ohos"))
    ))]
    reserved: BTreeMap<PathBuf, Rules>,
}

impl Guard {
    /// `writable` lists every folder the command may write to, and
    /// `workspaces` the ones among them that belong to the workspace.
    pub(crate) fn new(writable: &[PathBuf], workspaces: &[PathBuf]) -> Self {
        #[cfg(all(target_os = "linux", not(target_env = "ohos")))]
        watch::settle_running();
        let canonical = |roots: &[PathBuf]| -> Vec<PathBuf> {
            roots
                .iter()
                .map(|root| crate::policy::canonical_or_self(root))
                .collect()
        };
        #[cfg(not(any(
            target_os = "macos",
            all(target_os = "linux", not(target_env = "ohos"))
        )))]
        let _ = workspaces;
        Self {
            writable: canonical(writable),
            budget: Budget::default(),
            #[cfg(any(
                target_os = "macos",
                all(target_os = "linux", not(target_env = "ohos"))
            ))]
            open: BTreeSet::new(),
            #[cfg(any(
                target_os = "macos",
                all(target_os = "linux", not(target_env = "ohos"))
            ))]
            surveys: survey::Surveys::new(canonical(workspaces)),
            #[cfg(any(
                target_os = "macos",
                all(target_os = "linux", not(target_env = "ohos"))
            ))]
            waiting: canonical(workspaces),
            #[cfg(any(
                target_os = "macos",
                all(target_os = "linux", not(target_env = "ohos"))
            ))]
            reserved: BTreeMap::new(),
        }
    }

    /// Protect every repository in the workspace folder `root`. `keep_plain`
    /// says that a folder inside a larger repository may not become a
    /// repository of its own.
    pub(crate) fn workspace(&mut self, root: &Path, keep_plain: bool) -> GitProtection {
        let root = crate::policy::canonical_or_self(root);
        #[cfg(any(
            target_os = "macos",
            all(target_os = "linux", not(target_env = "ohos"))
        ))]
        let mut scan = {
            self.reserve(&root);
            Scan::resume(self, &root)
        };
        #[cfg(not(any(
            target_os = "macos",
            all(target_os = "linux", not(target_env = "ohos"))
        )))]
        let mut scan = Scan::new(self);
        if !scan.main_repository(&root) {
            let inside_repository = root
                .ancestors()
                .skip(1)
                .any(|parent| exists(&parent.join(".git")));
            if keep_plain && inside_repository {
                scan.pin_up_to(&root);
                scan.head(&root);
                scan.hold(root.join(".git"));
            }
        }
        #[cfg(any(
            target_os = "macos",
            all(target_os = "linux", not(target_env = "ohos"))
        ))]
        scan.surveyed(&root);
        scan.finish()
    }

    /// Protect only the repository at `root`, for a folder such as `/tmp` that
    /// is writable without being part of the workspace.
    pub(crate) fn folder(&mut self, root: &Path) -> GitProtection {
        #[cfg(any(
            target_os = "macos",
            all(target_os = "linux", not(target_env = "ohos"))
        ))]
        self.reserve(root);
        let mut scan = Scan::new(self);
        scan.main_repository(&crate::policy::canonical_or_self(root));
        scan.finish()
    }

    /// Protect a Git directory that is a writable root itself, as the ones of
    /// a linked worktree are.
    pub(crate) fn git_dir(&mut self, git_dir: &Path) -> GitProtection {
        #[cfg(any(
            target_os = "macos",
            all(target_os = "linux", not(target_env = "ohos"))
        ))]
        self.reserve(git_dir);
        let mut scan = Scan::new(self);
        scan.is_main = true;
        scan.git_dir(&crate::policy::canonical_or_self(git_dir));
        scan.finish()
    }

    #[cfg(any(
        target_os = "macos",
        all(target_os = "linux", not(target_env = "ohos"))
    ))]
    fn reserve(&mut self, root: &Path) {
        let mut roots = std::mem::take(&mut self.waiting);
        if roots.is_empty() {
            return;
        }
        roots.sort_by_key(|waiting| waiting != root);
        let steps: [fn(&mut Scan, &Path); 4] = [
            |scan, root| scan.hold_existing(root),
            |scan, root| scan.hold_shut(root, survey::Shut::Before),
            |scan, root| scan.follow_existing(root),
            |scan, root| scan.hold_shut(root, survey::Shut::Later),
        ];
        for step in steps {
            for root in &roots {
                let mut scan = Scan::resume(self, root);
                step(&mut scan, root);
                let rules = scan.rules;
                self.reserved.insert(root.clone(), rules);
            }
        }
    }
}

/// Bounds the rules of one command. Each mount costs bubblewrap more than the
/// one before, and Seatbelt refuses a profile whose compiled form is over
/// 64 KiB.
#[derive(Debug, Default)]
pub(crate) struct Budget {
    spent: usize,
    folders: BTreeSet<PathBuf>,
    parents: BTreeSet<PathBuf>,
}

impl Budget {
    const LIMIT: usize = if cfg!(target_os = "linux") {
        600
    } else {
        120_000
    };

    pub(crate) fn is_spent(&self) -> bool {
        self.spent >= Self::LIMIT
    }

    fn charge_mount(&mut self) {
        if cfg!(target_os = "linux") {
            self.spent += 1;
        }
    }

    /// Seatbelt gets one rule for all repositories that share a parent folder,
    /// so the first name costs more than the next one.
    pub(crate) fn charge_rule(&mut self, folder: &Path) {
        const GROUP: usize = 250;
        if cfg!(target_os = "linux") {
            return;
        }
        let folder = if folder.ends_with(".git") {
            folder.parent().unwrap_or(folder)
        } else {
            folder
        };
        if !self.folders.insert(folder.to_path_buf()) {
            return;
        }
        if !shares_a_rule(folder) {
            self.charge_alone(folder);
            return;
        }
        let parent = folder.parent().unwrap_or(folder);
        if self.parents.insert(parent.to_path_buf()) {
            self.spent += GROUP + 2 * parent.as_os_str().len();
        }
        self.spent += 20 + 3 * folder.file_name().map_or(0, |name| name.len());
    }

    fn charge_alone(&mut self, folder: &Path) {
        if !cfg!(target_os = "linux") {
            self.spent += 800 + 8 * folder.as_os_str().len();
        }
    }
}

/// Whether Seatbelt can take the name of this folder as part of a pattern, so
/// that it shares a rule with its neighbours.
pub(crate) fn shares_a_rule(folder: &Path) -> bool {
    folder.file_name().is_some()
        && folder.to_str().is_some_and(|text| {
            text.len() < 450
                && text.bytes().all(|byte| {
                    byte.is_ascii_alphanumeric()
                        || !byte.is_ascii()
                        || b"/.-_ @+,=:~%".contains(&byte)
                })
        })
}

#[derive(Debug, Default)]
struct Rules {
    /// Repositories held before the limits could be reached.
    held: BTreeSet<PathBuf>,
    read_only: BTreeSet<PathBuf>,
    pinned: BTreeSet<PathBuf>,
    closed: BTreeSet<PathBuf>,
    #[cfg(any(
        target_os = "macos",
        all(target_os = "linux", not(target_env = "ohos"))
    ))]
    shut: BTreeSet<PathBuf>,
    unheld: BTreeSet<PathBuf>,
    unclear: BTreeSet<PathBuf>,
    followed: BTreeSet<PathBuf>,
}

struct Scan<'guard> {
    guard: &'guard mut Guard,
    git_dirs: BTreeSet<PathBuf>,
    work_trees: BTreeSet<PathBuf>,
    walked: BTreeSet<PathBuf>,
    visited: usize,
    /// Whether to close a folder with more repositories than the limits allow.
    /// That stops commits there, so only the opened repository does it.
    may_close: bool,
    /// Whether to leave out what a repository keeps in `worktrees` and
    /// `modules`.
    is_shallow: bool,
    follows_links: bool,
    is_main: bool,
    rules: Rules,
}

impl<'guard> Scan<'guard> {
    fn new(guard: &'guard mut Guard) -> Self {
        Self {
            guard,
            git_dirs: BTreeSet::new(),
            work_trees: BTreeSet::new(),
            walked: BTreeSet::new(),
            visited: 0,
            may_close: true,
            is_shallow: false,
            follows_links: true,
            is_main: false,
            rules: Rules::default(),
        }
    }

    #[cfg(any(
        target_os = "macos",
        all(target_os = "linux", not(target_env = "ohos"))
    ))]
    fn resume(guard: &'guard mut Guard, root: &Path) -> Self {
        let rules = guard.reserved.remove(root).unwrap_or_default();
        Self {
            rules,
            ..Self::new(guard)
        }
    }

    fn finish(self) -> GitProtection {
        GitProtection {
            read_only: self.rules.read_only.into_iter().collect(),
            pinned: self.rules.pinned.into_iter().collect(),
            closed: self.rules.closed.into_iter().collect(),
            unclear: self.rules.unclear.into_iter().collect(),
            ..GitProtection::default()
        }
    }

    fn main_repository(&mut self, root: &Path) -> bool {
        self.is_main = true;
        let is_held = if exists(&root.join(".git")) {
            self.work_tree(root)
        } else if looks_like_git_dir(root) {
            self.git_dir(root)
        } else {
            false
        };
        self.is_main = false;
        is_held
    }

    #[cfg(any(
        target_os = "macos",
        all(target_os = "linux", not(target_env = "ohos"))
    ))]
    fn each_existing(&mut self, root: &Path, mut hold: impl FnMut(&mut Self, PathBuf, bool)) {
        self.is_shallow = true;
        self.may_close = false;
        let survey = self.guard.surveys.begin(root).0;
        let (folders, git_dirs) = lock(&survey).existing_before(root);
        for folder in folders {
            hold(self, folder, true);
        }
        for git_dir in git_dirs {
            hold(self, git_dir, false);
        }
        self.git_dirs.clear();
        self.work_trees.clear();
        self.rules.unheld.clear();
        self.is_shallow = false;
        self.may_close = true;
    }

    #[cfg(any(
        target_os = "macos",
        all(target_os = "linux", not(target_env = "ohos"))
    ))]
    fn hold_existing(&mut self, root: &Path) {
        self.follows_links = false;
        self.each_existing(root, |scan, path, is_tree| {
            let is_held = if is_tree {
                scan.found(&path)
            } else {
                scan.optional_git_dir(&path)
            };
            if is_held {
                scan.rules.held.insert(path);
            }
        });
        self.follows_links = true;
    }

    #[cfg(any(
        target_os = "macos",
        all(target_os = "linux", not(target_env = "ohos"))
    ))]
    fn follow_existing(&mut self, root: &Path) {
        self.each_existing(root, |scan, path, is_tree| {
            if scan.guard.budget.is_spent() || !scan.rules.held.contains(&path) {
                return;
            }
            if is_tree {
                scan.found(&path);
            } else {
                scan.optional_git_dir(&path);
            }
        });
    }

    #[cfg(any(
        target_os = "macos",
        all(target_os = "linux", not(target_env = "ohos"))
    ))]
    fn hold_shut(&mut self, root: &Path, since: survey::Shut) {
        let survey = self.guard.surveys.begin(root).0;
        let shut = lock(&survey).shut(since);
        for folder in shut {
            self.shut_out(&folder);
        }
        self.rules.unheld.clear();
    }

    #[cfg(any(
        target_os = "macos",
        all(target_os = "linux", not(target_env = "ohos"))
    ))]
    fn found(&mut self, folder: &Path) -> bool {
        if exists(&folder.join(".git")) {
            self.optional_work_tree(folder)
        } else {
            self.optional_git_dir(folder)
        }
    }

    #[cfg(any(
        target_os = "macos",
        all(target_os = "linux", not(target_env = "ohos"))
    ))]
    fn surveyed(&mut self, root: &Path) {
        self.may_close = false;
        let (survey, found) = self.guard.surveys.begin(root);
        for folder in found {
            if !self.found(&folder) {
                self.rules.unheld.insert(folder);
            }
        }
        let (known, shut) = {
            let survey = lock(&survey);
            let mut shut = survey.shut(survey::Shut::Before);
            shut.extend(survey.shut(survey::Shut::Later));
            (survey.git_dirs(), shut)
        };
        for folder in shut {
            self.shut_out(&folder);
        }
        for git_dir in known {
            if !self.optional_git_dir(&git_dir) {
                self.rules.unheld.insert(git_dir);
            }
        }
        let unheld = std::mem::take(&mut self.rules.unheld);
        self.rules.unheld = unheld
            .iter()
            .filter(|path| {
                !path
                    .ancestors()
                    .skip(1)
                    .any(|above| unheld.contains(above) || self.rules.closed.contains(above))
            })
            .cloned()
            .collect();
        let mut survey = lock(&survey);
        survey.remember(std::mem::take(&mut self.git_dirs));
        survey.mention_unheld(std::mem::take(&mut self.rules.unheld));
        survey.mention_shut(&self.rules.shut);
    }

    #[cfg(any(
        target_os = "macos",
        all(target_os = "linux", not(target_env = "ohos"))
    ))]
    fn shut_out(&mut self, path: &Path) -> Option<bool> {
        if path
            .ancestors()
            .any(|above| self.rules.shut.contains(above))
        {
            return Some(true);
        }
        let mut folders: Vec<PathBuf> = path
            .ancestors()
            .take_while(|folder| self.is_writable(folder) && !self.guard.open.contains(*folder))
            .map(Path::to_path_buf)
            .collect();
        while let Some(folder) = folders.pop() {
            if !access::is_shut(&folder) {
                self.guard.open.insert(folder);
                continue;
            }
            if self.rules.closed.contains(&folder) {
                self.rules.shut.insert(folder);
                return Some(true);
            }
            if !can_be_ruled(&folder) || !(self.rules.held.contains(path) || self.may_add(&folder))
            {
                self.rules.unheld.insert(folder);
                return Some(false);
            }
            if let Some(parent) = folder.parent() {
                self.pin_up_to(parent);
            }
            self.guard.budget.charge_mount();
            self.guard.budget.charge_alone(&folder);
            self.rules.shut.insert(folder.clone());
            self.rules.closed.insert(folder);
            return Some(true);
        }
        None
    }

    #[cfg(not(any(
        target_os = "macos",
        all(target_os = "linux", not(target_env = "ohos"))
    )))]
    fn shut_out(&mut self, _path: &Path) -> Option<bool> {
        None
    }

    #[cfg(any(
        target_os = "macos",
        all(target_os = "linux", not(target_env = "ohos"))
    ))]
    fn hidden(&mut self, path: &Path, error: &std::io::Error) {
        if says_gone(error) {
            return;
        }
        let sight = access::second_look(path, |path| self.is_writable(path));
        let access::Sight::Hidden(end) = sight else {
            return;
        };
        for folder in end.ancestors() {
            self.guard.open.remove(folder);
        }
        if self.shut_out(&end).is_none() {
            self.rules.unclear.insert(end);
        }
    }

    #[cfg(not(any(
        target_os = "macos",
        all(target_os = "linux", not(target_env = "ohos"))
    )))]
    fn hidden(&mut self, _path: &Path, _error: &std::io::Error) {}

    fn is_kind(&mut self, path: &Path, is_kind: fn(&fs::Metadata) -> bool) -> bool {
        match fs::metadata(path) {
            Ok(metadata) => is_kind(&metadata),
            Err(error) => {
                self.hidden(path, &error);
                false
            }
        }
    }

    fn is_entry(&mut self, path: &Path, is_kind: fn(&fs::Metadata) -> bool) -> bool {
        match fs::symlink_metadata(path) {
            Ok(metadata) => is_kind(&metadata),
            Err(error) => {
                self.hidden(path, &error);
                false
            }
        }
    }

    fn is_writable(&self, path: &Path) -> bool {
        self.guard
            .writable
            .iter()
            .any(|root| path.starts_with(root))
    }

    fn pin(&mut self, folder: PathBuf) -> bool {
        if self.rules.pinned.contains(&folder) {
            return false;
        }
        if !can_be_ruled(&folder) {
            self.rules.unheld.insert(folder);
            return false;
        }
        self.guard.budget.charge_mount();
        self.guard.budget.charge_rule(&folder);
        self.rules.pinned.insert(folder)
    }

    fn pin_up_to(&mut self, folder: &Path) {
        for ancestor in folder.ancestors() {
            if !self.is_writable(ancestor) || !self.pin(ancestor.to_path_buf()) {
                break;
            }
        }
    }

    fn hold(&mut self, entry: PathBuf) {
        if self.rules.read_only.contains(&entry) {
            return;
        }
        if !can_be_ruled(&entry) {
            self.rules.unheld.insert(entry);
            return;
        }
        if exists(&entry) {
            self.guard.budget.charge_mount();
        }
        if let Some(folder) = entry.parent() {
            self.guard.budget.charge_rule(folder);
        }
        self.rules.read_only.insert(entry);
    }

    /// Hold an entry, and when it is a link also every link on the way and
    /// what they lead to. The last name may be missing. When a folder before it
    /// is missing too, a checkout may have to create that one, so it stays free
    /// and the person is told.
    fn protect(&mut self, entry: PathBuf) {
        if !self.is_entry(&entry, |metadata| metadata.file_type().is_symlink()) {
            self.hold(entry);
            return;
        }
        let end = self.hold_links(&entry);
        self.hold(entry);
        let Some((end, is_last)) = end.filter(|(end, _)| self.is_writable(end)) else {
            return;
        };
        if !is_last {
            self.rules.unheld.insert(end);
            return;
        }
        let holds_more = self.rules.pinned.contains(&end)
            || self
                .guard
                .writable
                .iter()
                .any(|root| root.starts_with(&end));
        if holds_more {
            self.rules.unheld.insert(end);
            return;
        }
        if let Some(parent) = end.parent() {
            self.pin_up_to(parent);
        }
        self.hold(end);
    }

    fn hold_links(&mut self, path: &Path) -> Option<(PathBuf, bool)> {
        if !self.follows_links {
            return None;
        }
        if !self.rules.followed.contains(path) {
            if !self.is_main && self.guard.budget.is_spent() && is_link(path) {
                self.rules.unheld.insert(path.to_path_buf());
                return None;
            }
            self.rules.followed.insert(path.to_path_buf());
        }
        let (links, end, is_last) = resolve(path)?;
        if let Err(error) = fs::symlink_metadata(&end)
            && !says_gone(&error)
        {
            self.hidden(&end, &error);
        }
        for link in links {
            if self.is_writable(&link) {
                if let Some(parent) = link.parent() {
                    self.pin_up_to(parent);
                }
                self.hold(link);
            }
        }
        Some((end, is_last))
    }

    fn close(&mut self, folder: PathBuf) {
        if !self.may_close || !can_be_ruled(&folder) {
            self.rules.unheld.insert(folder);
        } else if !self
            .rules
            .closed
            .iter()
            .any(|closed| folder.starts_with(closed))
        {
            self.rules.closed.insert(folder);
        }
    }

    /// Without a usable `.git`, Git takes a folder with a `HEAD` file and a
    /// few more entries for a repository.
    fn head(&mut self, folder: &Path) {
        let head = folder.join("HEAD");
        if head.is_dir() {
            self.pin(head);
        } else {
            self.protect(head);
        }
    }

    /// Returns whether the repository at `folder` is protected.
    fn optional_work_tree(&mut self, folder: &Path) -> bool {
        !self.is_writable(folder)
            || self.work_trees.contains(folder)
            || (self.may_add(folder) && self.work_tree(folder))
    }

    fn optional_git_dir(&mut self, git_dir: &Path) -> bool {
        !self.is_writable(git_dir)
            || self.git_dirs.contains(git_dir)
            || (self.may_add(git_dir) && self.git_dir(git_dir))
    }

    fn may_add(&self, folder: &Path) -> bool {
        self.rules.held.contains(folder) || !self.guard.budget.is_spent()
    }

    fn work_tree(&mut self, folder: &Path) -> bool {
        if !can_be_ruled(folder) {
            return false;
        }
        if !self.is_writable(folder) || !self.work_trees.insert(folder.to_path_buf()) {
            return true;
        }
        let entry = folder.join(".git");
        if let Some(shut) = self.shut_out(folder) {
            return shut;
        }
        self.pin_up_to(folder);
        if self.is_entry(&entry, fs::Metadata::is_dir)
            && let Some(shut) = self.shut_out(&entry)
        {
            return shut;
        }
        if self.is_kind(&entry, fs::Metadata::is_dir) {
            self.head(folder);
        }
        if self.is_entry(&entry, fs::Metadata::is_dir) {
            self.pin_up_to(&entry);
        } else {
            self.hold_links(&entry);
            self.hold(entry.clone());
        }
        if let Some(target) = pointer_target(folder) {
            self.hold_links(&target);
        }
        let Some(git_dir) = git_dir_at(folder) else {
            let target = pointer_target(folder).unwrap_or(entry);
            if let Err(error) = target.canonicalize() {
                self.hidden(&target, &error);
            } else if target.is_dir() {
                self.rules.unclear.insert(target);
            }
            return true;
        };
        if !self.git_dir(&git_dir) {
            self.close(git_dir);
        }
        true
    }

    /// Returns whether the folder could be protected within the limits.
    fn git_dir(&mut self, git_dir: &Path) -> bool {
        self.git_dir_within(git_dir, true)
    }

    /// Git reads one `commondir` file and does not go on from there.
    fn git_dir_within(&mut self, git_dir: &Path, follows_common: bool) -> bool {
        if !can_be_ruled(git_dir) {
            return false;
        }
        if !self.is_writable(git_dir) || !self.git_dirs.insert(git_dir.to_path_buf()) {
            return true;
        }
        if let Some(shut) = self.shut_out(git_dir) {
            return shut;
        }
        self.pin_up_to(git_dir);
        let linked = self.is_kind(&git_dir.join("commondir"), fs::Metadata::is_file)
            && self.is_kind(&git_dir.join("gitdir"), fs::Metadata::is_file);
        let names: &[&str] = if linked {
            &["commondir", "config.worktree", "gitdir"]
        } else {
            &["hooks", "config", "commondir", "config.worktree"]
        };
        for name in names {
            self.protect(git_dir.join(name));
        }
        if let Some(target) = common_target(git_dir) {
            self.hold_links(&target);
        }
        if follows_common
            && let Some(common) = common_dir_of(git_dir)
            && !self.git_dir_within(&common, false)
        {
            self.close(common);
        }
        if self.is_shallow {
            return true;
        }
        let worktrees = git_dir.join("worktrees");
        self.shut_out(&worktrees);
        let records = if is_second_link(git_dir, &worktrees) {
            Vec::new()
        } else {
            folders(&worktrees)
        };
        for linked in records {
            self.pin(worktrees.clone());
            if !exists(&linked.join("commondir")) || !exists(&linked.join("gitdir")) {
                continue;
            }
            if self.optional_git_dir(&linked) {
                self.pin(linked.clone());
            } else {
                self.close(worktrees.clone());
            }
            if let Some(folder) = linked_work_tree(&linked)
                && !self.optional_work_tree(&folder)
            {
                self.rules.unheld.insert(folder);
            }
        }
        let modules = git_dir.join("modules");
        if self.shut_out(&modules).is_none() && self.is_kind(&modules, fs::Metadata::is_dir) {
            self.pin(modules.clone());
            if let Some(inner) = followed(git_dir, &modules)
                && !self.modules(&inner)
            {
                self.close(modules);
            }
        }
        true
    }

    fn modules(&mut self, folder: &Path) -> bool {
        if let Some(shut) = self.shut_out(folder) {
            return shut;
        }
        let mut complete = true;
        for child in folders(folder) {
            self.visited += 1;
            if self.visited >= MODULE_WALK_LIMIT || self.guard.budget.is_spent() {
                return false;
            }
            complete &= if is_module_dir(&child) {
                self.submodule(&child)
            } else {
                self.modules(&child)
            };
        }
        complete
    }

    fn submodule(&mut self, git_dir: &Path) -> bool {
        let is_first = self.walked.insert(git_dir.to_path_buf());
        self.pin_up_to(git_dir);
        let mut complete = self.git_dir(git_dir);
        if let Some(folder) = submodule_work_tree(git_dir)
            && !self.optional_work_tree(&folder)
        {
            self.rules.unheld.insert(folder);
        }
        if is_first {
            complete &= self.within_submodule(git_dir);
        }
        complete
    }

    fn within_submodule(&mut self, git_dir: &Path) -> bool {
        let mut complete = true;
        let is_git_dir = looks_like_git_dir(git_dir);
        for child in folders(git_dir) {
            let is_submodule = looks_like_git_dir(&child);
            let is_own = child
                .file_name()
                .is_some_and(|name| name == "modules" || (is_git_dir && is_git_folder(name)));
            if !is_submodule && is_own {
                continue;
            }
            self.visited += 1;
            if self.visited >= MODULE_WALK_LIMIT || self.guard.budget.is_spent() {
                return false;
            }
            complete &= if is_submodule {
                self.submodule(&child)
            } else {
                self.modules(&child)
            };
        }
        complete
    }
}

/// Bubblewrap takes its mounts as text here, so a name that is not valid
/// UTF-8 cannot be mounted. Neither can one the system finds too long.
fn can_be_ruled(path: &Path) -> bool {
    const LONGEST: usize = 4000;
    path.to_str().is_some_and(|path| path.len() < LONGEST)
}

fn is_link(path: &Path) -> bool {
    resolve(path).is_none_or(|(links, _, _)| !links.is_empty())
}

fn is_second_link(git_dir: &Path, folder: &Path) -> bool {
    fs::symlink_metadata(folder).is_ok_and(|entry| entry.file_type().is_symlink())
        && is_link(git_dir)
}

fn followed(git_dir: &Path, folder: &Path) -> Option<PathBuf> {
    if !fs::symlink_metadata(folder).is_ok_and(|entry| entry.file_type().is_symlink()) {
        return Some(folder.to_path_buf());
    }
    if is_link(git_dir) {
        return None;
    }
    let target = folder.canonicalize().ok()?;
    (!folder.starts_with(&target)).then_some(target)
}

/// Follow `path` one name at a time. Returns every link passed, where the way
/// ends, which is the first missing entry when there is one, and whether no
/// name comes after it.
pub(crate) fn resolve(path: &Path) -> Option<(Vec<PathBuf>, PathBuf, bool)> {
    let parts = |path: &Path| -> Vec<std::ffi::OsString> {
        path.components()
            .rev()
            .map(|part| part.as_os_str().to_os_string())
            .collect()
    };
    let mut links = Vec::new();
    let mut at = PathBuf::new();
    let mut left = parts(path);
    while let Some(part) = left.pop() {
        if part == ".." {
            at.pop();
            continue;
        }
        if part == "." {
            continue;
        }
        let next = at.join(&part);
        match fs::symlink_metadata(&next) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                links.push(next.clone());
                if links.len() > LINK_LIMIT {
                    return None;
                }
                let Ok(target) = fs::read_link(&next) else {
                    return Some((links, next, left.is_empty()));
                };
                left.extend(parts(&target));
            }
            Ok(_) => at = next,
            Err(_) => return Some((links, next, left.is_empty())),
        }
    }
    Some((links, at, true))
}

#[cfg(any(
    target_os = "macos",
    all(target_os = "linux", not(target_env = "ohos"))
))]
fn is_own(metadata: &fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    // SAFETY: geteuid has no preconditions and cannot fail.
    metadata.uid() == unsafe { libc::geteuid() }
}

#[cfg(any(
    target_os = "macos",
    all(target_os = "linux", not(target_env = "ohos"))
))]
fn lock<T>(mutex: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[cfg(any(
    target_os = "macos",
    all(target_os = "linux", not(target_env = "ohos"))
))]
pub(super) fn shown(path: &Path) -> String {
    path.display()
        .to_string()
        .chars()
        .map(|character| {
            if character.is_control() {
                '\u{fffd}'
            } else {
                character
            }
        })
        .collect()
}

pub(crate) fn says_gone(error: &std::io::Error) -> bool {
    matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory)
}

fn exists(path: &Path) -> bool {
    fs::symlink_metadata(path).map_or_else(|error| !says_gone(&error), |_| true)
}

fn looks_like_git_dir(folder: &Path) -> bool {
    let is_there = |name: &str| fs::symlink_metadata(folder.join(name)).is_ok();
    is_there("HEAD")
        && (is_there("commondir")
            || (folder.join("objects").is_dir() && folder.join("refs").is_dir()))
}

fn is_module_dir(folder: &Path) -> bool {
    ["config", "HEAD"].iter().any(|name| {
        let entry = folder.join(name);
        fs::symlink_metadata(&entry).is_ok() && !entry.is_dir()
    })
}

fn is_git_folder(name: &std::ffi::OsStr) -> bool {
    GIT_FOLDERS.iter().any(|folder| name == *folder)
}

fn git_dir_at(work_tree: &Path) -> Option<PathBuf> {
    let entry = work_tree.join(".git");
    if entry.is_dir() {
        return entry.canonicalize().ok();
    }
    pointer_target(work_tree)?.canonicalize().ok()
}

/// The path that a `.git` file names, with any link still in it.
fn pointer_target(work_tree: &Path) -> Option<PathBuf> {
    let text = read_text(&work_tree.join(".git"))?;
    let target = text
        .lines()
        .find_map(|line| line.strip_prefix("gitdir:"))?
        .trim();
    Some(work_tree.join(target))
}

fn common_dir_of(git_dir: &Path) -> Option<PathBuf> {
    common_target(git_dir)?.canonicalize().ok()
}

fn common_target(git_dir: &Path) -> Option<PathBuf> {
    let text = read_text(&git_dir.join("commondir"))?;
    Some(git_dir.join(text.trim()))
}

fn linked_work_tree(git_dir: &Path) -> Option<PathBuf> {
    let text = read_text(&git_dir.join("gitdir"))?;
    let pointer = git_dir.join(text.trim());
    (pointer.file_name()? == ".git")
        .then(|| pointer.parent()?.canonicalize().ok())
        .flatten()
}

fn submodule_work_tree(git_dir: &Path) -> Option<PathBuf> {
    ["config.worktree", "config"].iter().find_map(|name| {
        let config = read_text(&git_dir.join(name))?;
        let work_tree = config.lines().find_map(|line| {
            let (key, value) = line.split_once('=')?;
            key.trim()
                .eq_ignore_ascii_case("worktree")
                .then(|| value.trim().trim_matches('"').to_string())
        })?;
        git_dir.join(work_tree).canonicalize().ok()
    })
}

fn folders(parent: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(parent) else {
        return Vec::new();
    };
    let mut found: Vec<PathBuf> = entries
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .map(|entry| entry.path())
        .collect();
    found.sort_unstable();
    found
}

pub(crate) fn read_limited(path: &Path, limit: u64) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK);
    }
    let file = options.open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.len() > limit {
        return Err(ErrorKind::InvalidData.into());
    }
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(ErrorKind::InvalidData.into());
    }
    Ok(bytes)
}

pub(crate) fn read_text(path: &Path) -> Option<String> {
    let bytes = read_limited(path, CONFIG_LIMIT).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

#[cfg(test)]
#[path = "git_guard/tests.rs"]
mod tests;
