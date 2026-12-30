use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use semver::Version;

use super::{NAME, PluginManifest, Receipt, off_runtime};

const APP: &str = "Applications/Codewhale Computer Use.app";
const PLUGIN: &str = "Contents/Resources/plugin";
const REQUIREMENT: &str = r#"-R=anchor apple generic and identifier "net.codewhale.computer-use" and certificate leaf[subject.OU] = "5RDNSHA5TY""#;

pub(super) fn app(receipt: &Receipt) -> Option<PathBuf> {
    if receipt.url.is_some() || !receipt.source_checksum.is_empty() {
        return None;
    }
    let path = receipt.spec.strip_prefix("path:")?;
    let home = std::env::var_os("HOME").map(PathBuf::from);
    std::iter::once(Path::new("/"))
        .chain(home.as_deref().filter(|home| home.is_absolute()))
        .map(|root| root.join(APP))
        .find(|app| app.join(PLUGIN).to_str() == Some(path))
}

pub(super) async fn verify(app: PathBuf, version: Version, digest: String) -> Result<()> {
    let source = app.join(PLUGIN);
    ensure!(
        tokio::fs::canonicalize(&source).await? == source,
        "unexpected companion plugin path"
    );
    let status = tokio::time::timeout(
        Duration::from_secs(30),
        tokio::process::Command::new("/usr/bin/codesign")
            .args(["--verify", "--strict", "--deep", REQUIREMENT])
            .arg(&app)
            .env_clear()
            .current_dir("/")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .status(),
    )
    .await
    .context("companion signature verification timed out")??;
    ensure!(status.success(), "invalid Computer Use companion signature");
    off_runtime(move || {
        let path = crate::agent_plugin::resolve_manifest_path(&source)
            .context("missing companion plugin manifest")?;
        let signed = PluginManifest::validate_from_path(&path).map_err(anyhow::Error::msg)?;
        ensure!(
            signed.canonical_root == source
                && signed.manifest.plugin.name == NAME
                && signed.manifest.plugin.version == version.to_string()
                && signed.content_hash == digest,
            "installed plugin differs from the signed companion"
        );
        Ok(())
    })
    .await
}
