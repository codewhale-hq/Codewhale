use super::*;
use crate::test_support::{EnvVarGuard, TestEnvLock, lock_test_env};
use chrono::TimeDelta;
use codewhale_net::network_policy::DecisionToml;
use serde_json::{Value, json};
use wiremock::matchers::{header as sent, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

static SHIPPED: LazyLock<HeldCatalog> =
    LazyLock::new(|| shipped_with(json!([listed("shipped", json!({}))]), json!([])).clone());

pub(in crate::mcp) fn connection(id: &str, url: &str) -> Value {
    json!({
        "id": id, "name": id, "url": url, "auth": "oauth", "status": "needs-sign-in",
        "category": "dev", "summary": "Issues.", "docs": "https://docs.example/mcp",
        "featured": true
    })
}

fn listed(id: &str, change: Value) -> Value {
    let mut entry = connection(id, &format!("https://mcp.{id}.example/mcp"));
    for (key, value) in change.as_object().unwrap() {
        entry[key] = value.clone();
    }
    entry
}

fn document(revision: char, connections: Value, withheld: &[&str]) -> Value {
    json!({
        "schema": 1, "revision": revision.to_string().repeat(64),
        "source": {"repository": "https://example.com/marketplace", "commit": "a".repeat(40)},
        "connections": connections, "withheld": withheld
    })
}

fn copy(document: &Value, confirmed_at: Option<DateTime<Utc>>) -> HeldCatalog {
    let document = serde_json::value::to_raw_value(document).unwrap();
    HeldCatalog {
        catalog: ConnectorCatalog::parse(&document).unwrap(),
        confirmed_at,
        shared_clients: shipped_shared_clients(&document).unwrap_or_default(),
        document,
    }
}

fn save(place: &Place, confirmed_at: DateTime<Utc>, document: &Value) {
    let path = place.path.as_deref().unwrap();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let saved =
        json!({"service": place.service, "confirmedAt": confirmed_at, "document": document});
    std::fs::write(path, saved.to_string()).unwrap();
}

pub(in crate::mcp) fn hold_served_copy(connections: Value, shared_client: Value) {
    let later = BUNDLED_COPY.catalog.source.committed_at.unwrap() + TimeDelta::days(1);
    let mut served = document('f', connections, &[]);
    served["sharedClient"] = shared_client;
    save(&Place::current(), later, &served);
}

pub(in crate::mcp) fn shipped_with(
    connections: Value,
    shared_client: Value,
) -> &'static HeldCatalog {
    let mut shipped = document('a', connections, &[]);
    shipped["sharedClient"] = shared_client;
    shipped["source"]["committedAt"] = json!("2026-01-01T00:00:00Z");
    Box::leak(Box::new(copy(&shipped, None)))
}

struct Fixture {
    server: MockServer,
    place: Place,
    home: tempfile::TempDir,
    _guards: Vec<EnvVarGuard>,
    _lock: TestEnvLock,
}

impl Fixture {
    async fn start() -> Self {
        let lock = lock_test_env();
        let server = MockServer::start().await;
        let home = tempfile::tempdir().unwrap();
        let mut guards = vec![
            EnvVarGuard::set("CODEWHALE_HOME", home.path()),
            EnvVarGuard::set("CODEWHALE_CLOUD_API_BASE", server.uri()),
            EnvVarGuard::set("NO_PROXY", "*"),
        ];
        for name in [
            "CI",
            "CONTINUOUS_INTEGRATION",
            "GITHUB_ACTIONS",
            "DO_NOT_TRACK",
            "CODEWHALE_DISABLE_MODELS_DEV_FETCH",
        ] {
            guards.push(EnvVarGuard::remove(name));
        }
        Self {
            server,
            place: Place {
                bundled: &SHIPPED,
                ..Place::current()
            },
            home,
            _guards: guards,
            _lock: lock,
        }
    }

    async fn answer(&self, response: ResponseTemplate) {
        self.server.reset().await;
        Mock::given(method("GET"))
            .and(path(SERVICE_PATH))
            .respond_with(response)
            .mount(&self.server)
            .await;
    }

    async fn asked(&self) -> usize {
        self.server.received_requests().await.unwrap().len()
    }

    fn saved_bytes(&self) -> Option<Vec<u8>> {
        std::fs::read(self.home.path().join("catalog").join(CACHE_FILE)).ok()
    }
}

fn ids(held: &HeldCatalog) -> Vec<&str> {
    held.catalog
        .connections
        .iter()
        .map(|connection| connection.id.as_str())
        .collect()
}

#[test]
fn the_bundled_copy_is_complete_and_names_its_own_content() {
    let raw: Value = serde_json::from_str(BUNDLED).unwrap();
    let entries = raw["connections"].as_array().unwrap();
    let bundled = &BUNDLED_COPY.catalog;
    assert_eq!(bundled.connections.len(), entries.len());
    assert!(bundled.source.committed_at.is_some());
    assert!(!bundled.suggested().is_empty());
    let mut canonical = raw["connections"].clone();
    canonical.sort_all_objects();
    let digest = <sha2::Sha256 as sha2::Digest>::digest(serde_json::to_vec(&canonical).unwrap());
    assert_eq!(hex::encode(digest), bundled.revision);
    let checked = &BUNDLED_COPY.shared_clients;
    assert!(!checked.is_empty() && checked.len() < bundled.connections.len() / 10);
    for client in checked {
        assert_eq!(bundled.connection(&client.id).unwrap().url, client.url);
        assert!(is_address(&client.issuer), "{}", client.id);
    }
    for connection in &bundled.connections {
        assert_eq!(
            connection.checked_on().is_some(),
            connection.status == ConnectorStatus::Qualified,
            "{}",
            connection.id
        );
    }
}

#[test]
fn a_bad_entry_is_skipped_and_a_withheld_one_is_never_listed() {
    let raw = document(
        'b',
        json!([
            listed("good", json!({"checkedAt": "2026-12-27T17:41:42.206Z"})),
            listed(
                "live",
                json!({"status": "qualified", "checkedAt": "2026-12-27T17:41:42.206Z"})
            ),
            listed("undated", json!({"status": "qualified"})),
            listed("good", json!({"name": "a second entry with the same id"})),
            listed("gone", json!({})),
            listed("plain-http", json!({"url": "http://mcp.example.com/mcp"})),
            listed(
                "credentials",
                json!({"url": "https://user:secret@mcp.example.com/mcp"})
            ),
            listed("script", json!({"docs": "javascript:alert(1)"})),
            listed("router", json!({"url": "https://192.168.1.1/mcp"})),
            listed("metadata", json!({"url": "https://169.254.169.254/mcp"})),
            listed("own-host", json!({"url": "https://db.localhost/mcp"})),
            listed(
                "lookalike",
                json!({"url": "https://mcp.lin\u{435}ar.app/mcp"})
            ),
            listed("broken", json!({"status": "failed"})),
            listed("escape", json!({"summary": "red \u{1b}[31m text"})),
            listed("reordered", json!({"name": "safe \u{202e}txet"})),
            listed(
                "invisible",
                json!({"summary": "Issues.\u{e0049}\u{e0067}\u{200b}"})
            ),
            listed("split", json!({"note": "one\u{2028}two"})),
            listed("tools", json!({"enabledTools": ["two words"]})),
            listed(
                "token-on-oauth",
                json!({"token": {"url": "https://keys.example"}})
            ),
            listed(
                "token-cookie",
                json!({"auth": "bearer", "token": {"url": "https://keys.example", "headers": [{"name": "Cookie"}]}})
            ),
            listed(
                "token-unlabeled",
                json!({"auth": "bearer", "token": {"url": "https://keys.example", "headers": [{"name": "X-A"}, {"name": "X-B"}]}})
            ),
            listed(
                "keyed",
                json!({"auth": "bearer", "token": {"url": "https://keys.example", "headers": [{"name": "X-Api-Key", "label": "API key"}, {"name": "X-App-Key", "label": "App key"}]}})
            ),
            json!("not an entry"),
        ]),
        &["gone"],
    );
    let kept = copy(&raw, None).catalog.connections;
    let kept: Vec<(&str, Option<String>)> = kept
        .iter()
        .map(|entry| {
            (
                entry.id.as_str(),
                entry.checked_on().map(|on| on.to_string()),
            )
        })
        .collect();
    assert_eq!(
        kept,
        [
            ("good", None),
            ("live", Some("2026-12-27".to_owned())),
            ("undated", None),
            ("keyed", None)
        ],
        "only a dated live check counts as checked"
    );
}

#[test]
fn a_token_setting_follows_the_header_the_service_reads() {
    let settings = |change: Value| -> Vec<(String, Option<String>, Option<String>)> {
        let entry: CatalogConnection = serde_json::from_value(listed("keyed", change)).unwrap();
        entry
            .token_settings()
            .into_iter()
            .map(|setting| (setting.key, setting.label, setting.prefix))
            .collect()
    };
    let with = |headers: Value| json!({"auth": "bearer", "token": {"url": "https://keys.example", "headers": headers}});
    let usual = vec![("bearer_token_env_var".to_owned(), None, None)];
    assert!(settings(json!({})).is_empty());
    assert_eq!(settings(json!({"auth": "bearer"})), usual);
    assert_eq!(
        settings(with(json!([{"name": "Authorization", "scheme": "Bearer"}]))),
        usual
    );
    assert_eq!(
        settings(with(json!([
            {"name": "X-Api-Key", "label": "API key"},
            {"name": "Authorization", "scheme": "Token", "label": "App key"}
        ]))),
        [
            (
                "env_headers.X-Api-Key".to_owned(),
                Some("API key".to_owned()),
                None
            ),
            (
                "env_headers.Authorization".to_owned(),
                Some("App key".to_owned()),
                Some("Token ".to_owned())
            )
        ]
    );
}

#[tokio::test]
async fn a_key_with_its_own_scheme_is_sent_as_written_and_never_as_a_bearer() {
    let _lock = lock_test_env();
    let _key = EnvVarGuard::set("KEYED_AUTHORIZATION", "Apikey k-123");
    let entry: CatalogConnection = serde_json::from_value(listed(
        "keyed",
        json!({"auth": "bearer", "token": {
            "url": "https://keys.example",
            "headers": [{"name": "Authorization", "scheme": "Apikey"}]
        }}),
    ))
    .unwrap();
    let [setting] = entry.token_settings().try_into().unwrap();
    assert_eq!(setting.prefix.as_deref(), Some("Apikey "));
    let header = setting.key.strip_prefix("env_headers.").unwrap();
    let mut server = entry.server_config().unwrap();
    assert!(server.bearer_token_env_var.is_none() && server.env_headers.is_empty());
    server
        .env_headers
        .insert(header.to_owned(), "KEYED_AUTHORIZATION".to_owned());
    let sent = crate::mcp::http_client::McpHttpAuth::from_config("keyed", &server, None)
        .resolved_headers()
        .await
        .unwrap();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent["Authorization"], "Apikey k-123");
}

#[test]
fn a_search_puts_names_first_then_checked_and_featured_services() {
    let checked = json!({"status": "qualified", "checkedAt": "2026-12-27T17:41:42.206Z"});
    let plain = json!({"featured": false});
    let catalog = copy(
        &document(
            'b',
            json!([
                listed(
                    "atlas",
                    json!({"summary": "Sync Notes pages.", "category": "docs"})
                ),
                listed("board", plain.clone()),
                listed("clock", checked.clone()),
                listed("field-notes", plain),
                listed("notes", json!({"name": "Notes"})),
                listed("quick-notes", checked),
            ]),
            &[],
        ),
        None,
    )
    .catalog;
    let found = |query: &str| -> Vec<String> {
        catalog
            .search(query)
            .iter()
            .map(|connection| connection.id.clone())
            .collect()
    };
    assert_eq!(
        found("NOTES"),
        ["quick-notes", "notes", "field-notes", "atlas"]
    );
    assert_eq!(found("docs pages"), ["atlas"]);
    assert_eq!(found("notes dev"), ["quick-notes", "notes", "field-notes"]);
    assert!(found("notes absent").is_empty());
    assert_eq!(
        found(""),
        [
            "clock",
            "quick-notes",
            "atlas",
            "notes",
            "board",
            "field-notes"
        ]
    );
    let suggested: Vec<&str> = catalog
        .suggested()
        .iter()
        .map(|connection| connection.id.as_str())
        .collect();
    assert_eq!(suggested, ["clock", "quick-notes", "atlas", "notes"]);
}

#[tokio::test]
async fn a_refresh_saves_the_served_copy_then_confirms_it_without_a_body() {
    let fixture = Fixture::start().await;
    let (place, config) = (&fixture.place, Config::default());
    assert_eq!(ids(&place.read()), ["shipped"]);
    let served = document('b', json!([listed("tracker", json!({}))]), &["shipped"]);
    fixture
        .answer(ResponseTemplate::new(200).set_body_json(&served))
        .await;

    let first = place.refreshed(&config).await;
    assert_eq!(
        ids(&first),
        ["tracker"],
        "the copy that came with the release may not bring back what the service withholds"
    );
    assert!(first.confirmed_at.is_some());
    let requests = fixture.server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].url.query(), None);
    let shipped = format!("\"{}\"", SHIPPED.catalog.revision);
    assert_eq!(requests[0].headers["if-none-match"], shipped.as_str());
    let mut names: Vec<&str> = requests[0]
        .headers
        .keys()
        .map(header::HeaderName::as_str)
        .collect();
    names.sort_unstable();
    assert_eq!(names, ["accept", "host", "if-none-match", "user-agent"]);

    assert_eq!(ids(&place.refreshed(&config).await), ["tracker"]);
    assert_eq!(
        fixture.asked().await,
        1,
        "a copy confirmed within the hour is not asked about again"
    );

    let earlier = Utc::now() - TimeDelta::minutes(61);
    save(place, earlier, &served);
    fixture.server.reset().await;
    Mock::given(method("GET"))
        .and(path(SERVICE_PATH))
        .and(sent(
            "if-none-match",
            format!("\"{}\"", "b".repeat(64)).as_str(),
        ))
        .respond_with(ResponseTemplate::new(304))
        .expect(1)
        .mount(&fixture.server)
        .await;
    let confirmed = place.refreshed(&config).await;
    assert_eq!(ids(&confirmed), ["tracker"]);
    assert!(confirmed.confirmed_at.unwrap() > earlier + TimeDelta::hours(1));
}

#[tokio::test]
async fn an_unusable_answer_leaves_the_held_copy_alone() {
    let fixture = Fixture::start().await;
    let (place, config) = (&fixture.place, Config::default());
    let kept = document('c', json!([listed("tracker", json!({}))]), &["shipped"]);
    let usable = |change: Value| {
        let mut body = document('d', json!([listed("other", json!({}))]), &[]);
        for (key, value) in change.as_object().unwrap() {
            body[key] = value.clone();
        }
        ResponseTemplate::new(200).set_body_json(body)
    };
    for (case, answer) in [
        ("missing", ResponseTemplate::new(404)),
        ("not attached", ResponseTemplate::new(503)),
        (
            "moved",
            ResponseTemplate::new(302).insert_header("location", "https://elsewhere.example/"),
        ),
        (
            "a page",
            ResponseTemplate::new(200).set_body_string("<!doctype html>"),
        ),
        ("a newer schema", usable(json!({"schema": 2}))),
        ("no digest", usable(json!({"revision": "latest"}))),
        ("no withheld list", usable(json!({"withheld": null}))),
        ("nothing usable", usable(json!({"connections": [{}]}))),
        (
            "too large",
            ResponseTemplate::new(200).set_body_string(" ".repeat(MAX_DOCUMENT_BYTES + 1)),
        ),
    ] {
        fixture.answer(answer).await;
        let _ = std::fs::remove_file(place.path.as_deref().unwrap());
        assert_eq!(
            ids(&place.refreshed(&config).await),
            ["shipped"],
            "{case}: with nothing saved the bundled copy stays"
        );
        assert_eq!(fixture.saved_bytes(), None, "{case}");

        save(place, Utc::now() - TimeDelta::hours(2), &kept);
        let before = fixture.saved_bytes();
        assert_eq!(ids(&place.refreshed(&config).await), ["tracker"], "{case}");
        assert_eq!(fixture.saved_bytes(), before, "{case}");
        assert_eq!(
            fixture.asked().await,
            2,
            "{case}: asked once each time, and never followed elsewhere"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn a_service_that_never_answers_is_given_up_on() {
    let _lock = lock_test_env();
    let _proxy = EnvVarGuard::set("NO_PROXY", "*");
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let home = tempfile::tempdir().unwrap();
    let place = Place {
        service: format!("http://{}", listener.local_addr().unwrap()),
        path: Some(home.path().join(CACHE_FILE)),
        bundled: &SHIPPED,
    };
    let started = tokio::time::Instant::now();
    assert!(place.refresh(None).await.is_err());
    assert!(started.elapsed() <= REFRESH_TIMEOUT + Duration::from_secs(1));
    assert!(!home.path().join(CACHE_FILE).exists());
}

#[tokio::test]
async fn the_newer_copy_from_this_service_is_the_one_held() {
    let fixture = Fixture::start().await;
    let place = &fixture.place;
    let shipped_at = SHIPPED.catalog.source.committed_at.unwrap();
    let served = document('e', json!([listed("tracker", json!({}))]), &[]);
    let after = shipped_at + TimeDelta::days(1);
    save(place, after, &served);
    assert_eq!(ids(&place.read()), ["tracker"]);
    save(place, shipped_at - TimeDelta::days(1), &served);
    assert_eq!(ids(&place.read()), ["shipped"], "an older copy gives way");
    let elsewhere = Place {
        service: "https://elsewhere.example".to_owned(),
        ..place.clone()
    };
    save(&elsewhere, after, &served);
    assert_eq!(ids(&place.read()), ["shipped"], "another service's copy");
    std::fs::write(place.path.as_deref().unwrap(), "{").unwrap();
    assert_eq!(ids(&place.read()), ["shipped"], "a damaged copy");

    let now = Utc::now();
    for (age, due) in [(0, false), (59, false), (61, true), (-5, true)] {
        let held = copy(&served, Some(now - TimeDelta::minutes(age)));
        assert_eq!(held.is_due(now), due, "{age} minutes old");
    }
    assert!(SHIPPED.is_due(now));
}

#[test]
fn what_a_release_withholds_comes_back_only_with_a_newer_check() {
    let mut shipped = document(
        'a',
        json!([listed("tracker", json!({}))]),
        &["forge", "shop", "undated"],
    );
    shipped["source"]["committedAt"] = json!("2026-12-27T12:00:00Z");
    let served = document(
        'b',
        json!([
            listed("tracker", json!({})),
            listed("forge", json!({"checkedAt": "2026-12-20T12:00:00Z"})),
            listed("shop", json!({"checkedAt": "2026-12-28T12:00:00Z"})),
            listed("undated", json!({})),
        ]),
        &["gone"],
    );
    let held = newer_copy(
        &copy(&shipped, None),
        Some(copy(&served, "2026-12-29T12:00:00Z".parse().ok())),
    );
    assert_eq!(ids(&held), ["tracker", "shop"]);
    assert_eq!(
        held.catalog.withheld,
        BTreeSet::from(["forge", "gone", "undated"].map(str::to_owned))
    );
}

#[tokio::test]
async fn nothing_is_sent_where_policy_or_the_person_turned_it_off() {
    let fixture = Fixture::start().await;
    fixture.answer(ResponseTemplate::new(404)).await;
    let place = &fixture.place;
    for default in [DecisionToml::Deny, DecisionToml::Prompt] {
        let policy = NetworkPolicyDecider::new(
            NetworkPolicy {
                default,
                ..NetworkPolicy::default()
            },
            None,
        );
        assert!(place.refresh(Some(&policy)).await.is_err());
    }
    let on = Config::default();
    assert!(place.may_refresh(&on));
    let mut off = Config::default();
    off.catalog = Some(codewhale_runtime::config::CatalogConfig {
        auto_refresh: false,
    });
    place.refreshed(&off).await;
    assert!(!place.spawn_refresh(&off, &SHIPPED));
    for name in ["DO_NOT_TRACK", "CI"] {
        let _switch = EnvVarGuard::set(name, "1");
        place.refreshed(&on).await;
        assert!(!place.spawn_refresh(&on, &SHIPPED), "{name}");
    }
    assert_eq!(fixture.asked().await, 0);
}

#[tokio::test]
async fn a_background_refresh_runs_once_and_waits_after_a_failure() {
    let fixture = Fixture::start().await;
    let config = Config::default();
    fixture.answer(ResponseTemplate::new(503)).await;
    let ask = |place: &Place| place.spawn_refresh(&config, &place.read());
    let settled = async |place: &Place| {
        for _ in 0..500 {
            if !ask(place) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("the background refresh did not settle");
    };
    assert!(ask(&fixture.place));
    assert!(ask(&fixture.place), "one already runs");
    settled(&fixture.place).await;
    assert_eq!(fixture.asked().await, 1);
    assert!(!ask(&fixture.place), "a failure is not hammered");
    assert_eq!(ids(&fixture.place.read()), ["shipped"]);

    let second = MockServer::start().await;
    let place = Place {
        service: second.uri(),
        ..fixture.place.clone()
    };
    let served = document('b', json!([listed("tracker", json!({}))]), &[]);
    Mock::given(method("GET"))
        .and(path(SERVICE_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_json(served))
        .expect(1)
        .mount(&second)
        .await;
    assert!(ask(&place));
    settled(&place).await;
    assert_eq!(ids(&place.read()), ["tracker"]);
}

#[test]
fn an_added_entry_keeps_its_reviewed_address_and_replaces_nothing() {
    let home = tempfile::tempdir().unwrap();
    let config = home.path().join("mcp.json");
    let entry = |id: &str, change: Value| -> CatalogConnection {
        serde_json::from_value(listed(id, change)).unwrap()
    };
    let bank = entry("bank", json!({"enabledTools": ["read_balance"]}));
    let add = |connection: &CatalogConnection, name: Option<&str>| {
        connection.add_to(&config, name, connection.server_config().unwrap())
    };
    let added = |name: &str| CatalogAdd::Added(name.to_owned());
    let present = |name: &str| CatalogAdd::AlreadyPresent(name.to_owned());
    assert_eq!(add(&bank, None).unwrap(), added("bank"));
    let written: Value = serde_json::from_slice(&std::fs::read(&config).unwrap()).unwrap();
    assert_eq!(
        written["servers"]["bank"]["url"],
        "https://mcp.bank.example/mcp"
    );
    assert_eq!(
        written["servers"]["bank"]["enabled_tools"],
        json!(["read_balance"])
    );
    assert_eq!(add(&bank, None).unwrap(), present("bank"));
    assert_eq!(add(&bank, Some("work")).unwrap(), added("work"));

    std::fs::write(
        &config,
        json!({"servers": {
            "forge": {"url": "https://mcp.forge.example/older"},
            "issues": {"url": "https://MCP.tracker.example:443/mcp"}
        }})
        .to_string(),
    )
    .unwrap();
    let before = std::fs::read(&config).unwrap();
    let taken = add(&entry("forge", json!({})), None)
        .unwrap_err()
        .to_string();
    assert!(taken.contains("--from-catalog forge"), "{taken}");
    assert_eq!(
        add(&entry("tracker", json!({})), None).unwrap(),
        present("issues")
    );
    assert_eq!(std::fs::read(&config).unwrap(), before);
}

#[test]
fn a_listing_names_the_servers_set_up_at_each_address() {
    let servers: std::collections::HashMap<String, McpServerConfig> =
        serde_json::from_value(json!({
            "issues": {"url": "https://mcp.tracker.example/mcp"},
            "more-issues": {"url": "https://mcp.tracker.example/mcp"},
            "lookalike": {"url": "https://mcp.forge.example/other"},
            "local": {"command": "node", "url": "https://mcp.shop.example/mcp"}
        }))
        .unwrap();
    let entries = json!([
        listed("forge", json!({})),
        listed("shop", json!({})),
        listed("tracker", json!({})),
    ]);
    let held = copy(&document('b', entries, &["gone"]), None);
    let listing = serde_json::to_value(held.listing(&servers)).unwrap();
    assert_eq!(listing["origin"], "bundled");
    assert_eq!(listing["schema"], 1);
    assert_eq!(listing["withheld"], json!(["gone"]));
    let rows = listing["connections"].as_array().unwrap();
    for (row, expected) in rows
        .iter()
        .zip([json!([]), json!([]), json!(["issues", "more-issues"])])
    {
        assert_eq!(row["servers"], expected, "{row}");
        assert_eq!(row["configured"], expected != json!([]), "{row}");
    }

    let listing = serde_json::to_value(BUNDLED_COPY.listing(&servers)).unwrap();
    let raw: Value = serde_json::from_str(BUNDLED).unwrap();
    let rows = listing["connections"].as_array().unwrap();
    for (row, served) in rows.iter().zip(raw["connections"].as_array().unwrap()) {
        for (key, value) in served.as_object().unwrap() {
            let shown = &row[key];
            if key == "checkedAt" {
                let instant = |at: &Value| at.as_str().unwrap().parse::<DateTime<Utc>>().unwrap();
                assert_eq!(instant(shown), instant(value));
            } else {
                assert_eq!(
                    shown, value,
                    "a client reads a listed entry as a served one"
                );
            }
        }
    }
}
