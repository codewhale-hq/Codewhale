//! Installed `codewhale` and `codew` commands that differ from the running one.
//!
//! Nothing found here is ever executed or changed. The build identity is read
//! from the version text compiled into the file.

use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use crate::installs::is_codewhale_binary;

const COMMANDS: [&str; 2] = ["codewhale", "codew"];
const CHUNK: usize = 1 << 20;
const LONGEST_IDENTITY: usize = 64;
const COMMIT_DIGITS: usize = 12;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OtherBuild {
    pub path: PathBuf,
    pub build: Option<String>,
    pub first_on_path: bool,
}

#[must_use]
pub fn other_builds(running: &Path) -> Vec<OtherBuild> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let on_path: Vec<PathBuf> = std::env::split_paths(&path)
        .filter(|dir| dir.is_absolute())
        .collect();
    let home_dirs = crate::installs::home_dir()
        .map(|home| {
            [
                home.join(".local").join("bin"),
                home.join(".cargo").join("bin"),
            ]
        })
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
    other_builds_in(running, &on_path, &home_dirs)
}

fn executable(path: &Path) -> bool {
    let Ok(metadata) = fs::metadata(path) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        if metadata.permissions().mode() & 0o111 == 0 {
            return false;
        }
    }
    metadata.is_file()
}

fn launches_running_install(path: &Path, running: &Path) -> bool {
    let Some(bin) = path.parent() else {
        return false;
    };
    matches!(
        path.file_name().and_then(|name| name.to_str()),
        Some("codewhale.js" | "codew.js")
    ) && bin.ends_with("bin")
        && running.starts_with(bin.join("downloads"))
}

fn other_builds_in(running: &Path, on_path: &[PathBuf], extra: &[PathBuf]) -> Vec<OtherBuild> {
    let running = fs::canonicalize(running).unwrap_or_else(|_| running.to_path_buf());
    let mut seen = vec![running.clone()];
    let mut others = Vec::new();
    for command in COMMANDS {
        let file = format!("{command}{}", std::env::consts::EXE_SUFFIX);
        let mut first = true;
        for (dir, searched) in on_path
            .iter()
            .map(|dir| (dir, true))
            .chain(extra.iter().map(|dir| (dir, false)))
        {
            let path = dir.join(&file);
            let Ok(resolved) = fs::canonicalize(&path) else {
                continue;
            };
            if !executable(&resolved) {
                continue;
            }
            let first_on_path = searched && std::mem::take(&mut first);
            if seen.contains(&resolved) {
                continue;
            }
            seen.push(resolved.clone());
            if launches_running_install(&resolved, &running) || same_contents(&running, &resolved) {
                continue;
            }
            others.push(OtherBuild {
                build: is_codewhale_binary(&resolved)
                    .then(|| embedded_build(&resolved))
                    .flatten(),
                path,
                first_on_path,
            });
        }
    }
    others
}

fn same_contents(left: &Path, right: &Path) -> bool {
    let (Ok(mut left), Ok(mut right)) = (fs::File::open(left), fs::File::open(right)) else {
        return false;
    };
    let length = |file: &fs::File| file.metadata().map(|meta| meta.len()).ok();
    if length(&left) != length(&right) {
        return false;
    }
    let (mut ours, mut theirs) = (vec![0; CHUNK], vec![0; CHUNK]);
    loop {
        let Ok(read) = left.read(&mut ours) else {
            return false;
        };
        if read == 0 {
            return true;
        }
        if right.read_exact(&mut theirs[..read]).is_err() || ours[..read] != theirs[..read] {
            return false;
        }
    }
}

fn embedded_build(path: &Path) -> Option<String> {
    let mut file = fs::File::open(path).ok()?;
    let mut window = Vec::with_capacity(CHUNK + LONGEST_IDENTITY);
    let mut chunk = vec![0; CHUNK];
    let mut counts: HashMap<String, usize> = HashMap::new();
    loop {
        let read = file.read(&mut chunk).ok()?;
        if read == 0 {
            break;
        }
        let carried = window.len();
        window.extend_from_slice(&chunk[..read]);
        for identity in identities(&window, carried) {
            *counts.entry(identity).or_default() += 1;
        }
        let keep = window.len().saturating_sub(LONGEST_IDENTITY);
        window.drain(..keep);
    }
    counts
        .into_iter()
        .max_by(|(left, left_count), (right, right_count)| {
            left_count
                .cmp(right_count)
                .then_with(|| right.len().cmp(&left.len()))
                .then_with(|| left.cmp(right))
        })
        .map(|(identity, _)| identity)
}

fn identities(bytes: &[u8], after: usize) -> Vec<String> {
    let mut found = Vec::new();
    for close in after..bytes.len() {
        if bytes[close] != b')' || close < COMMIT_DIGITS + 7 {
            continue;
        }
        let commit = close - COMMIT_DIGITS;
        if !bytes[commit..close].iter().all(u8::is_ascii_hexdigit)
            || &bytes[commit - 2..commit] != b" ("
        {
            continue;
        }
        let end = commit - 2;
        let start = bytes[..end]
            .iter()
            .rposition(|byte| !(byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-')))
            .map_or(0, |index| index + 1);
        let version = String::from_utf8_lossy(&bytes[start..end]);
        if let Some(version) = version_suffix(&version) {
            found.push(format!(
                "{version} ({})",
                String::from_utf8_lossy(&bytes[commit..close])
            ));
        }
    }
    found
}

fn version_suffix(text: &str) -> Option<&str> {
    let core = text.split_once('-').map_or(text, |(core, _)| core);
    let mut dots = core.rmatch_indices('.').map(|(index, _)| index);
    let (patch, minor) = (dots.next()?, dots.next()?);
    let major = core[..minor]
        .rfind(|c: char| !c.is_ascii_digit())
        .map_or(0, |index| index + 1);
    let numbers = [
        &core[major..minor],
        &core[minor + 1..patch],
        &core[patch + 1..],
    ];
    numbers
        .iter()
        .all(|part| (1..=4).contains(&part.len()) && part.chars().all(|c| c.is_ascii_digit()))
        .then(|| &text[major..])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mark_executable(path: &Path) {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
        }
        #[cfg(not(unix))]
        let _ = path;
    }

    fn binary(path: &Path, build: &str) {
        let mut bytes = b"\x7fELF".to_vec();
        bytes.extend_from_slice(crate::UPDATE_USER_AGENT.as_bytes());
        bytes.resize(CHUNK - 6, 0);
        for prefix in ["\0", "\0", "6"] {
            bytes.extend_from_slice(format!("{prefix}{build}\0").as_bytes());
        }
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
        mark_executable(path);
    }

    #[test]
    fn reports_only_differing_builds_and_reads_their_identity() {
        let root = tempfile::tempdir().unwrap();
        let name = |dir: &str, command: &str| {
            root.path()
                .join(dir)
                .join(format!("{command}{}", std::env::consts::EXE_SUFFIX))
        };
        let running = name("running", "codewhale");
        binary(&running, "0.10.7 (0123456789ab)");
        binary(&name("same", "codewhale"), "0.10.7 (0123456789ab)");
        binary(&name("old", "codewhale"), "0.10.5-beta.2 (ba9876543210)");
        let launcher = name("extra", "codew");
        fs::create_dir_all(launcher.parent().unwrap()).unwrap();
        fs::write(&launcher, "#!/bin/sh\nexit 1\n").unwrap();

        mark_executable(&launcher);
        let dirs = |names: &[&str]| {
            names
                .iter()
                .map(|name| root.path().join(name))
                .collect::<Vec<_>>()
        };
        let others = other_builds_in(
            &running,
            &dirs(&["old", "same", "missing"]),
            &dirs(&["extra", "old", "running"]),
        );
        assert_eq!(
            others,
            [
                OtherBuild {
                    path: name("old", "codewhale"),
                    build: Some("0.10.5-beta.2 (ba9876543210)".to_string()),
                    first_on_path: true,
                },
                OtherBuild {
                    path: launcher,
                    build: None,
                    first_on_path: false,
                },
            ]
        );
    }

    #[cfg(unix)]
    #[test]
    fn ignores_the_running_npm_install_and_skips_nonexecutables() {
        let root = tempfile::tempdir().unwrap();
        let bin = root.path().join("node_modules/codewhale/bin");
        let running = bin.join("downloads/codewhale");
        binary(&running, "0.10.7 (0123456789ab)");
        let links = root.path().join("bin");
        fs::create_dir_all(&links).unwrap();
        for command in COMMANDS {
            let script = bin.join(format!("{command}.js"));
            fs::write(&script, "#!/usr/bin/env node").unwrap();
            mark_executable(&script);
            std::os::unix::fs::symlink(&script, links.join(command)).unwrap();
        }
        let other = root.path().join("other");
        fs::create_dir_all(&other).unwrap();
        let script = other.join("codewhale");
        fs::write(&script, "#!/bin/sh").unwrap();
        let path = [other, links];
        assert!(other_builds_in(&running, &path, &[]).is_empty());
        mark_executable(&script);
        assert_eq!(
            other_builds_in(&running, &path, &[]),
            [OtherBuild {
                path: script,
                build: None,
                first_on_path: true,
            }]
        );
    }
}
