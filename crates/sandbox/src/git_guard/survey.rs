use super::settings::{Programs, Source, Stamp, now};
use super::{Path, PathBuf, access, exists, fs, index, looks_like_git_dir};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

const SKIPPED: [&str; 2] = ["node_modules", "target"];
const NAMED_FOLDERS: usize = 5;
const READ_LIMIT: usize = 16 * super::MODULE_WALK_LIMIT;

#[derive(Debug, Clone, Copy)]
pub(super) struct Limits {
    /// Time the first command waits while folders are looked at.
    pub(super) first: Duration,
    /// Time each later check may spend on folders that changed.
    pub(super) step: Duration,
    pub(super) folders: usize,
    pub(super) in_background: bool,
}

const LIMITS: Limits = Limits {
    first: Duration::from_millis(400),
    step: Duration::from_millis(250),
    folders: 60_000,
    in_background: true,
};

pub(super) type Shared = Arc<Mutex<Survey>>;

/// Every Git repository found below one workspace root. It is kept for the
/// life of the process, so nothing a command changes makes Codewhale forget a
/// repository that still exists.
#[derive(Debug)]
pub(super) struct Survey {
    root: PathBuf,
    limits: Limits,
    folders: HashMap<PathBuf, Option<Stamp>>,
    /// Folders nobody has looked at yet, nearest first.
    unseen: BTreeSet<(usize, PathBuf)>,
    /// Folders that appeared or changed since they were last looked at.
    changed: BTreeSet<(usize, PathBuf)>,
    unreadable: BTreeMap<PathBuf, Shut>,
    /// Folders where commands could write before this survey began, and since
    /// when.
    used: Vec<(PathBuf, Duration)>,
    /// How many folders were looked at for the first time without a change.
    looked: usize,
    trees: BTreeMap<(usize, PathBuf), Tree>,
    dirs: BTreeMap<PathBuf, Dir>,
    indexes: BTreeMap<PathBuf, index::Recorded>,
    owners: BTreeSet<PathBuf>,
    started: Option<Duration>,
    extending: bool,
    notices: Vec<String>,
    told_looking: bool,
    told_gaps: BTreeSet<PathBuf>,
    told_shut: BTreeSet<PathBuf>,
    told_unheld: BTreeSet<PathBuf>,
    told_partial: BTreeSet<PathBuf>,
}

/// When a folder that nobody can look into was closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Shut {
    /// Before the first command ran.
    Before,
    /// Perhaps by a command, after it was looked at or before anyone could.
    Later,
    /// It appeared that way after the first command started.
    New,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Origin {
    /// Seen before the first command ran.
    Before,
    /// In a folder that nobody had looked at before.
    Late,
    /// In a folder that did not hold it before.
    New,
}

#[derive(Debug)]
struct Tree {
    origin: Origin,
    adopted: bool,
    /// Whether it appeared after the first command started.
    is_new: bool,
    source: Option<Source>,
}

#[derive(Debug)]
struct Dir {
    shown: PathBuf,
    is_new: bool,
    linked: bool,
    programs: Programs,
}

#[derive(Debug, Clone)]
struct ModuleFolder {
    at: PathBuf,
    shown: PathBuf,
    linked: bool,
    is_module: bool,
    appeared: bool,
}

#[derive(Debug, Default)]
struct Modules {
    found: Vec<ModuleFolder>,
    listed: BTreeSet<PathBuf>,
    left_out: Vec<PathBuf>,
}

pub(super) fn of(root: &Path) -> Shared {
    static SURVEYS: OnceLock<Mutex<HashMap<PathBuf, Shared>>> = OnceLock::new();
    let surveys = SURVEYS.get_or_init(Mutex::default);
    let mut surveys = super::lock(surveys);
    if let Some(known) = surveys.get(root) {
        return Arc::clone(known);
    }
    let mut survey = Survey::new(root.to_path_buf(), LIMITS);
    survey.used = surveys
        .iter()
        .filter(|(other, _)| root.starts_with(other) || other.starts_with(root))
        .filter_map(|(other, known)| Some((other.clone(), super::lock(known).started?)))
        .collect();
    let survey = Arc::new(Mutex::new(survey));
    surveys.insert(root.to_path_buf(), Arc::clone(&survey));
    survey
}

/// The surveys one command needs. A folder inside another workspace folder
/// needs none of its own once that one has been looked at completely.
#[derive(Debug)]
pub(super) struct Surveys {
    workspaces: Vec<PathBuf>,
    begun: BTreeMap<PathBuf, (Shared, Vec<PathBuf>)>,
}

impl Surveys {
    pub(super) fn new(mut workspaces: Vec<PathBuf>) -> Self {
        workspaces.sort_unstable();
        workspaces.dedup();
        Self {
            workspaces,
            begun: BTreeMap::new(),
        }
    }

    /// The repositories to protect in `root`, nearest first.
    pub(super) fn begin(&mut self, root: &Path) -> (Shared, Vec<PathBuf>) {
        let outer: Vec<PathBuf> = self
            .workspaces
            .iter()
            .filter(|outer| root != *outer && root.starts_with(outer))
            .cloned()
            .collect();
        for outer in &outer {
            let (survey, found) = self.begin_one(outer);
            if super::lock(&survey).is_complete() {
                let found = found
                    .into_iter()
                    .filter(|folder| folder.starts_with(root))
                    .collect();
                return (survey, found);
            }
        }
        self.begin_one(root)
    }

    fn begin_one(&mut self, root: &Path) -> (Shared, Vec<PathBuf>) {
        self.begun
            .entry(root.to_path_buf())
            .or_insert_with(|| {
                let survey = of(root);
                let found = begin(&survey);
                (survey, found)
            })
            .clone()
    }
}

/// Bring the survey up to date before a command starts. Every repository
/// found counts as existing from here on.
pub(super) fn begin(shared: &Shared) -> Vec<PathBuf> {
    let mut survey = super::lock(shared);
    survey.look();
    survey.review();
    survey.adopt();
    let background = survey.limits.in_background && !survey.extending && survey.has_more();
    if background {
        let extended = Arc::clone(shared);
        survey.extending = std::thread::Builder::new()
            .name("git-survey".to_string())
            .spawn(move || extend(&extended))
            .is_ok();
    }
    survey.mention_gaps();
    survey
        .trees
        .iter()
        .filter(|(_, tree)| tree.adopted)
        .map(|((_, folder), _)| folder.clone())
        .collect()
}

fn extend(shared: &Shared) {
    const BATCH: Duration = Duration::from_millis(10);
    loop {
        let mut survey = super::lock(shared);
        survey.walk(Instant::now() + BATCH, true);
        if !survey.has_more() {
            survey.extending = false;
            return;
        }
        drop(survey);
        std::thread::sleep(Duration::from_millis(1));
    }
}

impl Survey {
    pub(super) fn new(root: PathBuf, limits: Limits) -> Self {
        Self {
            unseen: BTreeSet::from([(0, root.clone())]),
            root,
            limits,
            folders: HashMap::new(),
            changed: BTreeSet::new(),
            unreadable: BTreeMap::new(),
            used: Vec::new(),
            looked: 0,
            trees: BTreeMap::new(),
            dirs: BTreeMap::new(),
            indexes: BTreeMap::new(),
            owners: BTreeSet::new(),
            started: None,
            extending: false,
            notices: Vec::new(),
            told_looking: false,
            told_gaps: BTreeSet::new(),
            told_shut: BTreeSet::new(),
            told_unheld: BTreeSet::new(),
            told_partial: BTreeSet::new(),
        }
    }

    fn is_complete(&self) -> bool {
        self.started.is_some()
            && self.unseen.is_empty()
            && self.changed.is_empty()
            && self.unreadable.is_empty()
    }

    fn has_more(&self) -> bool {
        !self.changed.is_empty() || (!self.unseen.is_empty() && self.looked < self.limits.folders)
    }

    /// Check what happened since the last look and return what the person
    /// should know.
    pub(super) fn check(&mut self) -> Vec<String> {
        if self.started.is_none() {
            return Vec::new();
        }
        self.look();
        self.review();
        self.mention_gaps();
        std::mem::take(&mut self.notices)
    }

    pub(super) fn pass_on(&mut self, notices: &[String]) {
        self.notices.extend_from_slice(notices);
    }

    fn look(&mut self) {
        if self.started.is_none() {
            self.walk(Instant::now() + self.limits.first, true);
            self.follow_indexes();
            self.started = Some(now());
        } else {
            self.find_changed_folders();
            self.walk(Instant::now() + self.limits.step, false);
            self.follow_indexes();
        }
    }

    fn depth(&self, folder: &Path) -> usize {
        folder
            .strip_prefix(&self.root)
            .map_or(usize::MAX, |inner| inner.components().count())
    }

    fn find_changed_folders(&mut self) {
        const SHARE: usize = 4096;
        const WORKERS: usize = 4;
        let known: Vec<(&PathBuf, &Option<Stamp>)> = self.folders.iter().collect();
        let differing = |part: &[(&PathBuf, &Option<Stamp>)]| -> Vec<(PathBuf, bool)> {
            part.iter()
                .filter_map(|(folder, stamp)| {
                    let found = Stamp::of(folder);
                    (found.is_none() || found != **stamp)
                        .then(|| ((*folder).clone(), found.is_some()))
                })
                .collect()
        };
        let changed = if known.len() < SHARE {
            differing(&known)
        } else {
            std::thread::scope(|scope| {
                let workers: Vec<_> = known
                    .chunks(known.len().div_ceil(WORKERS))
                    .map(|part| scope.spawn(|| differing(part)))
                    .collect();
                workers
                    .into_iter()
                    .flat_map(|worker| worker.join().unwrap_or_default())
                    .collect()
            })
        };
        for (folder, there) in changed {
            if there || exists(&folder) {
                self.changed.insert((self.depth(&folder), folder));
            } else {
                self.folders.remove(&folder);
            }
        }
        for folder in self.unreadable.keys() {
            self.changed.insert((self.depth(folder), folder.clone()));
        }
    }

    fn walk(&mut self, until: Instant, unseen_too: bool) {
        loop {
            if let Some((_, folder)) = self.changed.pop_first() {
                self.list(&folder, true);
            } else if unseen_too
                && self.looked < self.limits.folders
                && let Some((_, folder)) = self.unseen.pop_first()
            {
                self.looked += 1;
                self.list(&folder, false);
            } else {
                return;
            }
            if Instant::now() >= until {
                return;
            }
        }
    }

    fn list(&mut self, folder: &Path, changed: bool) {
        let was_known = self.folders.contains_key(folder);
        let was_unreadable = self.unreadable.remove(folder);
        let metadata = match fs::symlink_metadata(folder) {
            Ok(metadata) => metadata,
            Err(error) => {
                if super::says_gone(&error) {
                    self.folders.remove(folder);
                } else if let Some(shut) = was_unreadable {
                    self.unreadable.insert(folder.to_path_buf(), shut);
                }
                return;
            }
        };
        if !metadata.is_dir() {
            self.folders.remove(folder);
            return;
        }
        let depth = self.depth(folder);
        let entries = match fs::read_dir(folder) {
            Ok(entries) if !(super::is_own(&metadata) && access::denies_search(folder)) => entries,
            _ => {
                self.folders.remove(folder);
                if super::is_own(&metadata) {
                    let shut = was_unreadable.unwrap_or_else(|| {
                        if changed && !was_known {
                            Shut::New
                        } else if self.used_since(folder).is_none() {
                            Shut::Before
                        } else {
                            Shut::Later
                        }
                    });
                    self.unreadable.insert(folder.to_path_buf(), shut);
                }
                return;
            }
        };
        let stamp = Stamp::from(&metadata);
        self.folders
            .insert(folder.to_path_buf(), (!stamp.is_recent()).then_some(stamp));
        let (mut has_entry, mut has_head) = (false, false);
        let mut inner = Vec::new();
        for entry in entries.flatten() {
            let name = entry.file_name();
            if name.eq_ignore_ascii_case(".git") {
                has_entry = true;
                continue;
            }
            has_head |= name.eq_ignore_ascii_case("HEAD");
            if entry.file_type().is_ok_and(|kind| kind.is_dir())
                && !SKIPPED.iter().any(|skipped| name == *skipped)
            {
                inner.push(name);
            }
        }
        let is_tree = has_entry && exists(&folder.join(".git"));
        let is_git_dir = !is_tree && has_head && looks_like_git_dir(folder);
        if is_tree || is_git_dir {
            let origin = match (self.used_since(folder), changed) {
                (None, _) => Origin::Before,
                (Some(_), true) => Origin::New,
                (Some(_), false) => Origin::Late,
            };
            self.add(folder.to_path_buf(), origin);
        }
        for name in inner {
            if is_git_dir && (name == "objects" || name == "refs") {
                continue;
            }
            let inner = folder.join(name);
            let place = (depth + 1, inner);
            if self.folders.contains_key(&place.1) || self.unseen.contains(&place) {
                continue;
            }
            if changed {
                self.changed.insert(place);
            } else {
                self.unseen.insert(place);
            }
        }
    }

    /// Since when commands could have changed `folder`.
    fn used_since(&self, folder: &Path) -> Option<Duration> {
        used_since(&self.used, self.started, folder)
    }

    fn add(&mut self, folder: PathBuf, origin: Origin) {
        let place = (self.depth(&folder), folder);
        self.trees.entry(place).or_insert(Tree {
            origin,
            adopted: origin == Origin::Before,
            is_new: origin == Origin::New,
            source: None,
        });
    }

    /// Add repositories that an index records in folders the walk leaves out.
    /// Only the index of the root and of repositories found this way matter:
    /// every other folder is looked at directly.
    fn follow_indexes(&mut self) {
        const FOLLOWED: usize = 512;
        let mut waiting = vec![self.root.clone()];
        let mut done = BTreeSet::new();
        while let Some(folder) = waiting.pop() {
            if done.len() >= FOLLOWED || !done.insert(folder.clone()) {
                continue;
            }
            let Some(source) = Source::of(&folder) else {
                continue;
            };
            let is_current = self
                .indexes
                .get(&folder)
                .is_some_and(index::Recorded::is_current);
            if !is_current
                && let Some(mut recorded) = index::nested_work_trees(&folder, &source.git_dir)
            {
                if recorded.is_partial {
                    self.mention_partial(&folder);
                    if let Some(known) = self.indexes.remove(&folder) {
                        recorded.work_trees.extend(known.work_trees);
                    }
                }
                self.indexes.insert(folder.clone(), recorded);
            }
            let nested: Vec<PathBuf> = self
                .indexes
                .get(&folder)
                .into_iter()
                .flat_map(|recorded| &recorded.work_trees)
                .filter(|nested| !self.folders.contains_key(*nested))
                .filter(|nested| exists(&nested.join(".git")))
                .map(|nested| crate::policy::canonical_or_self(nested))
                .filter(|nested| nested.starts_with(&self.root))
                .collect();
            for nested in nested {
                let origin = match self.used_since(&nested) {
                    None => Origin::Before,
                    Some(_) if self.started.is_none() => Origin::Late,
                    Some(_) if self.is_unseen(&nested) => Origin::Late,
                    Some(_) => Origin::New,
                };
                self.add(nested.clone(), origin);
                waiting.push(nested);
            }
        }
    }

    fn is_unseen(&self, folder: &Path) -> bool {
        !self.unseen.is_empty()
            && folder.ancestors().any(|above| {
                self.unseen
                    .contains(&(self.depth(above), above.to_path_buf()))
            })
    }

    /// Compare what can start programs in each repository with what was there
    /// at the last look.
    fn review(&mut self) {
        let mut notices = Vec::new();
        let mut gone = Vec::new();
        let used = self.used.clone();
        let started = self.started;
        for (place, tree) in &mut self.trees {
            let folder = &place.1;
            let source = Source::of(folder);
            if source
                .iter()
                .flat_map(Source::dirs)
                .any(|git_dir| access::is_shut(git_dir))
            {
                continue;
            }
            if source.is_none() {
                if !exists(&folder.join(".git")) {
                    gone.push(place.clone());
                }
                continue;
            }
            if tree.adopted && tree.source.is_some() && source != tree.source {
                notices.push(moved_notice(folder));
            }
            for git_dir in source.iter().flat_map(Source::dirs) {
                if let Some(dir) = self.dirs.get_mut(git_dir) {
                    dir.linked = false;
                    continue;
                }
                let programs = Programs::read(git_dir);
                let is_new = match tree.origin {
                    Origin::Before => false,
                    Origin::New => true,
                    Origin::Late => used_since(&used, started, folder)
                        .is_some_and(|since| programs.are_newer(git_dir, since)),
                };
                tree.is_new |= is_new;
                let shown = if exists(&folder.join(".git")) {
                    folder
                } else {
                    git_dir
                };
                if is_new && !programs.found.is_empty() {
                    notices.push(risk_notice(shown));
                }
                self.dirs.insert(
                    git_dir.clone(),
                    Dir {
                        shown: shown.clone(),
                        is_new,
                        linked: false,
                        programs,
                    },
                );
            }
            tree.source = source;
            tree.origin = Origin::New;
        }
        for place in gone {
            self.trees.remove(&place);
        }
        self.dirs.retain(|git_dir, dir| {
            if dir.programs.is_current() || cannot_tell(git_dir) {
                return true;
            }
            let programs = Programs::read(git_dir);
            if !programs.found.is_subset(&dir.programs.found) {
                notices.push(risk_notice(&dir.shown));
            }
            dir.programs = programs;
            exists(git_dir)
        });
        self.notices.extend(notices);
        let mut modules = Modules::default();
        for (git_dir, dir) in &self.dirs {
            let shown = if dir.linked { &dir.shown } else { git_dir };
            let appeared = !self.owners.insert(git_dir.clone()) || dir.is_new;
            modules.walk(git_dir, shown, dir.linked, appeared);
        }
        for found in modules.found {
            self.keep(found.at, found.shown, found.linked, found.appeared);
        }
        self.mention_left_out(modules.left_out);
    }

    fn adopt(&mut self) {
        for tree in self.trees.values_mut() {
            tree.adopted |= tree.source.as_ref().is_some_and(|source| {
                source.common.is_some()
                    || (exists(&source.git_dir.join("HEAD"))
                        && exists(&source.git_dir.join("config")))
            });
        }
    }

    /// Git directories found earlier, whatever the repository that owns them
    /// says now.
    pub(super) fn git_dirs(&self) -> Vec<PathBuf> {
        self.dirs.keys().cloned().collect()
    }

    pub(super) fn shut(&self, since: Shut) -> Vec<PathBuf> {
        self.unreadable
            .iter()
            .filter(|(_, shut)| **shut == since)
            .map(|(folder, _)| folder.clone())
            .collect()
    }

    pub(super) fn mention_shut(&mut self, shut: &BTreeSet<PathBuf>) {
        let new: Vec<PathBuf> = shut.difference(&self.told_shut).cloned().collect();
        self.told_shut.clone_from(shut);
        if !new.is_empty() {
            self.notices.push(format!(
                "Codewhale cannot look inside {}, because its permissions do not allow that. Sandboxed commands cannot change it or anything in it until you run `chmod u+rwx` on it.",
                named(&new)
            ));
        }
    }

    /// The repositories and Git directories in `root` that were there before
    /// the first command. They come first when the limits are reached, so a
    /// command cannot crowd them out with new ones.
    pub(super) fn existing_before(&self, root: &Path) -> (Vec<PathBuf>, Vec<PathBuf>) {
        let folders = self
            .trees
            .iter()
            .filter(|((_, folder), tree)| tree.adopted && !tree.is_new && folder.starts_with(root))
            .map(|((_, folder), _)| folder.clone())
            .collect();
        let git_dirs = self
            .dirs
            .iter()
            .filter(|(_, dir)| !dir.is_new)
            .map(|(git_dir, _)| git_dir.clone())
            .collect();
        (folders, git_dirs)
    }

    /// Keep Git directories that the rules of a command found.
    pub(super) fn remember(&mut self, git_dirs: impl IntoIterator<Item = PathBuf>) {
        for git_dir in git_dirs {
            if !self.dirs.contains_key(&git_dir) {
                self.keep(git_dir.clone(), git_dir, false, false);
            }
        }
    }

    fn keep(&mut self, git_dir: PathBuf, shown: PathBuf, linked: bool, appeared: bool) {
        if let Some(dir) = self.dirs.get_mut(&git_dir) {
            dir.linked &= linked;
            return;
        }
        let programs = Programs::read(&git_dir);
        let is_new = appeared
            || self
                .used_since(&git_dir)
                .is_some_and(|since| programs.are_newer(&git_dir, since));
        if is_new && !programs.found.is_empty() {
            self.notices.push(risk_notice(&shown));
        }
        self.dirs.insert(
            git_dir,
            Dir {
                shown,
                is_new,
                linked,
                programs,
            },
        );
    }

    /// Say once which repositories the sandbox could not hold in place.
    pub(super) fn mention_unheld(&mut self, unheld: BTreeSet<PathBuf>) {
        if self.extending {
            return;
        }
        let new: Vec<PathBuf> = unheld
            .into_iter()
            .filter(|path| self.told_unheld.insert(path.clone()))
            .collect();
        if !new.is_empty() {
            self.notices.push(format!(
                "The sandbox could not lock the Git settings at {}. Codewhale checks them after each command and says when they can start new programs.",
                named(&new)
            ));
        }
    }

    fn mention_left_out(&mut self, mut paths: Vec<PathBuf>) {
        paths.retain(|path| self.told_gaps.insert(path.clone()));
        if !paths.is_empty() {
            self.notices.push(format!(
                "Codewhale did not look at everything in {}, because it does not follow every link there and stops when there is too much to look at. It may not say when a Git repository there has new settings or hooks that can start programs. Check them before you run Git there.",
                named(&paths)
            ));
        }
    }

    fn mention_partial(&mut self, folder: &Path) {
        if self.told_partial.insert(folder.to_path_buf()) {
            self.notices.push(format!(
                "Codewhale could not read all of the Git index in {}. It may not say when a Git repository recorded there has new settings or hooks that can start programs. Check them before you run Git there.",
                super::shown(folder)
            ));
        }
    }

    fn mention_gaps(&mut self) {
        if self.extending {
            if !self.told_looking {
                self.told_looking = true;
                self.notices.push(format!(
                    "Codewhale is still looking for Git repositories in {}. Until it has finished, sandboxed commands can change the Git settings of repositories deep inside it.",
                    super::shown(&self.root)
                ));
            }
            return;
        }
        let mut left: BTreeSet<PathBuf> = self
            .unreadable
            .iter()
            .filter(|(folder, shut)| {
                **shut == Shut::New
                    || (fs::read_dir(folder).is_err() && !folder.ancestors().any(access::is_shut))
            })
            .map(|(folder, _)| folder.clone())
            .collect();
        for (_, folder) in &self.unseen {
            let inner = folder.strip_prefix(&self.root).unwrap_or(folder);
            left.insert(
                self.root
                    .join(inner.components().take(1).collect::<PathBuf>()),
            );
        }
        let left: Vec<PathBuf> = left
            .into_iter()
            .filter(|folder| self.told_gaps.insert(folder.clone()))
            .collect();
        if left.is_empty() {
            return;
        }
        self.notices.push(format!(
            "Codewhale did not look for Git repositories in every folder. Sandboxed commands can change the Git settings of repositories deep inside {}. Open a smaller folder to have them all protected.",
            named(&left)
        ));
    }
}

impl ModuleFolder {
    fn follow(&mut self, git_dir: &Path) -> bool {
        if self.linked {
            return false;
        }
        let Some(target) = super::followed(git_dir, &self.at).filter(|target| target.is_dir())
        else {
            return false;
        };
        self.at = target;
        self.linked = true;
        true
    }
}

impl Modules {
    fn walk(&mut self, git_dir: &Path, shown: &Path, linked: bool, appeared: bool) {
        let mut top = ModuleFolder {
            at: git_dir.join("modules"),
            shown: shown.join("modules"),
            linked,
            is_module: false,
            appeared,
        };
        if fs::symlink_metadata(&top.at).is_ok_and(|entry| entry.is_symlink())
            && !top.follow(git_dir)
        {
            self.left_out.push(top.shown);
            return;
        }
        let mut waiting = vec![top];
        let mut behind_links = Vec::new();
        let (mut visited, mut read) = (0, 0);
        while let Some(folder) = waiting.pop().or_else(|| behind_links.pop()) {
            if !fs::symlink_metadata(&folder.at).is_ok_and(|entry| entry.is_dir())
                || (folder.linked && !self.listed.insert(folder.at.clone()))
            {
                continue;
            }
            let is_git_dir = folder.is_module && looks_like_git_dir(&folder.at);
            for entry in fs::read_dir(&folder.at).into_iter().flatten().flatten() {
                let Ok(kind) = entry.file_type() else {
                    continue;
                };
                let name = entry.file_name();
                let passed_over = folder.is_module && {
                    let path = entry.path();
                    let is_folder = kind.is_dir() || (kind.is_symlink() && path.is_dir());
                    !is_folder
                        || (is_git_dir && super::is_git_folder(&name) && !looks_like_git_dir(&path))
                };
                read += 1;
                visited += usize::from(!passed_over);
                if visited >= super::MODULE_WALK_LIMIT || read >= READ_LIMIT {
                    self.left_out.push(git_dir.join("modules"));
                    return;
                }
                if passed_over || !(kind.is_dir() || kind.is_symlink()) {
                    continue;
                }
                let mut child = ModuleFolder {
                    at: folder.at.join(&name),
                    shown: folder.shown.join(&name),
                    linked: folder.linked,
                    is_module: false,
                    appeared: folder.appeared,
                };
                if kind.is_symlink() && !child.follow(git_dir) {
                    self.left_out.push(child.shown);
                    continue;
                }
                child.is_module = if folder.is_module {
                    looks_like_git_dir(&child.at)
                } else {
                    super::is_module_dir(&child.at)
                };
                if child.is_module {
                    self.found.push(child.clone());
                }
                if kind.is_symlink() {
                    behind_links.push(child);
                } else {
                    waiting.push(child);
                }
            }
        }
    }
}

fn used_since(
    used: &[(PathBuf, Duration)],
    started: Option<Duration>,
    folder: &Path,
) -> Option<Duration> {
    used.iter()
        .filter(|(used, _)| folder.starts_with(used))
        .map(|(_, since)| *since)
        .chain(started)
        .min()
}

fn cannot_tell(git_dir: &Path) -> bool {
    let config = git_dir.join("config");
    exists(&config) && fs::symlink_metadata(&config).is_err()
}

fn named(paths: &[PathBuf]) -> String {
    let mut text = paths
        .iter()
        .take(NAMED_FOLDERS)
        .map(|path| super::shown(path))
        .collect::<Vec<_>>()
        .join(", ");
    if paths.len() > NAMED_FOLDERS {
        text.push_str(&format!(" and {} more", paths.len() - NAMED_FOLDERS));
    }
    text
}

fn risk_notice(folder: &Path) -> String {
    format!(
        "The Git repository at {} has new settings or hooks that can start programs. Check them before you run Git there.",
        super::shown(folder)
    )
}

fn moved_notice(folder: &Path) -> String {
    format!(
        "The Git repository at {} now takes its settings from another folder. Check its .git entry before you run Git there.",
        super::shown(folder)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repository_at(folder: &Path) {
        fs::create_dir_all(folder.join(".git/hooks")).expect("repository");
        fs::write(folder.join(".git/HEAD"), "ref: refs/heads/main\n").expect("head");
        fs::write(folder.join(".git/config"), "[core]\n").expect("config");
    }

    fn survey(limits: Limits) -> (tempfile::TempDir, PathBuf, Shared) {
        let temp = tempfile::tempdir().expect("temporary folder");
        let root = temp.path().canonicalize().expect("canonical");
        let shared = Arc::new(Mutex::new(Survey::new(root.clone(), limits)));
        (temp, root, shared)
    }

    const SMALL: Limits = Limits {
        first: Duration::from_secs(60),
        step: Duration::from_secs(60),
        folders: 4,
        in_background: false,
    };

    #[test]
    fn the_nearest_repositories_come_first_and_the_rest_is_named() {
        let (_temp, root, shared) = survey(SMALL);
        repository_at(&root.join("near"));
        repository_at(&root.join("far/far/far/far/far"));
        assert_eq!(begin(&shared), [root.join("near")]);
        let notices = super::super::lock(&shared).check();
        assert_eq!(notices.len(), 1, "{notices:?}");
        assert!(
            notices[0].contains(&format!("{}.", root.join("far").display())),
            "{notices:?}"
        );
        assert!(super::super::lock(&shared).check().is_empty(), "told once");
    }

    #[test]
    fn known_repositories_stay_when_a_limit_is_reached() {
        let (_temp, root, shared) = survey(SMALL);
        repository_at(&root.join("a/b"));
        assert_eq!(begin(&shared), [root.join("a/b")]);
        for number in 0..50 {
            repository_at(&root.join(format!("new-{number}")));
        }
        assert_eq!(begin(&shared).len(), 51);
        let (folders, _) = super::super::lock(&shared).existing_before(&root);
        assert_eq!(folders, [root.join("a/b")]);
    }

    #[test]
    fn new_folders_do_not_end_the_first_look() {
        let (_temp, root, shared) = survey(Limits {
            first: Duration::ZERO,
            folders: 20,
            ..SMALL
        });
        repository_at(&root.join("a/b/c"));
        assert!(begin(&shared).is_empty());
        for number in 0..50 {
            fs::create_dir(root.join(format!("new-{number}"))).expect("folder");
        }
        begin(&shared);
        extend(&shared);
        assert_eq!(begin(&shared), [root.join("a/b/c")]);
    }

    fn add_hook(git_dir: &Path) {
        use std::os::unix::fs::PermissionsExt;
        let hook = git_dir.join("hooks/post-checkout");
        fs::create_dir_all(git_dir.join("hooks")).expect("hooks");
        fs::write(&hook, "#!/bin/sh\n").expect("hook");
        fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).expect("mode");
    }

    #[test]
    fn hooks_in_a_new_submodule_folder_are_reported() {
        let (_temp, root, shared) = survey(SMALL);
        repository_at(&root);
        begin(&shared);
        assert!(super::super::lock(&shared).check().is_empty());
        std::thread::sleep(Duration::from_millis(60));
        let modules = root.join(".git/modules");
        for name in ["libs/sub", "libs/config", "tools/HEAD"] {
            add_hook(&modules.join(name));
            fs::write(modules.join(name).join("HEAD"), "ref: refs/heads/main\n").expect("head");
        }
        add_hook(&modules.join("unborn"));
        std::os::unix::fs::symlink("refs/heads/main", modules.join("unborn/HEAD")).expect("link");
        let notices = super::super::lock(&shared).check();
        for name in ["libs/sub", "libs/config", "tools/HEAD", "unborn"] {
            let at = format!("modules/{name} has new");
            assert!(
                notices.iter().any(|notice| notice.contains(&at)),
                "{name}: {notices:?}"
            );
        }
        assert!(super::super::lock(&shared).check().is_empty(), "told once");
    }

    #[test]
    fn a_folder_moved_into_the_modules_is_reported() {
        let (_temp, root, shared) = survey(SMALL);
        repository_at(&root);
        add_hook(&root.join("payload"));
        std::thread::sleep(Duration::from_millis(60));
        begin(&shared);
        assert!(super::super::lock(&shared).check().is_empty());
        let module = root.join(".git/modules/libs/sub");
        fs::create_dir_all(module.parent().expect("parent")).expect("modules");
        fs::rename(root.join("payload"), &module).expect("move");
        fs::write(module.join("HEAD"), "ref: refs/heads/main\n").expect("head");
        let notices = super::super::lock(&shared).check();
        let at = format!("{} has new", module.display());
        assert!(
            notices.iter().any(|notice| notice.contains(&at)),
            "{notices:?}"
        );
        assert!(super::super::lock(&shared).check().is_empty(), "told once");
    }

    #[test]
    fn links_in_module_folders_do_not_grow_the_walk() {
        let cases: [([&str; 2], &[&str]); 2] =
            [(["a", "b"], &[]), (["a/modules", "b/modules"], &["a", "b"])];
        for (links, names) in cases {
            let (_temp, root, shared) = survey(SMALL);
            repository_at(&root);
            begin(&shared);
            let modules = root.join(".git/modules");
            fs::create_dir(&modules).expect("modules");
            let mut expected = vec![root.join(".git")];
            for name in names {
                let module = modules.join(name);
                fs::create_dir(&module).expect("module");
                fs::write(module.join("HEAD"), "ref: refs/heads/main\n").expect("head");
                expected.push(module);
            }
            for link in links {
                std::os::unix::fs::symlink("..", modules.join(link)).expect("link");
            }
            let notices = super::super::lock(&shared).check();
            for link in links {
                let link = modules.join(link).display().to_string();
                assert!(
                    notices.iter().any(|notice| notice.contains(&link)),
                    "{notices:?}"
                );
            }
            assert!(super::super::lock(&shared).check().is_empty(), "told once");
            let known = super::super::lock(&shared).git_dirs();
            assert!(known == expected, "{links:?}: {} folders", known.len());
        }
    }

    #[test]
    fn hooks_written_behind_a_module_link_are_reported() {
        for (link, target, module, shown) in [
            (".git/modules/evil", "../x", ".git/x", ".git/modules/evil"),
            (".git/modules", "x", ".git/x/sub", ".git/modules/sub"),
        ] {
            let (_temp, root, shared) = survey(SMALL);
            repository_at(&root);
            begin(&shared);
            fs::create_dir(root.join(".git/x")).expect("target");
            let link = root.join(link);
            fs::create_dir_all(link.parent().expect("parent")).expect("parent");
            std::os::unix::fs::symlink(target, &link).expect("link");
            assert!(super::super::lock(&shared).check().is_empty());
            std::thread::sleep(Duration::from_millis(60));
            let module = root.join(module);
            add_hook(&module);
            fs::write(module.join("HEAD"), "ref: refs/heads/main\n").expect("head");
            let notices = super::super::lock(&shared).check();
            let at = format!("{} has new", root.join(shown).display());
            assert!(
                notices.iter().any(|notice| notice.contains(&at)),
                "{notices:?}"
            );
            assert!(super::super::lock(&shared).git_dirs().contains(&module));
            assert!(super::super::lock(&shared).check().is_empty(), "told once");
        }
    }

    #[test]
    fn a_link_below_a_followed_link_is_named_and_left() {
        let (_temp, root, shared) = survey(SMALL);
        repository_at(&root);
        begin(&shared);
        let git_dir = root.join(".git");
        for folder in ["modules", "x", "y"] {
            fs::create_dir(git_dir.join(folder)).expect("folder");
        }
        fs::write(git_dir.join("y/HEAD"), "ref: refs/heads/main\n").expect("head");
        std::os::unix::fs::symlink("../x", git_dir.join("modules/evil")).expect("link");
        std::os::unix::fs::symlink("../y", git_dir.join("x/more")).expect("link");
        let notices = super::super::lock(&shared).check();
        let left = git_dir.join("modules/evil/more").display().to_string();
        assert!(
            notices.iter().any(|notice| notice.contains(&left)),
            "{notices:?}"
        );
        assert!(super::super::lock(&shared).check().is_empty(), "told once");
        assert_eq!(super::super::lock(&shared).git_dirs(), [git_dir]);
    }

    #[test]
    fn a_planted_head_does_not_hide_other_submodules() {
        let (_temp, root, shared) = survey(SMALL);
        repository_at(&root);
        let libs = root.join(".git/modules/libs");
        let module = libs.join("sub");
        for folder in ["objects", "refs", "logs/refs"] {
            fs::create_dir_all(module.join(folder)).expect("folder");
        }
        let grouped = libs.join("info/sub");
        fs::create_dir_all(&grouped).expect("folder");
        for head in [
            libs.join("HEAD"),
            grouped.join("HEAD"),
            module.join("HEAD"),
            module.join("logs/HEAD"),
        ] {
            fs::write(head, "ref: refs/heads/main\n").expect("head");
        }
        begin(&shared);
        let known = super::super::lock(&shared).git_dirs();
        assert_eq!(known, [root.join(".git"), libs, grouped, module]);
    }

    #[test]
    fn a_module_walk_that_stops_early_is_said_once() {
        let (_temp, root, shared) = survey(SMALL);
        repository_at(&root);
        begin(&shared);
        let modules = root.join(".git/modules");
        for number in 0..super::super::MODULE_WALK_LIMIT {
            fs::create_dir_all(modules.join(number.to_string())).expect("folder");
        }
        let notices = super::super::lock(&shared).check();
        let named = format!("everything in {},", modules.display());
        assert!(
            notices.iter().any(|notice| notice.contains(&named)),
            "{notices:?}"
        );
        assert!(super::super::lock(&shared).check().is_empty(), "told once");
    }

    #[test]
    fn a_new_git_directory_without_settings_is_not_an_older_one() {
        let (_temp, root, shared) = survey(SMALL);
        let older = root.join("older");
        fs::create_dir(&older).expect("folder");
        std::thread::sleep(Duration::from_millis(60));
        begin(&shared);
        let newer = root.join("newer");
        fs::create_dir(&newer).expect("folder");
        let mut survey = super::super::lock(&shared);
        survey.remember([older.clone(), newer]);
        assert_eq!(survey.existing_before(&root).1, [older]);
    }

    #[test]
    fn a_slow_first_look_goes_on_in_the_background() {
        let (_temp, root, shared) = survey(Limits {
            first: Duration::ZERO,
            folders: 1000,
            in_background: true,
            ..SMALL
        });
        repository_at(&root.join("a/b/c"));
        assert!(begin(&shared).is_empty());
        let notices = super::super::lock(&shared).check();
        assert!(
            notices.is_empty() || notices[0].contains("still looking"),
            "{notices:?}"
        );
        let deadline = Instant::now() + Duration::from_secs(20);
        while super::super::lock(&shared).extending {
            assert!(Instant::now() < deadline, "the look must end");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(begin(&shared), [root.join("a/b/c")]);
        assert!(super::super::lock(&shared).notices.is_empty());
    }

    #[test]
    fn a_repository_someone_removed_is_forgotten() {
        let (_temp, root, shared) = survey(SMALL);
        repository_at(&root.join("a"));
        assert_eq!(begin(&shared).len(), 1);
        fs::remove_dir_all(root.join("a")).expect("remove");
        assert!(begin(&shared).is_empty());
    }

    #[test]
    fn a_half_made_repository_is_not_locked_yet() {
        let (_temp, root, shared) = survey(SMALL);
        begin(&shared);
        fs::create_dir_all(root.join("a/.git")).expect("start");
        assert!(begin(&shared).is_empty());
        repository_at(&root.join("a"));
        assert_eq!(begin(&shared), [root.join("a")]);
    }
}
