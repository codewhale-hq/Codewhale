use std::io::Read as _;
use std::path::{Path, PathBuf};

use codewhale_config::hooks::{HooksConfig, ImportedHook};

const MAX_HOOK_FILE_BYTES: u64 = 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewedHook {
    pub trigger: String,
    pub command: String,
}

impl std::fmt::Display for ReviewedHook {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.trigger, self.command)
    }
}

pub(crate) fn reviewed_hooks(
    native: &[PathBuf],
    imported: &[ImportedHook],
) -> Result<Vec<ReviewedHook>, String> {
    let imported = imported.iter().map(|hook| ReviewedHook {
        trigger: hook.trigger(),
        command: hook.command_line(),
    });
    let mut hooks = Vec::new();
    for path in native {
        for file in
            hook_files(path).map_err(|error| format!("failed to inspect plugin hooks: {error}"))?
        {
            hooks.extend(native_hooks(&file));
        }
    }
    hooks.extend(imported);
    Ok(hooks)
}

fn hook_files(path: &Path) -> std::io::Result<Vec<PathBuf>> {
    if path.is_file() {
        return Ok(vec![path.to_path_buf()]);
    }
    let mut files = Vec::new();
    codewhale_util::files::visit_confined_dir(path, None, |entry| {
        if entry.undecodable_name.is_some() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "invalid hook file name",
            ));
        }
        let file = path.join(entry.name);
        if !entry.is_dir && file.extension().is_some_and(|ext| ext == "toml") {
            files.push(file);
        }
        Ok(())
    })?;
    files.sort();
    Ok(files)
}

fn native_hooks(path: &Path) -> Vec<ReviewedHook> {
    let Some(config) = read_config(path) else {
        let file = path.file_name().unwrap_or_default().to_string_lossy();
        return vec![ReviewedHook {
            trigger: file.into_owned(),
            command: "this file cannot be read, so its hooks do not run".to_string(),
        }];
    };
    config
        .hooks
        .into_iter()
        .map(|hook| ReviewedHook {
            trigger: match hook.condition {
                None => hook.event.as_str().to_string(),
                Some(_) => format!("{} (with a condition)", hook.event.as_str()),
            },
            command: hook.command,
        })
        .collect()
}

fn read_config(path: &Path) -> Option<HooksConfig> {
    let mut text = String::new();
    codewhale_util::bundle_file::open_bundle_file(path)
        .ok()?
        .take(MAX_HOOK_FILE_BYTES + 1)
        .read_to_string(&mut text)
        .ok()?;
    if text.len() as u64 > MAX_HOOK_FILE_BYTES {
        return None;
    }
    toml::from_str(&text).ok()
}
