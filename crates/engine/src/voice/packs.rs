use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use codewhale_net::guard::{GuardedGet, PrivateTargets};
use codewhale_net::network_policy::{DecisionToml, NetworkPolicy};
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

pub(super) struct Detector {
    pub(super) file: RemoteFile,
    pub(super) unpacked_sha256: &'static str,
}

impl Detector {
    fn intact_at(&self, path: &Path) -> bool {
        let mut bytes = Vec::new();
        path.is_file()
            && File::open(path)
                .and_then(|file| file.take(UNPACKED_VAD_MAX).read_to_end(&mut bytes))
                .is_ok()
            && hex_bytes(Sha256::digest(&bytes)) == self.unpacked_sha256
    }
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

fn installed_in(root: &Path) -> Vec<InstalledPack> {
    let dir = revision_dir(root);
    let vad = dir.join(VAD.file.name);
    PACKS
        .iter()
        .filter_map(|pack| {
            let path = dir.join(pack.file.name);
            path.is_file().then(|| InstalledPack {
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
    let detector_intact =
        packs_root().is_some_and(|root| detector_intact(&revision_dir(&root).join(VAD.file.name)));
    pack.file.bytes + if detector_intact { 0 } else { VAD.file.bytes }
}

pub(super) fn detector_intact(path: &Path) -> bool {
    VAD.intact_at(path)
}

pub fn install_pack(
    config: &Config,
    pack: &Pack,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<InstalledPack> {
    let root = packs_root().context("the Codewhale home directory could not be found")?;
    let source = Source::pinned(download_policy(config));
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

fn download_policy(config: &Config) -> NetworkPolicy {
    config.network.clone().map_or_else(
        || NetworkPolicy {
            default: DecisionToml::Allow,
            audit: false,
            ..NetworkPolicy::default()
        },
        NetworkPolicy::from,
    )
}

struct Source {
    base: String,
    network: NetworkPolicy,
    private: PrivateTargets,
    redirect: fn(&reqwest::Url) -> Result<()>,
}

impl Source {
    fn pinned(network: NetworkPolicy) -> Self {
        Self {
            base: format!("https://{PACK_SOURCE}/resolve/{REVISION}/models"),
            network,
            private: PrivateTargets::Refuse,
            redirect: |url| {
                ensure!(
                    trusted_redirect(url),
                    "unexpected redirect to {} for a speech pack",
                    url.host_str().unwrap_or("an address without a host")
                );
                Ok(())
            },
        }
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

fn with_packs_locked<T>(root: &Path, work: impl FnOnce() -> Result<T>) -> Result<T> {
    let path = root.join(".lock");
    let mut lock = fd_lock::RwLock::new(
        File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&path)
            .with_context(|| format!("cannot open {}", path.display()))?,
    );
    let _guard = lock.try_write().context(
        "another codewhale voice command is changing the speech packs; try again when it finishes",
    )?;
    work()
}

fn install_from(
    source: &Source,
    root: &Path,
    pack: &Pack,
    vad: &Detector,
    progress: &mut dyn FnMut(u64, u64),
    verify: Verify<'_>,
) -> Result<InstalledPack> {
    let dir = revision_dir(root);
    std::fs::create_dir_all(&dir).with_context(|| format!("cannot create {}", dir.display()))?;
    with_packs_locked(root, || {
        sweep_partials(&dir);
        let vad_path = dir.join(vad.file.name);
        let pack_path = dir.join(pack.file.name);
        let need_vad = !vad.intact_at(&vad_path);
        let total = pack.file.bytes + if need_vad { vad.file.bytes } else { 0 };
        let mut done = 0;
        let new_vad = need_vad
            .then(|| {
                fetch(source, &vad.file, &dir, UNPACKED_VAD_MAX, &mut |bytes| {
                    done += bytes;
                    progress(done, total);
                })
            })
            .transpose()?;
        let vad_in_use = new_vad
            .as_ref()
            .map_or(vad_path.as_path(), |file| file.path());
        let pack_works = pack_path.is_file() && verify(pack, &pack_path, vad_in_use).is_ok();
        let new_pack = (!pack_works)
            .then(|| {
                let file = fetch(source, &pack.file, &dir, UNPACKED_PACK_MAX, &mut |bytes| {
                    done += bytes;
                    progress(done, total);
                })?;
                verify(pack, file.path(), vad_in_use)?;
                anyhow::Ok(file)
            })
            .transpose()?;
        if let Some(file) = new_vad {
            file.persist(&vad_path)?;
        }
        if let Some(file) = new_pack {
            file.persist(&pack_path)?;
        }
        Ok(InstalledPack {
            pack: *pack,
            path: pack_path,
            vad: vad_path,
        })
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
    let mut packed = partial_file(dir)?;
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(download(source, file, packed.as_file_mut(), progress))
        .with_context(|| format!("could not download {}", file.name))?;
    packed.seek(SeekFrom::Start(0))?;
    unpack(&mut packed, file.name, dir, unpacked_max)
}

async fn download(
    source: &Source,
    file: &RemoteFile,
    packed: &mut File,
    progress: &mut dyn FnMut(u64),
) -> Result<()> {
    let name = file.name;
    let url = format!("{}/{name}.gz", source.base);
    let mut response = GuardedGet::new(&url, &source.network, "speech pack", source.private)
        .timeouts(CONNECT_TIMEOUT, DOWNLOAD_TIMEOUT)
        .redirect_check(&source.redirect)
        .send()
        .await?;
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
    let mut hash = Sha256::new();
    let mut received = 0u64;
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(reqwest::Error::without_url)
        .with_context(|| format!("the download of {name} was interrupted"))?
    {
        received += chunk.len() as u64;
        ensure!(
            received <= file.bytes,
            "{name} is larger than the expected {} bytes",
            file.bytes
        );
        hash.update(&chunk);
        packed.write_all(&chunk)?;
        progress(chunk.len() as u64);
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
    Ok(())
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
    if !root.is_dir() {
        return Ok(false);
    }
    with_packs_locked(root, || {
        let mut removed = false;
        for dir in std::fs::read_dir(root)?.flatten().map(|entry| entry.path()) {
            sweep_partials(&dir);
            let path = dir.join(pack.file.name);
            if path.is_file() {
                std::fs::remove_file(&path)
                    .with_context(|| format!("cannot remove {}", path.display()))?;
                removed = true;
            }
            let last = !PACKS.iter().any(|other| dir.join(other.file.name).exists());
            if last {
                let _ = std::fs::remove_file(dir.join(VAD.file.name));
                let _ = std::fs::remove_dir(&dir);
            }
        }
        Ok(removed)
    })
}

#[cfg(test)]
#[path = "tests/packs.rs"]
mod tests;
