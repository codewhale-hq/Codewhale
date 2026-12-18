use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use codewhale_config::private_directory::PrivateDirectory;
use codewhale_runtime::hashing::sha256_hex;
use serde::{Deserialize, Serialize};

use super::{Build, Bundle, MAX_BYTES, MAX_ENTRIES, layer_root, media_type};

const MAX_ARCHIVE: usize = 24 * 1024 * 1024;
const MAX_CATALOG: usize = 1024 * 1024;
const MAX_DIFF: usize = 64 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BuildRecord {
    pub id: String,
    pub run_id: String,
    pub project: String,
    pub prepared_at: String,
    pub tasks: Vec<String>,
    pub files: usize,
    pub unscored: Vec<String>,
    pub source: String,
    pub layered: bool,
    pub attempts: BTreeMap<String, AttemptRecord>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AttemptRecord {
    pub worker_id: String,
    pub attempt: u32,
    pub session_id: Option<String>,
    pub verification: String,
    pub changed_files: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct BuildComparison {
    pub before: BuildRecord,
    pub after: BuildRecord,
    pub changed_files: Vec<String>,
    pub diff: String,
    pub truncated: bool,
}

#[derive(Serialize, Deserialize)]
struct Entry {
    record: BuildRecord,
    sha256: String,
}

fn key(workspace: &Path) -> Result<String> {
    Ok(sha256_hex(
        workspace.canonicalize()?.as_os_str().as_encoded_bytes(),
    ))
}

fn directory(workspace: &Path) -> Result<PathBuf> {
    Ok(codewhale_config::codewhale_home()?
        .join("fleet-builds")
        .join(key(workspace)?))
}

fn full_id(id: &str) -> bool {
    id.len() == 64
        && id
            .bytes()
            .all(|c| c.is_ascii_digit() || matches!(c, b'a'..=b'f'))
}

fn read(dir: &PrivateDirectory, name: &str, limit: usize) -> Result<Option<Vec<u8>>> {
    let Some(file) = dir.open_owned_file_for_read(name)? else {
        return Ok(None);
    };
    let mut buf = Vec::new();
    file.take((limit + 1) as u64).read_to_end(&mut buf)?;
    ensure!(buf.len() <= limit, "Stored build exceeds the size limit");
    Ok(Some(buf))
}

fn catalog(dir: &PrivateDirectory) -> Result<Vec<Entry>> {
    let Some(bytes) = read(dir, "versions.json", MAX_CATALOG)? else {
        return Ok(Vec::new());
    };
    let index: Vec<Entry> = serde_json::from_slice(&bytes)?;
    ensure!(
        index
            .iter()
            .all(|e| full_id(&e.record.id) && full_id(&e.sha256)),
        "Invalid build catalog"
    );
    Ok(index)
}

pub fn list(workspace: &Path, run: Option<&str>) -> Result<Vec<BuildRecord>> {
    let path = directory(workspace)?;
    if !path.try_exists()? {
        return Ok(Vec::new());
    }
    let dir = PrivateDirectory::inspect(&path)?;
    Ok(catalog(&dir)?
        .into_iter()
        .map(|entry| entry.record)
        .filter(|item| run.is_none_or(|id| item.run_id == id))
        .collect())
}

pub fn remember(workspace: &Path, run: &str, build: &Build) -> Result<()> {
    ensure!(
        full_id(&build.id) && build.source != "history",
        "Only a prepared build can be saved"
    );
    let dir = PrivateDirectory::admit(&directory(workspace)?)?;
    let lock = dir.open_internal_file("history.lock")?;
    lock.lock()?;
    let mut index = catalog(&dir)?;
    if index.iter().any(|entry| entry.record.id == build.id) {
        return Ok(());
    }
    let record = BuildRecord {
        id: build.id.clone(),
        run_id: run.to_owned(),
        project: build.project.clone(),
        prepared_at: chrono::Utc::now().to_rfc3339(),
        tasks: build.tasks.clone(),
        files: build.files.len(),
        unscored: build.unscored.clone(),
        source: build.source.to_owned(),
        layered: build.layered,
        attempts: build.attempts.clone(),
    };
    let files: BTreeMap<_, _> = build
        .files
        .iter()
        .map(|(name, data)| (name, STANDARD.encode(data)))
        .collect();
    let payload = serde_json::to_vec(&(key(workspace)?, &record, files))?;
    ensure!(payload.len() <= MAX_ARCHIVE, "Build archive is too large");
    index.insert(
        0,
        Entry {
            record,
            sha256: sha256_hex(&payload),
        },
    );
    let expired = if index.len() > 12 { index.pop() } else { None };
    let bytes = serde_json::to_vec(&index)?;
    ensure!(bytes.len() <= MAX_CATALOG, "Build catalog is too large");
    dir.write_owned_file(&format!("{}.bundle", build.id), &payload, true)?;
    dir.write_owned_file("versions.json", &bytes, true)?;
    if let Some(old) = expired {
        let file = format!("{}.bundle", old.record.id);
        if let Some(data) = read(&dir, &file, MAX_ARCHIVE)?
            && sha256_hex(&data) == old.sha256
        {
            dir.remove_raw(&file)?;
        }
    }
    Ok(())
}

pub fn load(workspace: &Path, id: &str) -> Result<(BuildRecord, Build)> {
    ensure!(full_id(id), "Use the full Fleet build ID");
    let dir = PrivateDirectory::inspect(&directory(workspace)?)?;
    let entry = catalog(&dir)?
        .into_iter()
        .find(|row| row.record.id == id)
        .context("Build not found for this project and profile")?;
    let bytes = read(&dir, &format!("{id}.bundle"), MAX_ARCHIVE)?.context("Missing saved build")?;
    ensure!(
        sha256_hex(&bytes) == entry.sha256,
        "Saved build changed on disk"
    );
    let (project, record, files): (String, BuildRecord, BTreeMap<String, String>) =
        serde_json::from_slice(&bytes)?;
    ensure!(
        project == key(workspace)?
            && record.id == id
            && record.run_id == entry.record.run_id
            && files.len() == record.files
            && files.len() <= MAX_ENTRIES,
        "Saved build identity mismatch"
    );
    let mut bundle = Bundle::default();
    for (name, encoded) in files {
        layer_root(&name)?;
        ensure!(media_type(&name).is_some(), "Unsupported saved file");
        let content = STANDARD.decode(encoded)?;
        bundle.bytes += content.len();
        ensure!(
            bundle.bytes <= MAX_BYTES,
            "Saved build exceeds the preview limit"
        );
        bundle.files.insert(name, content);
    }
    bundle.validate()?;
    let build = Build {
        id: record.id.clone(),
        project: record.project.clone(),
        tasks: record.tasks.clone(),
        unscored: record.unscored.clone(),
        attempts: record.attempts.clone(),
        files: bundle.files,
        layered: record.layered,
        source: "history",
        stamp: PathBuf::new(),
    };
    Ok((record, build))
}

pub fn compare(workspace: &Path, a: &str, b: &str) -> Result<BuildComparison> {
    let (before, left) = load(workspace, a)?;
    let (after, right) = load(workspace, b)?;
    let mut diff = String::new();
    let mut changed_files = Vec::new();
    let mut truncated = false;
    for path in left
        .files
        .keys()
        .chain(right.files.keys().filter(|p| !left.files.contains_key(*p)))
    {
        let old = left.files.get(path);
        let new = right.files.get(path);
        if old == new {
            continue;
        }
        changed_files.push(path.to_owned());
        if truncated || changed_files.len() > 64 {
            truncated = true;
            continue;
        }
        let old = old.map(Vec::as_slice).unwrap_or_default();
        let new = new.map(Vec::as_slice).unwrap_or_default();
        if old.len() + new.len() > MAX_DIFF * 2 {
            truncated = true;
            continue;
        }
        let (Ok(old), Ok(new)) = (std::str::from_utf8(old), std::str::from_utf8(new)) else {
            continue;
        };
        let delta = similar::TextDiff::configure()
            .timeout(std::time::Duration::from_millis(75))
            .diff_lines(old, new)
            .unified_diff()
            .header(&format!("a/{path}"), &format!("b/{path}"))
            .to_string();
        let safe = codewhale_sanitize::redact::redact_secrets(&delta);
        if safe.len() + diff.len() > MAX_DIFF {
            truncated = true;
            continue;
        }
        diff.extend(safe.chars().filter(|c| {
            !codewhale_sanitize::sanitize::is_bidi_control(*c)
                && (!c.is_control() || matches!(c, '\n' | '\t'))
        }));
    }
    Ok(BuildComparison {
        before,
        after,
        changed_files,
        diff,
        truncated,
    })
}
