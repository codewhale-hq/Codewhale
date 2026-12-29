use super::*;
use crate::discovery::{DiscoveryConfig, discover_with_config};
use crate::install::{DEFAULT_MAX_SIZE_BYTES as LIMIT, install_prepared_remote};
use codewhale_skill_install::bounded_tar::test_archives::archive_from_entries;
use codewhale_skill_install::install::INSTALLED_FROM_MARKER;
use serde_json::json;
use std::fs;

fn policy(default: Decision) -> NetworkPolicy {
    NetworkPolicy {
        default: default.into(),
        ..Default::default()
    }
}

#[tokio::test]
async fn policy_precedes_metadata_and_pinned_redirects_require_separate_approval() {
    let prompt = policy(Decision::Prompt);
    let deny = policy(Decision::Deny);
    assert!(matches!(prepare_latest(&prompt, LIMIT).await.unwrap(),
        RemotePreviewOutcome::NeedsApproval(host) if host == "api.github.com"));
    assert!(matches!(prepare_latest(&deny, LIMIT).await.unwrap(),
        RemotePreviewOutcome::NetworkDenied(host) if host == "api.github.com"));

    let asset: reqwest::Url = format!("https://{ASSET_HOST}/asset?signature=secret")
        .parse()
        .unwrap();
    assert!(
        matches!(check_redirect(&prompt, false, &asset).unwrap_err().downcast::<PolicyStop>().unwrap(),
        PolicyStop::Prompt(host) if host == ASSET_HOST)
    );
    assert!(
        matches!(check_redirect(&deny, false, &asset).unwrap_err().downcast::<PolicyStop>().unwrap(),
        PolicyStop::Denied(host) if host == ASSET_HOST)
    );
    let allow = policy(Decision::Allow);
    check_redirect(&allow, false, &asset).unwrap();
    assert!(check_redirect(&allow, true, &asset).is_err());
    for url in [
        "https://example.org/asset",
        "https://release-assets.githubusercontent.com.example.org/asset",
        "http://release-assets.githubusercontent.com/asset",
        "https://release-assets.githubusercontent.com:8443/asset",
        "https://username@release-assets.githubusercontent.com/asset",
    ] {
        assert!(check_redirect(&allow, false, &url.parse().unwrap()).is_err());
    }
}

fn release() -> serde_json::Value {
    json!({
        "tag_name": "v1.2.3", "draft": false, "prerelease": false,
        "html_url": format!("{RELEASES}/tag/v1.2.3"),
        "assets": [{
            "name": ARCHIVE, "state": "uploaded",
            "browser_download_url": format!("{RELEASES}/download/v1.2.3/{ARCHIVE}"),
            "size": 4, "digest": format!("sha256:{}", sha256_hex(b"data"))
        }]
    })
}

#[test]
fn only_stable_official_release_with_unique_bounded_uploads_is_accepted() {
    let metadata = release();
    let valid: Release = serde_json::from_value(metadata.clone()).unwrap();
    let version = valid.version().unwrap();
    let archive = valid.asset(&version, ARCHIVE, 4).unwrap();
    archive.verify(b"data").unwrap();
    assert!(archive.verify(b"Data").is_err());
    assert!(archive.verify(b"data!").is_err());
    assert!(valid.asset(&version, ARCHIVE, 3).is_err());
    assert!(valid.asset(&version, SUMS, METADATA_LIMIT).is_err());

    for tag in [
        "1.2.3",
        "v1.2.3-rc.1",
        "v1.2.3+local",
        "v01.2.3",
        "v1.2.3/path",
    ] {
        let mut bad = metadata.clone();
        bad["tag_name"] = json!(tag);
        bad["html_url"] = json!(format!("{RELEASES}/tag/{tag}"));
        assert!(
            serde_json::from_value::<Release>(bad)
                .unwrap()
                .version()
                .is_err()
        );
    }
    for (field, value) in [
        ("draft", json!(true)),
        ("prerelease", json!(true)),
        ("html_url", json!("https://example.com/v1.2.3")),
    ] {
        let mut bad = metadata.clone();
        bad[field] = value;
        assert!(
            serde_json::from_value::<Release>(bad)
                .unwrap()
                .version()
                .is_err()
        );
    }
    for (field, value) in [
        ("state", json!("starter")),
        ("size", json!(0)),
        ("digest", json!(null)),
        ("digest", json!("sha256:bad")),
        (
            "browser_download_url",
            json!(format!("{RELEASES}/download/v1.2.2/{ARCHIVE}")),
        ),
        (
            "browser_download_url",
            json!(format!("https://example.com/{ARCHIVE}")),
        ),
    ] {
        let mut bad = metadata.clone();
        bad["assets"][0][field] = value;
        assert!(
            serde_json::from_value::<Release>(bad)
                .unwrap()
                .asset(&version, ARCHIVE, 4)
                .is_err()
        );
    }
    let mut duplicate = metadata.clone();
    duplicate["assets"]
        .as_array_mut()
        .unwrap()
        .push(metadata["assets"][0].clone());
    assert!(
        serde_json::from_value::<Release>(duplicate)
            .unwrap()
            .asset(&version, ARCHIVE, 4)
            .is_err()
    );
}

#[test]
fn checksum_file_and_immutable_bundled_pin_must_agree() {
    let (version, digest) = bundled_pin().unwrap();
    let line = format!("{digest}  {ARCHIVE}\n");
    check_sums(line.as_bytes(), digest).unwrap();
    check_sums(format!("{digest} *{ARCHIVE}\r\n").as_bytes(), digest).unwrap();
    assert!(check_sums(line.repeat(2).as_bytes(), digest).is_err());
    assert!(check_sums(line.as_bytes(), &sha256_hex(b"wrong")).is_err());
    assert!(check_sums(format!("{digest}  other.tar.gz").as_bytes(), digest).is_err());
    check_bundled_pin(version, digest).unwrap();
    assert!(check_bundled_pin(version, &sha256_hex(b"changed")).is_err());
    assert!(check_bundled_pin(&Version::new(0, 0, 0), digest).is_err());
}

fn archive(name: &str, version: &str, file: &[u8]) -> Vec<u8> {
    let manifest =
        format!("schema_version = 1\n[plugin]\nname = {name:?}\nversion = {version:?}\n");
    archive_from_entries(&[
        ("bundle/plugin.toml", manifest.as_bytes()),
        ("bundle/content.txt", file),
    ])
}

fn prepared(version: &str, file: &[u8]) -> PreparedRemote {
    let bytes = archive(NAME, version, file);
    let version = stable_version(version).unwrap();
    let resolved_url = release_url(&version, ARCHIVE);
    PreparedRemote {
        remote: InstallSource::DirectUrl(format!("{resolved_url}#sha256={}", sha256_hex(&bytes))),
        resolved_url,
        name: NAME.into(),
        content_hash: inspect_archive(&bytes, &version, LIMIT).unwrap(),
        bytes,
    }
}

#[test]
fn stage_checks_exact_manifest_without_installing() {
    let version = Version::new(1, 2, 3);
    let bytes = archive(NAME, "1.2.3", b"test");
    inspect_archive(&bytes, &version, LIMIT).unwrap();
    assert!(inspect_archive(&bytes, &version, 5).is_err());
    assert!(inspect_archive(&bytes, &Version::new(1, 2, 4), LIMIT).is_err());
    assert!(inspect_archive(&archive("different", "1.2.3", b""), &version, LIMIT).is_err());
}

fn discover(dir: &Path) -> LoadedPlugin {
    discover_with_config(&DiscoveryConfig {
        workspace: dir.join("workspace"),
        user_plugins_dir: dir.into(),
        workspace_plugins_dir: dir.join("workspace/.codewhale/plugins"),
        builtin_plugin_dirs: vec![],
        state_path: dir.join("state.json"),
    })
    .get(NAME)
    .unwrap()
    .clone()
}

async fn install(dir: &Path, release: &PreparedRemote) -> LoadedPlugin {
    let installed = install_prepared_remote(
        release,
        dir,
        LIMIT,
        &policy(Decision::Deny),
        &|_| None,
        &release.content_hash,
    )
    .await
    .unwrap();
    assert!(matches!(installed, PluginInstallOutcome::Installed(_)));
    discover(dir)
}

#[tokio::test]
async fn older_official_install_upgrades_without_granting_trust_or_replacing_identical_bytes() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let existing = install(dir, &prepared("0.0.1", b"old")).await;
    assert_eq!(official_version(&existing).as_deref(), Some("0.0.1"));
    assert!(!companion_install(&existing));
    verify_installed(&existing, dir, LIMIT).await.unwrap();
    let release = prepared("99.0.0", b"new");
    let network = policy(Decision::Deny);
    let result = update_verified(&release, dir, LIMIT, &network, &existing)
        .await
        .unwrap();
    assert!(matches!(result, PluginUpdateResult::Updated(_)));
    let now = discover(dir);
    assert_eq!(official_version(&now).as_deref(), Some("99.0.0"));
    assert!(!now.trusted());
    assert!(!now.enabled);
    assert_ne!(existing.install_nonce, now.install_nonce);
    assert!(verify_installed(&existing, dir, LIMIT).await.is_err());
    let result = update_verified(&release, dir, LIMIT, &network, &now)
        .await
        .unwrap();
    assert!(matches!(result, PluginUpdateResult::NoChange));
    assert_eq!(discover(dir).install_nonce, now.install_nonce);
}

#[tokio::test]
async fn updates_preserve_edited_bundles_and_reject_wrong_origins_and_version_changes() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let release = prepared("99.0.0", b"original");
    let existing = install(dir, &release).await;
    let mut wrong = existing.clone();
    wrong.scope = PluginScope::Workspace;
    assert!(official_version(&wrong).is_none());
    let network = policy(Decision::Deny);
    let next = prepared("99.0.1", b"replacement");
    let mut foreign = next.clone();
    foreign.resolved_url = "https://example.org/file.tar.gz".into();
    for candidate in [
        prepared("98.0.0", b"downgrade"),
        prepared("99.0.0", b"changed"),
        foreign,
    ] {
        assert!(
            update_verified(&candidate, dir, LIMIT, &network, &existing)
                .await
                .is_err()
        );
    }
    let content = dir.join(NAME).join("content.txt");
    fs::write(&content, b"local edits").unwrap();
    let edited = discover(dir);
    assert!(verify_installed(&edited, dir, LIMIT).await.is_err());
    assert!(
        update_verified(&next, dir, LIMIT, &network, &edited)
            .await
            .is_err()
    );
    assert_eq!(fs::read(&content).unwrap(), b"local edits");
    let marker = dir.join(NAME).join(INSTALLED_FROM_MARKER);
    let mut body: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&marker).unwrap()).unwrap();
    body["spec"] = json!("path:/tmp/other/Codewhale Computer Use.app/Contents/Resources/plugin");
    fs::write(marker, body.to_string()).unwrap();
    assert!(official_version(&discover(dir)).is_none());
}

#[cfg(target_os = "macos")]
#[test]
fn companion_matches_only_the_exact_local_app_receipt() {
    let mut receipt: Receipt = serde_json::from_value(json!({
        "schema_version": 2, "url": null, "source_checksum": "", "content_digest": sha256_hex(b"payload"),
        "installed_name": NAME, "install_nonce": "1234",
        "spec": "path:/Applications/Codewhale Computer Use.app/Contents/Resources/plugin"
    })).unwrap();
    assert_eq!(
        companion::app(&receipt).unwrap(),
        Path::new("/Applications/Codewhale Computer Use.app")
    );
    for path in [
        "path:/tmp/Applications/Codewhale Computer Use.app/Contents/Resources/plugin",
        "path:/Applications/Codewhale Computer Use.app/Contents/Resources/plugin/..",
        "path:/Applications/Codewhale Computer Use.app/Contents/Resources/other",
        "path:/Applications/Other.app/Contents/Resources/plugin",
    ] {
        receipt.spec = path.into();
        assert!(companion::app(&receipt).is_none());
    }
}
