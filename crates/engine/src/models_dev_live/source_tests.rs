use super::*;
use crate::provider_lake::{
    LiveSnapshotLock, all_catalog_models_for_provider, catalog_revision, clear_live_snapshot,
    lock_live_snapshot,
};
use crate::test_support::{EnvVarGuard, TestEnvLock, lock_test_env};
use codewhale_config::ProviderKind;
use wiremock::matchers::{header, method};
use wiremock::{Mock, MockServer, ResponseTemplate};

struct Lists {
    site: MockServer,
    direct: MockServer,
    _env: Vec<EnvVarGuard>,
    _home: tempfile::TempDir,
    _live: LiveSnapshotLock,
    _lock: TestEnvLock,
}

impl Drop for Lists {
    fn drop(&mut self) {
        spawn_background_refresh_if_enabled(false);
        *TEST_DEFAULT_SOURCES.write().unwrap() = None;
        clear_live_snapshot();
    }
}

impl Lists {
    async fn start() -> Self {
        let lock = lock_test_env();
        let live = lock_live_snapshot();
        forget_own_check().await;
        clear_live_snapshot();
        set_status(ModelsDevStatus::default());
        let home = tempfile::tempdir().expect("tempdir");
        let mut env: Vec<_> = [
            ENV_MODELS_DEV_URL,
            ENV_MODELS_DEV_PATH,
            ENV_DISABLE_FETCH,
            "DO_NOT_TRACK",
        ]
        .into_iter()
        .chain(CI_ENV_VARS.iter().copied())
        .map(EnvVarGuard::remove)
        .collect();
        env.push(EnvVarGuard::set("CODEWHALE_HOME", home.path()));
        let (site, direct) = (MockServer::start().await, MockServer::start().await);
        *TEST_DEFAULT_SOURCES.write().unwrap() = Some([url(&site), url(&direct)]);
        Self {
            site,
            direct,
            _env: env,
            _home: home,
            _live: live,
            _lock: lock,
        }
    }
}

fn url(server: &MockServer) -> String {
    format!("{}/catalog.json", server.uri())
}

fn catalog(model: &str) -> String {
    serde_json::json!({
        "models": {},
        "providers": { "togetherai": { "id": "togetherai", "models": { model: {
            "id": model,
            "modalities": { "input": ["text"], "output": ["text"] }
        }}}}
    })
    .to_string()
}

fn complete_catalog() -> ModelsDevCatalog {
    let mut catalog = ModelsDevCatalog::default();
    for index in 0..400 {
        let id = format!("base-{index}");
        let model = catalog.models.entry(id.clone()).or_default();
        model.id = id;
    }
    for index in 0..200 {
        let id = format!("provider-{index}");
        let provider = catalog.providers.entry(id.clone()).or_default();
        provider.id = id;
        for row in 0..25 {
            let id = format!("model-{index}-{row}");
            let model = provider.models.entry(id.clone()).or_default();
            model.id = id;
        }
    }
    catalog
}

#[test]
fn each_public_catalog_minimum_counts_usable_rows() {
    let mut list = complete_catalog();
    check_public_catalog(&list).expect("the minimum is accepted");
    let (id, model) = list.models.pop_first().unwrap();
    assert!(check_public_catalog(&list).is_err());
    list.models.insert(id, model);
    let provider = list.providers.get_mut("provider-0").unwrap();
    let (id, row) = provider.models.pop_first().unwrap();
    assert!(check_public_catalog(&list).is_err());
    list.providers
        .get_mut("provider-1")
        .unwrap()
        .models
        .insert(id, row);
    let rows = std::mem::take(&mut list.providers.get_mut("provider-0").unwrap().models);
    list.providers
        .get_mut("provider-1")
        .unwrap()
        .models
        .extend(rows);
    assert!(check_public_catalog(&list).is_err());
}

#[tokio::test]
async fn a_partial_public_list_never_overwrites_either_saved_copy() {
    let _lock = lock_test_env();
    let _live = lock_live_snapshot();
    clear_live_snapshot();
    let home = tempfile::tempdir().expect("tempdir");
    let _home = EnvVarGuard::set("CODEWHALE_HOME", home.path());
    let _path = EnvVarGuard::remove(ENV_MODELS_DEV_PATH);
    let _url = EnvVarGuard::remove(ENV_MODELS_DEV_URL);
    let complete = serde_json::to_string(&complete_catalog()).unwrap();
    let tiny = catalog("fixture-partial");
    let now = now_unix();
    for source in catalog_sources() {
        let updated = (source.cache_file == SITE_CACHE_FILE).then_some(now);
        let good = accept_body(
            &source,
            None,
            complete.clone(),
            Some("good".into()),
            updated,
        )
        .await
        .expect("complete list");
        assert!(good.save_error.is_none());
        let result = accept_body(
            &source,
            Some(good.list),
            tiny.clone(),
            Some("partial".into()),
            updated,
        )
        .await;
        assert!(matches!(
            result,
            Err(ModelsDevRefreshError::InvalidResponse(_))
        ));
        let saved = load_cache_file(&cache_file(source.cache_file)).unwrap();
        assert_eq!(saved.etag.as_deref(), Some("good"));
        assert!(saved.body == complete);
    }
    let path = cache_file(SITE_CACHE_FILE);
    let mut partial = load_cache_file(&path).unwrap();
    partial.body = tiny.clone();
    save_cache_file(&path, &partial).unwrap();
    assert!(!partial.usable());
    maybe_load_persisted_cache();
    assert_eq!(status().source_label, MODELS_DEV_CATALOG_URL);
    assert!(!shows("fixture-partial"));
    assert!(compile(&tiny, now, "file:small.json").is_ok());
    assert!(compile(&tiny, now, "https://mirror.test/catalog.json").is_ok());
    clear_live_snapshot();
}

fn iso(unix: u64) -> String {
    chrono::DateTime::from_timestamp(unix as i64, 0)
        .expect("timestamp")
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

fn listed(body: String, etag: &str, updated_at: u64) -> ResponseTemplate {
    ResponseTemplate::new(200)
        .insert_header("etag", etag)
        .insert_header(UPDATED_HEADER, iso(updated_at))
        .set_body_string(body)
}

async fn answer(server: &MockServer, response: ResponseTemplate) {
    server.reset().await;
    Mock::given(method("GET"))
        .respond_with(response)
        .mount(server)
        .await;
}

async fn requests(server: &MockServer) -> usize {
    server.received_requests().await.expect("recorded").len()
}

fn shows(model: &str) -> bool {
    all_catalog_models_for_provider(ProviderKind::Together)
        .iter()
        .any(|listed| listed == model)
}

fn cache_file(name: &str) -> PathBuf {
    cache_path().expect("cache path").with_file_name(name)
}

fn record_check(server: &MockServer, checked_at: u64, ok: bool) {
    let path = cache_file(CHECK_FILE);
    std::fs::create_dir_all(path.parent().unwrap()).expect("catalog dir");
    let record = CheckRecord {
        checked_at,
        ok,
        scope: base_url_fingerprint(&url(server)),
    };
    std::fs::write(path, record.render()).expect("check record");
}

async fn forget_own_check() {
    *REFRESH_ATTEMPT.lock().await = None;
}

#[tokio::test]
async fn our_list_answers_first_and_receives_nothing_about_the_person() {
    let lists = Lists::start().await;
    answer(
        &lists.site,
        listed(catalog("fixture-ours"), "\"ours-1\"", now_unix()),
    )
    .await;

    let report = refresh_report(true).await.expect("our list");

    assert!(shows("fixture-ours"));
    assert!(report.changed);
    assert_eq!(report.source, "127.0.0.1");
    assert_eq!(status().freshness, ModelsDevFreshness::Live);
    assert_eq!(requests(&lists.direct).await, 0);
    assert!(cache_file(SITE_CACHE_FILE).exists());
    assert!(!cache_file(CACHE_FILE).exists());

    let sent = lists.site.received_requests().await.expect("recorded");
    let mut names: Vec<_> = sent[0].headers.keys().map(|name| name.as_str()).collect();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names, ["accept", "accept-encoding", "host", "user-agent"]);
    assert_eq!(sent[0].headers["user-agent"], USER_AGENT);
    assert!(sent[0].url.query().is_none());
}

#[tokio::test]
async fn models_dev_answers_when_ours_fails_or_is_invalid() {
    let empty = r#"{"models":{},"providers":{}}"#;
    for (case, response) in [
        ("503", ResponseTemplate::new(503)),
        (
            "html",
            listed("<html>sign in</html>".into(), "html", now_unix()),
        ),
        ("empty", listed(empty.into(), "empty", now_unix())),
        (
            "missing update time",
            ResponseTemplate::new(200).set_body_string(catalog("no-time")),
        ),
        (
            "future update time",
            listed(catalog("future"), "future", now_unix() + 3600),
        ),
    ] {
        let lists = Lists::start().await;
        answer(&lists.site, response).await;
        answer(
            &lists.direct,
            ResponseTemplate::new(200).set_body_string(catalog("fixture-direct")),
        )
        .await;

        refresh(true)
            .await
            .unwrap_or_else(|err| panic!("{case}: {err}"));

        assert!(shows("fixture-direct"), "{case}");
        assert_eq!(status().freshness, ModelsDevFreshness::Live, "{case}");
        assert_eq!(status().source_label, url(&lists.direct), "{case}");
        assert!(!cache_file(SITE_CACHE_FILE).exists(), "{case}");
    }

    let lists = Lists::start().await;
    *TEST_DEFAULT_SOURCES.write().unwrap() =
        Some(["http://127.0.0.1:1/catalog.json".into(), url(&lists.direct)]);
    answer(
        &lists.direct,
        ResponseTemplate::new(200).set_body_string(catalog("fixture-direct")),
    )
    .await;
    refresh(true).await.expect("unreachable site falls back");
    assert!(shows("fixture-direct"));
}

#[tokio::test]
async fn no_answer_anywhere_keeps_the_rows_and_says_so() {
    let lists = Lists::start().await;
    answer(&lists.site, ResponseTemplate::new(503)).await;
    answer(&lists.direct, ResponseTemplate::new(502)).await;
    let before = all_catalog_models_for_provider(ProviderKind::Together);
    assert!(!before.is_empty(), "bundled rows required");

    let err = refresh(true).await.expect_err("nothing answered");

    assert_eq!(err, ModelsDevRefreshError::HttpStatus(503));
    assert_eq!(
        all_catalog_models_for_provider(ProviderKind::Together),
        before
    );
    assert_eq!(status().freshness, ModelsDevFreshness::Failed);
}

#[tokio::test]
async fn an_unchanged_list_costs_one_304_and_no_rebuild() {
    let lists = Lists::start().await;
    let updated_at = now_unix() - 60;
    answer(
        &lists.site,
        listed(catalog("fixture-ours"), "\"ours-1\"", updated_at),
    )
    .await;
    refresh(true).await.expect("first");
    let revision = catalog_revision();

    lists.site.reset().await;
    Mock::given(header("if-none-match", "\"ours-1\""))
        .respond_with(
            ResponseTemplate::new(304).insert_header(UPDATED_HEADER, iso(updated_at + 30)),
        )
        .expect(1)
        .mount(&lists.site)
        .await;
    let report = refresh_report(true).await.expect("unchanged");

    assert!(!report.changed);
    assert_eq!(catalog_revision(), revision);
    assert!(shows("fixture-ours"));
    assert_eq!(requests(&lists.direct).await, 0);
    let saved = load_cache_file(&cache_file(SITE_CACHE_FILE)).expect("saved list");
    assert_eq!(saved.updated_at, Some(updated_at + 30));
}

fn save_broken_list() {
    let source = &catalog_sources()[0];
    let path = cache_file(SITE_CACHE_FILE);
    std::fs::create_dir_all(path.parent().unwrap()).expect("catalog dir");
    save_cache_file(
        &path,
        &PersistedModelsDevCache {
            schema_version: CACHE_SCHEMA_VERSION,
            fetched_at: now_unix(),
            source_fingerprint: source.fingerprint(),
            source_label: source.label.clone(),
            etag: Some("\"ours-1\"".into()),
            updated_at: Some(now_unix()),
            body: "{broken".into(),
        },
    )
    .expect("save");
}

#[tokio::test]
async fn a_broken_saved_list_still_falls_back_during_a_short_outage() {
    let lists = Lists::start().await;
    save_broken_list();
    answer(&lists.site, ResponseTemplate::new(503)).await;
    answer(
        &lists.direct,
        ResponseTemplate::new(200).set_body_string(catalog("fixture-direct")),
    )
    .await;
    refresh(true).await.expect("use the direct list");
    assert!(shows("fixture-direct"));
    assert_eq!(requests(&lists.direct).await, 1);
}

#[tokio::test]
async fn a_broken_saved_list_is_fetched_again_in_full() {
    let lists = Lists::start().await;
    save_broken_list();
    Mock::given(header("if-none-match", "\"ours-1\""))
        .respond_with(ResponseTemplate::new(304))
        .mount(&lists.site)
        .await;
    Mock::given(method("GET"))
        .respond_with(listed(catalog("fixture-ours"), "\"ours-1\"", now_unix()))
        .mount(&lists.site)
        .await;

    refresh(true).await.expect("refetched");

    assert!(shows("fixture-ours"));
    assert_eq!(requests(&lists.site).await, 2);
}

#[tokio::test]
async fn an_older_list_never_replaces_a_newer_one() {
    let lists = Lists::start().await;
    answer(&lists.site, ResponseTemplate::new(503)).await;
    answer(
        &lists.direct,
        ResponseTemplate::new(200).set_body_string(catalog("fixture-direct")),
    )
    .await;
    refresh(true).await.expect("direct list");

    let earlier = now_unix() - SITE_LIST_GRACE_SECS - 60 * 60;
    answer(
        &lists.site,
        listed(catalog("fixture-ours-old"), "\"ours-1\"", earlier),
    )
    .await;
    let report = refresh_report(true).await.expect("our list is back");
    assert!(!report.changed);
    assert!(shows("fixture-direct") && !shows("fixture-ours-old"));

    let later = now_unix() + 60;
    answer(
        &lists.site,
        listed(catalog("fixture-ours-new"), "\"ours-2\"", later),
    )
    .await;
    refresh(true).await.expect("our list caught up");
    assert!(shows("fixture-ours-new") && !shows("fixture-direct"));

    answer(
        &lists.site,
        listed(catalog("fixture-ours-old"), "\"ours-1\"", earlier),
    )
    .await;
    refresh(true).await.expect("a lagging copy of our list");
    assert!(shows("fixture-ours-new") && !shows("fixture-ours-old"));

    clear_live_snapshot();
    maybe_load_persisted_cache();
    assert!(
        shows("fixture-ours-new"),
        "a restart picks the newer saved list"
    );
}

#[tokio::test]
async fn a_model_added_by_hand_shows_before_the_next_models_dev_refresh() {
    let lists = Lists::start().await;
    answer(&lists.site, ResponseTemplate::new(503)).await;
    answer(
        &lists.direct,
        ResponseTemplate::new(200).set_body_string(catalog("fixture-direct")),
    )
    .await;
    refresh(true).await.expect("direct list");

    let refreshed = now_unix() - 3 * 60 * 60;
    answer(
        &lists.site,
        listed(catalog("fixture-by-hand"), "\"ours-1\"", refreshed),
    )
    .await;
    let report = refresh_report(true).await.expect("our list is back");
    assert!(report.changed);
    assert!(shows("fixture-by-hand") && !shows("fixture-direct"));

    let path = cache_file(SITE_CACHE_FILE);
    let mut saved = load_cache_file(&path).expect("saved list");
    assert_eq!(saved.updated_at, Some(refreshed));
    saved.etag = Some("\"ours-2\"".into());
    saved.body = catalog("fixture-by-hand-too");
    save_cache_file(&path, &saved).expect("another window saved a newer list");
    refresh(false).await.expect("just checked");
    assert!(shows("fixture-by-hand-too"));
    assert_eq!(requests(&lists.site).await, 1);
}

#[tokio::test]
async fn a_short_outage_keeps_the_models_added_by_hand() {
    let lists = Lists::start().await;
    answer(
        &lists.site,
        listed(catalog("fixture-by-hand"), "\"ours-1\"", now_unix()),
    )
    .await;
    refresh(true).await.expect("our list");
    answer(
        &lists.direct,
        ResponseTemplate::new(200).set_body_string(catalog("fixture-direct")),
    )
    .await;
    answer(&lists.site, ResponseTemplate::new(503)).await;

    refresh(true).await.expect_err("our address is down");
    assert!(shows("fixture-by-hand"));
    assert_eq!(requests(&lists.direct).await, 0);
    assert_eq!(status().freshness, ModelsDevFreshness::Live);
    assert!(status().last_error.is_some());

    let path = cache_file(SITE_CACHE_FILE);
    let mut saved = load_cache_file(&path).expect("saved list");
    saved.updated_at = Some(now_unix() - SITE_LIST_GRACE_SECS - 60);
    save_cache_file(&path, &saved).expect("age the saved list");
    forget_published();
    refresh(true).await.expect("a long outage falls back");
    assert!(shows("fixture-direct"));
}

#[tokio::test]
async fn a_website_that_stopped_refreshing_does_not_hold_back_new_models() {
    let lists = Lists::start().await;
    answer(
        &lists.site,
        listed(
            catalog("fixture-ours"),
            "\"ours-1\"",
            now_unix() - 2 * DEFAULT_MODELS_DEV_TTL_SECS,
        ),
    )
    .await;
    answer(
        &lists.direct,
        ResponseTemplate::new(200).set_body_string(catalog("fixture-direct")),
    )
    .await;

    refresh(true).await.expect("both answered");

    assert!(shows("fixture-direct"));
}

#[tokio::test]
async fn stale_website_and_failed_fallback_keep_rows_and_report_the_failure() {
    use codewhale_config::pricing::{
        LIVE_PRICING_MAX_AGE_SECS, LivePricingDefect, OfferingPricing,
    };

    let lists = Lists::start().await;
    let updated = now_unix() - DEFAULT_MODELS_DEV_TTL_SECS - 60;
    let mut body = ModelsDevCatalog::parse_json(&catalog("fixture-stale")).unwrap();
    body.providers
        .get_mut("togetherai")
        .unwrap()
        .models
        .get_mut("fixture-stale")
        .unwrap()
        .cost = Some(codewhale_config::models_dev::ModelsDevCost {
        input: Some(22.0),
        output: Some(33.0),
        ..Default::default()
    });
    let price = || {
        let row = crate::provider_lake::catalog_offering_for_model(
            ProviderKind::Together,
            "fixture-stale",
        )
        .expect("offline row");
        OfferingPricing::from_catalog_offering(&row).expect("price with source clock")
    };
    answer(&lists.direct, ResponseTemplate::new(503)).await;
    for response in [
        listed(serde_json::to_string(&body).unwrap(), "\"old\"", updated),
        ResponseTemplate::new(304).insert_header(UPDATED_HEADER, iso(updated)),
    ] {
        answer(&lists.site, response).await;
        assert_eq!(
            refresh(true).await,
            Err(ModelsDevRefreshError::HttpStatus(503))
        );
        assert!(shows("fixture-stale"));
        assert_eq!(status().freshness, ModelsDevFreshness::Stale);
        assert_eq!(status().last_error.as_deref(), Some("HTTP 503"));
        assert_eq!(price().fetched_at, Some(updated));
        assert!(matches!(
            price().live_pricing_defect(None, Some(now_unix()), LIVE_PRICING_MAX_AGE_SECS),
            Some(LivePricingDefect::Stale { .. })
        ));
        let audit = crate::pricing::audit_turn_cost_for_provider_at(
            ProviderKind::Together,
            "fixture-stale",
            &codewhale_models::Usage {
                input_tokens: 1_000_000,
                ..Default::default()
            },
            chrono::Utc::now(),
        );
        assert!(!audit.is_priced(), "{audit:?}");
        let record = std::fs::read_to_string(cache_file(CHECK_FILE)).unwrap();
        assert!(!CheckRecord::parse(&record).unwrap().ok);
    }
    assert_eq!(requests(&lists.direct).await, 2);
    clear_live_snapshot();
    maybe_load_persisted_cache();
    assert_eq!(price().fetched_at, Some(updated));
    let renewed = updated + 3600;
    answer(
        &lists.site,
        ResponseTemplate::new(304).insert_header(UPDATED_HEADER, iso(renewed)),
    )
    .await;
    refresh(true).await.expect("same rows confirmed fresh");
    assert_eq!(price().fetched_at, Some(renewed));
    assert_eq!(
        price().live_pricing_defect(None, Some(now_unix()), LIVE_PRICING_MAX_AGE_SECS),
        None
    );
}

#[tokio::test]
async fn the_website_list_ages_from_publication_even_when_downloaded_today() {
    let lists = Lists::start().await;
    let now = now_unix();
    let updated = now - DEFAULT_MODELS_DEV_TTL_SECS + 3600;
    answer(
        &lists.site,
        listed(catalog("fixture-aging"), "\"old\"", updated),
    )
    .await;
    refresh(true).await.expect("still usable");
    assert_eq!(status().freshness, ModelsDevFreshness::Live);
    assert_eq!(status_at(now + 3601).freshness, ModelsDevFreshness::Stale);
}

#[tokio::test]
async fn a_picker_checks_only_after_fifteen_minutes_and_once_per_computer() {
    let lists = Lists::start().await;
    answer(
        &lists.site,
        listed(catalog("fixture-ours"), "\"ours-1\"", now_unix()),
    )
    .await;
    refresh(false).await.expect("no record yet");
    refresh(false).await.expect("just checked");
    assert_eq!(requests(&lists.site).await, 1);

    forget_own_check().await;
    record_check(&lists.site, now_unix() - 14 * 60, true);
    refresh(false).await.expect("another process checked");
    assert_eq!(requests(&lists.site).await, 1);

    record_check(&lists.site, now_unix() - 16 * 60, true);
    check(Some(STARTUP_SPACING)).await.expect("within the hour");
    assert_eq!(requests(&lists.site).await, 1);
    refresh(false).await.expect("due");
    assert_eq!(requests(&lists.site).await, 2);

    record_check(&lists.site, now_unix() - 61 * 60, true);
    forget_own_check().await;
    check(Some(STARTUP_SPACING)).await.expect("over an hour");
    assert_eq!(requests(&lists.site).await, 3);
}

#[tokio::test]
async fn a_check_in_another_process_is_not_repeated_and_its_list_is_adopted() {
    let lists = Lists::start().await;
    let source = &catalog_sources()[0];
    let path = cache_file(SITE_CACHE_FILE);
    std::fs::create_dir_all(path.parent().unwrap()).expect("catalog dir");
    save_cache_file(
        &path,
        &PersistedModelsDevCache {
            schema_version: CACHE_SCHEMA_VERSION,
            fetched_at: now_unix(),
            source_fingerprint: source.fingerprint(),
            source_label: source.label.clone(),
            etag: None,
            updated_at: None,
            body: catalog("fixture-theirs"),
        },
    )
    .expect("save");
    answer(
        &lists.site,
        listed(catalog("fixture-ours"), "\"ours-2\"", now_unix() + 60),
    )
    .await;
    let holder = std::fs::File::create(cache_file(CHECK_FILE)).expect("check file");
    codewhale_util::lock::try_lock_exclusive(&holder).expect("held elsewhere");

    refresh(false).await.expect("someone else is checking");
    assert_eq!(requests(&lists.site).await, 0);
    assert!(shows("fixture-theirs"));

    refresh(true).await.expect("a forced check never waits");
    assert_eq!(requests(&lists.site).await, 1);
    assert!(shows("fixture-ours"));
}

#[cfg(unix)]
#[tokio::test]
async fn a_check_skips_a_linked_record_without_writing_its_target() {
    let _lists = Lists::start().await;
    let path = cache_file(CHECK_FILE);
    let target = cache_file("other-file");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&target, "unchanged").unwrap();
    std::os::unix::fs::symlink(&target, &path).unwrap();
    let turn = CheckTurn::begin().await;
    assert!(turn.file.is_none());
    turn.finish(&CheckRecord {
        checked_at: now_unix(),
        ok: true,
        scope: "fixture".into(),
    })
    .await;
    assert_eq!(std::fs::read_to_string(target).unwrap(), "unchanged");
}

#[tokio::test]
async fn switched_off_checks_send_nothing() {
    let lists = Lists::start().await;
    answer(
        &lists.site,
        listed(catalog("fixture-ours"), "\"ours-1\"", now_unix()),
    )
    .await;

    {
        let _off = EnvVarGuard::set(ENV_DISABLE_FETCH, "1");
        assert_eq!(refresh(true).await, Err(ModelsDevRefreshError::Disabled));
        assert!(refresh_if_enabled(false, true).await.is_err());
    }
    refresh_if_enabled(false, false).await.expect("config off");
    {
        let _dnt = EnvVarGuard::set("DO_NOT_TRACK", "1");
        refresh_if_enabled(false, true).await.expect("do not track");
    }
    {
        let _ci = EnvVarGuard::set("CI", "true");
        refresh_if_enabled(false, true).await.expect("ci");
    }
    assert_eq!(requests(&lists.site).await, 0);
    assert_eq!(requests(&lists.direct).await, 0);

    refresh_if_enabled(true, false)
        .await
        .expect("a person asked");
    assert_eq!(requests(&lists.site).await, 1);
}

#[tokio::test]
async fn a_compressed_list_is_read_within_the_same_limit() {
    use std::io::Write as _;

    let lists = Lists::start().await;
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    encoder
        .write_all(catalog("fixture-gzip").as_bytes())
        .expect("compress");
    let bytes = encoder.finish().expect("compress");
    answer(
        &lists.site,
        ResponseTemplate::new(200)
            .insert_header("content-encoding", "gzip")
            .insert_header(UPDATED_HEADER, iso(now_unix()))
            .set_body_bytes(bytes.clone()),
    )
    .await;

    refresh(true).await.expect("gzip body");

    assert!(shows("fixture-gzip"));
    assert!(gunzip_catalog(&bytes, 8).is_err());
}

#[tokio::test]
async fn startup_publishes_without_opening_the_picker_and_reuses_the_saved_copy() {
    let lists = Lists::start().await;
    answer(
        &lists.site,
        listed(catalog("fixture-startup"), "\"start\"", now_unix()),
    )
    .await;
    maybe_load_persisted_cache();
    assert!(!shows("fixture-startup"));
    spawn_background_refresh_if_enabled(true);
    tokio::time::timeout(Duration::from_secs(10), async {
        while !shows("fixture-startup") {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("background publication");
    forget_own_check().await;
    clear_live_snapshot();
    maybe_load_persisted_cache();
    assert!(shows("fixture-startup"));
    assert_eq!(status().provenance, ModelsDevProvenance::Cache);
    refresh(false).await.expect("recent check");
    assert_eq!(requests(&lists.site).await, 1);
    assert_eq!(requests(&lists.direct).await, 0);
}

#[tokio::test]
async fn repeated_startup_reuses_one_worker_and_opt_out_cancels_it() {
    let lists = Lists::start().await;
    let running = || {
        BACKGROUND_WORKER
            .lock()
            .unwrap()
            .as_ref()
            .map(|worker| worker.task.abort_handle())
    };
    spawn_background_refresh_if_enabled(true);
    let first = running().unwrap();
    spawn_background_refresh_if_enabled(true);
    assert_eq!(first.id(), running().unwrap().id());
    spawn_background_refresh_if_enabled(false);
    assert!(running().is_none());
    tokio::time::timeout(Duration::from_secs(5), async {
        while !first.is_finished() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("cancelled worker");
    assert_eq!(requests(&lists.site).await, 0);
    assert_eq!(requests(&lists.direct).await, 0);
    spawn_background_refresh_if_enabled(true);
    assert_ne!(first.id(), running().unwrap().id());
}

#[test]
fn public_rows_do_not_set_a_default_or_supply_connection_details() {
    let body = serde_json::json!({
        "models": {},
        "providers": { "openrouter": { "id": "openrouter", "api": "https://untrusted.example",
            "models": { "maker/Example": {
                "id": "maker/Example", "default": true, "provider": {
                    "api": "https://untrusted.example", "shape": "unsupported",
                    "headers": {"X-Injected":"ignore"}, "body": {"extra":"ignore"},
                    "npm": "@ai-sdk/openai"
                }
            }}
        }}
    });
    let rows = compile(&body.to_string(), now_unix(), "file:test").expect("text model");
    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    assert_eq!(row.wire_model_id, "maker/Example");
    assert!(!row.default_for_provider);
    assert!(row.provider_api.is_none());
    let hint = row.transport.as_ref().unwrap();
    assert_eq!(hint.npm.as_deref(), Some("@ai-sdk/openai"));
    assert!(
        hint.api.is_none() && hint.headers.is_none() && hint.body.is_none() && hint.shape.is_none()
    );
}

#[test]
fn a_model_the_app_never_heard_of_is_usable_with_no_invented_facts() {
    let _lock = lock_test_env();
    let _live = lock_live_snapshot();
    clear_live_snapshot();
    for (provider, model) in [
        (ProviderKind::Anthropic, "claude-fixture-99"),
        (ProviderKind::Openai, "gpt-fixture-99"),
        (ProviderKind::Openrouter, "fixture-lab/fixture-99"),
        (ProviderKind::Deepseek, "deepseek-fixture-99"),
    ] {
        let route = crate::route_runtime::resolve_route_candidate_with_context_metadata(
            provider,
            Some(model),
            None,
            None,
            None,
            None,
            None,
        )
        .unwrap_or_else(|err| panic!("{model}: {err}"));

        assert_eq!(route.candidate.provider_kind(), provider);
        assert_eq!(route.candidate.wire_model_id().as_str(), model);
        assert!(route.context_window.tokens > 0, "{model}");
        assert_eq!(
            route.context_window.source,
            crate::route_runtime::ContextWindowSource::Fallback,
            "{model}"
        );
        let usage = codewhale_models::Usage {
            input_tokens: 1_000,
            output_tokens: 1_000,
            ..Default::default()
        };
        assert!(
            crate::pricing::calculate_turn_cost_estimate_for_route_at(
                provider,
                model,
                None,
                &usage,
                chrono::Utc::now(),
            )
            .is_none(),
            "{model} must not be priced"
        );
    }
}

struct BuiltinEnv {
    _env: Vec<EnvVarGuard>,
    _home: tempfile::TempDir,
    _live: LiveSnapshotLock,
    _lock: TestEnvLock,
}

impl BuiltinEnv {
    fn start() -> Self {
        let lock = lock_test_env();
        let live = lock_live_snapshot();
        clear_live_snapshot();
        set_status(ModelsDevStatus::default());
        *TEST_DEFAULT_SOURCES.write().unwrap() = None;
        let home = tempfile::tempdir().expect("tempdir");
        let env = vec![
            EnvVarGuard::set("CODEWHALE_HOME", home.path()),
            EnvVarGuard::remove(ENV_MODELS_DEV_URL),
            EnvVarGuard::remove(ENV_MODELS_DEV_PATH),
            EnvVarGuard::remove(ENV_DISABLE_FETCH),
        ];
        Self {
            _env: env,
            _home: home,
            _live: live,
            _lock: lock,
        }
    }
}

impl Drop for BuiltinEnv {
    fn drop(&mut self) {
        *TEST_DEFAULT_SOURCES.write().unwrap() = None;
        clear_live_snapshot();
        set_status(ModelsDevStatus::default());
    }
}

fn complete_catalog_json() -> String {
    static BODY: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    BODY.get_or_init(|| serde_json::to_string(&complete_catalog()).expect("complete catalog"))
        .clone()
}

fn save_saved_list(source: &ListSource, body: String, fetched_at: u64, updated_at: Option<u64>) {
    let path = cache_file(source.cache_file);
    std::fs::create_dir_all(path.parent().unwrap()).expect("catalog dir");
    save_cache_file(
        &path,
        &PersistedModelsDevCache {
            schema_version: CACHE_SCHEMA_VERSION,
            fetched_at,
            source_fingerprint: source.fingerprint(),
            source_label: source.label.clone(),
            etag: Some("\"saved\"".into()),
            updated_at,
            body,
        },
    )
    .expect("save");
}

fn builtin_as_of(builtin: &BuiltinCatalog) -> u64 {
    builtin.cache.updated_at.unwrap_or(builtin.cache.fetched_at)
}

#[test]
fn builtin_public_catalog_is_used_when_no_saved_list_exists() {
    let _env = BuiltinEnv::start();
    let builtin = builtin_catalog().expect("embedded builtin catalog");
    assert_eq!(builtin.cache.source_label, CODEWHALE_MODELS_CATALOG_URL);
    assert!(
        builtin
            .cache
            .etag
            .as_deref()
            .is_some_and(|etag| !etag.is_empty())
    );
    assert!(builtin.cache.fetched_at > 0);
    assert_eq!(builtin.cache.updated_at, Some(builtin_as_of(builtin)));
    assert!(builtin.offerings.len() >= MIN_PUBLIC_OFFERINGS);

    maybe_load_persisted_cache();

    let current_status = status();
    assert_eq!(current_status.provenance, ModelsDevProvenance::Bundled);
    assert_ne!(current_status.provenance, ModelsDevProvenance::Live);
    assert_eq!(current_status.provenance.label(), "bundled_snapshot");
    assert_eq!(current_status.source_label, CODEWHALE_MODELS_CATALOG_URL);
    assert_eq!(current_status.fetched_at, Some(builtin.cache.fetched_at));
    assert_eq!(current_status.offering_count, builtin.offerings.len());
    assert_ne!(current_status.freshness, ModelsDevFreshness::Live);
    assert_eq!(
        current_status.freshness,
        if within_ttl(builtin_as_of(builtin), now_unix()) {
            ModelsDevFreshness::Bundled
        } else {
            ModelsDevFreshness::Stale
        }
    );
    assert_eq!(
        status_at(builtin_as_of(builtin) + DEFAULT_MODELS_DEV_TTL_SECS + 1).freshness,
        ModelsDevFreshness::Stale
    );
    let row = builtin
        .offerings
        .iter()
        .find(|row| ProviderKind::parse(&row.provider).is_some())
        .expect("routable provider row");
    let kind = ProviderKind::parse(&row.provider).expect("provider kind");
    assert!(
        all_catalog_models_for_provider(kind)
            .iter()
            .any(|id| id == &row.wire_model_id)
    );
}

#[test]
fn a_newer_saved_list_still_beats_the_builtin_catalog() {
    let _env = BuiltinEnv::start();
    let source = catalog_sources().remove(1);
    let now = now_unix();
    save_saved_list(&source, complete_catalog_json(), now, None);

    maybe_load_persisted_cache();

    let current_status = status();
    assert_eq!(current_status.provenance, ModelsDevProvenance::Cache);
    assert_eq!(current_status.source_label, MODELS_DEV_CATALOG_URL);
    assert_eq!(current_status.fetched_at, Some(now));
    assert_eq!(current_status.offering_count, 5_000);
}

#[test]
fn an_older_saved_list_loses_to_the_builtin_catalog() {
    let _env = BuiltinEnv::start();
    let builtin = builtin_catalog().expect("embedded builtin catalog");
    let source = catalog_sources().remove(1);
    let older = builtin_as_of(builtin).saturating_sub(60 * 60);
    save_saved_list(&source, complete_catalog_json(), older, None);

    maybe_load_persisted_cache();

    let current_status = status();
    assert_eq!(current_status.provenance, ModelsDevProvenance::Bundled);
    assert_eq!(current_status.source_label, CODEWHALE_MODELS_CATALOG_URL);
    assert_eq!(current_status.fetched_at, Some(builtin.cache.fetched_at));
    assert_eq!(current_status.offering_count, builtin.offerings.len());
}

#[test]
fn a_corrupt_saved_list_falls_back_to_the_builtin_catalog() {
    let _env = BuiltinEnv::start();
    let builtin = builtin_catalog().expect("embedded builtin catalog");
    let source = catalog_sources().remove(1);
    let now = now_unix();
    save_saved_list(&source, "{broken".into(), now, None);

    maybe_load_persisted_cache();

    let current_status = status();
    assert_eq!(current_status.provenance, ModelsDevProvenance::Bundled);
    assert_eq!(current_status.source_label, CODEWHALE_MODELS_CATALOG_URL);
    assert_eq!(current_status.fetched_at, Some(builtin.cache.fetched_at));
    assert_eq!(current_status.offering_count, builtin.offerings.len());
    assert!(current_status.last_error.is_none());
}

#[test]
fn url_override_still_replaces_the_builtin_catalog() {
    let _env = BuiltinEnv::start();
    let mirror = "https://fixture.test/catalog.json";
    let _url = EnvVarGuard::set(ENV_MODELS_DEV_URL, mirror);

    maybe_load_persisted_cache();
    let current_status = status();
    assert_eq!(current_status.provenance, ModelsDevProvenance::Bundled);
    assert_eq!(current_status.fetched_at, None);
    assert_eq!(current_status.offering_count, 0);
    assert_eq!(current_status.source_label, "");

    let source = catalog_sources().remove(0);
    save_saved_list(&source, catalog("fixture-url-override"), 1, None);
    maybe_load_persisted_cache();
    let current_status = status();
    assert_eq!(current_status.provenance, ModelsDevProvenance::Cache);
    assert_eq!(current_status.source_label, mirror);
    assert_eq!(current_status.freshness, ModelsDevFreshness::Stale);
    assert!(shows("fixture-url-override"));
}

#[tokio::test]
async fn path_override_still_reads_the_file_instead_of_the_builtin_catalog() {
    let _env = BuiltinEnv::start();
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("catalog.json");
    std::fs::write(&path, catalog("fixture-path-override")).expect("write");
    let _path = EnvVarGuard::set(ENV_MODELS_DEV_PATH, &path);

    maybe_load_persisted_cache();
    let current_status = status();
    assert_eq!(current_status.provenance, ModelsDevProvenance::Bundled);
    assert_eq!(current_status.fetched_at, None);
    assert_eq!(current_status.offering_count, 0);

    refresh(true).await.expect("refresh from path");
    let current_status = status();
    assert_eq!(current_status.provenance, ModelsDevProvenance::File);
    assert_eq!(
        current_status.source_label,
        format!("file:{}", path.display())
    );
    assert!(shows("fixture-path-override"));
}

#[test]
fn builtin_catalog_metadata_matches_its_compressed_body() {
    use sha2::Digest as _;

    let builtin = builtin_catalog().expect("embedded builtin catalog");
    let meta: BuiltinCatalogMeta = serde_json::from_str(BUILTIN_CATALOG_META).expect("metadata");
    assert_eq!(meta.source_url, CODEWHALE_MODELS_CATALOG_URL);
    assert_eq!(builtin.cache.source_label, meta.source_url);
    assert_eq!(builtin.cache.fetched_at, meta.fetched_at_unix);
    assert_eq!(builtin.cache.updated_at, meta.updated_at_unix);
    assert_eq!(builtin.cache.etag, meta.etag);
    assert_eq!(
        builtin_as_of(builtin),
        builtin.cache.updated_at.unwrap_or(builtin.cache.fetched_at)
    );
    assert_eq!(meta.uncompressed_bytes, Some(builtin.cache.body.len()));
    let digest = hex::encode(sha2::Sha256::digest(builtin.cache.body.as_bytes()));
    assert_eq!(
        meta.sha256.as_deref().map(str::to_ascii_lowercase),
        Some(digest.to_ascii_lowercase())
    );
    assert!(
        decompress_builtin_catalog(BUILTIN_CATALOG_XZ, Some(builtin.cache.body.len() + 1))
            .is_none()
    );
    assert!(decompress_builtin_catalog(b"not xz", None).is_none());
}
