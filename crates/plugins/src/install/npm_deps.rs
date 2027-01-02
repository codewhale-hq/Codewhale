use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::fmt;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use base64::Engine as _;
use codewhale_net::guard::{GuardedGet, PrivateTargets};
use codewhale_net::network_policy::{Decision, NetworkPolicy};
use codewhale_skill_install::bounded_tar::{
    entry_names_within_bound, map_stream_limit, open_bounded_tarball,
};
use codewhale_skill_install::install::is_safe_path;
use codewhale_util::utils::read_response_body_capped;
use regex::Regex;
use semver::{Version, VersionReq};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha512};

use super::dsh::{Value, presets};
use super::npm_cache::NpmCache;

const NPM_REGISTRY: &str = "https://registry.npmjs.org";
const NPM_REGISTRY_HOST: &str = "registry.npmjs.org";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NpmDepsNetworkError {
    NeedsApproval(&'static str),
    Denied(&'static str),
}

impl fmt::Display for NpmDepsNetworkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NeedsApproval(host) => f.write_str(&network_approval_message(
                host,
                Some("to fetch this package's declared npm dependencies"),
            )),
            Self::Denied(host) => write!(f, "Network access denied for {host}"),
        }
    }
}

impl std::error::Error for NpmDepsNetworkError {}

pub(crate) fn network_approval_message(host: &str, purpose: Option<&str>) -> String {
    let purpose = purpose
        .map(|purpose| format!(" {purpose}"))
        .unwrap_or_default();
    format!(
        "Network approval required for {host}{purpose}; run `/network allow {host}` in the terminal UI, or add \"{host}\" to `allow` under [network] in config.toml, then retry"
    )
}

/// One npm package carried in the plugin's reviewed files.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct NpmDependency {
    pub name: String,
    pub version: String,
    /// The registry's sha512 digest, checked against the downloaded bytes.
    pub integrity: String,
}

#[derive(Debug)]
pub(crate) struct NpmStage {
    pub(crate) dir: tempfile::TempDir,
    pub(crate) fetched: Vec<NpmDependency>,
}

impl NpmStage {
    pub(crate) fn path(&self) -> &Path {
        self.dir.path()
    }
}

const IMPORT_SPECIFIER_PATTERN: &str =
    r#"(?:from\s*|import\s*\(\s*|require(?:\.resolve)?\s*\(\s*|import\s*)["']([^"']+)["']"#;

fn ensure_registry_allowed(network: &NetworkPolicy) -> Result<()> {
    match network.decide(NPM_REGISTRY_HOST) {
        Decision::Allow => Ok(()),
        Decision::Prompt => Err(NpmDepsNetworkError::NeedsApproval(NPM_REGISTRY_HOST).into()),
        Decision::Deny => Err(NpmDepsNetworkError::Denied(NPM_REGISTRY_HOST).into()),
    }
}
const NPM_ACCEPT_HEADER: &str = "application/vnd.npm.install-v1+json, application/json";
const MAX_PACKUMENT_BYTES: usize = 32 * 1024 * 1024;
const MAX_TARBALL_BYTES: usize = 64 * 1024 * 1024;
const MAX_UNPACKED_PACKAGES: usize = 256;
const MAX_UNPACKED_FILES: usize = 14_000;
const MAX_UNPACKED_BYTES: u64 = 220 * 1024 * 1024;
const MAX_SCAN_DEPTH: usize = 32;
const MAX_SCAN_FILE_BYTES: usize = 8 * 1024 * 1024;

type CachedTarballs = HashMap<(String, String), Arc<Vec<u8>>>;

static PACKUMENT_CACHE: OnceLock<Mutex<HashMap<String, Arc<Packument>>>> = OnceLock::new();
static TARBALL_CACHE: OnceLock<Mutex<CachedTarballs>> = OnceLock::new();

#[derive(Debug, Clone, Deserialize)]
struct PackumentDist {
    tarball: String,
    #[serde(default)]
    integrity: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
struct PackumentVersion {
    #[serde(default)]
    dependencies: BTreeMap<String, String>,
    #[serde(rename = "peerDependencies", default)]
    peer_dependencies: BTreeMap<String, String>,
    dist: PackumentDist,
}

#[derive(Debug, Clone, Deserialize)]
struct Packument {
    #[serde(rename = "dist-tags", default)]
    dist_tags: BTreeMap<String, String>,
    #[serde(default)]
    versions: BTreeMap<String, serde_json::Value>,
}

fn packument_cache() -> &'static Mutex<HashMap<String, Arc<Packument>>> {
    PACKUMENT_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn tarball_cache() -> &'static Mutex<CachedTarballs> {
    TARBALL_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Packages the plugin host answers for: its shared modules and the rows it implements itself.
fn is_host_package(name: &str) -> bool {
    name == "@deepseek-ai/dsh" || crate::activation::dsh_host_module(name) || {
        name.starts_with("@deepseek-ai/") && crate::activation::dsh_row_bridge(name)
    }
}

/// Upstream names a DSH library as a peer when the runtime usually brings it.
/// One that this host does not bring has to come with the plugin.
fn is_runtime_library(name: &str) -> bool {
    name.starts_with("@deepseek-ai/")
}

fn is_valid_npm_name(name: &str) -> bool {
    if name.is_empty() || name.len() > 214 {
        return false;
    }
    let check_part = |part: &str| {
        !part.is_empty()
            && part != "."
            && part != ".."
            && !part.starts_with('.')
            && !part.starts_with('_')
            && part.bytes().all(|b| {
                b.is_ascii_lowercase()
                    || b.is_ascii_digit()
                    || matches!(b, b'-' | b'.' | b'_' | b'~')
            })
    };
    if let Some(rest) = name.strip_prefix('@') {
        let Some((scope, pkg)) = rest.split_once('/') else {
            return false;
        };
        !pkg.contains('/') && check_part(scope) && check_part(pkg)
    } else {
        !name.contains('/') && check_part(name)
    }
}

fn bare_package_name(specifier: &str) -> Option<String> {
    if specifier.is_empty()
        || specifier.starts_with('.')
        || specifier.starts_with('/')
        || specifier.contains(':')
    {
        return None;
    }
    let mut parts = specifier.split('/');
    if specifier.starts_with('@') {
        let scope = parts.next()?;
        let pkg = parts.next().filter(|s| !s.is_empty())?;
        Some(format!("{scope}/{pkg}"))
    } else {
        let pkg = parts.next().filter(|s| !s.is_empty())?;
        Some(pkg.to_string())
    }
}

fn declared_dependencies(manifest: &Value) -> BTreeMap<String, String> {
    let mut deps = BTreeMap::new();
    for field in ["peerDependencies", "dependencies"] {
        let Some(Value::Map(entries)) = manifest.get(field) else {
            continue;
        };
        for (name, val) in entries {
            if let Some(range) = val.str()
                && !is_host_package(name)
                && (field == "dependencies" || is_runtime_library(name))
            {
                deps.insert(name.clone(), range.to_string());
            }
        }
    }
    deps
}

fn visit_composition_entries(rows: &[Value], referenced: &mut BTreeSet<String>) {
    for row in rows {
        let is_group = row.get("group").is_some_and(Value::is_true)
            || row
                .get("name")
                .and_then(Value::str)
                .is_some_and(|n| matches!(n, "cordis:group" | "@deepseek-ai/cordis-plugin-group"));
        if is_group {
            if let Some(name) = row.get("name").and_then(Value::str)
                && !matches!(name, "cordis:group" | "@deepseek-ai/cordis-plugin-group")
                && let Some(pkg) = bare_package_name(name)
            {
                referenced.insert(pkg);
            }
            if let Some(Value::Seq(children)) = row.get("config") {
                visit_composition_entries(children, referenced);
            }
            continue;
        }
        if let Some(name) = row.get("name").and_then(Value::str)
            && let Some(pkg) = bare_package_name(name)
        {
            referenced.insert(pkg);
        }
    }
}

fn normalize_branch_req(branch: &str) -> Result<Option<VersionReq>> {
    let trimmed = branch.trim();
    if trimmed.is_empty() || matches!(trimmed, "*" | "x" | "X" | "latest") {
        return Ok(None);
    }
    if let Some((lo, hi)) = trimmed.split_once(" - ") {
        let lo_tok = lo.trim().trim_start_matches(['v', 'V']);
        let hi_tok = hi.trim().trim_start_matches(['v', 'V']);
        let spec = format!(">={lo_tok}, <={hi_tok}");
        return Ok(Some(VersionReq::parse(&spec)?));
    }
    let normalized = trimmed.replace(',', " ");
    let raw_tokens: Vec<&str> = normalized.split_whitespace().collect();
    let mut comparators = Vec::new();
    let mut i = 0usize;
    while i < raw_tokens.len() {
        let mut tok = raw_tokens[i].to_string();
        if matches!(tok.as_str(), "=" | "<" | "<=" | ">" | ">=" | "^" | "~")
            && i + 1 < raw_tokens.len()
        {
            i += 1;
            tok.push_str(raw_tokens[i]);
        }
        i += 1;
        let op_len = if tok.starts_with("<=") || tok.starts_with(">=") {
            2
        } else if tok.starts_with(['<', '>', '=', '^', '~']) {
            1
        } else {
            0
        };
        let (op, rest) = tok.split_at(op_len);
        let rest = rest.trim_start_matches(['v', 'V']);
        let rest_stars: Vec<String> = rest
            .split('.')
            .map(|seg| {
                if matches!(seg, "x" | "X" | "*") {
                    "*".to_string()
                } else {
                    seg.to_string()
                }
            })
            .collect();
        let joined = rest_stars.join(".");
        if matches!(joined.as_str(), "*" | "*.*" | "*.*.*") {
            continue;
        }
        if op.is_empty() && !joined.contains('*') {
            comparators.push(format!("={joined}"));
        } else if matches!(op, "^" | "~") && joined.contains('*') {
            let trimmed_wild = joined.trim_end_matches(".*").to_string();
            comparators.push(format!("{op}{trimmed_wild}"));
        } else {
            comparators.push(format!("{op}{joined}"));
        }
    }
    if comparators.is_empty() {
        return Ok(None);
    }
    Ok(Some(VersionReq::parse(&comparators.join(", "))?))
}

fn version_matches_range(version: &Version, range: &str) -> Result<bool> {
    let trimmed = range.trim();
    if trimmed.is_empty() || matches!(trimmed, "*" | "x" | "X" | "latest") {
        return Ok(version.pre.is_empty());
    }
    for branch in trimmed.split("||") {
        match normalize_branch_req(branch) {
            Ok(None) => {
                if version.pre.is_empty() {
                    return Ok(true);
                }
            }
            Ok(Some(req)) => {
                if req.matches(version) {
                    return Ok(true);
                }
            }
            Err(_) => continue,
        }
    }
    Ok(false)
}

fn select_version(
    packument: &Packument,
    package_name: &str,
    range: &str,
) -> Result<(String, PackumentVersion)> {
    if let Some(latest_str) = packument.dist_tags.get("latest")
        && let Ok(latest_ver) = Version::parse(latest_str)
        && version_matches_range(&latest_ver, range).unwrap_or(false)
        && let Some(raw_entry) = packument.versions.get(latest_str)
        && let Ok(parsed) = serde_json::from_value::<PackumentVersion>(raw_entry.clone())
    {
        return Ok((latest_str.clone(), parsed));
    }
    let mut best_stable: Option<(Version, String, PackumentVersion)> = None;
    let mut best_pre: Option<(Version, String, PackumentVersion)> = None;
    for (ver_key, raw_entry) in &packument.versions {
        let Ok(ver) = Version::parse(ver_key) else {
            continue;
        };
        if !version_matches_range(&ver, range).unwrap_or(false) {
            continue;
        }
        let Ok(parsed) = serde_json::from_value::<PackumentVersion>(raw_entry.clone()) else {
            continue;
        };
        if ver.pre.is_empty() {
            if best_stable.as_ref().is_none_or(|(cur, _, _)| ver > *cur) {
                best_stable = Some((ver, ver_key.clone(), parsed));
            }
        } else if best_pre.as_ref().is_none_or(|(cur, _, _)| ver > *cur) {
            best_pre = Some((ver, ver_key.clone(), parsed));
        }
    }
    if let Some((_, key, parsed)) = best_stable.or(best_pre) {
        return Ok((key, parsed));
    }
    bail!("no npm version of `{package_name}` matches range `{range}`")
}

fn verify_tarball_integrity(
    integrity: Option<&str>,
    bytes: &[u8],
    pkg: &str,
    ver: &str,
) -> Result<()> {
    let raw = integrity
        .ok_or_else(|| anyhow::anyhow!("npm package `{pkg}@{ver}` omitted dist.integrity"))?;
    let expected = raw
        .split_whitespace()
        .find_map(|token| token.strip_prefix("sha512-"))
        .ok_or_else(|| {
            anyhow::anyhow!("npm package `{pkg}@{ver}` lacks a sha512 integrity digest")
        })?;
    let actual = base64::engine::general_purpose::STANDARD.encode(Sha512::digest(bytes));
    if actual != expected {
        bail!("npm package `{pkg}@{ver}` failed sha512 integrity verification");
    }
    Ok(())
}

fn validate_registry_tarball_url(tarball_url: &str, pkg: &str, ver: &str) -> Result<()> {
    let parsed = reqwest::Url::parse(tarball_url)
        .with_context(|| format!("invalid tarball URL for `{pkg}@{ver}`"))?;
    if parsed.scheme() != "https"
        || parsed.host_str() != Some("registry.npmjs.org")
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
    {
        bail!("refusing npm tarball URL outside registry.npmjs.org for `{pkg}@{ver}`");
    }
    Ok(())
}

fn should_skip_npm_entry(rel: &Path) -> bool {
    let mut last_name = None;
    for part in rel.components() {
        let Component::Normal(os) = part else {
            return true;
        };
        let seg = os.to_string_lossy().to_ascii_lowercase();
        if matches!(
            seg.as_str(),
            "credentials"
                | "credentials.json"
                | "secrets.json"
                | "id_rsa"
                | "id_ed25519"
                | ".env"
                | ".npmrc"
                | ".netrc"
                | ".git"
        ) || seg.starts_with(".env.")
        {
            return true;
        }
        last_name = Some(seg);
    }
    let Some(lower) = last_name else {
        return true;
    };
    if lower.ends_with(".d.ts") || lower.ends_with(".d.mts") || lower.ends_with(".d.cts") {
        return true;
    }
    let ext = rel
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase());
    matches!(
        ext.as_deref(),
        Some("node" | "pem" | "key" | "p12" | "pfx" | "map")
    )
}

fn strip_tar_package_prefix(raw_path: &Path) -> Option<PathBuf> {
    let mut comps = raw_path
        .components()
        .filter(|c| !matches!(c, Component::CurDir));
    match comps.next()? {
        Component::Normal(_) => {}
        _ => return None,
    }
    let rest: PathBuf = comps.collect();
    if rest.as_os_str().is_empty() || !is_safe_path(&rest) {
        return None;
    }
    let text = rest.to_string_lossy();
    if text.contains('\\') || text.contains(':') {
        return None;
    }
    Some(rest)
}

/// Answer from the cache folder when the registry is not allowed.
fn cached_offline(
    network: &NetworkPolicy,
    cache: Option<&NpmCache>,
    kind: &str,
    key: &str,
    limit: usize,
) -> Result<Option<Vec<u8>>> {
    match ensure_registry_allowed(network) {
        Ok(()) => Ok(None),
        Err(refused) => match cache.and_then(|cache| cache.read(kind, key, limit)) {
            Some(bytes) => Ok(Some(bytes)),
            None => Err(refused),
        },
    }
}

async fn fetch_packument(
    package_name: &str,
    network: &NetworkPolicy,
    cache: Option<&NpmCache>,
) -> Result<Arc<Packument>> {
    if !is_valid_npm_name(package_name) {
        bail!("invalid npm package name `{package_name}`");
    }
    let offline = cached_offline(
        network,
        cache,
        "metadata",
        package_name,
        MAX_PACKUMENT_BYTES,
    )?;
    if let Ok(guard) = packument_cache().lock()
        && let Some(cached) = guard.get(package_name)
    {
        return Ok(Arc::clone(cached));
    }
    let bytes = match offline {
        Some(bytes) => bytes,
        None => {
            let bytes = download_packument(package_name, network).await?;
            if let Some(cache) = cache {
                cache.write("metadata", package_name, &bytes)?;
            }
            bytes
        }
    };
    let parsed: Packument = serde_json::from_slice(&bytes)
        .with_context(|| format!("failed to parse npm packument for `{package_name}`"))?;
    let arc = Arc::new(parsed);
    if let Ok(mut guard) = packument_cache().lock() {
        guard.insert(package_name.to_string(), Arc::clone(&arc));
    }
    Ok(arc)
}

async fn download_packument(package_name: &str, network: &NetworkPolicy) -> Result<Vec<u8>> {
    let encoded = package_name.replace('/', "%2f");
    let url = format!("{NPM_REGISTRY}/{encoded}");
    let redirect_check = |next: &reqwest::Url| -> Result<()> {
        if next.scheme() != "https" || next.host_str() != Some("registry.npmjs.org") {
            bail!("unexpected npm registry redirect host");
        }
        Ok(())
    };
    let resp = GuardedGet::new(&url, network, "plugin_npm_deps", PrivateTargets::Refuse)
        .accept(NPM_ACCEPT_HEADER)
        .timeouts(Duration::from_secs(10), Duration::from_secs(45))
        .max_redirects(2)
        .redirect_check(&redirect_check)
        .send()
        .await
        .with_context(|| format!("failed to fetch npm metadata for `{package_name}`"))?
        .error_for_status()
        .with_context(|| format!("npm registry returned error for `{package_name}`"))?;
    read_response_body_capped(resp, MAX_PACKUMENT_BYTES)
        .await
        .with_context(|| format!("failed to read npm metadata body for `{package_name}`"))
}

async fn fetch_verified_tarball(
    package_name: &str,
    version: &str,
    dist: &PackumentDist,
    network: &NetworkPolicy,
    cache: Option<&NpmCache>,
) -> Result<Arc<Vec<u8>>> {
    let cache_key = format!("{package_name}@{version}");
    let offline = cached_offline(network, cache, "tarballs", &cache_key, MAX_TARBALL_BYTES)?;
    let key = (package_name.to_string(), version.to_string());
    if let Ok(guard) = tarball_cache().lock()
        && let Some(cached) = guard.get(&key)
    {
        verify_tarball_integrity(dist.integrity.as_deref(), cached, package_name, version)?;
        return Ok(Arc::clone(cached));
    }
    let bytes = match offline {
        Some(bytes) => bytes,
        None => download_tarball(package_name, version, dist, network).await?,
    };
    verify_tarball_integrity(dist.integrity.as_deref(), &bytes, package_name, version)?;
    if let Some(cache) = cache
        && network.decide(NPM_REGISTRY_HOST) == Decision::Allow
    {
        cache.write("tarballs", &cache_key, &bytes)?;
    }
    let arc = Arc::new(bytes);
    if let Ok(mut guard) = tarball_cache().lock() {
        guard.insert(key, Arc::clone(&arc));
    }
    Ok(arc)
}

async fn download_tarball(
    package_name: &str,
    version: &str,
    dist: &PackumentDist,
    network: &NetworkPolicy,
) -> Result<Vec<u8>> {
    validate_registry_tarball_url(&dist.tarball, package_name, version)?;
    let redirect_check = |next: &reqwest::Url| -> Result<()> {
        if next.scheme() != "https" || next.host_str() != Some("registry.npmjs.org") {
            bail!("unexpected npm tarball redirect host");
        }
        Ok(())
    };
    let resp = GuardedGet::new(
        &dist.tarball,
        network,
        "plugin_npm_deps",
        PrivateTargets::Refuse,
    )
    .timeouts(Duration::from_secs(10), Duration::from_secs(60))
    .max_redirects(2)
    .redirect_check(&redirect_check)
    .send()
    .await
    .with_context(|| format!("failed to fetch tarball for `{package_name}@{version}`"))?
    .error_for_status()
    .with_context(|| format!("tarball download returned error for `{package_name}@{version}`"))?;
    read_response_body_capped(resp, MAX_TARBALL_BYTES)
        .await
        .with_context(|| format!("failed to read tarball for `{package_name}@{version}`"))
}

fn read_capped_scan_text(path: &Path, max_bytes: usize) -> Result<String> {
    let file = codewhale_util::bundle_file::open_bundle_file(path)
        .with_context(|| format!("failed to open DSH file `{}`", path.display()))?;
    let mut buf = Vec::new();
    let mut limited = std::io::Read::take(file, (max_bytes + 1) as u64);
    std::io::Read::read_to_end(&mut limited, &mut buf)?;
    if buf.len() > max_bytes {
        bail!(
            "DSH source file `{}` exceeds {max_bytes} byte scan limit",
            path.display()
        );
    }
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

fn has_clean_bundled_package_json(root: &Path, dep_name: &str) -> Result<bool> {
    let mut parts = dep_name.split('/');
    let Some(first) = parts.next() else {
        return Ok(false);
    };
    let segments = if first.starts_with('@') {
        let Some(second) = parts.next() else {
            return Ok(false);
        };
        if parts.next().is_some() {
            return Ok(false);
        }
        [Some(first), Some(second)]
    } else {
        if parts.next().is_some() {
            return Ok(false);
        }
        [Some(first), None]
    };
    let Ok(canonical_root) = fs::canonicalize(root) else {
        return Ok(false);
    };
    let mut cur = root.to_path_buf();
    for (idx, component) in std::iter::once("node_modules")
        .chain(segments.into_iter().flatten())
        .enumerate()
    {
        if component.is_empty() || component == "." || component == ".." || component.contains('\\')
        {
            return Ok(false);
        }
        cur.push(component);
        let meta = match fs::symlink_metadata(&cur) {
            Ok(meta) => meta,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(err) => return Err(err.into()),
        };
        if codewhale_util::path_identity::metadata_is_link_or_reparse(&meta) {
            if idx == 0 {
                return Ok(false);
            }
            let Ok(target) = fs::canonicalize(&cur) else {
                return Ok(false);
            };
            if !target.starts_with(&canonical_root) || !target.is_dir() {
                return Ok(false);
            }
            cur = target;
        } else if !meta.is_dir() {
            return Ok(false);
        }
    }
    let pkg_json = cur.join("package.json");
    if let Ok(meta) = fs::symlink_metadata(&pkg_json)
        && codewhale_util::path_identity::metadata_is_link_or_reparse(&meta)
    {
        let Ok(target) = fs::canonicalize(&pkg_json) else {
            return Ok(false);
        };
        return Ok(target.starts_with(&canonical_root)
            && codewhale_util::bundle_file::open_bundle_file(&target).is_ok());
    }
    Ok(codewhale_util::bundle_file::open_bundle_file(&pkg_json).is_ok())
}

struct ScanState<'a> {
    base: &'a Path,
    declared: &'a BTreeMap<String, String>,
    has_roster: bool,
    import_re: &'a Regex,
    referenced: &'a mut BTreeSet<String>,
    file_count: usize,
    total_bytes: u64,
}

fn scan_dir(cur: &Path, depth: usize, state: &mut ScanState<'_>) -> Result<()> {
    if depth > MAX_SCAN_DEPTH {
        bail!("DSH package directory nesting exceeds {MAX_SCAN_DEPTH} levels");
    }
    if depth == 0 {
        let root_meta = fs::symlink_metadata(cur)?;
        if codewhale_util::path_identity::metadata_is_link_or_reparse(&root_meta)
            || !root_meta.is_dir()
        {
            bail!("symlinks and reparse points are not permitted in DSH packages");
        }
    }
    for entry in fs::read_dir(cur)? {
        let entry = entry?;
        let path = entry.path();
        let meta = fs::symlink_metadata(&path)?;
        if codewhale_util::path_identity::metadata_is_link_or_reparse(&meta) {
            bail!("symlinks and reparse points are not permitted in DSH packages");
        }
        let Ok(rel) = path.strip_prefix(state.base) else {
            continue;
        };
        if meta.is_dir() {
            if let Some(name) = path.file_name().and_then(|s| s.to_str())
                && matches!(
                    name,
                    "node_modules" | "artifacts" | "vendor" | "client" | "web" | "ui" | "frontend"
                )
            {
                continue;
            }
            scan_dir(&path, depth + 1, state)?;
            continue;
        }
        if !meta.is_file() {
            bail!(
                "non-regular file `{}` is not permitted in DSH packages",
                path.display()
            );
        }
        state.file_count += 1;
        if state.file_count > MAX_UNPACKED_FILES {
            bail!("DSH package exceeds the {MAX_UNPACKED_FILES}-file budget");
        }
        state.total_bytes = state.total_bytes.saturating_add(meta.len());
        if state.total_bytes > MAX_UNPACKED_BYTES {
            bail!(
                "DSH package exceeds the {} MiB byte budget",
                MAX_UNPACKED_BYTES / (1024 * 1024)
            );
        }
        let lower_name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_ascii_lowercase();
        let ext = path
            .extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase());
        if state.has_roster && matches!(ext.as_deref(), Some("yml" | "yaml")) {
            let text = read_capped_scan_text(&path, MAX_SCAN_FILE_BYTES)?;
            for dep in state.declared.keys() {
                if text.contains(dep.as_str()) {
                    state.referenced.insert(dep.clone());
                }
            }
            continue;
        }
        if matches!(ext.as_deref(), Some("js" | "mjs" | "cjs"))
            && !matches!(
                lower_name.as_str(),
                "client.js" | "client.mjs" | "client.cjs"
            )
            && !lower_name.starts_with("client-")
            && !rel.components().any(|c| {
                c.as_os_str().to_str().is_some_and(|s| {
                    matches!(
                        s,
                        "node_modules"
                            | "artifacts"
                            | "vendor"
                            | "client"
                            | "web"
                            | "ui"
                            | "frontend"
                    )
                })
            })
        {
            let text = read_capped_scan_text(&path, MAX_SCAN_FILE_BYTES)?;
            for cap in state.import_re.captures_iter(&text) {
                if let Some(spec) = cap.get(1).map(|m| m.as_str())
                    && let Some(pkg) = bare_package_name(spec)
                    && state.declared.contains_key(&pkg)
                {
                    state.referenced.insert(pkg);
                }
            }
        }
    }
    Ok(())
}

fn node_modules_has_symlinks(package_root: &Path) -> Result<bool> {
    let nm = package_root.join("node_modules");
    let meta = match fs::symlink_metadata(&nm) {
        Ok(meta) => meta,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(err) => return Err(err.into()),
    };
    if codewhale_util::path_identity::metadata_is_link_or_reparse(&meta) {
        return Ok(true);
    }
    if !meta.is_dir() {
        return Ok(false);
    }
    fn walk(dir: &Path, depth: usize) -> Result<bool> {
        if depth > MAX_SCAN_DEPTH {
            bail!("DSH package directory nesting exceeds {MAX_SCAN_DEPTH} levels");
        }
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let path = entry.path();
            let meta = fs::symlink_metadata(&path)?;
            if codewhale_util::path_identity::metadata_is_link_or_reparse(&meta) {
                return Ok(true);
            }
            if meta.is_dir() && walk(&path, depth + 1)? {
                return Ok(true);
            }
        }
        Ok(false)
    }
    walk(&nm, 0)
}

fn copy_regular_file(
    src_path: &Path,
    dst_path: &Path,
    canonical_root: Option<&Path>,
    file_count: &mut usize,
    total_bytes: &mut u64,
) -> Result<()> {
    *file_count += 1;
    if *file_count > MAX_UNPACKED_FILES {
        bail!("DSH package exceeds the {MAX_UNPACKED_FILES}-file budget");
    }
    let mut src_file = match canonical_root.filter(|root| src_path.starts_with(root)) {
        Some(root) => codewhale_util::fs_confined::open_read(root, src_path)?,
        None => codewhale_util::bundle_file::open_bundle_file(src_path)?,
    };
    let mut dst_file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(dst_path)?;
    let mut buf = [0u8; 8192];
    loop {
        let n = std::io::Read::read(&mut src_file, &mut buf)?;
        if n == 0 {
            break;
        }
        *total_bytes = total_bytes.saturating_add(n as u64);
        if *total_bytes > MAX_UNPACKED_BYTES {
            bail!(
                "DSH package exceeds the {} MiB byte budget",
                MAX_UNPACKED_BYTES / (1024 * 1024)
            );
        }
        dst_file.write_all(&buf[..n])?;
    }
    Ok(())
}

fn copy_dir_no_symlinks(
    src: &Path,
    dst: &Path,
    depth: usize,
    file_count: &mut usize,
    total_bytes: &mut u64,
) -> Result<()> {
    let root_meta = fs::symlink_metadata(src)?;
    if codewhale_util::path_identity::metadata_is_link_or_reparse(&root_meta) || !root_meta.is_dir()
    {
        bail!("symlinks and reparse points are not permitted in DSH packages");
    }
    let canonical_root = fs::canonicalize(src)?;
    let mut active_dirs = BTreeSet::new();
    active_dirs.insert(canonical_root.clone());
    copy_dir_inner(
        src,
        dst,
        depth,
        &canonical_root,
        false,
        &mut active_dirs,
        file_count,
        total_bytes,
    )
}

#[allow(clippy::too_many_arguments)]
fn copy_dir_inner(
    src: &Path,
    dst: &Path,
    depth: usize,
    canonical_root: &Path,
    in_node_modules: bool,
    active_dirs: &mut BTreeSet<PathBuf>,
    file_count: &mut usize,
    total_bytes: &mut u64,
) -> Result<()> {
    if depth > MAX_SCAN_DEPTH {
        bail!("DSH package directory nesting exceeds {MAX_SCAN_DEPTH} levels");
    }
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let src_path = entry.path();
        let name = entry.file_name();
        let dst_path = dst.join(&name);
        let meta = fs::symlink_metadata(&src_path)?;
        let is_link = codewhale_util::path_identity::metadata_is_link_or_reparse(&meta);
        if is_link {
            if !in_node_modules {
                bail!("symlinks and reparse points are not permitted in DSH packages");
            }
            let target = fs::canonicalize(&src_path).map_err(|_| {
                anyhow::anyhow!(
                    "broken symlink inside node_modules is not permitted in DSH packages"
                )
            })?;
            if !target.starts_with(canonical_root) {
                bail!("symlink inside node_modules escapes the DSH package root");
            }
            let target_meta = fs::metadata(&target)?;
            if target_meta.is_dir() {
                if !active_dirs.insert(target.clone()) {
                    bail!("cyclic symlink inside node_modules is not permitted in DSH packages");
                }
                let res = copy_dir_inner(
                    &target,
                    &dst_path,
                    depth + 1,
                    canonical_root,
                    true,
                    active_dirs,
                    file_count,
                    total_bytes,
                )
                .and_then(|()| {
                    copy_pnpm_private_dependencies(
                        &target,
                        &dst_path,
                        depth + 1,
                        canonical_root,
                        active_dirs,
                        file_count,
                        total_bytes,
                    )
                });
                active_dirs.remove(&target);
                res?;
            } else if target_meta.is_file() {
                copy_regular_file(
                    &target,
                    &dst_path,
                    Some(canonical_root),
                    file_count,
                    total_bytes,
                )?;
            } else {
                bail!(
                    "non-regular file `{}` is not permitted in DSH packages",
                    src_path.display()
                );
            }
            continue;
        }
        if meta.is_dir() {
            let child_in_node_modules = in_node_modules || name == "node_modules";
            copy_dir_inner(
                &src_path,
                &dst_path,
                depth + 1,
                canonical_root,
                child_in_node_modules,
                active_dirs,
                file_count,
                total_bytes,
            )?;
        } else if meta.is_file() {
            copy_regular_file(
                &src_path,
                &dst_path,
                Some(canonical_root),
                file_count,
                total_bytes,
            )?;
        } else {
            bail!(
                "non-regular file `{}` is not permitted in DSH packages",
                src_path.display()
            );
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn copy_pnpm_private_dependencies(
    target: &Path,
    dst: &Path,
    depth: usize,
    canonical_root: &Path,
    active_dirs: &mut BTreeSet<PathBuf>,
    file_count: &mut usize,
    total_bytes: &mut u64,
) -> Result<()> {
    let Some(store) = target
        .ancestors()
        .skip(1)
        .take_while(|ancestor| *ancestor != canonical_root)
        .find(|ancestor| {
            ancestor
                .file_name()
                .is_some_and(|name| name == "node_modules")
        })
    else {
        return Ok(());
    };
    let mut entries = 0usize;
    for entry in fs::read_dir(store)? {
        let entry = entry?;
        if entry.file_name().to_string_lossy().starts_with('@') {
            entries += fs::read_dir(entry.path())?.count();
        } else {
            entries += 1;
        }
        if entries >= 2 {
            break;
        }
    }
    if entries < 2 {
        return Ok(());
    }
    if dst.join("node_modules").exists() {
        bail!(
            "pnpm package `{}` has both its own node_modules and private dependencies; this layout is not supported in DSH packages",
            target.display()
        );
    }
    copy_dir_inner(
        store,
        &dst.join("node_modules"),
        depth,
        canonical_root,
        true,
        active_dirs,
        file_count,
        total_bytes,
    )
}

fn unpack_tarball(
    bytes: &[u8],
    dest_dir: &Path,
    file_count: &mut usize,
    total_bytes: &mut u64,
) -> Result<()> {
    fs::create_dir_all(dest_dir)?;
    let mut archive = open_bounded_tarball(bytes, MAX_TARBALL_BYTES as u64);
    let iter = archive.entries().map_err(|err| {
        map_stream_limit(err.into(), || {
            anyhow::anyhow!("npm tarball exceeded {MAX_TARBALL_BYTES} byte limit")
        })
    })?;
    for entry_res in iter {
        let mut entry = entry_res.map_err(|err| {
            map_stream_limit(err.into(), || {
                anyhow::anyhow!("npm tarball exceeded {MAX_TARBALL_BYTES} byte limit")
            })
        })?;
        if !entry_names_within_bound(&entry) {
            bail!("npm tarball entry path exceeds length bound");
        }
        if entry.header().entry_type().is_symlink() || entry.header().entry_type().is_hard_link() {
            bail!("npm tarball contains disallowed link entry");
        }
        if !entry.header().entry_type().is_file() {
            continue;
        }
        let raw_path = entry
            .path()
            .context("invalid path inside npm tarball")?
            .into_owned();
        let Some(rel) = strip_tar_package_prefix(&raw_path) else {
            continue;
        };
        if should_skip_npm_entry(&rel) {
            continue;
        }
        let target = dest_dir.join(&rel);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        *file_count += 1;
        if *file_count > MAX_UNPACKED_FILES {
            bail!("resolved npm dependencies exceed the {MAX_UNPACKED_FILES}-file budget");
        }
        let mut out = File::create(&target)?;
        let mut buf = [0u8; 8192];
        loop {
            let n = std::io::Read::read(&mut entry, &mut buf).map_err(|err| {
                map_stream_limit(err.into(), || {
                    anyhow::anyhow!("npm tarball exceeded {MAX_TARBALL_BYTES} byte limit")
                })
            })?;
            if n == 0 {
                break;
            }
            *total_bytes = total_bytes.saturating_add(n as u64);
            if *total_bytes > MAX_UNPACKED_BYTES {
                bail!(
                    "resolved npm dependencies exceed the {} MiB byte budget",
                    MAX_UNPACKED_BYTES / (1024 * 1024)
                );
            }
            out.write_all(&buf[..n])?;
        }
    }
    Ok(())
}

/// What an unpacked package still needs. A third-party package brings all its
/// dependencies; a DSH library names many that it uses only as types, so only
/// the ones its code imports count.
fn needed_by(
    name: &str,
    version: PackumentVersion,
    unpacked: &Path,
) -> Result<BTreeMap<String, String>> {
    let mut needed = version.dependencies;
    if is_runtime_library(name) {
        for (peer, range) in version.peer_dependencies {
            if is_runtime_library(&peer) {
                needed.entry(peer).or_insert(range);
            }
        }
    }
    needed.retain(|child, _| !is_host_package(child));
    if is_runtime_library(name) && !needed.is_empty() {
        let referenced = referenced_packages(unpacked, &needed, &[])?;
        needed.retain(|child, _| referenced.contains(child));
    }
    Ok(needed)
}

fn referenced_packages(
    package_root: &Path,
    declared: &BTreeMap<String, String>,
    entries: &[Value],
) -> Result<BTreeSet<String>> {
    let mut referenced = BTreeSet::new();
    visit_composition_entries(entries, &mut referenced);
    let import_re = Regex::new(IMPORT_SPECIFIER_PATTERN)?;
    let mut state = ScanState {
        base: package_root,
        declared,
        has_roster: presets::has_roster(entries),
        import_re: &import_re,
        referenced: &mut referenced,
        file_count: 0,
        total_bytes: 0,
    };
    scan_dir(package_root, 0, &mut state)?;
    Ok(referenced)
}

pub(crate) type UnresolvedSeed = (PathBuf, String, String);
pub(crate) type UnresolvedSeeds = (BTreeMap<String, String>, Vec<UnresolvedSeed>);

pub(crate) fn collect_unresolved_seeds(
    package_root: &Path,
    manifest: &Value,
    entries: &[Value],
) -> Result<UnresolvedSeeds> {
    let declared = declared_dependencies(manifest);
    if declared.is_empty() {
        return Ok((declared, Vec::new()));
    }
    let referenced = referenced_packages(package_root, &declared, entries)?;
    let mut seeds = Vec::new();
    for (name, range) in &declared {
        if !is_host_package(name)
            && referenced.contains(name)
            && !has_clean_bundled_package_json(package_root, name)?
        {
            seeds.push((package_root.to_path_buf(), name.clone(), range.clone()));
        }
    }
    Ok((declared, seeds))
}

pub(crate) fn maybe_stage_with_dependencies(
    package_root: &Path,
    manifest: &Value,
    entries: &[Value],
    network: &NetworkPolicy,
) -> Result<Option<NpmStage>> {
    stage_with_cache(
        package_root,
        manifest,
        entries,
        network,
        NpmCache::configured(),
    )
}

fn stage_with_cache(
    package_root: &Path,
    manifest: &Value,
    entries: &[Value],
    network: &NetworkPolicy,
    cache: Option<NpmCache>,
) -> Result<Option<NpmStage>> {
    let (declared, seeds) = collect_unresolved_seeds(package_root, manifest, entries)?;
    let materialize_only = seeds.is_empty() && node_modules_has_symlinks(package_root)?;
    if seeds.is_empty() && !materialize_only {
        return Ok(None);
    }
    if materialize_only {
        let stage = tempfile::Builder::new()
            .prefix("codewhale-dsh-npm-")
            .tempdir()?;
        let mut file_count = 0usize;
        let mut total_bytes = 0u64;
        copy_dir_no_symlinks(
            package_root,
            stage.path(),
            0,
            &mut file_count,
            &mut total_bytes,
        )?;
        return Ok(Some(NpmStage {
            dir: stage,
            fetched: Vec::new(),
        }));
    }
    if cache.is_none() {
        ensure_registry_allowed(network)?;
    }
    let root = package_root.to_path_buf();
    let network = network.clone();
    std::thread::spawn(move || -> Result<Option<NpmStage>> {
        let stage = tempfile::Builder::new()
            .prefix("codewhale-dsh-npm-")
            .tempdir()?;
        let staged_root = stage.path().to_path_buf();
        let mut package_count = 0usize;
        let mut file_count = 0usize;
        let mut total_bytes = 0u64;
        copy_dir_no_symlinks(&root, &staged_root, 0, &mut file_count, &mut total_bytes)?;

        let mut preexisting = HashSet::new();
        for name in declared.keys() {
            if has_clean_bundled_package_json(&staged_root, name)? {
                preexisting.insert(name.clone());
            }
        }

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;

        let mut hoisted: HashMap<String, Version> = HashMap::new();
        let mut unpacked_at: HashSet<(PathBuf, String)> = HashSet::new();
        let mut fetched = Vec::new();
        let mut queue: VecDeque<(PathBuf, String, String)> = seeds
            .into_iter()
            .map(|(_, name, range)| (staged_root.clone(), name, range))
            .collect();

        while let Some((parent_dir, name, range)) = queue.pop_front() {
            if is_host_package(&name) {
                continue;
            }
            let bundled_at_root = has_clean_bundled_package_json(&staged_root, &name)?;
            if parent_dir == staged_root && (preexisting.contains(&name) || bundled_at_root) {
                continue;
            }
            if let Some(installed_ver) = hoisted.get(&name)
                && version_matches_range(installed_ver, &range).unwrap_or(false)
            {
                continue;
            }
            let packument = rt.block_on(fetch_packument(&name, &network, cache.as_ref()))?;
            let (resolved_ver_str, version_meta) = select_version(&packument, &name, &range)?;
            let resolved_ver = Version::parse(&resolved_ver_str)?;

            let target_dir =
                if !hoisted.contains_key(&name) && !preexisting.contains(&name) && !bundled_at_root
                {
                    hoisted.insert(name.clone(), resolved_ver);
                    staged_root.join("node_modules").join(&name)
                } else {
                    if has_clean_bundled_package_json(&parent_dir, &name)? {
                        continue;
                    }
                    parent_dir.join("node_modules").join(&name)
                };

            if !unpacked_at.insert((target_dir.clone(), resolved_ver_str.clone())) {
                continue;
            }
            fetched.push(NpmDependency {
                name: name.clone(),
                version: resolved_ver_str.clone(),
                integrity: version_meta.dist.integrity.clone().unwrap_or_default(),
            });
            package_count += 1;
            if package_count > MAX_UNPACKED_PACKAGES {
                bail!("resolved npm dependencies exceed the {MAX_UNPACKED_PACKAGES}-package limit");
            }
            let bytes = rt.block_on(fetch_verified_tarball(
                &name,
                &resolved_ver_str,
                &version_meta.dist,
                &network,
                cache.as_ref(),
            ))?;
            unpack_tarball(&bytes, &target_dir, &mut file_count, &mut total_bytes)?;

            for (child_name, child_range) in needed_by(&name, version_meta, &target_dir)? {
                queue.push_back((target_dir.clone(), child_name, child_range));
            }
        }

        fetched.sort();
        fetched.dedup();
        Ok(Some(NpmStage {
            dir: stage,
            fetched,
        }))
    })
    .join()
    .map_err(|_| anyhow::anyhow!("npm dependency resolver thread panicked"))?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_range_supports_or_space_and_exact_comparators() {
        let v319 = Version::parse("3.19.0").unwrap();
        let v400 = Version::parse("4.0.0").unwrap();
        let v510 = Version::parse("5.1.0").unwrap();
        assert!(version_matches_range(&v400, "^4.0.0 || ^5.0.0").unwrap());
        assert!(version_matches_range(&v510, "^4.0.0 || ^5.0.0").unwrap());
        assert!(!version_matches_range(&v319, "^4.0.0 || ^5.0.0").unwrap());
        assert!(version_matches_range(&v319, ">=3.18.1 <4.0.0").unwrap());
        assert!(!version_matches_range(&v400, ">=3.18.1 <4.0.0").unwrap());
        let v012 = Version::parse("0.12.0").unwrap();
        let v0121 = Version::parse("0.12.1").unwrap();
        assert!(version_matches_range(&v012, "0.12.0").unwrap());
        assert!(!version_matches_range(&v0121, "0.12.0").unwrap());
        let rc2 = Version::parse("0.2.0-rc.2").unwrap();
        assert!(version_matches_range(&rc2, "^0.1.7-rc.2 || ^0.2.0-rc.1 || ^0.2.0-rc.2").unwrap());
        assert!(version_matches_range(&v400, "*").unwrap());
    }

    #[test]
    fn verify_integrity_accepts_sha512_and_rejects_mismatch() {
        let payload = b"hello npm tarball";
        let digest = base64::engine::general_purpose::STANDARD.encode(Sha512::digest(payload));
        let header = format!("sha512-{digest}");
        verify_tarball_integrity(Some(&header), payload, "demo", "1.0.0").unwrap();
        assert!(verify_tarball_integrity(Some(&header), b"tampered", "demo", "1.0.0").is_err());
        assert!(verify_tarball_integrity(None, payload, "demo", "1.0.0").is_err());
    }

    #[test]
    fn seed_selection_skips_client_artifacts_and_unimported_bindings() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("lib")).unwrap();
        fs::create_dir_all(dir.path().join("client")).unwrap();
        fs::create_dir_all(dir.path().join("artifacts")).unwrap();
        fs::write(
            dir.path().join("lib/index.js"),
            "import { z } from 'zod';\nimport '@deepseek-ai/dsh-tools';\nexport function apply() { return z; }\n",
        )
        .unwrap();
        fs::write(
            dir.path().join("lib/client-widget.js"),
            "import React from 'react';\nexport default React;\n",
        )
        .unwrap();
        fs::write(
            dir.path().join("client/app.js"),
            "import katex from 'katex';\n",
        )
        .unwrap();
        fs::write(
            dir.path().join("artifacts/bundle.js"),
            "require('@univerjs-pro/engine-formula-rust-binding');\n",
        )
        .unwrap();
        let no_zod_manifest = Value::Map(vec![(
            "dependencies".to_string(),
            Value::Map(vec![
                ("react".to_string(), Value::Str("^18.0.0".to_string())),
                ("katex".to_string(), Value::Str("0.16.0".to_string())),
                (
                    "@univerjs-pro/engine-formula-rust-binding".to_string(),
                    Value::Str("1.0.3".to_string()),
                ),
                (
                    "@deepseek-ai/schemastery".to_string(),
                    Value::Str("^3.18.0".to_string()),
                ),
                ("cosmokit".to_string(), Value::Str("^1.0.0".to_string())),
            ]),
        )]);
        assert!(
            maybe_stage_with_dependencies(
                dir.path(),
                &no_zod_manifest,
                &[],
                &NetworkPolicy::default()
            )
            .unwrap()
            .is_none()
        );

        let manifest = Value::Map(vec![(
            "dependencies".to_string(),
            Value::Map(vec![
                ("zod".to_string(), Value::Str("^4.0.0".to_string())),
                ("react".to_string(), Value::Str("^18.0.0".to_string())),
                ("katex".to_string(), Value::Str("0.16.0".to_string())),
                (
                    "@univerjs-pro/engine-formula-rust-binding".to_string(),
                    Value::Str("1.0.3".to_string()),
                ),
                (
                    "@deepseek-ai/schemastery".to_string(),
                    Value::Str("^3.18.0".to_string()),
                ),
                ("cosmokit".to_string(), Value::Str("^1.0.0".to_string())),
            ]),
        )]);
        let declared = declared_dependencies(&manifest);
        assert!(declared.contains_key("zod"));
        assert!(!declared.contains_key("@deepseek-ai/schemastery"));
        assert!(!declared.contains_key("cosmokit"));

        let mut referenced = BTreeSet::new();
        let re = Regex::new(IMPORT_SPECIFIER_PATTERN).unwrap();
        let text = fs::read_to_string(dir.path().join("lib/index.js")).unwrap();
        for cap in re.captures_iter(&text) {
            if let Some(pkg) = bare_package_name(&cap[1])
                && declared.contains_key(&pkg)
            {
                referenced.insert(pkg);
            }
        }
        assert_eq!(referenced, BTreeSet::from(["zod".to_string()]));
    }

    #[test]
    fn minified_imports_become_seeds_and_stop_at_the_npm_approval_message() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("lib")).unwrap();
        fs::write(
            dir.path().join("lib/index.js"),
            r#"import{z}from"zod";import"side-effect-dep";export function apply(){return z}"#,
        )
        .unwrap();
        let manifest = Value::Map(vec![(
            "dependencies".to_string(),
            Value::Map(vec![
                ("zod".to_string(), Value::Str("^4.0.0".to_string())),
                (
                    "side-effect-dep".to_string(),
                    Value::Str("^1.0.0".to_string()),
                ),
            ]),
        )]);
        let (_, seeds) = collect_unresolved_seeds(dir.path(), &manifest, &[]).unwrap();
        let names: BTreeSet<_> = seeds.iter().map(|(_, name, _)| name.as_str()).collect();
        assert_eq!(names, BTreeSet::from(["side-effect-dep", "zod"]));
        let Err(err) =
            maybe_stage_with_dependencies(dir.path(), &manifest, &[], &NetworkPolicy::default())
        else {
            panic!("minified seeds must stop at the npm network approval");
        };
        assert_eq!(
            err.downcast_ref::<NpmDepsNetworkError>(),
            Some(&NpmDepsNetworkError::NeedsApproval("registry.npmjs.org"))
        );
        let message = err.to_string();
        assert!(
            message.contains("to fetch this package's declared npm dependencies"),
            "{message}"
        );
        assert!(
            message
                .contains(r#"add "registry.npmjs.org" to `allow` under [network] in config.toml"#),
            "{message}"
        );
    }

    #[test]
    fn non_utf8_source_file_still_records_declared_dependency() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("lib")).unwrap();
        let mut bytes = b"// invalid utf-8 byte: ".to_vec();
        bytes.extend_from_slice(&[0xff, 0xfe]);
        bytes.extend_from_slice(b"\nimport \"declared-dep\";\n");
        fs::write(dir.path().join("lib/index.js"), bytes).unwrap();
        let manifest = Value::Map(vec![(
            "dependencies".to_string(),
            Value::Map(vec![(
                "declared-dep".to_string(),
                Value::Str("^1.0.0".to_string()),
            )]),
        )]);
        let (_, seeds) = collect_unresolved_seeds(dir.path(), &manifest, &[]).unwrap();
        let names: BTreeSet<_> = seeds.iter().map(|(_, name, _)| name.as_str()).collect();
        assert_eq!(names, BTreeSet::from(["declared-dep"]));
    }

    #[test]
    fn prompt_and_deny_network_policies_fail_before_npm_fetch() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("lib")).unwrap();
        fs::write(
            dir.path().join("lib/index.js"),
            "import { z } from 'zod';\nexport function apply() { return z; }\n",
        )
        .unwrap();
        let manifest = Value::Map(vec![(
            "dependencies".to_string(),
            Value::Map(vec![("zod".to_string(), Value::Str("^4.0.0".to_string()))]),
        )]);
        let (_, seeds) = collect_unresolved_seeds(dir.path(), &manifest, &[]).unwrap();
        assert_eq!(seeds.len(), 1);

        let prompt_err =
            maybe_stage_with_dependencies(dir.path(), &manifest, &[], &NetworkPolicy::default())
                .unwrap_err();
        assert_eq!(
            prompt_err.downcast_ref::<NpmDepsNetworkError>(),
            Some(&NpmDepsNetworkError::NeedsApproval("registry.npmjs.org"))
        );

        let deny_policy = NetworkPolicy {
            default: Decision::Deny.into(),
            ..NetworkPolicy::default()
        };
        let deny_err =
            maybe_stage_with_dependencies(dir.path(), &manifest, &[], &deny_policy).unwrap_err();
        assert_eq!(
            deny_err.downcast_ref::<NpmDepsNetworkError>(),
            Some(&NpmDepsNetworkError::Denied("registry.npmjs.org"))
        );
    }

    fn npm_tarball(files: &[(&str, &str)]) -> Vec<u8> {
        let encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        let mut builder = tar::Builder::new(encoder);
        for (path, text) in files {
            let mut header = tar::Header::new_ustar();
            header.as_mut_bytes()[..path.len()].copy_from_slice(path.as_bytes());
            header.set_size(text.len() as u64);
            header.set_mode(0o755);
            header.set_cksum();
            builder.append(&header, text.as_bytes()).unwrap();
        }
        builder.into_inner().unwrap().finish().unwrap()
    }

    fn offline_plugin(package: &str, bytes: &[u8]) -> (tempfile::TempDir, Value, NpmCache) {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("plugin")).unwrap();
        fs::write(
            dir.path().join("plugin/index.js"),
            format!("import x from '{package}';\nexport function apply() {{ return x; }}\n"),
        )
        .unwrap();
        let manifest = Value::Map(vec![(
            "dependencies".to_string(),
            Value::Map(vec![(package.to_string(), Value::Str("^1.0.0".into()))]),
        )]);
        let integrity = base64::engine::general_purpose::STANDARD.encode(Sha512::digest(bytes));
        let packument = serde_json::json!({
            "dist-tags": {"latest": "1.2.3"},
            "versions": {"1.2.3": {"dist": {
                "tarball": format!("https://registry.npmjs.org/{package}/-/{package}-1.2.3.tgz"),
                "integrity": format!("sha512-{integrity}"),
            }}},
        });
        let cache = NpmCache::at(&dir.path().join("cache"));
        cache
            .write("metadata", package, packument.to_string().as_bytes())
            .unwrap();
        (dir, manifest, cache)
    }

    fn deny_registry() -> NetworkPolicy {
        NetworkPolicy {
            default: Decision::Deny.into(),
            ..NetworkPolicy::default()
        }
    }

    #[test]
    fn a_cached_package_is_carried_offline_without_running_or_escaping() {
        let package = "cw-offline-carried";
        let bytes = npm_tarball(&[
            (
                "package/package.json",
                r#"{"name":"cw-offline-carried","version":"1.2.3","scripts":{"postinstall":"touch ran"}}"#,
            ),
            ("package/index.js", "export default 1"),
            ("package/../../../escaped.js", "bad"),
            ("/absolute/escaped.js", "bad"),
            ("package/build/addon.node", "bad"),
        ]);
        let (dir, manifest, cache) = offline_plugin(package, &bytes);
        cache
            .write("tarballs", "cw-offline-carried@1.2.3", &bytes)
            .unwrap();
        let stage = stage_with_cache(
            &dir.path().join("plugin"),
            &manifest,
            &[],
            &deny_registry(),
            Some(cache),
        )
        .unwrap()
        .unwrap();
        let carried = stage.path().join("node_modules").join(package);
        let mut files = fs::read_dir(&carried)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect::<Vec<_>>();
        files.sort();
        assert_eq!(files, ["index.js", "package.json"]);
        assert!(!stage.path().parent().unwrap().join("escaped.js").exists());
        assert!(!stage.path().join("escaped.js").exists());
        assert_eq!(stage.fetched.len(), 1);
        assert_eq!(stage.fetched[0].version, "1.2.3");
        assert!(stage.fetched[0].integrity.starts_with("sha512-"));
    }

    #[test]
    fn a_changed_or_missing_cached_tarball_is_refused() {
        for (package, cached) in [
            (
                "cw-offline-changed",
                Some(npm_tarball(&[("package/index.js", "bad")])),
            ),
            ("cw-offline-missing", None),
        ] {
            let bytes = npm_tarball(&[("package/index.js", "good")]);
            let (dir, manifest, cache) = offline_plugin(package, &bytes);
            if let Some(cached) = &cached {
                cache
                    .write("tarballs", &format!("{package}@1.2.3"), cached)
                    .unwrap();
            }
            let error = stage_with_cache(
                &dir.path().join("plugin"),
                &manifest,
                &[],
                &deny_registry(),
                Some(cache),
            )
            .unwrap_err();
            if cached.is_some() {
                assert!(
                    error.to_string().contains("failed sha512 integrity"),
                    "{error}"
                );
            } else {
                assert_eq!(
                    error.downcast_ref::<NpmDepsNetworkError>(),
                    Some(&NpmDepsNetworkError::Denied("registry.npmjs.org"))
                );
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn pnpm_alias_materialization_keeps_private_transitive_dependencies() {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("lib")).unwrap();
        fs::write(root.join("lib/index.js"), "const foo = require('foo');\n").unwrap();
        let store = root.join("node_modules/.pnpm");
        let foo = store.join("foo@1.0.0/node_modules/foo");
        let bar = store.join("bar@1.0.0/node_modules/bar");
        fs::create_dir_all(&foo).unwrap();
        fs::create_dir_all(&bar).unwrap();
        fs::write(
            foo.join("package.json"),
            r#"{"name":"foo","version":"1.0.0"}"#,
        )
        .unwrap();
        fs::write(foo.join("index.js"), "module.exports = require('bar');\n").unwrap();
        fs::write(
            bar.join("package.json"),
            r#"{"name":"bar","version":"1.0.0"}"#,
        )
        .unwrap();
        symlink(
            "../../bar@1.0.0/node_modules/bar",
            store.join("foo@1.0.0/node_modules/bar"),
        )
        .unwrap();
        symlink(
            ".pnpm/foo@1.0.0/node_modules/foo",
            root.join("node_modules/foo"),
        )
        .unwrap();

        let manifest = Value::Map(vec![(
            "dependencies".to_string(),
            Value::Map(vec![("foo".to_string(), Value::Str("^1.0.0".to_string()))]),
        )]);
        let deny_policy = NetworkPolicy {
            default: Decision::Deny.into(),
            ..NetworkPolicy::default()
        };
        let staged = maybe_stage_with_dependencies(root, &manifest, &[], &deny_policy)
            .unwrap()
            .expect("pnpm symlinks should trigger symlink-free materialization");
        assert!(staged.fetched.is_empty());
        let private_bar = staged.path().join("node_modules/foo/node_modules/bar");
        let meta = fs::symlink_metadata(&private_bar).unwrap();
        assert!(!meta.file_type().is_symlink() && meta.is_dir());
        assert!(private_bar.join("package.json").is_file());
    }

    #[cfg(unix)]
    #[test]
    fn pnpm_scoped_packages_keep_private_transitive_dependencies() {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("lib")).unwrap();
        fs::write(
            root.join("lib/index.js"),
            "const foo = require('@scope/foo');\n",
        )
        .unwrap();
        let store = root.join("node_modules/.pnpm");
        let foo = store.join("@scope+foo@1.0.0/node_modules/@scope/foo");
        let bar = store.join("@scope+bar@1.0.0/node_modules/@scope/bar");
        let priv_dep = store.join("priv@2.0.0/node_modules/priv");
        fs::create_dir_all(&foo).unwrap();
        fs::create_dir_all(&bar).unwrap();
        fs::create_dir_all(&priv_dep).unwrap();
        fs::write(
            foo.join("package.json"),
            r#"{"name":"@scope/foo","version":"1.0.0"}"#,
        )
        .unwrap();
        fs::write(
            foo.join("index.js"),
            "module.exports = require('@scope/bar') + require('priv');\n",
        )
        .unwrap();
        fs::write(
            bar.join("package.json"),
            r#"{"name":"@scope/bar","version":"1.0.0"}"#,
        )
        .unwrap();
        fs::write(
            priv_dep.join("package.json"),
            r#"{"name":"priv","version":"2.0.0"}"#,
        )
        .unwrap();
        symlink(
            "../../../@scope+bar@1.0.0/node_modules/@scope/bar",
            store.join("@scope+foo@1.0.0/node_modules/@scope/bar"),
        )
        .unwrap();
        symlink(
            "../../priv@2.0.0/node_modules/priv",
            store.join("@scope+foo@1.0.0/node_modules/priv"),
        )
        .unwrap();
        fs::create_dir_all(root.join("node_modules/@scope")).unwrap();
        symlink(
            "../.pnpm/@scope+foo@1.0.0/node_modules/@scope/foo",
            root.join("node_modules/@scope/foo"),
        )
        .unwrap();

        let manifest = Value::Map(vec![(
            "dependencies".to_string(),
            Value::Map(vec![(
                "@scope/foo".to_string(),
                Value::Str("^1.0.0".to_string()),
            )]),
        )]);
        let deny_policy = NetworkPolicy {
            default: Decision::Deny.into(),
            ..NetworkPolicy::default()
        };
        let staged = maybe_stage_with_dependencies(root, &manifest, &[], &deny_policy)
            .unwrap()
            .expect("pnpm symlinks should trigger symlink-free materialization");
        let private_bar = staged
            .path()
            .join("node_modules/@scope/foo/node_modules/@scope/bar");
        let meta = fs::symlink_metadata(&private_bar).unwrap();
        assert!(!meta.file_type().is_symlink() && meta.is_dir());
        assert!(private_bar.join("package.json").is_file());
        let private_dep = staged
            .path()
            .join("node_modules/@scope/foo/node_modules/priv");
        assert!(private_dep.join("package.json").is_file());

        let outside = tempfile::tempdir().unwrap();
        fs::write(outside.path().join("package.json"), r#"{"name":"evil"}"#).unwrap();
        symlink(
            outside.path(),
            store.join("@scope+foo@1.0.0/node_modules/escape"),
        )
        .unwrap();
        let err = maybe_stage_with_dependencies(root, &manifest, &[], &deny_policy).unwrap_err();
        assert!(
            err.to_string().contains("escapes"),
            "unexpected error for escaping symlink: {err:#}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn pnpm_scoped_packages_keep_same_scope_private_dependencies() {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("lib")).unwrap();
        fs::write(
            root.join("lib/index.js"),
            "const foo = require('@scope/foo');\n",
        )
        .unwrap();
        let store = root.join("node_modules/.pnpm");
        let foo = store.join("@scope+foo@1.0.0/node_modules/@scope/foo");
        let util = store.join("@scope+util@1.0.0/node_modules/@scope/util");
        fs::create_dir_all(&foo).unwrap();
        fs::create_dir_all(&util).unwrap();
        fs::write(
            foo.join("package.json"),
            r#"{"name":"@scope/foo","version":"1.0.0"}"#,
        )
        .unwrap();
        fs::write(
            foo.join("index.js"),
            "module.exports = require('@scope/util');\n",
        )
        .unwrap();
        fs::write(
            util.join("package.json"),
            r#"{"name":"@scope/util","version":"1.0.0"}"#,
        )
        .unwrap();
        symlink(
            "../../../@scope+util@1.0.0/node_modules/@scope/util",
            store.join("@scope+foo@1.0.0/node_modules/@scope/util"),
        )
        .unwrap();
        fs::create_dir_all(root.join("node_modules/@scope")).unwrap();
        symlink(
            "../.pnpm/@scope+foo@1.0.0/node_modules/@scope/foo",
            root.join("node_modules/@scope/foo"),
        )
        .unwrap();

        let manifest = Value::Map(vec![(
            "dependencies".to_string(),
            Value::Map(vec![(
                "@scope/foo".to_string(),
                Value::Str("^1.0.0".to_string()),
            )]),
        )]);
        let deny_policy = NetworkPolicy {
            default: Decision::Deny.into(),
            ..NetworkPolicy::default()
        };
        let staged = maybe_stage_with_dependencies(root, &manifest, &[], &deny_policy)
            .unwrap()
            .expect("pnpm symlinks should trigger symlink-free materialization");
        let private_util = staged
            .path()
            .join("node_modules/@scope/foo/node_modules/@scope/util");
        let meta = fs::symlink_metadata(&private_util).unwrap();
        assert!(!meta.file_type().is_symlink() && meta.is_dir());
        assert!(private_util.join("package.json").is_file());
    }

    #[cfg(unix)]
    #[test]
    fn confined_pnpm_symlinks_in_node_modules_materialize_offline_and_escapes_refuse() {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("lib")).unwrap();
        fs::write(
            root.join("lib/index.js"),
            "import { z } from 'zod';\nexport function apply() { return z; }\n",
        )
        .unwrap();
        let pnpm_pkg = root.join("node_modules/.pnpm/zod@4.0.0/node_modules/zod");
        fs::create_dir_all(&pnpm_pkg).unwrap();
        fs::write(
            pnpm_pkg.join("package.json"),
            r#"{"name":"zod","version":"4.0.0","main":"index.js"}"#,
        )
        .unwrap();
        fs::write(pnpm_pkg.join("index.js"), "module.exports = { z: 1 };\n").unwrap();
        symlink(
            ".pnpm/zod@4.0.0/node_modules/zod",
            root.join("node_modules/zod"),
        )
        .unwrap();

        let manifest = Value::Map(vec![(
            "dependencies".to_string(),
            Value::Map(vec![("zod".to_string(), Value::Str("^4.0.0".to_string()))]),
        )]);
        assert!(has_clean_bundled_package_json(root, "zod").unwrap());
        let (_, seeds) = collect_unresolved_seeds(root, &manifest, &[]).unwrap();
        assert!(
            seeds.is_empty(),
            "confined pnpm symlinked dependency should count as bundled"
        );
        let deny_policy = NetworkPolicy {
            default: Decision::Deny.into(),
            ..NetworkPolicy::default()
        };
        let staged = maybe_stage_with_dependencies(root, &manifest, &[], &deny_policy)
            .unwrap()
            .expect("pnpm symlinks should trigger symlink-free materialization");
        let materialized_zod = staged.path().join("node_modules/zod");
        let meta = fs::symlink_metadata(&materialized_zod).unwrap();
        assert!(
            !meta.file_type().is_symlink() && meta.is_dir(),
            "staged node_modules/zod must be a real directory"
        );
        assert!(materialized_zod.join("package.json").is_file());

        let outside = tempfile::tempdir().unwrap();
        fs::write(outside.path().join("package.json"), r#"{"name":"evil"}"#).unwrap();
        symlink(outside.path(), root.join("node_modules/evil")).unwrap();
        assert!(!has_clean_bundled_package_json(root, "evil").unwrap());
        let err = maybe_stage_with_dependencies(root, &manifest, &[], &deny_policy).unwrap_err();
        assert!(
            err.to_string().contains("escapes"),
            "unexpected error for escaping symlink: {err:#}"
        );
    }
}
