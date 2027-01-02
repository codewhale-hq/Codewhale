use super::document::{LoadedCatalogDocument, valid_marketplace_name};
use super::parsers::{MarketplaceDocument, parse_catalog};
use super::store::StoredMarketplaceCatalog;
use super::types::{MarketplaceCatalogId, MarketplaceFormat, MarketplaceSourceSpec};
use anyhow::{Context, Result, ensure};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use codewhale_net::guard::{GuardedGet, PrivateTargets};
use codewhale_net::network_policy::{Decision, NetworkPolicy, host_from_url};
use serde::{Deserialize, Serialize};
use std::path::{Component, Path};
use std::time::Duration;

const LIMIT: usize = 4 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SignedIndex {
    pub sequence: u64,
    pub expires: i64,
    pub digest: String,
    pub commit: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    payload: String,
    signature: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Release {
    format: String,
    sequence: u64,
    issued: i64,
    expires: i64,
    commit: String,
    catalog: serde_json::Value,
}

fn valid_hash(value: &str, digits: usize) -> bool {
    value.len() == digits && value.bytes().all(|ch| ch.is_ascii_hexdigit())
}

fn verify(bytes: &[u8], key: &str, now: i64) -> Result<(serde_json::Value, SignedIndex)> {
    let envelope: Envelope = serde_json::from_slice(bytes)?;
    let payload = URL_SAFE_NO_PAD.decode(envelope.payload)?;
    let signature = URL_SAFE_NO_PAD.decode(envelope.signature)?;
    let key = URL_SAFE_NO_PAD.decode(key)?;
    ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519, key)
        .verify(&payload, &signature)
        .map_err(|_| anyhow::anyhow!("The catalog signature did not match its pinned key"))?;
    let release: Release = serde_json::from_slice(&payload)?;
    ensure!(
        release.format == "codewhale-marketplace-v1"
            && release.sequence > 0
            && release.issued <= now
            && release.expires > now
            && release.expires.saturating_sub(release.issued) <= 604800
            && valid_hash(&release.commit, 40),
        "Invalid or expired catalog release"
    );
    let receipt = SignedIndex {
        sequence: release.sequence,
        expires: release.expires,
        digest: codewhale_runtime::hashing::sha256_hex(payload),
        commit: release.commit,
    };
    Ok((release.catalog, receipt))
}

#[must_use]
pub fn is_remote(source: &str) -> bool {
    ["https://", "git:", "signed:"]
        .iter()
        .any(|prefix| source.starts_with(prefix))
}

fn https(url: &str) -> Result<()> {
    let parsed = reqwest::Url::parse(url)?;
    ensure!(
        parsed.scheme() == "https"
            && parsed.username().is_empty()
            && parsed.password().is_none()
            && parsed.query().is_none()
            && parsed.fragment().is_none()
            && parsed.as_str() == url
            && !codewhale_net::guard::is_visibly_local_host(
                parsed.host_str().context("Missing host")?
            ),
        "Expected a public HTTPS URL without credentials, query or fragment"
    );
    Ok(())
}

fn safe_part(part: &str) -> bool {
    !part.is_empty()
        && part != "."
        && part != ".."
        && part
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
}

struct GitDocument<'a> {
    repo: &'a str,
    sha: &'a str,
    path: &'a str,
}

fn git_document(source: &str) -> Result<GitDocument<'_>> {
    let spec = source
        .strip_prefix("git:github.com/")
        .context("Use git:github.com/owner/repository@commit/path")?;
    let (repo, rest) = spec.split_once('@').context("Pin the repository commit")?;
    let (sha, path) = rest.split_once('/').context("Name the catalog document")?;
    ensure!(
        repo.split('/').count() == 2
            && repo.split('/').all(safe_part)
            && valid_hash(sha, 40)
            && path.split('/').all(safe_part)
            && path.ends_with(".json"),
        "Use a GitHub repository, full commit and relative JSON document path"
    );
    Ok(GitDocument { repo, sha, path })
}

pub(super) fn resolve_directory(source: &str, path: &Path) -> Result<String, String> {
    let doc = git_document(source).map_err(|_| "A web catalog cannot install a local directory")?;
    let parent = doc.path.rsplit_once('/').map_or("", |(dir, _)| dir);
    let mut parts: Vec<_> = if matches!(
        parent,
        "" | ".claude-plugin" | ".github/plugin" | ".agents/plugins" | ".plugin"
    ) {
        Vec::new()
    } else {
        parent.split('/').collect()
    };
    for part in path.components() {
        match part {
            Component::Normal(value) => parts.push(
                value
                    .to_str()
                    .filter(|part| safe_part(part))
                    .ok_or("Invalid directory in Git catalog")?,
            ),
            Component::CurDir => {}
            _ => return Err("A Git catalog path must stay inside the repository".into()),
        }
    }
    let archive = format!("https://github.com/{}/archive/{}.tar.gz", doc.repo, doc.sha);
    Ok(if parts.is_empty() {
        archive
    } else {
        format!("{archive}#path={}", parts.join("/"))
    })
}

fn parse_remote(name: &str, source: &str, bytes: &[u8], now: i64) -> Result<LoadedCatalogDocument> {
    let (root, signed) = if let Some(spec) = source.strip_prefix("signed:") {
        let (key, _) = spec.split_once(':').context("Missing catalog key")?;
        let (root, receipt) = verify(bytes, key, now)?;
        (root, Some(receipt))
    } else {
        (serde_json::from_slice(bytes)?, None)
    };
    let format = if signed.is_some() {
        MarketplaceFormat::Codewhale
    } else if source.ends_with("/.claude-plugin/marketplace.json")
        || source.ends_with("/.plugin/marketplace.json")
        || source.ends_with("/.github/plugin/marketplace.json")
    {
        MarketplaceFormat::Claude
    } else {
        MarketplaceFormat::Auto
    };
    let catalog = parse_catalog(MarketplaceDocument {
        catalog_id: MarketplaceCatalogId::new(name),
        format,
        root,
        base: Some(source.to_owned()),
    });
    ensure!(
        !catalog.candidates.is_empty(),
        "No recognized marketplace candidates"
    );
    if signed.is_some() {
        ensure!(
            catalog.error_count() == 0,
            "Signed catalog has invalid entries"
        );
        for item in &catalog.candidates {
            let MarketplaceSourceSpec::ArchiveUrl {
                url,
                sha256: Some(pin),
            } = &item.source
            else {
                anyhow::bail!("Signed entries must pin a release archive");
            };
            https(url)?;
            ensure!(
                valid_hash(pin, 64) && item.install_plan.is_supported() && !item.has_errors(),
                "Invalid pinned release archive"
            );
        }
    }
    Ok(LoadedCatalogDocument {
        candidate_count: catalog.total_candidates(),
        warning_count: catalog.warning_count(),
        entry: StoredMarketplaceCatalog {
            added_at: chrono::Utc::now().to_rfc3339(),
            source_path: source.to_owned(),
            catalog,
            signed,
        },
    })
}

pub async fn fetch(
    name: &str,
    source: &str,
    network: &NetworkPolicy,
) -> Result<LoadedCatalogDocument> {
    ensure!(
        valid_marketplace_name(name) && source.len() <= 4096,
        "Invalid marketplace name or source"
    );
    let url = if source.starts_with("git:") {
        let doc = git_document(source)?;
        format!(
            "https://raw.githubusercontent.com/{}/{}/{}",
            doc.repo, doc.sha, doc.path
        )
    } else if let Some(spec) = source.strip_prefix("signed:") {
        let (pin, url) = spec
            .split_once(':')
            .context("Expected signed:<public-key>:<https-url>")?;
        ensure!(
            URL_SAFE_NO_PAD.decode(pin)?.len() == 32,
            "Invalid catalog public key"
        );
        url.to_owned()
    } else {
        source.to_owned()
    };
    https(&url)?;
    let host = host_from_url(&url).context("Missing marketplace host")?;
    match network.decide(&host) {
        Decision::Allow => {}
        Decision::Prompt => {
            anyhow::bail!(
                "network access to '{host}' requires explicit approval before adding this marketplace"
            )
        }
        Decision::Deny => anyhow::bail!("Network policy denies access to {host}"),
    }
    let response = GuardedGet::new(&url, network, "plugin_marketplace", PrivateTargets::Refuse)
        .accept("application/json")
        .max_redirects(0)
        .timeouts(Duration::from_secs(10), Duration::from_secs(30))
        .send()
        .await?
        .error_for_status()?;
    let bytes = codewhale_util::utils::read_response_body_capped(response, LIMIT).await?;
    parse_remote(name, source, &bytes, chrono::Utc::now().timestamp())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::signature::{Ed25519KeyPair, KeyPair};
    use serde_json::json;

    fn fixture(key: &Ed25519KeyPair, serial: u64, source: &str) -> Vec<u8> {
        let payload = serde_json::to_vec(&json!({
            "format": "codewhale-marketplace-v1", "sequence": serial,
            "issued": 100, "expires": 200, "commit": "a".repeat(40),
            "catalog": {"name":"alpha","version":"2","plugins":[
                {"name":"hello","version":"1.2.3","source":source,"sha256":"b".repeat(64)}
            ]}
        }))
        .unwrap();
        serde_json::to_vec(&json!({
            "payload": URL_SAFE_NO_PAD.encode(&payload),
            "signature": URL_SAFE_NO_PAD.encode(key.sign(&payload).as_ref())
        }))
        .unwrap()
    }

    #[test]
    fn verified_indexes_bind_the_key_release_time_and_archive() {
        let pair = Ed25519KeyPair::from_seed_unchecked(&[3; 32]).unwrap();
        let pin = URL_SAFE_NO_PAD.encode(pair.public_key().as_ref());
        let url = format!("signed:{pin}:https://market.example/index.json");
        let bytes = fixture(&pair, 2, "https://market.example/plugin.tgz");
        let loaded = parse_remote("alpha", &url, &bytes, 150).unwrap();
        assert_eq!(loaded.entry.signed.as_ref().unwrap().sequence, 2);
        assert_eq!(loaded.entry.catalog.candidates.len(), 1);
        assert!(parse_remote("alpha", &url, &bytes, 200).is_err());
        assert!(parse_remote("alpha", &url, &bytes, 99).is_err());
        let other = Ed25519KeyPair::from_seed_unchecked(&[4; 32]).unwrap();
        assert!(
            parse_remote(
                "alpha",
                &url,
                &fixture(&other, 9, "https://market.example/plugin.tgz"),
                150
            )
            .is_err()
        );
        assert!(parse_remote("alpha", &url, &fixture(&pair, 9, "path:plugin"), 150).is_err());
        let folder = tempfile::tempdir().unwrap();
        let registry = folder.path().join("plugins/state.json");
        let store = super::super::store::MarketplaceStore::open(Some(&registry)).unwrap();
        let id = loaded.entry.catalog.id.clone();
        store.add(&id, loaded.entry).unwrap();
        for sequence in [1, 2] {
            let changed = fixture(&pair, sequence, "https://market.example/new.tgz");
            let stale = parse_remote("alpha", &url, &changed, 150).unwrap();
            assert!(store.add(&id, stale.entry).is_err());
        }
    }

    #[test]
    fn only_git_directories_can_resolve_inside_the_pinned_repository() {
        let sha = "a".repeat(40);
        let source = format!("git:github.com/example/tools@{sha}/.claude-plugin/marketplace.json");
        let path = Path::new("./plugins/tool");
        assert_eq!(
            resolve_directory(&source, path).unwrap(),
            format!("https://github.com/example/tools/archive/{sha}.tar.gz#path=plugins/tool")
        );
        assert!(resolve_directory("https://market.example/catalog.json", path).is_err());
        assert!(resolve_directory(&source, Path::new("../outside")).is_err());
        assert!(git_document("git:github.com/example/tools@main/marketplace.json").is_err());
        for url in [
            "https://example.org/?token=x",
            "https://localhost/index",
            "http://example.org/",
            "https://me@example.org/index",
        ] {
            assert!(https(url).is_err());
        }
    }
}
