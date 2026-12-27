//! Live public model list: conditional fetch + secret-free disk cache (#4187).
//!
//! Codewhale's own copy at `https://codewhale.net/api/models/catalog.json` is
//! asked first; Models.dev answers directly when that address is unreachable,
//! invalid, or has not refreshed for a day. Both serve the Models.dev catalog
//! shape and carry the same trust. Neither source decides a provider's
//! address, key, sign-in, or the user's selection.
//!
//! - Startup and pickers read the saved lists and the compiled-in public
//!   catalog and never wait for the network.
//! - Each source keeps its own cache file and `ETag`; our list is shown while
//!   its last refresh is under 6 hours old, otherwise the newer one.
//!
//! Override knobs (tests / dogfood):
//! - `CODEWHALE_MODELS_DEV_URL`: base URL (appends `/catalog.json`) or a full
//!   `*.json` URL; replaces both default sources.
//! - `CODEWHALE_MODELS_DEV_PATH`: local file path; skips the network.
//! - `CODEWHALE_DISABLE_MODELS_DEV_FETCH`: when truthy, never hits the network.

use codewhale_runtime::catalog_cache::{CACHE_FILE, cache_path};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::Duration;

use codewhale_config::catalog::{
    CatalogOffering, CatalogSnapshot, base_url_fingerprint, live_offerings_from_models_dev,
    now_unix,
};
use codewhale_config::models_dev::{
    CODEWHALE_MODELS_CATALOG_URL, MODELS_DEV_CATALOG_URL, ModelsDevCatalog,
};
use codewhale_config::persistence::atomic_write;
use serde::{Deserialize, Serialize};

/// Age past which a shown model list is reported as stale (24h, #4187 / #4114).
pub const DEFAULT_MODELS_DEV_TTL_SECS: u64 = 24 * 60 * 60;

/// Bounded HTTP timeout for one model-list request.
pub const FETCH_TIMEOUT: Duration = Duration::from_secs(15);

/// Explicit user-agent; no credentials, no session cookies.
pub const USER_AGENT: &str = concat!("CodeWhale/", env!("CARGO_PKG_VERSION"), " (+models-dev)");

/// Env: override Models.dev base URL or full catalog URL.
pub const ENV_MODELS_DEV_URL: &str = "CODEWHALE_MODELS_DEV_URL";
/// Env: load catalog JSON from a local path (skips network).
pub const ENV_MODELS_DEV_PATH: &str = "CODEWHALE_MODELS_DEV_PATH";
/// Env: disable network fetch entirely (`1`/`true`/`yes`/`on`).
pub const ENV_DISABLE_FETCH: &str = "CODEWHALE_DISABLE_MODELS_DEV_FETCH";

const SITE_CACHE_FILE: &str = "codewhale-models.json";
const CHECK_FILE: &str = "models-list-check";
const UPDATED_HEADER: &str = "x-codewhale-models-updated";
const SITE_LIST_GRACE_SECS: u64 = 6 * 60 * 60;
const BACKGROUND_WAKE_SECS: u64 = 5 * 60;
const MIN_PUBLIC_PROVIDERS: usize = 200;
const MIN_PUBLIC_OFFERINGS: usize = 5_000;
const MIN_PUBLIC_MODELS: usize = 400;
const BUILTIN_CATALOG_XZ: &[u8] = include_bytes!("models_dev_live/builtin_catalog.json.xz");
const BUILTIN_CATALOG_META: &str = include_str!("models_dev_live/builtin_catalog.meta.json");

#[derive(Debug, Clone, Copy)]
struct CheckSpacing {
    after_success: u64,
    after_failure: u64,
}

const STARTUP_SPACING: CheckSpacing = CheckSpacing {
    after_success: 60 * 60,
    after_failure: 15 * 60,
};
const PICKER_SPACING: CheckSpacing = CheckSpacing {
    after_success: 15 * 60,
    after_failure: 60,
};

#[derive(Debug, Clone, PartialEq, Eq)]
struct CheckRecord {
    checked_at: u64,
    ok: bool,
    scope: String,
}

impl CheckRecord {
    fn parse(text: &str) -> Option<Self> {
        let mut fields = text.split_ascii_whitespace();
        let checked_at = fields.next()?.parse().ok()?;
        let ok = match fields.next()? {
            "ok" => true,
            "failed" => false,
            _ => return None,
        };
        let scope = fields.next()?.to_string();
        Some(Self {
            checked_at,
            ok,
            scope,
        })
    }

    fn render(&self) -> String {
        format!(
            "{} {} {}\n",
            self.checked_at,
            if self.ok { "ok" } else { "failed" },
            self.scope
        )
    }

    fn is_recent(&self, spacing: CheckSpacing, now: u64) -> bool {
        let wait = if self.ok {
            spacing.after_success
        } else {
            spacing.after_failure
        };
        self.checked_at <= now.saturating_add(MAX_CACHE_CLOCK_SKEW_SECS)
            && now.saturating_sub(self.checked_at) < wait
    }
}

struct RefreshAttempt {
    record: CheckRecord,
    error: Option<ModelsDevRefreshError>,
}

static REFRESH_ATTEMPT: tokio::sync::Mutex<Option<RefreshAttempt>> =
    tokio::sync::Mutex::const_new(None);

#[derive(Debug, Clone)]
struct PublishedList {
    source_label: String,
    digest: u64,
    etag: Option<String>,
    rows_as_of: u64,
    as_of: u64,
    builtin: bool,
}

static PUBLISHED: RwLock<Option<PublishedList>> = RwLock::new(None);

pub(crate) fn forget_published() {
    if let Ok(mut guard) = PUBLISHED.write() {
        *guard = None;
    }
}

fn published() -> Option<PublishedList> {
    PUBLISHED.read().ok().and_then(|guard| guard.clone())
}

fn published_from(sources: &[ListSource]) -> Option<PublishedList> {
    published().filter(|shown| {
        sources
            .iter()
            .any(|source| source.label == shown.source_label)
    })
}

fn list_as_of(updated_at: Option<u64>, fetched_at: u64, now: u64) -> u64 {
    let as_of = updated_at.unwrap_or(fetched_at);
    if as_of > now.saturating_add(MAX_CACHE_CLOCK_SKEW_SECS) {
        0
    } else {
        as_of
    }
}

fn standing(sources: &[ListSource], label: &str, as_of: u64, now: u64) -> (bool, u64) {
    let ours = sources.len() > 1 && sources[0].label == label;
    (
        ours && now.saturating_sub(as_of) <= SITE_LIST_GRACE_SECS,
        as_of,
    )
}

fn body_digest(body: &str) -> u64 {
    use std::hash::{Hash as _, Hasher as _};
    let mut hasher = std::hash::DefaultHasher::new();
    body.hash(&mut hasher);
    hasher.finish()
}

const CACHE_SCHEMA_VERSION: u32 = 1;
/// Largest catalog body accepted from the network, an override file, or the
/// disk cache. The public catalog is a few MiB; anything past this is refused
/// instead of being read whole into memory.
const MAX_CATALOG_BYTES: usize = 32 * 1024 * 1024;
const MAX_CACHE_HEADER_BYTES: u64 = 64 * 1024;
/// Clock skew tolerated on a cache timestamp. A `fetched_at` further in the
/// future than this is not "age zero": it is untrustworthy, so the cache is
/// published as stale and the next refresh fetches.
const MAX_CACHE_CLOCK_SKEW_SECS: u64 = 5 * 60;

/// Provenance / freshness of the public model list for UI chips (#4187).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ModelsDevFreshness {
    /// No live network/cache layer; a bundled snapshot (seed or compiled public
    /// catalog) supplies rows.
    #[default]
    Bundled,
    /// Live (or disk-cache) rows within TTL.
    Live,
    /// Disk-cache / prior live rows past TTL; still visible.
    Stale,
    /// Last refresh failed; prior/bundled rows remain available.
    Failed,
}

/// Where the rows a caller can currently see were produced.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelsDevProvenance {
    #[default]
    Bundled,
    Live,
    Cache,
    File,
}

impl ModelsDevProvenance {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Bundled => "bundled_snapshot",
            Self::Live => "models_dev_live",
            Self::Cache => "models_dev_cache",
            Self::File => "models_dev_file",
        }
    }
}

/// Quiet status snapshot for UI / `/model refresh` feedback.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ModelsDevStatus {
    pub freshness: ModelsDevFreshness,
    pub provenance: ModelsDevProvenance,
    pub offering_count: usize,
    pub fetched_at: Option<u64>,
    pub source_label: String,
    pub last_error: Option<String>,
}

static STATUS: RwLock<ModelsDevStatus> = RwLock::new(ModelsDevStatus {
    freshness: ModelsDevFreshness::Bundled,
    provenance: ModelsDevProvenance::Bundled,
    offering_count: 0,
    fetched_at: None,
    source_label: String::new(),
    last_error: None,
});

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PersistedModelsDevCache {
    schema_version: u32,
    /// Unix seconds the payload was fetched (or loaded from an override path).
    fetched_at: u64,
    /// Fingerprint of the source URL/path this body was fetched from. It scopes
    /// the on-disk cache; it is deliberately not carried on the published rows,
    /// which describe a model rather than an endpoint (`ModelsDevLive`).
    source_fingerprint: String,
    /// Human-readable source label (URL or `file:…`); never a secret.
    source_label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    etag: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    updated_at: Option<u64>,
    /// Raw Models.dev-shaped catalog JSON body (secret-free by construction).
    body: String,
}

impl PersistedModelsDevCache {
    fn as_of(&self, now: u64) -> u64 {
        list_as_of(self.updated_at, self.fetched_at, now)
    }

    fn is_shown(&self) -> bool {
        published().is_some_and(|shown| {
            shown.source_label == self.source_label && shown.digest == body_digest(&self.body)
        })
    }

    fn usable(&self) -> bool {
        self.is_shown() || compile(&self.body, self.as_of(now_unix()), &self.source_label).is_ok()
    }
}

/// Metadata header for the v2 cache format.
///
/// v1 serialized the whole cache as one JSON envelope with the catalog body
/// escaped inside it, so loading parsed ~5MB twice (envelope, then body) plus
/// a full-body copy on every interactive boot. v2 stores the metadata as a
/// single JSON header line followed by the raw catalog body bytes, so boot
/// performs exactly one catalog parse and zero body copies.
const CACHE_SCHEMA_VERSION_V2: u32 = 2;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PersistedModelsDevCacheV2 {
    schema_version: u32,
    fetched_at: u64,
    source_fingerprint: String,
    source_label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    etag: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    updated_at: Option<u64>,
}

#[derive(Debug, Clone, Deserialize)]
struct BuiltinCatalogMeta {
    source_url: String,
    #[serde(default)]
    etag: Option<String>,
    fetched_at_unix: u64,
    #[serde(default)]
    updated_at_unix: Option<u64>,
    #[serde(default)]
    compression: Option<String>,
    #[serde(default)]
    uncompressed_bytes: Option<usize>,
    #[serde(default)]
    sha256: Option<String>,
}

struct BuiltinCatalog {
    as_of: u64,
    cache: PersistedModelsDevCache,
    offerings: Vec<CatalogOffering>,
}

static BUILTIN_META: OnceLock<Option<BuiltinCatalogMeta>> = OnceLock::new();
static BUILTIN_CATALOG: OnceLock<Option<BuiltinCatalog>> = OnceLock::new();

fn builtin_meta() -> Option<&'static BuiltinCatalogMeta> {
    BUILTIN_META
        .get_or_init(|| serde_json::from_str(BUILTIN_CATALOG_META).ok())
        .as_ref()
}

fn builtin_catalog() -> Option<&'static BuiltinCatalog> {
    BUILTIN_CATALOG.get_or_init(load_builtin_catalog).as_ref()
}

fn builtin_selection_meta(sources: &[ListSource]) -> Option<&'static BuiltinCatalogMeta> {
    let default_selection = sources.len() == 2
        && sources[0].label == CODEWHALE_MODELS_CATALOG_URL
        && sources[1].label == MODELS_DEV_CATALOG_URL
        && override_path().is_none()
        && override_url().is_none();
    default_selection.then(builtin_meta).flatten()
}

fn load_builtin_catalog() -> Option<BuiltinCatalog> {
    use sha2::Digest as _;

    let meta = builtin_meta()?.clone();
    if meta
        .compression
        .as_deref()
        .is_some_and(|compression| compression != "xz")
    {
        return None;
    }
    let body = decompress_builtin_catalog(BUILTIN_CATALOG_XZ, meta.uncompressed_bytes)?;
    if let Some(expected) = meta.sha256.as_deref()
        && !expected.eq_ignore_ascii_case(&hex::encode(sha2::Sha256::digest(body.as_bytes())))
    {
        return None;
    }
    let as_of = meta.updated_at_unix.unwrap_or(meta.fetched_at_unix);
    let offerings = compile_checked(&body, as_of, true).ok()?;
    let cache = PersistedModelsDevCache {
        schema_version: CACHE_SCHEMA_VERSION,
        fetched_at: meta.fetched_at_unix,
        source_fingerprint: base_url_fingerprint(&meta.source_url),
        source_label: meta.source_url,
        etag: meta.etag,
        updated_at: meta.updated_at_unix,
        body,
    };
    Some(BuiltinCatalog {
        as_of,
        cache,
        offerings,
    })
}

fn decompress_builtin_catalog(bytes: &[u8], expected_len: Option<usize>) -> Option<String> {
    use std::io::Read as _;

    let mut expanded = Vec::new();
    liblzma::read::XzDecoder::new(bytes)
        .take(MAX_CATALOG_BYTES as u64 + 1)
        .read_to_end(&mut expanded)
        .ok()?;
    if expanded.len() > MAX_CATALOG_BYTES {
        return None;
    }
    if expected_len.is_some_and(|expected| expected != expanded.len()) {
        return None;
    }
    String::from_utf8(expanded).ok()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelsDevRefreshReport {
    pub offering_count: usize,
    pub source: String,
    pub changed: bool,
}

/// Why a model-list refresh did not publish new rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelsDevRefreshError {
    Disabled,
    Network(String),
    HttpStatus(u16),
    InvalidResponse(String),
    EmptyCatalog,
    Io(String),
}

impl ModelsDevRefreshError {
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::Disabled => "fetch_disabled",
            Self::Network(_) => "network",
            Self::HttpStatus(_) => "http_status",
            Self::InvalidResponse(_) => "invalid_response",
            Self::EmptyCatalog => "empty_catalog",
            Self::Io(_) => "cache_io",
        }
    }
}

impl std::fmt::Display for ModelsDevRefreshError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Disabled => write!(f, "model list fetch disabled"),
            Self::Network(msg) => write!(f, "network: {msg}"),
            Self::HttpStatus(code) => write!(f, "HTTP {code}"),
            Self::InvalidResponse(msg) => write!(f, "invalid response: {msg}"),
            Self::EmptyCatalog => write!(f, "empty catalog"),
            Self::Io(msg) => write!(f, "io: {msg}"),
        }
    }
}

/// Current quiet status (for UI / slash-command feedback).
#[must_use]
pub fn status() -> ModelsDevStatus {
    status_at(now_unix())
}

fn status_at(now: u64) -> ModelsDevStatus {
    let mut current = STATUS.read().map(|guard| guard.clone()).unwrap_or_default();
    if current.freshness == ModelsDevFreshness::Live
        && published()
            .filter(|list| list.source_label == current.source_label)
            .map(|list| list.as_of)
            .or(current.fetched_at)
            .is_none_or(|timestamp| !within_ttl(timestamp, now))
    {
        current.freshness = ModelsDevFreshness::Stale;
    }
    let bundled_at = if current.freshness == ModelsDevFreshness::Bundled {
        published()
            .filter(|list| list.source_label == current.source_label)
            .map(|list| list.as_of)
            .or(current.fetched_at)
            .or_else(codewhale_config::catalog::reviewed::bundled_source_fetched_at)
    } else {
        codewhale_config::catalog::reviewed::bundled_source_fetched_at()
    };
    honor_bundled_staleness(
        current,
        bundled_at.is_none_or(|fetched_at| !within_ttl(fetched_at, now)),
    )
}

/// A Bundled-only report whose snapshot is itself past TTL reports `Stale`:
/// rows stay visible for offline use, but never as a current catalog (#A2).
fn honor_bundled_staleness(mut status: ModelsDevStatus, bundled_stale: bool) -> ModelsDevStatus {
    if status.freshness == ModelsDevFreshness::Bundled && bundled_stale {
        status.freshness = ModelsDevFreshness::Stale;
    }
    status
}

fn set_status(next: ModelsDevStatus) {
    if let Ok(mut guard) = STATUS.write() {
        *guard = next;
    }
}

#[cfg(test)]
pub(crate) fn reset_status_for_test() {
    set_status(ModelsDevStatus::default());
}

fn env_truthy(name: &str) -> bool {
    std::env::var(name)
        .map(|v| {
            matches!(
                v.trim().to_ascii_lowercase().as_str(),
                "1" | "true" | "yes" | "on"
            )
        })
        .unwrap_or(false)
}

fn override_path() -> Option<PathBuf> {
    let raw = std::env::var(ENV_MODELS_DEV_PATH).ok()?;
    let trimmed = raw.trim();
    (!trimmed.is_empty()).then(|| PathBuf::from(trimmed))
}

#[must_use]
pub fn resolve_catalog_url() -> String {
    override_url().unwrap_or_else(|| CODEWHALE_MODELS_CATALOG_URL.to_string())
}

fn override_url() -> Option<String> {
    let raw = std::env::var(ENV_MODELS_DEV_URL).ok()?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        None
    } else if trimmed.ends_with(".json") {
        Some(trimmed.to_string())
    } else {
        Some(format!("{}/catalog.json", trimmed.trim_end_matches('/')))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ListSource {
    label: String,
    cache_file: &'static str,
}

impl ListSource {
    fn new(label: impl Into<String>, cache_file: &'static str) -> Self {
        Self {
            label: label.into(),
            cache_file,
        }
    }

    fn fingerprint(&self) -> String {
        base_url_fingerprint(&self.label)
    }
}

#[cfg(test)]
static TEST_DEFAULT_SOURCES: RwLock<Option<[String; 2]>> = RwLock::new(None);

fn default_source_urls() -> [String; 2] {
    #[cfg(test)]
    {
        let urls = TEST_DEFAULT_SOURCES
            .read()
            .ok()
            .and_then(|urls| urls.clone());
        if let Some(urls) = urls {
            return urls;
        }
    }
    [
        CODEWHALE_MODELS_CATALOG_URL.to_string(),
        MODELS_DEV_CATALOG_URL.to_string(),
    ]
}

fn catalog_sources() -> Vec<ListSource> {
    if let Some(path) = override_path() {
        return vec![ListSource::new(
            format!("file:{}", path.display()),
            CACHE_FILE,
        )];
    }
    if let Some(url) = override_url() {
        return vec![ListSource::new(url, CACHE_FILE)];
    }
    let [site, models_dev] = default_source_urls();
    vec![
        ListSource::new(site, SITE_CACHE_FILE),
        ListSource::new(models_dev, CACHE_FILE),
    ]
}

fn source_name(label: &str) -> String {
    url::Url::parse(label)
        .ok()
        .and_then(|url| url.host_str().map(str::to_string))
        .unwrap_or_else(|| label.trim_start_matches("file:").to_string())
}

struct SavedLists {
    lists: Vec<Option<PersistedModelsDevCache>>,
    foreign: bool,
}

fn load_saved_lists(sources: &[ListSource], cache: Option<&Path>) -> SavedLists {
    let mut foreign = false;
    let lists = sources
        .iter()
        .map(|source| {
            let list = load_cache_file(&cache?.with_file_name(source.cache_file))?;
            if list.source_label == source.label && list.source_fingerprint == source.fingerprint()
            {
                return Some(list);
            }
            foreign = true;
            None
        })
        .collect();
    SavedLists { lists, foreign }
}

async fn saved_headers(sources: &[ListSource]) -> Vec<PersistedModelsDevCacheV2> {
    let Some(cache) = cache_path() else {
        return Vec::new();
    };
    let owned = sources.to_vec();
    tokio::task::spawn_blocking(move || {
        owned
            .iter()
            .filter_map(|source| {
                let file = std::fs::File::open(cache.with_file_name(source.cache_file)).ok()?;
                load_cache_header(file).filter(|header| {
                    header.source_label == source.label
                        && header.source_fingerprint == source.fingerprint()
                })
            })
            .collect()
    })
    .await
    .unwrap_or_default()
}

async fn saved_lists(sources: &[ListSource]) -> Vec<Option<PersistedModelsDevCache>> {
    let cache = cache_path();
    let owned = sources.to_vec();
    tokio::task::spawn_blocking(move || load_saved_lists(&owned, cache.as_deref()).lists)
        .await
        .unwrap_or_else(|_| sources.iter().map(|_| None).collect())
}

/// Seed ProviderLake from the saved lists before any picker read.
///
/// For the default public sources, a missing, corrupt, or older saved list
/// falls back to the compressed public catalog compiled into this binary; a
/// saved list at least as new as that copy wins. Overrides still use only their
/// own saved list. Stale caches and the built-in copy publish with stale
/// freshness once past the TTL so offline startups keep the last-known rows.
pub fn maybe_load_persisted_cache() {
    let sources = catalog_sources();
    let saved = load_saved_lists(&sources, cache_path().as_deref());
    let mut saved_lists: Vec<PersistedModelsDevCache> = saved.lists.into_iter().flatten().collect();
    if let Some(meta) = builtin_selection_meta(&sources) {
        let now = now_unix();
        let builtin_as_of = meta.updated_at_unix.unwrap_or(meta.fetched_at_unix);
        let (fresh_saved, older_saved): (Vec<_>, Vec<_>) = saved_lists
            .into_iter()
            .partition(|list| list.as_of(now) >= builtin_as_of);
        if !fresh_saved.is_empty()
            && publish_newest(
                fresh_saved.into_iter().map(CheckedList::from).collect(),
                &sources,
                ModelsDevProvenance::Cache,
            )
            .is_ok()
        {
            return;
        }
        if let Some(builtin) = builtin_catalog()
            && publish_builtin(builtin).is_ok()
        {
            return;
        }
        saved_lists = older_saved;
    }
    let lists: Vec<CheckedList> = saved_lists.into_iter().map(CheckedList::from).collect();
    if lists.is_empty() {
        // A cache belongs to its source. Another mirror or override cannot
        // supply fallback facts for this selection.
        if saved.foreign {
            mark_failed(ModelsDevRefreshError::InvalidResponse(
                "cached catalog belongs to a different source".into(),
            ));
        }
        return;
    }
    if let Err(err) = publish_newest(lists, &sources, ModelsDevProvenance::Cache) {
        tracing::debug!(
            target: "models_dev_live",
            error = %err,
            "persisted model list failed to publish; keeping bundled"
        );
    }
}

/// Check for a newer list: always when `force_network`, else only when no
/// process on this computer has checked for a while.
///
/// On success, publishes to ProviderLake and updates the disk cache. On
/// failure, keeps any prior live/bundled rows and records a quiet Failed
/// status. A cache write that fails after a successful publish keeps the fresh
/// rows and reports only the persistence error.
pub async fn refresh(force_network: bool) -> Result<usize, ModelsDevRefreshError> {
    refresh_report(force_network)
        .await
        .map(|report| report.offering_count)
}

pub async fn refresh_report(
    force_network: bool,
) -> Result<ModelsDevRefreshReport, ModelsDevRefreshError> {
    check((!force_network).then_some(PICKER_SPACING)).await
}

pub async fn refresh_if_enabled(
    force_network: bool,
    auto_refresh: bool,
) -> Result<usize, ModelsDevRefreshError> {
    if !force_network && !env_truthy(ENV_DISABLE_FETCH) && background_fetch_disabled(auto_refresh) {
        return Ok(status().offering_count);
    }
    refresh(force_network).await
}

async fn check(
    spacing: Option<CheckSpacing>,
) -> Result<ModelsDevRefreshReport, ModelsDevRefreshError> {
    let mut attempt = REFRESH_ATTEMPT.lock().await;
    if let Some(path) = override_path() {
        return refresh_from_path(&path).await;
    }
    if env_truthy(ENV_DISABLE_FETCH) {
        mark_failed(ModelsDevRefreshError::Disabled);
        return Err(ModelsDevRefreshError::Disabled);
    }

    let sources = catalog_sources();
    let scope = sources[0].fingerprint();
    let turn = CheckTurn::begin().await;
    if let Some(spacing) = spacing {
        let last = turn
            .last
            .iter()
            .chain(attempt.as_ref().map(|attempt| &attempt.record))
            .filter(|record| record.scope == scope)
            .max_by_key(|record| record.checked_at)
            .filter(|record| record.is_recent(spacing, now_unix()));
        if turn.busy || last.is_some() {
            let confirmed = last.is_some_and(|last| last.ok);
            let has_list = show_newer_saved_list(&sources, confirmed).await;
            if let Some(last) = last.filter(|last| !last.ok)
                && let Some(error) = attempt
                    .as_ref()
                    .filter(|attempt| attempt.record == *last)
                    .and_then(|attempt| attempt.error.clone())
            {
                return Err(error);
            }
            if turn.busy || has_list || !confirmed {
                return Ok(current_report(false));
            }
        }
    }

    let result = check_sources(&sources).await;
    let record = CheckRecord {
        checked_at: now_unix(),
        ok: result.is_ok(),
        scope,
    };
    turn.finish(&record).await;
    *attempt = Some(RefreshAttempt {
        record,
        error: result.as_ref().err().cloned(),
    });
    result
}

#[derive(Default)]
struct CheckTurn {
    file: Option<std::fs::File>,
    busy: bool,
    last: Option<CheckRecord>,
}

impl CheckTurn {
    async fn begin() -> Self {
        let Some(path) = cache_path().map(|path| path.with_file_name(CHECK_FILE)) else {
            return Self::default();
        };
        tokio::task::spawn_blocking(move || {
            use std::io::Read as _;

            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let Ok(mut file) = crate::session_manager::open_private_lock_file(&path) else {
                return Self::default();
            };
            if let Err(err) = codewhale_util::lock::try_lock_exclusive(&file) {
                return Self {
                    busy: codewhale_util::lock::is_contention(&err),
                    ..Self::default()
                };
            }
            let mut text = String::new();
            let last = (&mut file)
                .take(codewhale_util::lock::OWNER_LOCK_HOLDER_MAX_BYTES)
                .read_to_string(&mut text)
                .ok()
                .and_then(|_| CheckRecord::parse(&text));
            Self {
                file: Some(file),
                busy: false,
                last,
            }
        })
        .await
        .unwrap_or_default()
    }

    async fn finish(self, record: &CheckRecord) {
        let Some(mut file) = self.file else {
            return;
        };
        let text = record.render();
        let _ = tokio::task::spawn_blocking(move || {
            use std::io::{Seek as _, Write as _};

            file.rewind()?;
            file.write_all(text.as_bytes())?;
            file.set_len(text.len() as u64)
        })
        .await;
    }
}

struct CheckedList {
    list: PersistedModelsDevCache,
    offerings: Option<Vec<CatalogOffering>>,
    save_error: Option<ModelsDevRefreshError>,
}

impl From<PersistedModelsDevCache> for CheckedList {
    fn from(list: PersistedModelsDevCache) -> Self {
        Self {
            list,
            offerings: None,
            save_error: None,
        }
    }
}

async fn check_sources(
    sources: &[ListSource],
) -> Result<ModelsDevRefreshReport, ModelsDevRefreshError> {
    let saved = saved_lists(sources).await;
    let mut lists = Vec::with_capacity(sources.len());
    let mut error = None;
    let mut reached = false;
    let mut fresh = false;
    let mut keep_saved = false;
    for (index, (source, saved)) in sources.iter().zip(saved).enumerate() {
        if fresh || keep_saved {
            lists.extend(saved.map(CheckedList::from));
            continue;
        }
        let now = now_unix();
        match check_source(source, saved.clone()).await {
            Ok(checked) => {
                reached = true;
                fresh = within_ttl(checked.list.as_of(now), now);
                lists.push(checked);
            }
            Err(err) => {
                tracing::debug!(
                    target: "models_dev_live",
                    source = %source.label,
                    error = %err,
                    "model list source did not answer"
                );
                keep_saved = index + 1 < sources.len()
                    && saved.as_ref().is_some_and(|list| {
                        now.saturating_sub(list.as_of(now)) <= SITE_LIST_GRACE_SECS && list.usable()
                    });
                error.get_or_insert(err);
                lists.extend(saved.map(CheckedList::from));
            }
        }
    }

    if !reached {
        let err = error.unwrap_or(ModelsDevRefreshError::EmptyCatalog);
        show_newer_saved_list(sources, false).await;
        if keep_saved {
            note_error(&err);
        } else {
            mark_failed(err.clone());
        }
        return Err(err);
    }
    let save_error = lists.iter_mut().find_map(|list| list.save_error.take());
    let changed = publish_newest(lists, sources, ModelsDevProvenance::Live)?;
    if !fresh {
        let err = error.unwrap_or_else(|| {
            ModelsDevRefreshError::InvalidResponse("model list is stale".into())
        });
        note_error(&err);
        return Err(err);
    }
    if let Some(err) = save_error {
        note_error(&err);
        return Err(err);
    }
    Ok(current_report(changed))
}

async fn check_source(
    source: &ListSource,
    mut saved: Option<PersistedModelsDevCache>,
) -> Result<CheckedList, ModelsDevRefreshError> {
    loop {
        let etag = saved.as_ref().and_then(|list| list.etag.clone());
        match fetch_catalog(source, etag.as_deref()).await? {
            FetchedCatalog::NotModified { updated_at } => {
                let Some(mut list) = saved.take() else {
                    return Err(ModelsDevRefreshError::HttpStatus(304));
                };
                let now = now_unix();
                let updated_at = updated_at.max(list.updated_at);
                let save = updated_at != list.updated_at
                    || now.abs_diff(list.fetched_at) > DEFAULT_MODELS_DEV_TTL_SECS / 2;
                list.updated_at = updated_at;
                list.fetched_at = now;
                let offerings = if list.is_shown() {
                    None
                } else {
                    match compile(&list.body, list.as_of(now), &list.source_label) {
                        Ok(offerings) => Some(offerings),
                        Err(_) => continue,
                    }
                };
                return Ok(if save {
                    save_list(source, list, offerings).await
                } else {
                    CheckedList {
                        list,
                        offerings,
                        save_error: None,
                    }
                });
            }
            FetchedCatalog::Body {
                body,
                etag,
                updated_at,
            } => return accept_body(source, saved, body, etag, updated_at).await,
        }
    }
}

async fn accept_body(
    source: &ListSource,
    saved: Option<PersistedModelsDevCache>,
    body: String,
    etag: Option<String>,
    updated_at: Option<u64>,
) -> Result<CheckedList, ModelsDevRefreshError> {
    let fetched_at = now_unix();
    let as_of = list_as_of(updated_at, fetched_at, fetched_at);
    let offerings = compile(&body, as_of, &source.label)?;
    if let Some(saved) = saved
        && let (Some(received), Some(held)) = (updated_at, saved.updated_at)
        && received < held
        && saved.usable()
    {
        return Ok(saved.into());
    }
    let list = PersistedModelsDevCache {
        schema_version: CACHE_SCHEMA_VERSION,
        fetched_at,
        source_fingerprint: source.fingerprint(),
        source_label: source.label.clone(),
        etag,
        updated_at,
        body,
    };
    Ok(save_list(source, list, Some(offerings)).await)
}

async fn save_list(
    source: &ListSource,
    list: PersistedModelsDevCache,
    offerings: Option<Vec<CatalogOffering>>,
) -> CheckedList {
    let Some(path) = cache_path().map(|path| path.with_file_name(source.cache_file)) else {
        return CheckedList {
            list,
            offerings,
            save_error: None,
        };
    };
    let list = Arc::new(list);
    let saved = Arc::clone(&list);
    let save_error = match tokio::task::spawn_blocking(move || save_cache_file(&path, &saved)).await
    {
        Ok(result) => result.err(),
        Err(error) => Some(ModelsDevRefreshError::Io(error.to_string())),
    };
    CheckedList {
        list: Arc::unwrap_or_clone(list),
        offerings,
        save_error,
    }
}

async fn show_newer_saved_list(sources: &[ListSource], confirmed: bool) -> bool {
    let now = now_unix();
    let shown = published_from(sources);
    let recovered = confirmed && status().freshness == ModelsDevFreshness::Failed;
    if let Some(shown) = shown.as_ref().filter(|_| !recovered) {
        let held = standing(sources, &shown.source_label, shown.as_of, now);
        let best = saved_headers(sources)
            .await
            .into_iter()
            .map(|header| {
                let as_of = list_as_of(header.updated_at, header.fetched_at, now);
                (
                    standing(sources, &header.source_label, as_of, now),
                    header.etag,
                )
            })
            .max_by_key(|(standing, _)| *standing);
        if best.is_none_or(|(standing, etag)| {
            standing < held || (standing == held && etag == shown.etag)
        }) {
            return true;
        }
    }
    let lists: Vec<CheckedList> = saved_lists(sources)
        .await
        .into_iter()
        .flatten()
        .map(Into::into)
        .collect();
    if lists.is_empty() {
        return shown.is_some();
    }
    publish_newest(lists, sources, ModelsDevProvenance::Cache).is_ok()
}

fn current_report(changed: bool) -> ModelsDevRefreshReport {
    let current = status();
    ModelsDevRefreshReport {
        offering_count: current.offering_count,
        source: source_name(&current.source_label),
        changed,
    }
}

/// Whether a payload fetched at `fetched_at` is still inside the TTL at
/// `now`. A timestamp beyond the tolerated clock skew is never fresh: a
/// saturating age would read it as zero and suppress refresh until the clock
/// caught up.
fn within_ttl(fetched_at: u64, now: u64) -> bool {
    if fetched_at > now.saturating_add(MAX_CACHE_CLOCK_SKEW_SECS) {
        return false;
    }
    now.saturating_sub(fetched_at) < DEFAULT_MODELS_DEV_TTL_SECS
}

const CI_ENV_VARS: &[&str] = &[
    "CI",
    "CONTINUOUS_INTEGRATION",
    "GITHUB_ACTIONS",
    "GITLAB_CI",
    "BUILDKITE",
    "CIRCLECI",
    "JENKINS_URL",
    "TRAVIS",
    "TF_BUILD",
    "TEAMCITY_VERSION",
    "CODEBUILD_BUILD_ID",
];

fn is_ci_env() -> bool {
    CI_ENV_VARS.iter().any(|name| {
        std::env::var(name).is_ok_and(|raw| {
            let trimmed = raw.trim();
            !trimmed.is_empty()
                && !matches!(
                    trimmed.to_ascii_lowercase().as_str(),
                    "0" | "false" | "no" | "off"
                )
        })
    })
}

pub fn background_fetch_disabled(auto_refresh: bool) -> bool {
    override_path().is_none() && automatic_checks_off(auto_refresh)
}

pub fn automatic_checks_off(auto_refresh: bool) -> bool {
    !auto_refresh
        || env_truthy(ENV_DISABLE_FETCH)
        || is_ci_env()
        || codewhale_config::do_not_track()
}

fn jitter(limit: u64) -> u64 {
    (uuid::Uuid::new_v4().as_u128() % u128::from(limit.max(1))) as u64
}

pub fn spawn_background_refresh() {
    spawn_background_refresh_if_enabled(true);
}

struct BackgroundWorker {
    sources: Vec<ListSource>,
    task: tokio::task::JoinHandle<()>,
}

static BACKGROUND_WORKER: Mutex<Option<BackgroundWorker>> = Mutex::new(None);

pub fn spawn_background_refresh_if_enabled(auto_refresh: bool) {
    let mut worker = BACKGROUND_WORKER
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    let enabled = auto_refresh && !background_fetch_disabled(auto_refresh);
    let sources = catalog_sources();
    if enabled
        && worker
            .as_ref()
            .is_some_and(|running| running.sources == sources && !running.task.is_finished())
    {
        return;
    }
    if let Some(previous) = worker.take() {
        previous.task.abort();
    }
    if !enabled {
        if !auto_refresh && override_path().is_some() {
            spawn_picker_refresh(false);
        }
        return;
    }
    let Ok(handle) = tokio::runtime::Handle::try_current() else {
        return;
    };
    let task = handle.spawn(async move {
        let later = CheckSpacing {
            after_success: STARTUP_SPACING.after_success + jitter(10 * 60),
            after_failure: STARTUP_SPACING.after_failure + jitter(5 * 60),
        };
        let mut spacing = STARTUP_SPACING;
        while !background_fetch_disabled(true) {
            log_check(&check(Some(spacing)).await);
            spacing = later;
            tokio::time::sleep(Duration::from_secs(BACKGROUND_WAKE_SECS + jitter(60))).await;
        }
    });
    *worker = Some(BackgroundWorker { sources, task });
}

pub fn spawn_picker_refresh(auto_refresh: bool) {
    if background_fetch_disabled(auto_refresh) {
        return;
    }
    if let Ok(handle) = tokio::runtime::Handle::try_current() {
        handle.spawn(async { log_check(&check(Some(PICKER_SPACING)).await) });
    }
}

fn log_check(result: &Result<ModelsDevRefreshReport, ModelsDevRefreshError>) {
    match result {
        Ok(report) => tracing::debug!(
            target: "models_dev_live",
            offering_count = report.offering_count,
            source = %report.source,
            changed = report.changed,
            "model list checked"
        ),
        Err(err) => tracing::debug!(
            target: "models_dev_live",
            error = %err,
            "model list check skipped"
        ),
    }
}

async fn refresh_from_path(path: &Path) -> Result<ModelsDevRefreshReport, ModelsDevRefreshError> {
    let source = ListSource::new(format!("file:{}", path.display()), CACHE_FILE);
    let body = read_catalog_file(path)
        .await
        .inspect_err(|err| mark_failed(err.clone()))?;
    let list = PersistedModelsDevCache {
        schema_version: CACHE_SCHEMA_VERSION,
        fetched_at: now_unix(),
        source_fingerprint: source.fingerprint(),
        source_label: source.label.clone(),
        etag: None,
        updated_at: None,
        body,
    };
    let already_shown = list.is_shown();
    let changed = publish(&list, None, ModelsDevProvenance::File)
        .inspect_err(|err| mark_failed(err.clone()))?;
    if !already_shown && let Some(err) = save_list(&source, list, None).await.save_error {
        note_error(&err);
        return Err(err);
    }
    Ok(current_report(changed))
}

enum FetchedCatalog {
    NotModified {
        updated_at: Option<u64>,
    },
    Body {
        body: String,
        etag: Option<String>,
        updated_at: Option<u64>,
    },
}

async fn fetch_catalog(
    source: &ListSource,
    etag: Option<&str>,
) -> Result<FetchedCatalog, ModelsDevRefreshError> {
    use reqwest::header::{ACCEPT_ENCODING, CONTENT_ENCODING, ETAG, IF_NONE_MATCH};

    let client = crate::platform_client_builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(FETCH_TIMEOUT)
        .connect_timeout(Duration::from_secs(10))
        .user_agent(USER_AGENT)
        .build()
        .map_err(|err| ModelsDevRefreshError::Network(err.to_string()))?;

    let mut request = client.get(&source.label).header(ACCEPT_ENCODING, "gzip");
    if let Some(etag) = etag {
        request = request.header(IF_NONE_MATCH, etag);
    }
    let response = request
        .send()
        .await
        .map_err(|err| ModelsDevRefreshError::Network(err.to_string()))?;

    let header = |name: &str| {
        response
            .headers()
            .get(name)
            .and_then(|value| value.to_str().ok())
            .map(str::trim)
            .filter(|value| !value.is_empty() && value.len() <= 256)
            .map(str::to_string)
    };
    let updated_at = header(UPDATED_HEADER)
        .and_then(|value| codewhale_config::cloud_facts::verify::parse_rfc3339_utc(&value))
        .filter(|updated_at| *updated_at <= now_unix().saturating_add(MAX_CACHE_CLOCK_SKEW_SECS));
    let status = response.status();
    if status == reqwest::StatusCode::NOT_MODIFIED && etag.is_some() {
        return Ok(FetchedCatalog::NotModified { updated_at });
    }
    if !status.is_success() {
        return Err(ModelsDevRefreshError::HttpStatus(status.as_u16()));
    }

    if (source.cache_file == SITE_CACHE_FILE || source.label == CODEWHALE_MODELS_CATALOG_URL)
        && updated_at.is_none()
    {
        return Err(ModelsDevRefreshError::InvalidResponse(
            "missing or invalid website refresh time".into(),
        ));
    }
    let etag = header(ETAG.as_str());
    let gzip = header(CONTENT_ENCODING.as_str())
        .is_some_and(|encoding| encoding.eq_ignore_ascii_case("gzip"));
    let mut bytes = read_catalog_response(response, MAX_CATALOG_BYTES).await?;
    if gzip {
        bytes = gunzip_catalog(&bytes, MAX_CATALOG_BYTES)?;
    }
    let body = String::from_utf8(bytes)
        .map_err(|_| ModelsDevRefreshError::InvalidResponse("catalog is not UTF-8".into()))?;
    Ok(FetchedCatalog::Body {
        body,
        etag,
        updated_at,
    })
}

fn oversized_catalog(limit: usize) -> ModelsDevRefreshError {
    ModelsDevRefreshError::InvalidResponse(format!("catalog exceeds {limit} bytes"))
}

/// Read a catalog response body without ever holding more than `limit` bytes.
async fn read_catalog_response(
    mut response: reqwest::Response,
    limit: usize,
) -> Result<Vec<u8>, ModelsDevRefreshError> {
    if response
        .content_length()
        .is_some_and(|length| length > limit as u64)
    {
        return Err(oversized_catalog(limit));
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|err| ModelsDevRefreshError::Network(err.to_string()))?
    {
        if bytes.len().saturating_add(chunk.len()) > limit {
            return Err(oversized_catalog(limit));
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

fn gunzip_catalog(bytes: &[u8], limit: usize) -> Result<Vec<u8>, ModelsDevRefreshError> {
    use std::io::Read as _;

    let mut expanded = Vec::new();
    flate2::read::GzDecoder::new(bytes)
        .take(limit as u64 + 1)
        .read_to_end(&mut expanded)
        .map_err(|err| ModelsDevRefreshError::InvalidResponse(err.to_string()))?;
    if expanded.len() > limit {
        return Err(oversized_catalog(limit));
    }
    Ok(expanded)
}

/// Read an override catalog file, refusing one larger than the catalog limit.
async fn read_catalog_file(path: &Path) -> Result<String, ModelsDevRefreshError> {
    use tokio::io::AsyncReadExt as _;

    let file = tokio::fs::File::open(path)
        .await
        .map_err(|err| ModelsDevRefreshError::Io(err.to_string()))?;
    let mut bytes = Vec::new();
    file.take(MAX_CATALOG_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .await
        .map_err(|err| ModelsDevRefreshError::Io(err.to_string()))?;
    if bytes.len() > MAX_CATALOG_BYTES {
        return Err(oversized_catalog(MAX_CATALOG_BYTES));
    }
    String::from_utf8(bytes)
        .map_err(|_| ModelsDevRefreshError::InvalidResponse("catalog is not UTF-8".into()))
}

fn check_public_catalog(catalog: &ModelsDevCatalog) -> Result<(), ModelsDevRefreshError> {
    let mut providers = 0;
    let mut offerings = 0;
    for (key, provider) in &catalog.providers {
        if key.trim().is_empty() || key != &provider.id {
            continue;
        }
        let count = provider
            .models
            .iter()
            .filter(|(id, model)| {
                !id.trim().is_empty() && id.as_str() == model.id && model.supports_text_chat()
            })
            .count();
        if count > 0 {
            providers += 1;
            offerings += count;
        }
    }
    let models = catalog
        .models
        .iter()
        .filter(|(id, model)| !id.trim().is_empty() && id.as_str() == model.id)
        .count();
    if providers < MIN_PUBLIC_PROVIDERS
        || offerings < MIN_PUBLIC_OFFERINGS
        || models < MIN_PUBLIC_MODELS
    {
        return Err(ModelsDevRefreshError::InvalidResponse(format!(
            "incomplete public catalog ({providers} providers, {offerings} text offerings, {models} base models)"
        )));
    }
    Ok(())
}

fn compile(
    body: &str,
    as_of: u64,
    source: &str,
) -> Result<Vec<CatalogOffering>, ModelsDevRefreshError> {
    compile_checked(
        body,
        as_of,
        matches!(
            source,
            CODEWHALE_MODELS_CATALOG_URL | MODELS_DEV_CATALOG_URL
        ),
    )
}

fn compile_checked(
    body: &str,
    as_of: u64,
    validate_public: bool,
) -> Result<Vec<CatalogOffering>, ModelsDevRefreshError> {
    let catalog = ModelsDevCatalog::parse_json(body)
        .map_err(|err| ModelsDevRefreshError::InvalidResponse(err.to_string()))?;
    if validate_public {
        check_public_catalog(&catalog)?;
    }
    // The source fingerprint scopes the *disk cache*, not the rows: a
    // models.dev row describes a model, not an endpoint (`ModelsDevLive`).
    let mut offerings = live_offerings_from_models_dev(&catalog, as_of);
    for row in &mut offerings {
        row.default_for_provider = false;
        row.provider_api = None;
        if let Some(transport) = &mut row.transport {
            transport.api = None;
            transport.headers = None;
            transport.body = None;
            transport.shape = None;
        }
    }
    if offerings.is_empty() {
        return Err(ModelsDevRefreshError::EmptyCatalog);
    }
    Ok(offerings)
}

fn publish_builtin(builtin: &BuiltinCatalog) -> Result<bool, ModelsDevRefreshError> {
    let offerings = (!builtin.cache.is_shown()).then(|| builtin.offerings.clone());
    publish(&builtin.cache, offerings, ModelsDevProvenance::Bundled)
}

fn publish_newest(
    mut lists: Vec<CheckedList>,
    sources: &[ListSource],
    provenance: ModelsDevProvenance,
) -> Result<bool, ModelsDevRefreshError> {
    let now = now_unix();
    let rank = |list: &PersistedModelsDevCache| {
        standing(sources, &list.source_label, list.as_of(now), now)
    };
    if let Some(shown) = published_from(sources).filter(|shown| !shown.builtin) {
        let held = standing(sources, &shown.source_label, shown.as_of, now);
        lists.retain(|checked| rank(&checked.list) >= held || checked.list.is_shown());
        if lists.is_empty() {
            return Ok(false);
        }
    }
    lists.sort_by_key(|checked| std::cmp::Reverse(rank(&checked.list)));
    let mut error = ModelsDevRefreshError::EmptyCatalog;
    for checked in lists {
        match publish(&checked.list, checked.offerings, provenance) {
            Ok(changed) => return Ok(changed),
            Err(err) => error = err,
        }
    }
    mark_failed(error.clone());
    Err(error)
}

fn publish(
    list: &PersistedModelsDevCache,
    offerings: Option<Vec<CatalogOffering>>,
    provenance: ModelsDevProvenance,
) -> Result<bool, ModelsDevRefreshError> {
    let now = now_unix();
    let as_of = list.as_of(now);
    let shown = published();
    let same_list = list.is_shown();
    let rows_current = same_list
        && shown.as_ref().is_some_and(|shown| {
            as_of >= shown.rows_as_of
                && as_of - shown.rows_as_of <= DEFAULT_MODELS_DEV_TTL_SECS / 2
                && within_ttl(shown.rows_as_of, now) == within_ttl(as_of, now)
        });
    let offering_count = if rows_current {
        status().offering_count
    } else {
        let offerings = match offerings {
            Some(offerings) => offerings,
            None => compile(&list.body, as_of, &list.source_label)?,
        };
        let count = offerings.len();
        crate::provider_lake::set_live_snapshot(
            CatalogSnapshot { offerings },
            crate::provider_lake::LiveSource::ModelsDev,
        );
        count
    };
    if let Ok(mut guard) = PUBLISHED.write() {
        *guard = Some(PublishedList {
            source_label: list.source_label.clone(),
            digest: body_digest(&list.body),
            etag: list.etag.clone(),
            rows_as_of: match shown.filter(|_| rows_current) {
                Some(shown) => shown.rows_as_of,
                None => as_of,
            },
            as_of,
            builtin: provenance == ModelsDevProvenance::Bundled,
        });
    }
    let freshness = if within_ttl(as_of, now) {
        if provenance == ModelsDevProvenance::Bundled {
            ModelsDevFreshness::Bundled
        } else {
            ModelsDevFreshness::Live
        }
    } else {
        ModelsDevFreshness::Stale
    };
    set_status(ModelsDevStatus {
        freshness,
        provenance,
        offering_count,
        fetched_at: Some(list.fetched_at),
        source_label: list.source_label.clone(),
        last_error: None,
    });
    Ok(!same_list)
}

fn note_error(err: &ModelsDevRefreshError) {
    let mut next = status();
    next.last_error = Some(err.to_string());
    set_status(next);
}

fn mark_failed(err: ModelsDevRefreshError) {
    let mut next = status();
    // Keep prior offering_count / fetched_at so UI can still show the last
    // rows, but mark the last refresh outcome distinctly from TTL staleness.
    next.freshness = ModelsDevFreshness::Failed;
    next.last_error = Some(err.to_string());
    set_status(next);
}

fn load_cache_header(file: std::fs::File) -> Option<PersistedModelsDevCacheV2> {
    use std::io::{BufRead as _, Read as _};

    let mut line = Vec::new();
    std::io::BufReader::new(file)
        .take(MAX_CACHE_HEADER_BYTES)
        .read_until(b'\n', &mut line)
        .ok()?;
    serde_json::from_slice::<PersistedModelsDevCacheV2>(&line)
        .ok()
        .filter(|header| header.schema_version == CACHE_SCHEMA_VERSION_V2)
}

/// Load one source's on-disk cache.
///
/// Reads v2 (single-parse: one header line + raw body) and v1 (JSON envelope
/// with an escaped body) formats. Returns metadata and the *unescaped* body
/// after validating their size.
fn load_cache_file(path: &Path) -> Option<PersistedModelsDevCache> {
    use std::io::Read as _;

    // Header line plus body; a larger file is not ours to trust or to read
    // whole, so the bundled rows stand instead.
    const MAX_CACHE_FILE_BYTES: u64 = MAX_CATALOG_BYTES as u64 + MAX_CACHE_HEADER_BYTES;
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(MAX_CACHE_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > MAX_CACHE_FILE_BYTES {
        return None;
    }
    // v2: single-line JSON header terminated by a newline, then the verbatim
    // catalog body. Only the header needs a metadata parse.
    if bytes.first() == Some(&b'{') && bytes.contains(&b'\n') {
        let split = bytes.iter().position(|b| *b == b'\n')?;
        if let Ok(header) = serde_json::from_slice::<PersistedModelsDevCacheV2>(&bytes[..split])
            && header.schema_version == CACHE_SCHEMA_VERSION_V2
            && split < MAX_CACHE_HEADER_BYTES as usize
            && (1..=MAX_CATALOG_BYTES).contains(&bytes[split + 1..].len())
        {
            let body = String::from_utf8(bytes[split + 1..].to_vec()).ok()?;
            return Some(PersistedModelsDevCache {
                schema_version: CACHE_SCHEMA_VERSION,
                fetched_at: header.fetched_at,
                source_fingerprint: header.source_fingerprint,
                source_label: header.source_label,
                etag: header.etag,
                updated_at: header.updated_at,
                body,
            });
        }
    }
    // v1 fallback: whole-file JSON envelope with the body escaped inside.
    let cache: PersistedModelsDevCache = serde_json::from_slice(&bytes).ok()?;
    if cache.schema_version != CACHE_SCHEMA_VERSION {
        return None;
    }
    if cache.body.len() > MAX_CATALOG_BYTES || cache.body.trim().is_empty() {
        return None;
    }
    Some(cache)
}

fn save_cache_file(
    path: &Path,
    cache: &PersistedModelsDevCache,
) -> Result<(), ModelsDevRefreshError> {
    // Write the single-parse format so the next boot parses the catalog once.
    let header = PersistedModelsDevCacheV2 {
        schema_version: CACHE_SCHEMA_VERSION_V2,
        fetched_at: cache.fetched_at,
        source_fingerprint: cache.source_fingerprint.clone(),
        source_label: cache.source_label.clone(),
        etag: cache.etag.clone(),
        updated_at: cache.updated_at,
    };
    let mut header_line =
        serde_json::to_vec(&header).map_err(|err| ModelsDevRefreshError::Io(err.to_string()))?;
    header_line.push(b'\n');
    let mut payload = header_line;
    payload.extend_from_slice(cache.body.as_bytes());
    atomic_write(path, &payload).map_err(|err| ModelsDevRefreshError::Io(err.to_string()))
}

/// Compile helper exposed for unit tests: body → live offerings with normalized
/// provider ids.
#[cfg(any(test, feature = "test-support"))]
pub fn offerings_from_json_for_test(
    body: &str,
) -> Result<Vec<codewhale_config::catalog::CatalogOffering>, String> {
    compile(body, 1_700_000_000, "file:test").map_err(|error| error.to_string())
}

#[cfg(test)]
mod source_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider_lake::{
        all_catalog_models_for_provider, clear_live_snapshot, lock_live_snapshot,
    };
    use crate::test_support::{EnvVarGuard, lock_test_env};
    use codewhale_config::ProviderKind;
    use codewhale_config::catalog::CatalogSource;

    const FIXTURE: &str = r#"{
      "models": {},
      "providers": {
        "togetherai": {
          "id": "togetherai",
          "models": {
            "deepseek-ai/DeepSeek-V4-Pro": {
              "id": "deepseek-ai/DeepSeek-V4-Pro",
              "name": "DeepSeek V4 Pro",
              "modalities": { "input": ["text"], "output": ["text"] },
              "limit": { "context": 128000, "output": 8192 }
            }
          }
        },
        "moonshotai": {
          "id": "moonshotai",
          "models": {
            "kimi-k2.5": {
              "id": "kimi-k2.5",
              "name": "Kimi K2.5",
              "modalities": { "input": ["text"], "output": ["text"] },
              "limit": { "context": 256000, "output": 8192 }
            }
          }
        },
        "unknown-gateway": {
          "id": "unknown-gateway",
          "models": {
            "mystery-1": {
              "id": "mystery-1",
              "modalities": { "input": ["text"], "output": ["text"] }
            }
          }
        }
      }
    }"#;

    /// An unguarded test must not resolve the developer's catalog cache.
    ///
    /// `resolve_state_dir` lives in `codewhale-config`, which is a plain
    /// dependency here and cannot see this crate's isolated test root, so this
    /// path had no equivalent of the settings confinement (#5359). A picker
    /// test then rendered against whatever models the developer last fetched.
    #[test]
    fn unguarded_cache_path_stays_inside_the_isolated_test_root() {
        let path = cache_path().expect("cache path");
        let isolated = crate::test_support::isolated_test_state_root();
        assert!(
            path.starts_with(isolated),
            "catalog cache escaped the isolated test root: {}",
            path.display()
        );
        assert_eq!(path.file_name().and_then(|n| n.to_str()), Some(CACHE_FILE));
    }

    /// A test that does seal the environment still resolves it, so the
    /// confinement above cannot silently break the guarded callers.
    #[test]
    fn guarded_cache_path_follows_the_sealed_home() {
        let _lock = lock_test_env();
        let home = tempfile::tempdir().expect("tempdir");
        let _guard = EnvVarGuard::set("CODEWHALE_HOME", home.path());

        let path = cache_path().expect("cache path");

        assert!(
            path.starts_with(home.path()),
            "sealed CODEWHALE_HOME was ignored: {}",
            path.display()
        );
    }

    #[test]
    fn our_list_leads_and_an_override_replaces_both_defaults() {
        let _lock = lock_test_env();
        let _path = EnvVarGuard::remove(ENV_MODELS_DEV_PATH);
        let _url = EnvVarGuard::remove(ENV_MODELS_DEV_URL);
        assert_eq!(
            catalog_sources(),
            [
                ListSource::new(CODEWHALE_MODELS_CATALOG_URL, SITE_CACHE_FILE),
                ListSource::new(MODELS_DEV_CATALOG_URL, CACHE_FILE),
            ]
        );
        assert_eq!(source_name(CODEWHALE_MODELS_CATALOG_URL), "codewhale.net");
        assert_eq!(resolve_catalog_url(), CODEWHALE_MODELS_CATALOG_URL);

        for (raw, label) in [
            ("https://example.test", "https://example.test/catalog.json"),
            (
                "https://example.test/api.json",
                "https://example.test/api.json",
            ),
        ] {
            let _url = EnvVarGuard::set(ENV_MODELS_DEV_URL, raw);
            assert_eq!(catalog_sources(), [ListSource::new(label, CACHE_FILE)]);
            assert_eq!(resolve_catalog_url(), label);
        }
    }

    #[test]
    fn a_check_record_survives_the_file_and_never_trusts_the_future() {
        let record = CheckRecord {
            checked_at: 2_000_000_000,
            ok: false,
            scope: base_url_fingerprint(CODEWHALE_MODELS_CATALOG_URL),
        };
        let text = record.render();
        assert!(text.len() as u64 <= codewhale_util::lock::OWNER_LOCK_HOLDER_MAX_BYTES);
        assert_eq!(CheckRecord::parse(&text), Some(record.clone()));
        assert_eq!(CheckRecord::parse("2000000000 ok"), None);
        assert!(record.is_recent(PICKER_SPACING, record.checked_at + 59));
        assert!(!record.is_recent(PICKER_SPACING, record.checked_at + 61));
        assert!(!record.is_recent(STARTUP_SPACING, record.checked_at - 24 * 60 * 60));
    }

    #[test]
    fn live_offerings_normalize_models_dev_provider_ids() {
        let rows = offerings_from_json_for_test(FIXTURE).expect("fixture");
        let providers: Vec<_> = rows.iter().map(|r| r.provider.as_str()).collect();
        assert!(providers.contains(&"together"));
        assert!(providers.contains(&"moonshot"));
        assert!(providers.contains(&"unknown-gateway"));
        assert!(!providers.contains(&"togetherai"));
        assert!(!providers.contains(&"moonshotai"));
        // Layer 10, not layer 20: a refresh of a public catalog is external
        // enrichment about a model, not a provider's answer about an endpoint,
        // so it stays correctable by the signed layer above it.
        assert!(
            rows.iter()
                .all(|r| matches!(r.source, CatalogSource::ModelsDevLive { .. }))
        );
    }

    #[test]
    fn publish_from_path_updates_provider_lake() {
        let _lock = lock_test_env();
        let _live = lock_live_snapshot();
        clear_live_snapshot();
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("catalog.json");
        std::fs::write(&path, FIXTURE).expect("write fixture");

        let _home = EnvVarGuard::set("CODEWHALE_HOME", dir.path().join("home"));
        let _disable = EnvVarGuard::set(ENV_DISABLE_FETCH, "1");
        let _path = EnvVarGuard::set(ENV_MODELS_DEV_PATH, &path);

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");
        let count = rt.block_on(refresh(true)).expect("refresh from path");
        assert!(count >= 2);

        let together = all_catalog_models_for_provider(ProviderKind::Together);
        assert!(
            together.iter().any(|m| m == "deepseek-ai/DeepSeek-V4-Pro"),
            "Together lake missing live Models.dev row: {together:?}"
        );
        let moonshot = all_catalog_models_for_provider(ProviderKind::Moonshot);
        assert!(
            moonshot.iter().any(|m| m == "kimi-k2.5"),
            "Moonshot lake missing live Models.dev row: {moonshot:?}"
        );

        let st = status();
        assert_eq!(st.freshness, ModelsDevFreshness::Live);
        assert!(st.last_error.is_none());
        assert!(st.offering_count >= 2);

        // Cache file should exist and be secret-free.
        let cache = cache_path().expect("cache path");
        assert!(cache.exists());
        let on_disk = std::fs::read_to_string(&cache).expect("read cache");
        let lowered = on_disk.to_lowercase();
        for needle in ["api_key", "authorization", "bearer", "password"] {
            assert!(
                !lowered.contains(&format!("\"{needle}\"")),
                "cache must not persist `{needle}`"
            );
        }

        clear_live_snapshot();
    }

    #[test]
    fn bundled_staleness_flips_only_bundled_reports() {
        let bundled = ModelsDevStatus::default();
        assert_eq!(bundled.freshness, ModelsDevFreshness::Bundled);
        assert_eq!(
            honor_bundled_staleness(bundled.clone(), true).freshness,
            ModelsDevFreshness::Stale
        );
        assert_eq!(
            honor_bundled_staleness(bundled, false).freshness,
            ModelsDevFreshness::Bundled
        );
        let live = ModelsDevStatus {
            freshness: ModelsDevFreshness::Live,
            ..ModelsDevStatus::default()
        };
        assert_eq!(
            honor_bundled_staleness(live, true).freshness,
            ModelsDevFreshness::Live
        );
    }

    #[test]
    fn invalid_json_keeps_bundled_and_marks_failed() {
        let _lock = lock_test_env();
        let _live = lock_live_snapshot();
        clear_live_snapshot();
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("bad.json");
        std::fs::write(&path, "{not-json").expect("write");

        let _home = EnvVarGuard::set("CODEWHALE_HOME", dir.path().join("home"));
        let _path = EnvVarGuard::set(ENV_MODELS_DEV_PATH, &path);

        let before = all_catalog_models_for_provider(ProviderKind::Together);
        assert!(!before.is_empty(), "bundled Together rows required");

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");
        let err = rt.block_on(refresh(true)).expect_err("bad json");
        assert!(matches!(err, ModelsDevRefreshError::InvalidResponse(_)));

        let after = all_catalog_models_for_provider(ProviderKind::Together);
        assert_eq!(after, before, "bundled rows must survive parse failure");
        let st = status();
        assert_eq!(st.freshness, ModelsDevFreshness::Failed);
        assert!(st.last_error.is_some());
        clear_live_snapshot();
    }

    #[test]
    fn stale_disk_cache_still_publishes() {
        let _lock = lock_test_env();
        let _live = lock_live_snapshot();
        clear_live_snapshot();
        let dir = tempfile::tempdir().expect("tempdir");
        let home = dir.path().join("home");
        let _home = EnvVarGuard::set("CODEWHALE_HOME", &home);
        let _path = EnvVarGuard::remove(ENV_MODELS_DEV_PATH);
        let mirror = "https://fixture.test/catalog.json";
        let _url = EnvVarGuard::set(ENV_MODELS_DEV_URL, mirror);

        let cache_dir = home.join("catalog");
        std::fs::create_dir_all(&cache_dir).expect("mkdir");
        let cache = cache_dir.join(CACHE_FILE);
        let stale = PersistedModelsDevCache {
            schema_version: CACHE_SCHEMA_VERSION,
            fetched_at: 1, // far in the past → stale
            source_fingerprint: base_url_fingerprint(mirror),
            source_label: mirror.into(),
            etag: None,
            updated_at: None,
            body: FIXTURE.into(),
        };
        save_cache_file(&cache, &stale).expect("save");

        maybe_load_persisted_cache();
        let st = status();
        assert_eq!(st.freshness, ModelsDevFreshness::Stale);
        assert!(st.offering_count >= 2);
        let together = all_catalog_models_for_provider(ProviderKind::Together);
        assert!(together.iter().any(|m| m == "deepseek-ai/DeepSeek-V4-Pro"));
        clear_live_snapshot();
    }

    #[test]
    fn a_future_or_foreign_cache_is_never_live() {
        let now = 2_000_000_000;
        assert!(within_ttl(now - 60, now));
        assert!(within_ttl(now + 30, now), "small skew is tolerated");
        assert!(
            !within_ttl(now + 3 * 24 * 60 * 60, now),
            "a future timestamp is not age zero"
        );
        assert!(!within_ttl(now - DEFAULT_MODELS_DEV_TTL_SECS - 1, now));

        let _lock = lock_test_env();
        let _live = lock_live_snapshot();
        clear_live_snapshot();
        let dir = tempfile::tempdir().expect("tempdir");
        let home = dir.path().join("home");
        let _home = EnvVarGuard::set("CODEWHALE_HOME", &home);
        let _path = EnvVarGuard::remove(ENV_MODELS_DEV_PATH);
        let mirror = "https://fixture.test/catalog.json";
        let _url = EnvVarGuard::set(ENV_MODELS_DEV_URL, mirror);
        let cache_dir = home.join("catalog");
        std::fs::create_dir_all(&cache_dir).expect("mkdir");
        let cache = cache_dir.join(CACHE_FILE);

        // Fresh by the clock, but fetched from another source.
        let foreign = PersistedModelsDevCache {
            schema_version: CACHE_SCHEMA_VERSION,
            fetched_at: now_unix(),
            source_fingerprint: base_url_fingerprint("https://mirror.example/catalog.json"),
            source_label: "https://mirror.example/catalog.json".into(),
            etag: None,
            updated_at: None,
            body: FIXTURE.into(),
        };
        save_cache_file(&cache, &foreign).expect("save");
        maybe_load_persisted_cache();
        assert_eq!(status().freshness, ModelsDevFreshness::Failed);

        // From the current source, but stamped far in the future.
        let future = PersistedModelsDevCache {
            fetched_at: now_unix() + 30 * 24 * 60 * 60,
            source_fingerprint: base_url_fingerprint(mirror),
            source_label: mirror.into(),
            ..foreign.clone()
        };
        save_cache_file(&cache, &future).expect("save");
        maybe_load_persisted_cache();
        assert_eq!(status().freshness, ModelsDevFreshness::Stale);

        // The same cache stamped now is live.
        let current = PersistedModelsDevCache {
            fetched_at: now_unix(),
            ..future
        };
        save_cache_file(&cache, &current).expect("save");
        maybe_load_persisted_cache();
        assert_eq!(status().freshness, ModelsDevFreshness::Live);
        clear_live_snapshot();
    }

    #[test]
    fn an_oversized_override_catalog_is_refused() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("huge.json");
        let file = std::fs::File::create(&path).expect("create");
        file.set_len(MAX_CATALOG_BYTES as u64 + 1)
            .expect("sparse size");
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");
        let error = rt
            .block_on(read_catalog_file(&path))
            .expect_err("oversized catalog must be refused");
        assert!(error.to_string().contains("exceeds"), "{error}");
    }

    #[test]
    fn network_failure_keeps_prior_rows_and_marks_failed() {
        let _lock = lock_test_env();
        let _live = lock_live_snapshot();
        clear_live_snapshot();
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("catalog.json");
        std::fs::write(&path, FIXTURE).expect("write");

        let _home = EnvVarGuard::set("CODEWHALE_HOME", dir.path().join("home"));
        let _path = EnvVarGuard::set(ENV_MODELS_DEV_PATH, &path);

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");
        let count = rt.block_on(refresh(true)).expect("seed from path");
        assert!(count >= 2);

        // Point at a dead URL and force network (clear path override).
        let _path = EnvVarGuard::remove(ENV_MODELS_DEV_PATH);
        let _disable = EnvVarGuard::remove(ENV_DISABLE_FETCH);
        let _url = EnvVarGuard::set(ENV_MODELS_DEV_URL, "http://127.0.0.1:1");

        let err = rt.block_on(refresh(true)).expect_err("dead URL");
        assert!(matches!(err, ModelsDevRefreshError::Network(_)));

        let together = all_catalog_models_for_provider(ProviderKind::Together);
        assert!(
            together.iter().any(|m| m == "deepseek-ai/DeepSeek-V4-Pro"),
            "prior live rows must survive network failure"
        );
        let st = status();
        assert_eq!(st.freshness, ModelsDevFreshness::Failed);
        assert!(st.last_error.is_some());
        assert!(
            st.offering_count >= 2,
            "status should retain prior live row count after failure"
        );
        clear_live_snapshot();
    }

    #[test]
    fn background_fetch_respects_config_ci_and_do_not_track() {
        let _lock = lock_test_env();
        let _disable = EnvVarGuard::remove(ENV_DISABLE_FETCH);
        let _ci = EnvVarGuard::remove("CI");
        let _gha = EnvVarGuard::remove("GITHUB_ACTIONS");
        let _gl = EnvVarGuard::remove("GITLAB_CI");
        let _dnt = EnvVarGuard::remove("DO_NOT_TRACK");

        assert!(!background_fetch_disabled(true));
        assert!(background_fetch_disabled(false));

        {
            let _ci_on = EnvVarGuard::set("CI", "true");
            assert!(background_fetch_disabled(true));
        }
        {
            let _dnt_on = EnvVarGuard::set("DO_NOT_TRACK", "1");
            assert!(background_fetch_disabled(true));
        }
        {
            let _dnt_off = EnvVarGuard::set("DO_NOT_TRACK", "0");
            assert!(!background_fetch_disabled(true));
        }
    }
}
