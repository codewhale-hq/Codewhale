use super::*;
use codewhale_util::files::WorkspaceFile;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::io::{self, Read};

const MARKER: &str = ".system/.fingerprint";
const LEGACY_MARKER: &str = ".system-installed-version";
const COMPANIONS: &str = include_str!("shipped_companions.txt");

#[derive(Deserialize, Serialize, PartialEq, Eq)]
struct Marker {
    fingerprint: String,
    selected: BTreeSet<String>,
}

fn read_optional(root: &Path, relative: &Path, limit: usize) -> io::Result<Option<String>> {
    let result = codewhale_util::fs_confined::open_read(root, &root.join(relative));
    let file = match result {
        Ok(file) => file,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err),
    };
    let mut text = String::new();
    file.take(limit as u64 + 1).read_to_string(&mut text)?;
    if text.len() > limit {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Skill receipt exceeds its size limit",
        ));
    }
    Ok(Some(text))
}

fn marker(root: &Path) -> io::Result<Option<Marker>> {
    Ok(read_optional(root, Path::new(MARKER), 16384)?.and_then(|s| serde_json::from_str(&s).ok()))
}

pub(super) fn installed_fingerprint(root: &Path) -> io::Result<Option<String>> {
    Ok(marker(root)?.map(|m| m.fingerprint))
}

fn desired(policy: &BundledSkillsConfig) -> Marker {
    let mut hash = Sha256::new();
    let mut selected = BTreeSet::new();
    for skill in BUNDLED_SKILLS {
        hash.update(skill.name.as_bytes());
        hash.update([0]);
        hash.update(skill.body.as_bytes());
        hash.update([0]);
        if bundled_enabled(policy, skill.name) {
            selected.insert(skill.name.to_owned());
        }
    }
    Marker {
        fingerprint: format!("{:x}", hash.finalize()),
        selected,
    }
}

fn legacy_tree(
    root: &Path,
    name: &str,
    dir: &Path,
    expected: &mut BTreeSet<String>,
) -> io::Result<bool> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let kind = entry.file_type()?;
        let rel = path
            .strip_prefix(root.join(name))
            .map_err(io::Error::other)?;
        let key = rel.to_string_lossy().replace('\\', "/");
        if kind.is_dir() {
            let prefix = format!("{key}/");
            if !expected.iter().any(|p| p.starts_with(&prefix))
                || !legacy_tree(root, name, &path, expected)?
            {
                return Ok(false);
            }
        } else if !kind.is_file() || !expected.remove(&key) {
            return Ok(false);
        } else if key != "SKILL.md" {
            let reference = format!("{name}/{key} ");
            let digest = COMPANIONS
                .lines()
                .find_map(|line| line.strip_prefix(&reference));
            let file = codewhale_util::fs_confined::open_read(root, &path)?;
            if file.metadata()?.len() > 1024 * 1024 {
                return Ok(false);
            }
            let mut file = file.take(1024 * 1024 + 1);
            let mut hash = Sha256::new();
            io::copy(&mut file, &mut hash)?;
            if digest != Some(format!("{:x}", hash.finalize()).as_str()) {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

pub(super) fn legacy_receipt_paths(root: &Path, name: &str) -> Vec<PathBuf> {
    let dir = root.join(name);
    let mut paths = BTreeSet::from([dir.join(".installed-from"), dir.clone()]);
    let prefix = format!("{name}/");
    for relative in COMPANIONS
        .lines()
        .filter_map(|line| line.split_once(' ')?.0.strip_prefix(&prefix))
    {
        for ancestor in Path::new(relative).ancestors() {
            paths.insert(dir.join(ancestor));
        }
    }
    paths.into_iter().collect()
}

pub(super) fn legacy_tree_is_shipped(root: &Path, name: &str) -> io::Result<bool> {
    let dir = root.join(name);
    let Ok(metadata) = fs::symlink_metadata(&dir) else {
        return Ok(false);
    };
    if !metadata.is_dir() || codewhale_util::files::reject_linked_path(root, &dir).is_err() {
        return Ok(false);
    }
    let prefix = format!("{name}/");
    let mut expected: BTreeSet<_> = COMPANIONS
        .lines()
        .filter_map(|line| {
            line.split_once(' ')?
                .0
                .strip_prefix(&prefix)
                .map(str::to_string)
        })
        .collect();
    expected.insert("SKILL.md".to_string());
    Ok(legacy_tree(root, name, &dir, &mut expected)? && expected.is_empty())
}

pub(super) fn legacy_generation(root: &Path) -> Option<u32> {
    if !fs::symlink_metadata(root.join(MARKER))
        .is_err_and(|err| err.kind() == io::ErrorKind::NotFound)
    {
        return None;
    }
    read_optional(root, Path::new(LEGACY_MARKER), 64)
        .ok()
        .flatten()?
        .trim()
        .parse::<u32>()
        .ok()
        .filter(|v| (1..=26).contains(v))
}

fn complete_shipped_copy(root: &Path, dir_name: &str, shipped_name: &str) -> bool {
    if !legacy_tree_is_shipped(root, dir_name).unwrap_or(false) {
        return false;
    }
    let relative = Path::new(dir_name).join("SKILL.md");
    read_optional(root, &relative, 1024 * 1024)
        .ok()
        .flatten()
        .is_some_and(|body| {
            is_exact_bundled_skill(shipped_name, &body)
                || is_superseded_shipped_body(shipped_name, &body)
        })
}

fn migration_stage(root: &Path) -> io::Result<PathBuf> {
    let receipt = Path::new(".system/.retirement");
    let id = match read_optional(root, receipt, 64)? {
        Some(id) => uuid::Uuid::parse_str(&id).map_err(io::Error::other)?,
        None => {
            let id = uuid::Uuid::new_v4();
            WorkspaceFile::open(root, receipt, true)?.publish(id.to_string().as_bytes())?;
            id
        }
    };
    let dir = root.join(format!(".system-retiring-{id}"));
    #[cfg(unix)]
    let builder = &mut fs::DirBuilder::new();
    #[cfg(unix)]
    let builder = std::os::unix::fs::DirBuilderExt::mode(builder, 0o700);
    #[cfg(not(unix))]
    let builder = fs::DirBuilder::new();
    match builder.create(&dir) {
        Ok(()) => {}
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
        Err(err) => return Err(err),
    }
    codewhale_util::files::reject_linked_path(root, &dir).map_err(io::Error::other)?;
    Ok(dir)
}

fn retire_legacy(
    root: &Path,
    staging: &Path,
    dir_name: &str,
    shipped_name: &str,
) -> io::Result<()> {
    let source = root.join(dir_name);
    let target = staging.join(dir_name);
    let deleting = staging.join(format!(".deleting-{dir_name}"));
    if deleting.try_exists()? {
        fs::remove_dir_all(&deleting)?;
    }
    if !target.try_exists()? {
        if !complete_shipped_copy(root, dir_name, shipped_name) {
            return Ok(());
        }
        codewhale_plugins::builtin::publish_snapshot(&source, &target)?;
    }
    if complete_shipped_copy(staging, dir_name, shipped_name) {
        codewhale_plugins::builtin::publish_snapshot(&target, &deleting)?;
        fs::remove_dir_all(&deleting)?;
    } else {
        codewhale_plugins::builtin::publish_snapshot(&target, &source)?;
    }
    Ok(())
}

pub(super) fn seed(root: &Path, skill: &BundledSkill, add_missing: bool) -> io::Result<()> {
    let relative = Path::new(".system").join(skill.name).join("SKILL.md");
    if fs::symlink_metadata(root.join(&relative).with_file_name(".installed-from")).is_ok() {
        return Ok(());
    }
    let existing = match read_optional(root, &relative, 1024 * 1024) {
        Err(err) if err.kind() == io::ErrorKind::InvalidData => return Ok(()),
        result => result?,
    };
    let pending = relative.with_file_name(".updating-SKILL");
    let previous = read_optional(root, &pending, 1024 * 1024);
    let edited = match &previous {
        Ok(Some(body)) => !is_superseded_shipped_body(skill.name, body),
        Err(err) => err.kind() == io::ErrorKind::InvalidData,
        _ => false,
    };
    if edited {
        if existing.is_none() {
            let entry = WorkspaceFile::open(root, &relative, false)?;
            let stage = entry.sibling(".updating-SKILL")?;
            let file = stage.open_retained()?;
            stage.move_opened_to_sibling(&file, &entry)?;
            entry.sync_parent()?;
        }
        return Ok(());
    }
    let previous = previous?;
    if existing
        .as_deref()
        .is_some_and(|body| body != skill.body && is_superseded_shipped_body(skill.name, body))
        && previous.is_none()
    {
        let entry = WorkspaceFile::open(root, &relative, false)?;
        let mut file = entry.open_retained()?;
        let stage = entry.sibling(".updating-SKILL")?;
        entry.move_opened_to_sibling(&file, &stage)?;
        let mut moved = Vec::new();
        (&mut file).take(1024 * 1024 + 1).read_to_end(&mut moved)?;
        if existing.as_deref().map(str::as_bytes) != Some(moved.as_slice()) {
            return stage.move_opened_to_sibling(&file, &entry);
        }
        entry.sync_parent()?;
    } else if existing.is_some() && previous.is_none() {
        return Ok(());
    }
    if add_missing || root.join(&pending).try_exists()? {
        let entry = WorkspaceFile::open(root, &relative, true)?;
        match entry.publish(skill.body.as_bytes()) {
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
            result => result?,
        }
        let stage = entry.sibling(".updating-SKILL")?;
        if let Some(body) = read_optional(root, &pending, 1024 * 1024)?
            && is_superseded_shipped_body(skill.name, &body)
        {
            fs::remove_file(root.join(&pending))?;
            stage.sync_parent()?;
        }
    }
    Ok(())
}

pub fn install_system_skills(root: &Path, policy: &BundledSkillsConfig) -> io::Result<()> {
    if policy.install == Some(BundledSkillsInstall::None) {
        return Ok(());
    }
    let next = desired(policy);
    let repair = policy.install == Some(BundledSkillsInstall::All);
    if !repair && marker(root)?.as_ref() == Some(&next) {
        return Ok(());
    }
    fs::create_dir_all(root)?;
    let lock = WorkspaceFile::open(root, Path::new(".system-install.lock"), true)?
        .open_update(true, false)?;
    lock.lock()?;
    let prior = marker(root)?;
    if !repair && prior.as_ref() == Some(&next) {
        return Ok(());
    }
    let legacy = legacy_generation(root);
    for skill in BUNDLED_SKILLS {
        if !next.selected.contains(skill.name) {
            continue;
        }
        let add_missing = repair
            || match &prior {
                Some(marker) => !marker.selected.contains(skill.name),
                None => legacy.is_none_or(|generation| {
                    generation < skill.introduced_in
                        || root.join(skill.name).join("SKILL.md").is_file()
                }),
            };
        seed(root, skill, add_missing)?;
    }
    if let Some(generation) = legacy {
        let staging = migration_stage(root)?;
        for name in BUNDLED_SKILLS
            .iter()
            .map(|s| s.name)
            .chain(RETIRED_BUNDLED_SKILL_NAMES.iter().copied())
        {
            if shipped_by(name, generation) {
                retire_legacy(root, &staging, name, name)?;
            }
        }
        if shipped_by("personal-goals", generation) && !root.join("personal-goals").try_exists()? {
            retire_legacy(root, &staging, "goals", "personal-goals")?;
        }
        fs::remove_dir(staging)?;
        fs::remove_file(root.join(".system/.retirement"))?;
    }
    if prior.as_ref() != Some(&next) {
        WorkspaceFile::open(root, Path::new(MARKER), true)?.replace(&serde_json::to_vec(&next)?)?;
    }
    Ok(())
}
