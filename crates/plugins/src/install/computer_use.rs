use std::path::Path;
use std::sync::OnceLock;

#[cfg(target_os = "macos")]
mod companion;

use anyhow::{Context, Result, ensure};
use codewhale_net::guard::{GuardedGet, PrivateTargets};
use codewhale_net::network_policy::{Decision, NetworkPolicy};
use codewhale_util::utils::read_response_body_capped;
use semver::Version;
use serde::Deserialize;

use super::{
    InstallSource, PluginInstallOutcome, PluginManifest, PluginUpdateResult, PreparedRemote,
    RemotePreviewOutcome, ensure_target_within_plugins_dir, install_remote_bytes, off_runtime,
    read_install_marker_body, sha256_hex, stage, tarball,
};
use crate::types::{LoadedPlugin, PluginOrigin, PluginScope};

pub const SWITCH_SUPPORTED: bool = cfg!(any(
    target_os = "macos",
    all(target_os = "windows", target_arch = "x86_64")
));
const NAME: &str = "computer-use";
const ARCHIVE: &str = "computer-use.tar.gz";
const SUMS: &str = "SHA256SUMS.txt";
const RELEASES: &str = "https://github.com/codewhale-hq/codewhale-cu-plugin/releases";
const LATEST: &str =
    "https://api.github.com/repos/codewhale-hq/codewhale-cu-plugin/releases/latest";
const ASSET_HOST: &str = "release-assets.githubusercontent.com";
const METADATA_LIMIT: u64 = 1024 * 1024;

fn stable_version(text: &str) -> Result<Version> {
    let version = Version::parse(text).context("invalid Computer Use release version")?;
    ensure!(
        version.pre.is_empty() && version.build.is_empty() && version.to_string() == text,
        "Computer Use requires a stable X.Y.Z version"
    );
    Ok(version)
}

fn is_digest(text: &str) -> bool {
    text.len() == 64
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
}

fn release_url(version: &Version, name: &str) -> String {
    format!("{RELEASES}/download/v{version}/{name}")
}

fn bundled_pin() -> Result<&'static (Version, String)> {
    static BUNDLED: OnceLock<Option<(Version, String)>> = OnceLock::new();
    BUNDLED
        .get_or_init(|| {
            let snapshot: serde_json::Value =
                serde_json::from_str(include_str!("../../assets/first-party-marketplace.json"))
                    .ok()?;
            let mut plugins = snapshot["catalog"]["plugins"]
                .as_array()?
                .iter()
                .filter(|entry| entry["name"] == NAME);
            let pin = plugins.next()?;
            let version = stable_version(pin["version"].as_str()?).ok()?;
            let digest = pin["sha256"].as_str()?;
            (plugins.next().is_none()
                && pin["source"] == release_url(&version, ARCHIVE)
                && is_digest(digest))
            .then(|| (version, digest.to_owned()))
        })
        .as_ref()
        .context("invalid bundled Computer Use pin")
}

fn check_bundled_pin(version: &Version, digest: &str) -> Result<()> {
    let (minimum, expected) = bundled_pin()?;
    ensure!(
        version >= minimum,
        "Computer Use release is older than the bundled version"
    );
    ensure!(
        version != minimum || expected == digest,
        "Computer Use archive disagrees with the bundled checksum"
    );
    Ok(())
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    html_url: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    state: String,
    browser_download_url: String,
    size: u64,
    digest: Option<String>,
}

impl Release {
    fn version(&self) -> Result<Version> {
        ensure!(
            !self.draft && !self.prerelease,
            "Computer Use release is not stable"
        );
        let version = stable_version(
            self.tag_name
                .strip_prefix('v')
                .context("expected a vX.Y.Z tag")?,
        )?;
        ensure!(
            self.html_url == format!("{RELEASES}/tag/v{version}"),
            "wrong Computer Use release URL"
        );
        Ok(version)
    }

    fn asset(&self, version: &Version, name: &str, limit: u64) -> Result<&Asset> {
        let mut matches = self.assets.iter().filter(|asset| asset.name == name);
        let asset = matches
            .next()
            .with_context(|| format!("missing Computer Use asset {name}"))?;
        ensure!(
            matches.next().is_none()
                && asset.state == "uploaded"
                && asset.browser_download_url == release_url(version, name)
                && (1..=limit).contains(&asset.size),
            "invalid or duplicate Computer Use asset {name}"
        );
        asset.sha256()?;
        Ok(asset)
    }
}

impl Asset {
    fn sha256(&self) -> Result<&str> {
        self.digest
            .as_deref()
            .and_then(|d| d.strip_prefix("sha256:"))
            .filter(|d| is_digest(d))
            .context("missing or invalid GitHub asset SHA-256")
    }

    fn verify(&self, bytes: &[u8]) -> Result<()> {
        ensure!(
            bytes.len() as u64 == self.size && sha256_hex(bytes) == self.sha256()?,
            "Computer Use asset {} differs from the GitHub release",
            self.name
        );
        Ok(())
    }

    async fn download(&self, network: &NetworkPolicy) -> Result<Vec<u8>> {
        let bytes = fetch(&self.browser_download_url, self.size, network).await?;
        self.verify(&bytes)?;
        Ok(bytes)
    }
}

fn check_sums(bytes: &[u8], digest: &str) -> Result<()> {
    let mut matches = std::str::from_utf8(bytes)?.lines().filter_map(|line| {
        let (hash, file) = line.split_once(' ')?;
        (file.strip_prefix([' ', '*']) == Some(ARCHIVE)).then_some(hash)
    });
    ensure!(
        matches.next() == Some(digest) && matches.next().is_none(),
        "Computer Use checksum list is missing, ambiguous, or disagrees with GitHub"
    );
    Ok(())
}

#[derive(Debug, thiserror::Error)]
enum PolicyStop {
    #[error("network approval required for {0}")]
    Prompt(String),
    #[error("network access denied for {0}")]
    Denied(String),
}

fn require_host(network: &NetworkPolicy, host: &str) -> Result<()> {
    match network.decide(host) {
        Decision::Allow => Ok(()),
        Decision::Prompt => Err(PolicyStop::Prompt(host.into()).into()),
        Decision::Deny => Err(PolicyStop::Denied(host.into()).into()),
    }
}

fn check_redirect(network: &NetworkPolicy, metadata: bool, url: &reqwest::Url) -> Result<()> {
    ensure!(
        !metadata
            && url.scheme() == "https"
            && url.host_str() == Some(ASSET_HOST)
            && url.port().is_none()
            && url.username().is_empty()
            && url.password().is_none()
            && url.fragment().is_none(),
        "unexpected Computer Use release redirect"
    );
    require_host(network, ASSET_HOST)
}

async fn fetch(url: &str, limit: u64, network: &NetworkPolicy) -> Result<Vec<u8>> {
    let metadata = url == LATEST;
    require_host(
        network,
        if metadata {
            "api.github.com"
        } else {
            "github.com"
        },
    )?;
    let policy = network.clone();
    let redirect = move |url: &reqwest::Url| check_redirect(&policy, metadata, url);
    let response = GuardedGet::new(url, network, "computer_use_install", PrivateTargets::Refuse)
        .accept(if metadata {
            "application/vnd.github+json"
        } else {
            "application/octet-stream"
        })
        .user_agent(concat!("codewhale/", env!("CARGO_PKG_VERSION")))
        .max_redirects(1)
        .redirect_check(&redirect)
        .send()
        .await?;
    ensure!(
        response.status() == reqwest::StatusCode::OK,
        "Computer Use release download failed (HTTP {})",
        response.status()
    );
    read_response_body_capped(response, usize::try_from(limit)?)
        .await
        .map_err(|_| {
            anyhow::anyhow!("Computer Use release download failed or exceeded its size limit")
        })
}

fn inspect_archive(bytes: &[u8], version: &Version, max_size: u64) -> Result<String> {
    let scan = tarball::scan_tarball_for_bundle(bytes, max_size, None)?;
    ensure!(!scan.is_dsh, "expected a native Computer Use plugin bundle");
    let temp = tempfile::tempdir()?;
    tarball::extract_into(&scan, bytes, temp.path(), max_size)?;
    let path = crate::agent_plugin::resolve_manifest_path(temp.path())
        .context("missing Computer Use plugin manifest")?;
    let validated = PluginManifest::validate_from_path(&path).map_err(anyhow::Error::msg)?;
    let plugin = validated.manifest.plugin;
    ensure!(
        plugin.name == NAME && plugin.version == version.to_string(),
        "Computer Use manifest name or version disagrees with the release"
    );
    Ok(validated.content_hash)
}

async fn resolve(network: &NetworkPolicy, max_size: u64) -> Result<PreparedRemote> {
    let metadata = fetch(LATEST, METADATA_LIMIT, network).await?;
    let release: Release =
        serde_json::from_slice(&metadata).context("invalid Computer Use release metadata")?;
    let version = release.version()?;
    let archive = release.asset(&version, ARCHIVE, max_size)?;
    let digest = archive.sha256()?;
    check_bundled_pin(&version, digest)?;
    let sums = release
        .asset(&version, SUMS, METADATA_LIMIT)?
        .download(network)
        .await?;
    check_sums(&sums, digest)?;
    let bytes = archive.download(network).await?;
    let resolved_url = archive.browser_download_url.clone();
    let remote = InstallSource::DirectUrl(format!("{resolved_url}#sha256={digest}"));
    off_runtime(move || {
        let content_hash = inspect_archive(&bytes, &version, max_size)?;
        Ok(PreparedRemote {
            remote,
            resolved_url,
            bytes,
            name: NAME.into(),
            content_hash,
        })
    })
    .await
}

pub async fn prepare_latest(
    network: &NetworkPolicy,
    max_size: u64,
) -> Result<RemotePreviewOutcome> {
    match resolve(network, max_size).await {
        Ok(prepared) => Ok(RemotePreviewOutcome::Ready(prepared)),
        Err(error) => match error.downcast::<PolicyStop>() {
            Ok(PolicyStop::Prompt(host)) => Ok(RemotePreviewOutcome::NeedsApproval(host)),
            Ok(PolicyStop::Denied(host)) => Ok(RemotePreviewOutcome::NetworkDenied(host)),
            Err(error) => Err(error),
        },
    }
}

#[derive(Deserialize)]
struct Receipt {
    schema_version: u32,
    spec: String,
    url: Option<String>,
    source_checksum: String,
    content_digest: String,
    installed_name: String,
    install_nonce: String,
}

fn official_receipt(plugin: &LoadedPlugin) -> Option<(Version, Receipt, String)> {
    if plugin.scope != PluginScope::User
        || plugin.origin != PluginOrigin::CodeWhaleHome
        || plugin.name() != NAME
        || plugin.canonical_root.file_name()? != NAME
    {
        return None;
    }
    let version = stable_version(&plugin.manifest.plugin.version).ok()?;
    let body = read_install_marker_body(&plugin.canonical_root)?;
    let receipt: Receipt = serde_json::from_str(&body).ok()?;
    if receipt.schema_version != 2
        || receipt.installed_name != NAME
        || !is_digest(&receipt.content_digest)
        || receipt.install_nonce.is_empty()
        || plugin.install_nonce.as_deref() != Some(receipt.install_nonce.as_str())
    {
        return None;
    }
    #[cfg(target_os = "macos")]
    if companion::app(&receipt).is_some() {
        return Some((version, receipt, body));
    }
    let url = release_url(&version, ARCHIVE);
    let (bundled, expected) = bundled_pin().ok()?;
    if (&version == bundled && receipt.source_checksum != *expected)
        || !is_digest(&receipt.source_checksum)
        || receipt.spec != format!("{url}#sha256={}", receipt.source_checksum)
        || !receipt
            .url
            .as_ref()
            .is_some_and(|value| *value == url || *value == receipt.spec)
    {
        return None;
    }
    Some((version, receipt, body))
}

#[must_use]
pub fn official_version(existing: &LoadedPlugin) -> Option<String> {
    official_receipt(existing).map(|(version, _, _)| version.to_string())
}

#[must_use]
pub fn companion_install(existing: &LoadedPlugin) -> bool {
    official_receipt(existing).is_some_and(|(_, receipt, _)| receipt.spec.starts_with("path:"))
}

fn verify_existing(
    existing: &LoadedPlugin,
    user_plugins_dir: &Path,
    max_size: u64,
) -> Result<(Version, Receipt, String)> {
    let (version, receipt, body) = official_receipt(existing)
        .context("Computer Use has no matching official install receipt")?;
    let target = user_plugins_dir.join(NAME);
    let verified_target = ensure_target_within_plugins_dir(&target, user_plugins_dir)?;
    ensure!(
        verified_target == existing.canonical_root,
        "the installed Computer Use path changed"
    );
    let temp = tempfile::tempdir()?;
    let original = stage::stage_local_copy(&target, temp.path(), max_size)?;
    ensure!(
        original.name == NAME
            && original.content_hash == receipt.content_digest
            && stage::validate_staged(&target)?.1 == existing.content_hash,
        "Computer Use files were edited. The installed copy was preserved"
    );
    Ok((version, receipt, body))
}

pub async fn verify_installed(
    existing: &LoadedPlugin,
    user_plugins_dir: &Path,
    max_size: u64,
) -> Result<()> {
    let current = existing.clone();
    let dir = user_plugins_dir.to_owned();
    let (_version, _receipt, _) =
        off_runtime(move || verify_existing(&current, &dir, max_size)).await?;
    #[cfg(target_os = "macos")]
    if _receipt.spec.starts_with("path:") {
        let app = companion::app(&_receipt).context("unexpected Computer Use companion path")?;
        companion::verify(app, _version, _receipt.content_digest)
            .await
            .context(
                "Could not verify Computer Use. Reinstall the plugin from the signed companion app",
            )?;
    }
    Ok(())
}

fn verify_replacement(
    prepared: &PreparedRemote,
    user_plugins_dir: &Path,
    max_size: u64,
    existing: &LoadedPlugin,
) -> Result<bool> {
    let new = prepared
        .resolved_url
        .strip_prefix(&format!("{RELEASES}/download/v"))
        .and_then(|path| path.strip_suffix(&format!("/{ARCHIVE}")))
        .context("unexpected Computer Use update source")?;
    let version = stable_version(new)?;
    let digest = sha256_hex(&prepared.bytes);
    ensure!(
        prepared.name == NAME
            && prepared.bytes.len() as u64 <= max_size
            && matches!(&prepared.remote, InstallSource::DirectUrl(spec)
                if *spec == format!("{}#sha256={digest}", prepared.resolved_url)),
        "Computer Use update does not match its release pin"
    );
    check_bundled_pin(&version, &digest)?;
    let (old, receipt, _) = verify_existing(existing, user_plugins_dir, max_size)?;
    ensure!(
        !receipt.spec.starts_with("path:"),
        "Update Computer Use from the signed companion app"
    );
    ensure!(version >= old, "refusing a Computer Use downgrade");
    ensure!(
        version != old
            || (digest == receipt.source_checksum
                && prepared.content_hash == receipt.content_digest),
        "Computer Use checksum changed for the installed version"
    );
    ensure!(
        inspect_archive(&prepared.bytes, &version, max_size)? == prepared.content_hash,
        "Computer Use update changed after preview"
    );

    Ok(version == old)
}

pub async fn update_verified(
    prepared: &PreparedRemote,
    user_plugins_dir: &Path,
    max_size: u64,
    network: &NetworkPolicy,
    existing: &LoadedPlugin,
) -> Result<PluginUpdateResult> {
    let candidate = prepared.clone();
    let dir = user_plugins_dir.to_owned();
    let current = existing.clone();
    let (bytes, same_version) = off_runtime(move || {
        let checked = verify_replacement(&candidate, &dir, max_size, &current)?;
        Ok((candidate.bytes, checked))
    })
    .await?;
    if same_version {
        return Ok(PluginUpdateResult::NoChange);
    }
    let outcome = install_remote_bytes(
        &prepared.remote,
        bytes,
        &prepared.resolved_url,
        network,
        user_plugins_dir,
        max_size,
        super::place::InstallMode::ReplaceExact(existing.content_hash.clone()),
        &|name| (name != NAME).then(|| "Computer Use update changed its plugin name".to_owned()),
        Some(&prepared.content_hash),
        None,
    )
    .await?;
    Ok(match outcome {
        None => PluginUpdateResult::NoChange,
        Some(PluginInstallOutcome::Installed(installed)) => PluginUpdateResult::Updated(installed),
        Some(PluginInstallOutcome::NeedsApproval(host)) => PluginUpdateResult::NeedsApproval(host),
        Some(PluginInstallOutcome::NetworkDenied(host)) => PluginUpdateResult::NetworkDenied(host),
    })
}

#[cfg(test)]
mod tests;
