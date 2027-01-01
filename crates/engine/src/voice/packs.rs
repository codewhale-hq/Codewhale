use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use codewhale_net::network_policy::{Decision, NetworkPolicy};
use codewhale_runtime::config::Config;
use codewhale_runtime::hashing::hex_bytes;
use sha2::{Digest, Sha256};

use super::pack_index::{PACKS, REVISION, VAD};

pub const PACK_SOURCE: &str = "huggingface.co/TelegramMessenger/TinyASR";
const SOURCE_HOST: &str = "huggingface.co";
const LOCALLY_TESTED: &[&str] = &["en-es-it-pt"];
const PARTIAL_PREFIX: &str = ".partial-";
const UNPACKED_PACK_MAX: u64 = 96 * 1024 * 1024;
const UNPACKED_VAD_MAX: u64 = 8 * 1024 * 1024;
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(45 * 60);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RemoteFile {
    pub name: &'static str,
    pub bytes: u64,
    pub sha256: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pack {
    pub name: &'static str,
    pub languages: &'static [&'static str],
    pub file: RemoteFile,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledPack {
    pub pack: Pack,
    pub path: PathBuf,
    pub vad: PathBuf,
}

impl Pack {
    pub fn tested_locally(&self) -> bool {
        LOCALLY_TESTED.contains(&self.name)
    }

    pub fn covers(&self, language: &str) -> bool {
        self.languages.contains(&base_language(language))
    }
}

pub fn all_packs() -> &'static [Pack] {
    PACKS
}

pub fn pack_revision() -> &'static str {
    REVISION
}

pub fn pack_named(name: &str) -> Option<&'static Pack> {
    PACKS.iter().find(|pack| pack.name == name)
}

pub fn pack_for_language(language: &str) -> Option<&'static Pack> {
    let base = base_language(language);
    pack_named(base).or_else(|| PACKS.iter().find(|pack| pack.covers(base)))
}

pub(super) fn base_language(language: &str) -> &str {
    let base = language.split('-').next().unwrap_or(language);
    match base {
        "nb" | "nn" => "no",
        base => base,
    }
}

fn packs_root() -> Option<PathBuf> {
    Some(
        codewhale_paths::codewhale_home()
            .ok()
            .flatten()?
            .join("models")
            .join("tinyasr"),
    )
}

fn revision_dir(root: &Path) -> PathBuf {
    root.join(&REVISION[..12])
}

fn usable_file(path: &Path, max: u64) -> bool {
    path.metadata()
        .is_ok_and(|meta| meta.is_file() && (1..=max).contains(&meta.len()))
}

fn installed_in(root: &Path) -> Vec<InstalledPack> {
    let dir = revision_dir(root);
    let vad = dir.join(VAD.name);
    if !usable_file(&vad, UNPACKED_VAD_MAX) {
        return Vec::new();
    }
    PACKS
        .iter()
        .filter_map(|pack| {
            let path = dir.join(pack.file.name);
            usable_file(&path, UNPACKED_PACK_MAX).then(|| InstalledPack {
                pack: *pack,
                path,
                vad: vad.clone(),
            })
        })
        .collect()
}

pub fn installed_packs() -> Vec<InstalledPack> {
    packs_root().map_or_else(Vec::new, |root| installed_in(&root))
}

pub fn installed_pack_for(language: &str) -> Option<InstalledPack> {
    let mut installed = installed_packs();
    let preferred = pack_for_language(language)?.name;
    let index = installed
        .iter()
        .position(|entry| entry.pack.name == preferred)
        .or_else(|| {
            installed
                .iter()
                .position(|entry| entry.pack.covers(language))
        })?;
    Some(installed.swap_remove(index))
}

pub fn download_bytes(pack: &Pack) -> u64 {
    let vad_installed = packs_root()
        .is_some_and(|root| usable_file(&revision_dir(&root).join(VAD.name), UNPACKED_VAD_MAX));
    pack.file.bytes + if vad_installed { 0 } else { VAD.bytes }
}

pub fn install_pack(
    config: &Config,
    pack: &Pack,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<InstalledPack> {
    if let Some(network) = config.network.clone()
        && NetworkPolicy::from(network).decide(SOURCE_HOST) == Decision::Deny
    {
        bail!("the [network] policy denies {SOURCE_HOST}, so nothing was downloaded");
    }
    let root = packs_root().context("the Codewhale home directory could not be found")?;
    let source = Source::pinned()?;
    install_from(&source, &root, pack, &VAD, progress, &|pack, path, vad| {
        super::tiny::verify_loads(pack, path, vad)
    })
}

pub fn remove_pack(pack: &Pack) -> Result<bool> {
    let Some(root) = packs_root() else {
        return Ok(false);
    };
    super::tiny::forget_loaded_models();
    remove_from(&root, pack)
}

struct Source {
    client: reqwest::blocking::Client,
    base: String,
}

impl Source {
    fn pinned() -> Result<Self> {
        let client = codewhale_release::tls::reqwest_blocking_client_builder()
            .https_only(true)
            .connect_timeout(CONNECT_TIMEOUT)
            .timeout(DOWNLOAD_TIMEOUT)
            .redirect(reqwest::redirect::Policy::custom(|attempt| {
                if attempt.previous().len() > 5 || !trusted_redirect(attempt.url()) {
                    attempt.error("unexpected redirect for a speech pack")
                } else {
                    attempt.follow()
                }
            }))
            .build()?;
        Ok(Self {
            client,
            base: format!("https://{PACK_SOURCE}/resolve/{REVISION}/models"),
        })
    }
}

fn trusted_redirect(url: &reqwest::Url) -> bool {
    url.scheme() == "https"
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && url.host_str().is_some_and(|host| {
            host == SOURCE_HOST || host.ends_with(".huggingface.co") || host.ends_with(".hf.co")
        })
}

type Verify<'a> = &'a dyn Fn(&Pack, &Path, &Path) -> Result<()>;

fn install_from(
    source: &Source,
    root: &Path,
    pack: &Pack,
    vad: &RemoteFile,
    progress: &mut dyn FnMut(u64, u64),
    verify: Verify<'_>,
) -> Result<InstalledPack> {
    let dir = revision_dir(root);
    std::fs::create_dir_all(&dir).with_context(|| format!("cannot create {}", dir.display()))?;
    let mut lock = fd_lock::RwLock::new(
        File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(root.join(".lock"))?,
    );
    let _guard = lock
        .try_write()
        .context("another speech pack download is running")?;
    sweep_partials(&dir);

    let vad_path = dir.join(vad.name);
    let pack_path = dir.join(pack.file.name);
    let need_vad = !usable_file(&vad_path, UNPACKED_VAD_MAX);
    let total = pack.file.bytes + if need_vad { vad.bytes } else { 0 };
    let mut done = 0;
    let new_vad = need_vad
        .then(|| {
            fetch(source, vad, &dir, UNPACKED_VAD_MAX, &mut |bytes| {
                done += bytes;
                progress(done, total);
            })
        })
        .transpose()?;
    let new_pack = fetch(source, &pack.file, &dir, UNPACKED_PACK_MAX, &mut |bytes| {
        done += bytes;
        progress(done, total);
    })?;
    verify(
        pack,
        new_pack.path(),
        new_vad
            .as_ref()
            .map_or(vad_path.as_path(), |file| file.path()),
    )?;
    if let Some(file) = new_vad {
        file.persist(&vad_path)?;
    }
    new_pack.persist(&pack_path)?;
    Ok(InstalledPack {
        pack: *pack,
        path: pack_path,
        vad: vad_path,
    })
}

fn partial_file(dir: &Path) -> Result<tempfile::NamedTempFile> {
    tempfile::Builder::new()
        .prefix(PARTIAL_PREFIX)
        .tempfile_in(dir)
        .with_context(|| format!("cannot write in {}", dir.display()))
}

fn sweep_partials(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if entry
            .file_name()
            .to_str()
            .is_some_and(|name| name.starts_with(PARTIAL_PREFIX))
        {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

fn fetch(
    source: &Source,
    file: &RemoteFile,
    dir: &Path,
    unpacked_max: u64,
    progress: &mut dyn FnMut(u64),
) -> Result<tempfile::NamedTempFile> {
    let name = file.name;
    let mut response = source
        .client
        .get(format!("{}/{name}.gz", source.base))
        .header(reqwest::header::ACCEPT_ENCODING, "identity")
        .send()
        .map_err(reqwest::Error::without_url)
        .with_context(|| format!("could not reach the download server for {name}"))?;
    ensure!(
        response.status().is_success(),
        "the download server answered {} for {name}",
        response.status()
    );
    if let Some(length) = response.content_length() {
        ensure!(
            length == file.bytes,
            "{name} is {length} bytes on the server, expected {}",
            file.bytes
        );
    }
    let mut packed = partial_file(dir)?;
    let mut hash = Sha256::new();
    let mut received = 0u64;
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        let read = response
            .read(&mut buffer)
            .with_context(|| format!("the download of {name} was interrupted"))?;
        if read == 0 {
            break;
        }
        received += read as u64;
        ensure!(
            received <= file.bytes,
            "{name} is larger than the expected {} bytes",
            file.bytes
        );
        hash.update(&buffer[..read]);
        packed.write_all(&buffer[..read])?;
        progress(read as u64);
    }
    ensure!(
        received == file.bytes,
        "the download of {name} stopped at {received} of {} bytes",
        file.bytes
    );
    ensure!(
        hex_bytes(hash.finalize()) == file.sha256,
        "{name} does not match its pinned SHA-256"
    );
    packed.seek(SeekFrom::Start(0))?;
    unpack(&mut packed, name, dir, unpacked_max)
}

fn unpack(
    packed: &mut dyn Read,
    name: &str,
    dir: &Path,
    unpacked_max: u64,
) -> Result<tempfile::NamedTempFile> {
    let mut plain = partial_file(dir)?;
    let mut reader = flate2::read::GzDecoder::new(packed).take(unpacked_max + 1);
    let size = std::io::copy(&mut reader, &mut plain)
        .with_context(|| format!("{name} could not be decompressed"))?;
    ensure!(
        (1..=unpacked_max).contains(&size),
        "{name} decompresses to an unexpected size"
    );
    plain.as_file().sync_all()?;
    Ok(plain)
}

fn remove_from(root: &Path, pack: &Pack) -> Result<bool> {
    let Ok(entries) = std::fs::read_dir(root) else {
        return Ok(false);
    };
    let mut removed = false;
    for dir in entries.flatten().map(|entry| entry.path()) {
        let path = dir.join(pack.file.name);
        if !path.is_file() {
            continue;
        }
        std::fs::remove_file(&path).with_context(|| format!("cannot remove {}", path.display()))?;
        removed = true;
        let last = !PACKS.iter().any(|other| dir.join(other.file.name).exists());
        if last {
            let _ = std::fs::remove_file(dir.join(VAD.name));
            let _ = std::fs::remove_dir(&dir);
        }
    }
    Ok(removed)
}

#[cfg(test)]
#[path = "tests/packs.rs"]
mod tests;
