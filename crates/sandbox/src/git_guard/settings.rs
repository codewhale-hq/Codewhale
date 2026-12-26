use super::{
    Path, PathBuf, common_dir_of, exists, fs, git_dir_at, looks_like_git_dir, read_text, resolve,
};
use std::collections::{BTreeMap, BTreeSet};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const CLOCK_STEP: Duration = Duration::from_millis(50);

/// Identity of a file or folder. The change time cannot be set back by a
/// command, so equal stamps mean equal content.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Stamp {
    inode: u64,
    device: u64,
    length: u64,
    changed: Duration,
}

impl Stamp {
    pub(super) fn of(path: &Path) -> Option<Self> {
        Some(Self::from(&fs::symlink_metadata(path).ok()?))
    }

    pub(super) fn from(metadata: &fs::Metadata) -> Self {
        Self {
            inode: metadata.ino(),
            device: metadata.dev(),
            length: metadata.len(),
            changed: Duration::new(
                u64::try_from(metadata.ctime()).unwrap_or(0),
                u32::try_from(metadata.ctime_nsec()).unwrap_or(0),
            ),
        }
    }

    pub(super) fn changed_since(&self, moment: Duration) -> bool {
        self.changed >= moment
    }

    /// Whether another change within the same clock step would look equal.
    pub(super) fn is_recent(&self) -> bool {
        self.changed_since(now().saturating_sub(CLOCK_STEP))
    }
}

pub(super) fn now() -> Duration {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
}

pub(super) fn stamp_through(
    stamps: &mut BTreeMap<PathBuf, Option<Stamp>>,
    path: &Path,
) -> Option<Stamp> {
    let metadata = fs::symlink_metadata(path).ok();
    let stamp = metadata.as_ref().map(Stamp::from);
    stamps.entry(path.to_path_buf()).or_insert(stamp);
    if metadata.is_some_and(|metadata| metadata.file_type().is_symlink())
        && let Some((links, target, _)) = resolve(path)
    {
        for passed in links {
            let stamp = Stamp::of(&passed);
            stamps.entry(passed).or_insert(stamp);
        }
        let stamp = Stamp::of(&target);
        stamps.entry(target).or_insert(stamp);
    }
    stamp
}

/// Where the repository at a folder keeps its settings: its own Git directory
/// and the one it shares with other worktrees.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Source {
    pub(super) git_dir: PathBuf,
    pub(super) common: Option<PathBuf>,
}

impl Source {
    pub(super) fn of(folder: &Path) -> Option<Self> {
        let git_dir = git_dir_at(folder)
            .or_else(|| looks_like_git_dir(folder).then(|| folder.to_path_buf()))?;
        let common = common_dir_of(&git_dir).filter(|common| *common != git_dir);
        Some(Self { git_dir, common })
    }

    pub(super) fn dirs(&self) -> impl Iterator<Item = &PathBuf> {
        std::iter::once(&self.git_dir).chain(&self.common)
    }
}

/// What in one Git directory can start programs, with the identity of every
/// file that says so.
#[derive(Debug, Clone, Default)]
pub(super) struct Programs {
    pub(super) found: BTreeSet<String>,
    stamps: BTreeMap<PathBuf, Option<Stamp>>,
}

impl Programs {
    pub(super) fn read(git_dir: &Path) -> Self {
        let mut programs = Self::default();
        for name in ["config", "config.worktree"] {
            let path = git_dir.join(name);
            let stamp = programs.stamp(&path);
            if stamp.is_none() && !exists(&path) {
                continue;
            }
            match read_text(&path) {
                Some(text) => programs.found.extend(program_settings(&text)),
                None => {
                    programs.found.insert(format!("{name} cannot be read"));
                }
            }
        }
        let hooks = git_dir.join("hooks");
        programs.stamp(&hooks);
        let entries = fs::read_dir(&hooks);
        if entries.is_err() && fs::metadata(&hooks).is_ok_and(|metadata| metadata.is_dir()) {
            programs.found.insert("hooks cannot be read".to_string());
        }
        for entry in entries.into_iter().flatten().flatten() {
            if entry.file_name().to_string_lossy().ends_with(".sample") {
                continue;
            }
            let path = entry.path();
            let Ok(target) = fs::metadata(&path) else {
                continue;
            };
            let stamp = programs.stamp(&path);
            if target.is_file() && target.permissions().mode() & 0o111 != 0 {
                programs.found.insert(format!(
                    "{} {stamp:?} {:?}",
                    path.display(),
                    Stamp::from(&target)
                ));
            }
        }
        programs
    }

    fn stamp(&mut self, path: &Path) -> Option<Stamp> {
        stamp_through(&mut self.stamps, path)
    }

    pub(super) fn is_current(&self) -> bool {
        !self.stamps.is_empty()
            && self.stamps.iter().all(|(path, stamp)| {
                Stamp::of(path) == *stamp && !stamp.is_some_and(|stamp| stamp.is_recent())
            })
    }

    /// Whether they changed after `moment`. Without any of these files, the
    /// Git directory itself has to say.
    pub(super) fn are_newer(&self, git_dir: &Path, moment: Duration) -> bool {
        let mut stamps = self.stamps.values().filter_map(|stamp| *stamp).peekable();
        if stamps.peek().is_none() {
            let earliest = moment.saturating_sub(CLOCK_STEP);
            return Stamp::of(git_dir).is_some_and(|stamp| stamp.changed_since(earliest));
        }
        stamps.any(|stamp| stamp.changed_since(moment))
    }
}

pub(super) fn is_harmless(path: &Path) -> bool {
    let Ok(metadata) = fs::symlink_metadata(path) else {
        return false;
    };
    let is_named = |name: &str| path.file_name().is_some_and(|own| own == name);
    if metadata.is_dir() && is_named("hooks") {
        return fs::read_dir(path).is_ok_and(|entries| {
            entries.into_iter().all(|entry| {
                entry.is_ok_and(|entry| entry.file_name().to_string_lossy().ends_with(".sample"))
            })
        });
    }
    metadata.is_file()
        && is_named("config.worktree")
        && read_text(path).is_some_and(|text| only_chooses_files(&text))
}

fn only_chooses_files(text: &str) -> bool {
    let mut section = String::new();
    text.lines().map(str::trim).all(|line| {
        if line.starts_with('[') {
            section = line.to_ascii_lowercase();
            return matches!(section.as_str(), "[core]" | "[index]");
        }
        let setting: String = line
            .chars()
            .filter(|character| !character.is_whitespace())
            .collect::<String>()
            .to_ascii_lowercase();
        let Some((key, "true" | "false")) = setting.split_once('=') else {
            return setting.is_empty();
        };
        match section.as_str() {
            "[core]" => matches!(key, "sparsecheckout" | "sparsecheckoutcone"),
            "[index]" => key == "sparse",
            _ => false,
        }
    })
}

/// Settings in a Git configuration that name a program, or another file that
/// may name one.
pub(super) fn program_settings(text: &str) -> BTreeSet<String> {
    let text = text
        .trim_start_matches('\u{feff}')
        .replace("\\\r\n", "")
        .replace("\\\n", "");
    let mut section = String::new();
    let mut found = BTreeSet::new();
    for line in text.lines() {
        let mut rest = line.trim_start();
        while rest.starts_with('[') {
            let (header, after) = split_section(rest);
            section = header.to_ascii_lowercase();
            rest = after.trim_start();
        }
        if rest.is_empty() || rest.starts_with(['#', ';']) {
            continue;
        }
        let setting: String = rest
            .chars()
            .filter(|character| !character.is_whitespace())
            .collect::<String>()
            .to_ascii_lowercase();
        let Some((key, value)) = setting.split_once('=') else {
            continue;
        };
        if starts_program(&section, key, value, &setting) {
            found.insert(format!("[{section}] {}", rest.trim_end()));
        }
    }
    found
}

fn starts_program(section: &str, key: &str, value: &str, setting: &str) -> bool {
    const PLAIN: [&str; 6] = [
        "fsmonitor=true",
        "fsmonitor=false",
        "clean=git-lfsclean--%f",
        "smudge=git-lfssmudge--%f",
        "smudge=git-lfssmudge--skip--%f",
        "process=git-lfsfilter-process",
    ];
    const EXACT: [&str; 13] = [
        "clean",
        "smudge",
        "process",
        "external",
        "program",
        "helper",
        "driver",
        "path",
        "uploadpack",
        "receivepack",
        "vcs",
        "templatedir",
        "httpd",
    ];
    const PARTIAL: [&str; 11] = [
        "fsmonitor",
        "hookspath",
        "textconv",
        "command",
        "cmd",
        "pager",
        "editor",
        "askpass",
        "gitproxy",
        "difffilter",
        "objectshook",
    ];
    let section = section.trim();
    let within = |name: &str| {
        section
            .strip_prefix(name)
            .is_some_and(|rest| !rest.starts_with(|next: char| next.is_ascii_alphanumeric()))
    };
    let value = value.trim_start_matches('"');
    if within("include") || within("includeif") {
        return true;
    }
    if section.contains("ext::") || value.contains("ext::") || value.starts_with('!') {
        return true;
    }
    if within("color") {
        return false;
    }
    if within("alias") && value.starts_with('-') {
        return true;
    }
    if within("pager") {
        return !["true", "false", "yes", "no", "on", "off", "0", "1"]
            .contains(&value.trim_end_matches('"'));
    }
    if key == "smtpserver" {
        return value.starts_with(['/', '~']);
    }
    !PLAIN.contains(&setting)
        && (EXACT.contains(&key) || PARTIAL.iter().any(|part| key.contains(part)))
}

fn split_section(line: &str) -> (&str, &str) {
    let mut quoted = false;
    let mut escaped = false;
    for (at, character) in line.char_indices().skip(1) {
        match character {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '"' => quoted = !quoted,
            ']' if !quoted => return (&line[1..at], &line[at + 1..]),
            _ => {}
        }
    }
    (&line[1..], "")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_directory_in_the_same_clock_step_counts_as_new() {
        let folder = tempfile::tempdir().expect("folder");
        let path = folder.path();
        let created = Stamp::of(path).expect("stamp").changed;
        let programs = Programs::read(path);
        assert!(programs.are_newer(path, created + CLOCK_STEP));
        assert!(!programs.are_newer(path, created + CLOCK_STEP + Duration::from_nanos(1)));
    }

    #[test]
    fn only_settings_that_start_programs_count() {
        for plain in [
            "[filter \"lfs\"]\n\tclean = git-lfs clean -- %f\n\tprocess = git-lfs filter-process\n",
            "[remote \"origin\"]\n\turl = https://example.invalid/pager/editor.git\n",
            "[core]\n\tfsmonitor = true\n",
            "[pager]\n\tlog = false\n",
            "[color]\n\tpager = true\n",
            "[alias]\n\tst = status --short\n",
            "[sendemail]\n\tsmtpServer = mail.example.invalid\n",
            "# [core]\n; pager = ./go\n",
        ] {
            assert!(program_settings(plain).is_empty(), "{plain}");
        }
        for risky in [
            "[include]\n\tpath = other\n",
            "[includeIf \"gitdir:x\"]\n\tpath = other\n",
            "[core]\n\thooksPath = here\n",
            "[filter \"x\"]\n\tclean = ./go\n",
            "[filter \"a=]b\"] clean = ./go\n",
            "[core] sshCommand = ./go\n",
            "[core] [diff \"x\"] textconv = ./go\n",
            "[core]\n\tpag\\\ner = ./go\n",
            "[credential]\n\thelper = ./go\n",
            "[alias]\n\tst = !./go\n",
            "[alias]\n\tst = -c core.pager=./go log\n",
            "[interactive]\n\tdiffFilter = ./go\n",
            "[pager]\n\tlog = ./go\n",
            "[gc]\n\trecentObjectsHook = ./go\n",
            "[uploadpack]\n\tpackObjectsHook = ./go\n",
            "[browser \"x\"]\n\tcmd = ./go\n",
            "[remote \"x\"]\n\turl = ext::./go\n",
            "[url \"ext::./go \"]\n\tinsteadOf = https://\n",
            "[init]\n\ttemplateDir = here\n",
            "[sendemail]\n\tsmtpServer = /bin/go\n",
        ] {
            assert_eq!(program_settings(risky).len(), 1, "{risky}");
        }
    }
}
