use super::*;

const SEATS: [&str; 6] = [
    "customize.plugins.detail",
    "conversation.composer.dock",
    "conversation.chat.node",
    "workpane.panel",
    "sidebar.section",
    "command.row",
];

const CONSUMER_BRIDGE_KEYS: [&str; 7] = [
    "kind",
    "dsh_version",
    "cordis_version",
    "compatibility_digest",
    "declared_range",
    "matched_version",
    "admission",
];

const CONSUMER_REFUSALS: [(u16, &str); 6] = [
    (404, "plugin_ui_not_declared"),
    (404, "plugin_ui_seat_not_admitted"),
    (400, "plugin_ui_unsupported"),
    (422, "plugin_ui_seat_unsupported"),
    (400, "plugin_ui_seat_unknown"),
    (404, "plugin_ui_file_not_reviewed"),
];

const DSH_CLIENT: &str = "const react = require(\"react\");\n\
const util = require(\"./util\");\n\
const keys = [\"sidebar.right.pane.tab\", \"settings.section\", \"contextMenu.icon\"];\n\
exports.apply = function apply(ctx) { return [react, util.v, keys, ctx]; };\n";

fn write_dsh_package(dir: &Path, name: &str, client: &str) -> Result<PathBuf> {
    let package = dir.join(name);
    fs::create_dir_all(package.join("lib"))?;
    fs::write(
        package.join("package.json"),
        serde_json::json!({
            "name": format!("@demo/{name}"),
            "version": "1.0.0",
            "exports": { "./client": { "default": "./lib/client.js" } },
            "dsh": {
                "bundle": { "patch": "./cordis.patch.yml" },
                "client": { "platform": "web" }
            }
        })
        .to_string(),
    )?;
    fs::write(
        package.join("cordis.patch.yml"),
        "- insert:\n  - id: skills\n    name: \"@deepseek-ai/dsh-skill-filesystem\"\n    config:\n      customSkillDirs:\n        - ./skills\n",
    )?;
    fs::create_dir_all(package.join("skills/greet"))?;
    fs::write(
        package.join("skills/greet/SKILL.md"),
        "---\nname: greet\ndescription: Greets a person\n---\nSay hi.\n",
    )?;
    fs::write(package.join("lib/client.js"), client)?;
    fs::write(package.join("lib/util.js"), "exports.v = 1;\n")?;
    Ok(package)
}

fn write_dsh_root_entry_package(dir: &Path, name: &str) -> Result<PathBuf> {
    let package = dir.join(name);
    fs::create_dir_all(&package)?;
    fs::write(
        package.join("package.json"),
        serde_json::json!({
            "name": format!("@demo/{name}"),
            "version": "1.0.0",
            "exports": { "./client": { "default": "./client.js" } },
            "dsh": {
                "bundle": { "patch": "./cordis.patch.yml" },
                "client": { "platform": "web" }
            }
        })
        .to_string(),
    )?;
    fs::write(
        package.join("cordis.patch.yml"),
        "- insert:\n  - id: skills\n    name: \"@deepseek-ai/dsh-skill-filesystem\"\n    config:\n      customSkillDirs:\n        - ./skills\n",
    )?;
    fs::create_dir_all(package.join("skills/greet"))?;
    fs::write(
        package.join("skills/greet/SKILL.md"),
        "---\nname: greet\ndescription: Greets a person\n---\nSay hi.\n",
    )?;
    fs::write(
        package.join("client.js"),
        "var util = require(\"./util\");\n\
exports.apply = function apply(ctx) { return [util.v, [\"sidebar.right.pane.tab\"], ctx]; };\n",
    )?;
    fs::write(package.join("util.js"), "exports.v = 1;\n")?;
    Ok(package)
}

fn write_native_ui_bundle(dir: &Path, name: &str) -> Result<PathBuf> {
    let bundle = write_plugin_source_bundle(dir, name)?;
    fs::write(
        bundle.join("package.json"),
        serde_json::json!({
            "name": name,
            "version": "1.0.0",
            "exports": { "./client": "./client.js" },
            "dsh": { "client": { "platform": "web" } }
        })
        .to_string(),
    )?;
    fs::write(bundle.join("client.js"), "window.__native = true;\n")?;
    Ok(bundle)
}

async fn send_json_ok(request: reqwest::RequestBuilder, step: &str) -> Result<serde_json::Value> {
    let response = request.send().await?;
    let status = response.status();
    let body = response.text().await?;
    anyhow::ensure!(status.is_success(), "{step} failed with {status}: {body}");
    Ok(serde_json::from_str(&body)?)
}

pub(super) async fn install_active(
    client: &reqwest::Client,
    base: &str,
    source: String,
) -> Result<serde_json::Value> {
    let install = send_json_ok(
        client
            .post(format!("{base}/install"))
            .json(&serde_json::json!({ "source": source })),
        "install plugin",
    )
    .await?;
    let name = install["name"]
        .as_str()
        .expect("installed name")
        .to_string();
    let detail = send_json_ok(client.get(format!("{base}/{name}")), "get plugin detail").await?;
    let token = detail["review"]["token"].as_str().unwrap().to_string();
    let _ = send_json_ok(
        client
            .post(format!("{base}/{name}/trust"))
            .json(&serde_json::json!({ "token": token })),
        "trust plugin",
    )
    .await?;
    let enabled = send_json_ok(
        client.post(format!("{base}/{name}/enable")),
        "enable plugin",
    )
    .await?;
    assert_eq!(enabled["state"], "active", "{enabled}");
    Ok(serde_json::json!({ "name": name, "path": detail["path"] }))
}

async fn ui(
    client: &reqwest::Client,
    base: &str,
    name: &str,
    query: &str,
) -> Result<(u16, serde_json::Value)> {
    let response = client
        .get(format!("{base}/{name}/ui?{query}"))
        .send()
        .await?;
    let status = response.status().as_u16();
    Ok((status, response.json().await?))
}

async fn mutate(client: &reqwest::Client, url: String) -> Result<(StatusCode, String)> {
    let response = client.post(url).send().await?;
    Ok((response.status(), response.text().await?))
}

fn refusal(status: u16, body: &serde_json::Value) -> (u16, String) {
    (
        status,
        body["error"]["code"].as_str().unwrap_or("").to_string(),
    )
}

fn assert_consumer_contract(name: &str, minted: &serde_json::Value, seat: &str, key: &str) {
    assert_eq!(minted["slot"], seat);
    assert_eq!(minted["dsh_slot"], key);
    assert!(SEATS.contains(&minted["slot"].as_str().unwrap()));
    let key = minted["dsh_slot"].as_str().unwrap();
    assert!(key.len() <= 128 && key.chars().next().unwrap().is_ascii_alphanumeric());
    assert!(
        key.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
    );
    let bridge = minted["bridge"].as_object().expect("bridge object");
    assert_eq!(bridge["kind"], "dsh-client");
    for (field, value) in bridge {
        assert!(CONSUMER_BRIDGE_KEYS.contains(&field.as_str()), "{field}");
        assert!(
            value
                .as_str()
                .is_some_and(|v| !v.is_empty() && v.len() <= 128)
        );
    }
    assert!(bridge.contains_key("dsh_version"));
    let base = minted["base"].as_str().unwrap();
    assert!(base.starts_with("http://127.0.0.1:"));
    assert!(base.ends_with(&format!(
        "/v1/apps/plugins/{}/ui/",
        urlencoding::encode(name)
    )));
    let entry = minted["entry"].as_str().unwrap();
    assert!(!entry.is_empty() && entry.len() <= 512 && !entry.contains(".."));
    assert!(
        minted["revision"]
            .as_str()
            .is_some_and(|r| r.starts_with('"'))
    );
}

#[tokio::test]
async fn bundled_agent_teams_reviews_and_opens_the_current_thread() -> Result<()> {
    let Some(node) =
        codewhale_engine::extension_host::test_support::node_for_tests("cold_plugin_route")
    else {
        return Ok(());
    };
    let _policy = codewhale_plugins::activation::TestPolicyGuard::extension_host(true);
    let mut fixture =
        codewhale_engine::extension_host::test_support::FixturePlugins::new(&[]).await;
    let manager = fixture.manager(node);
    let _manager_guard =
        codewhale_engine::extension_host::TestManagerGuard::install(manager.clone());
    let temp = tempfile::tempdir()?;
    fixture.config.builtin_plugin_dirs = vec![
        codewhale_plugins::builtin::materialize_at_home(temp.path())?
            .context("bundled Agent Teams")?,
    ];
    let mut config = Config::default().with_legacy_root(
        Some("route-fixture".into()),
        Some("http://127.0.0.1:1/v1".into()),
    );
    config.set_feature("extension_host", true)?;
    let (addr, _, handle) = spawn_test_server_with_root_token_mobile_workspace_and_overrides(
        temp.path().join("runtime"),
        temp.path().join("sessions"),
        None,
        false,
        fixture.workspace().to_path_buf(),
        TestServerOverrides {
            config: Some(config),
            plugin_discovery: Some(
                codewhale_plugins::PluginDiscoveryContext::from_config_and_environment(
                    &fixture.config,
                    codewhale_plugins::HostEnvironment::from_entries(Vec::new()),
                ),
            ),
            ..TestServerOverrides::default()
        },
    )
    .await?
    .context("cold plugin route requires loopback")?;
    let client = codewhale_release::tls::reqwest_client();
    let base = format!("http://{addr}/v1/apps/plugins");
    let plugin = format!("{base}/agent-teams");
    let query = "slot=workpane.panel&dsh_slot=sidebar.right.pane.tab";
    let route = format!("{plugin}/routes/plugins/dsh-agent-teams/state");
    let detail = send_json_ok(client.get(&plugin), "review").await?;
    assert_eq!(detail["native_service_state"], "needs_review");
    assert_eq!(detail["trust_status"], "not-reviewed");
    assert_eq!(detail["active"], false);
    let (_, preview) = ui(&client, &base, "agent-teams", query).await?;
    let preview_rev = preview["revision"].as_str().context("preview")?;
    let denied = client
        .get(&route)
        .header("If-Match", preview_rev)
        .send()
        .await?;
    assert_eq!(denied.status(), StatusCode::FORBIDDEN);
    send_json_ok(
        client
            .post(format!("{plugin}/trust"))
            .json(&serde_json::json!({
                "token": detail["review"]["token"],
                "host_services_token": detail["review"]["host_services"]["token"],
            })),
        "trust",
    )
    .await?;
    send_json_ok(client.post(format!("{plugin}/enable")), "enable").await?;
    let (_, grant) = ui(&client, &base, "agent-teams", query).await?;
    let rev = grant["revision"].as_str().context("grant")?;
    let thread = send_json_ok(
        client
            .post(format!("http://{addr}/v1/threads"))
            .json(&serde_json::json!({})),
        "create local conversation",
    )
    .await?;
    let id = thread["id"].as_str().context("conversation id")?;
    for suffix in [String::new(), format!("?session={id}&session={id}")] {
        let response = client
            .get(format!("{route}{suffix}"))
            .header("If-Match", rev)
            .send()
            .await?;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    }
    let state = send_json_ok(
        client
            .get(format!("{route}?session={id}&summary=1"))
            .header("If-Match", rev),
        "read current team",
    )
    .await?;
    assert_eq!(state, serde_json::json!({"teams":[]}));
    assert!(manager.spawn_attempts() > 0);
    send_json_ok(client.post(format!("{plugin}/disable")), "disable").await?;
    let stale = client
        .get(format!("{route}?session={id}"))
        .header("If-Match", rev)
        .send()
        .await?;
    assert_eq!(stale.status(), StatusCode::PRECONDITION_FAILED);
    handle.abort();
    Ok(())
}

#[tokio::test]
async fn cold_plugin_route_activates_only_the_granted_service() -> Result<()> {
    let Some(node) =
        codewhale_engine::extension_host::test_support::node_for_tests("cold_plugin_route")
    else {
        return Ok(());
    };
    let _policy = codewhale_plugins::activation::TestPolicyGuard::extension_host(true);
    let fixture = codewhale_engine::extension_host::test_support::FixturePlugins::new(&[]).await;
    let manager = fixture.manager(node);
    let _manager_guard =
        codewhale_engine::extension_host::TestManagerGuard::install(manager.clone());
    let temp = tempfile::tempdir()?;
    let mut config = Config::default().with_legacy_root(
        Some("route-fixture".into()),
        Some("http://127.0.0.1:1/v1".into()),
    );
    config.set_feature("extension_host", true)?;
    let (addr, _, handle) = spawn_test_server_with_root_token_mobile_workspace_and_overrides(
        temp.path().join("runtime"),
        temp.path().join("sessions"),
        None,
        false,
        fixture.workspace().to_path_buf(),
        TestServerOverrides {
            config: Some(config),
            plugin_discovery: Some(
                codewhale_plugins::PluginDiscoveryContext::from_config_and_environment(
                    &fixture.config,
                    codewhale_plugins::HostEnvironment::from_entries(Vec::new()),
                ),
            ),
            ..TestServerOverrides::default()
        },
    )
    .await?
    .context("cold plugin route requires loopback")?;
    let client = codewhale_release::tls::reqwest_client();
    let base = format!("http://{addr}/v1/apps/plugins");
    let mut installed_names = Vec::new();
    for (name, backend) in [
        (
            "panel-route",
            r#"export const inject = ['webServer']
export function apply(ctx) {
    let visits = 0
    ctx.webServer.register({kind: 'exact', path: '/api/state', handler(req, res) {
        res.writeHead(200, {'content-type': 'application/json'})
        res.end(JSON.stringify({visits: ++visits}))
    }})
}"#,
        ),
        (
            "panel-refused",
            "export function apply() { throw new Error('fixture refused activation') }",
        ),
    ] {
        let package = write_dsh_package(temp.path(), name, DSH_CLIENT)?;
        fs::write(
            package.join("cordis.patch.yml"),
            "- insert:\n  - id: backend\n    name: ./backend.mjs\n",
        )?;
        fs::write(package.join("backend.mjs"), backend)?;
        let installed =
            install_active(&client, &base, format!("dsh:{}", package.display())).await?;
        installed_names.push(installed["name"].as_str().unwrap().to_owned());
    }
    let ready = &installed_names[0];
    let refused = &installed_names[1];
    let (status, grant) = ui(&client, &base, ready, "slot=workpane.panel").await?;
    assert_eq!(status, 200, "{grant}");
    let ready_revision = grant["revision"].as_str().unwrap();
    let service_url = format!("{base}/{ready}/service");
    let initial = send_json_ok(
        client.get(&service_url).header("If-Match", ready_revision),
        "cold service",
    )
    .await?;
    assert_eq!(
        initial,
        serde_json::json!({"state":"not_started","revision":ready_revision})
    );
    assert_eq!(manager.spawn_attempts(), 0);
    let mut starts = None;
    for visits in [1, 2] {
        let response = client
            .get(format!("{base}/{ready}/routes/api/state"))
            .header("If-Match", grant["revision"].as_str().unwrap())
            .send()
            .await?;
        let status = response.status();
        let body: Value = response.json().await?;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["visits"], visits);
        let current = manager.spawn_attempts();
        assert!(current > 0);
        assert_eq!(*starts.get_or_insert(current), current);
    }

    for (name, expected) in [(ready, "active"), (refused, "not_started")] {
        let detail = send_json_ok(client.get(format!("{base}/{name}")), "native state").await?;
        assert_eq!(detail["native_service_state"], expected);
    }
    let (status, grant) = ui(&client, &base, refused, "slot=workpane.panel").await?;
    assert_eq!(status, 200, "{grant}");
    let response = client
        .get(format!("{base}/{refused}/routes/api/state"))
        .header("If-Match", grant["revision"].as_str().unwrap())
        .send()
        .await?;
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    let detail = send_json_ok(
        client.get(format!("{base}/{refused}")),
        "failed service state",
    )
    .await?;
    assert_eq!(detail["native_service_state"], "failed");
    let failed = send_json_ok(
        client
            .get(format!("{base}/{refused}/service"))
            .header("If-Match", grant["revision"].as_str().unwrap()),
        "refused service",
    )
    .await?;
    assert_eq!(failed["state"], "failed");
    assert!(
        failed["reason"].as_str().is_some_and(|s| !s.is_empty()),
        "{failed}"
    );
    let active = send_json_ok(
        client.get(&service_url).header("If-Match", ready_revision),
        "activated service",
    )
    .await?;
    assert_eq!(active["state"], "active");
    let before_disable = manager.attached_engines();
    send_json_ok(
        client.post(format!("{base}/{ready}/disable")),
        "disable routed plugin",
    )
    .await?;
    assert_eq!(manager.attached_engines() + 1, before_disable);
    assert_eq!(
        client
            .get(&service_url)
            .header("If-Match", ready_revision)
            .send()
            .await?
            .status(),
        StatusCode::PRECONDITION_FAILED
    );
    handle.abort();
    manager.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn plugin_ui_dsh_client_serves_admitted_seats_and_denies_and_revokes() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("runtime");
    let workspace = tmp.path().join("ws");
    fs::create_dir_all(&root)?;
    let package = write_dsh_package(tmp.path(), "panel", DSH_CLIENT)?;
    fs::write(
        package.join("lib/util.js"),
        "require('./client'); exports.v = require('./data.json').value + require('mapped').value; if (require('react-dom/client').id !== 'react-dom/client' || require('react/jsx-runtime').id !== 'react/jsx-runtime') throw new Error('host subpath mismatch');",
    )?;
    fs::write(package.join("lib/data.json"), r#"{"value":-2}"#)?;
    fs::create_dir_all(package.join("node_modules/mapped"))?;
    fs::write(
        package.join("node_modules/mapped/package.json"),
        r#"{"main":"./selected.cjs","exports":{".":{"import":"./selected.cjs","default":"./missing.cjs"}}}"#,
    )?;
    fs::write(
        package.join("node_modules/mapped/selected.cjs"),
        "exports.value = 3;",
    )?;

    let Some((addr, handle)) = spawn_plugin_api_server(root, workspace).await? else {
        return Ok(());
    };
    let client = codewhale_release::tls::reqwest_client();
    let base = format!("http://{addr}/v1/apps/plugins");
    let installed = install_active(&client, &base, format!("dsh:{}", package.display())).await?;
    let name = installed["name"].as_str().unwrap().to_string();
    let listed = send_json_ok(client.get(format!("{base}/{name}")), "get plugin detail").await?;
    assert_eq!(
        listed["ui_slots"],
        serde_json::json!([
            { "slot": "customize.plugins.detail", "dsh_slot": "settings.section" },
            { "slot": "workpane.panel", "dsh_slot": "sidebar.right.pane.tab" },
        ]),
        "{listed}"
    );
    assert!(listed.get("ui_slots_unavailable").is_none(), "{listed}");

    let (status, panel) = ui(&client, &base, &name, "slot=workpane.panel").await?;
    assert_eq!(status, 200, "{panel}");
    assert_consumer_contract(&name, &panel, "workpane.panel", "sidebar.right.pane.tab");
    assert_eq!(panel["entry"], "__codewhale_dsh_bootstrap.js");
    let (status, detail) = ui(&client, &base, &name, "slot=customize.plugins.detail").await?;
    assert_eq!(status, 200, "{detail}");
    assert_consumer_contract(
        &name,
        &detail,
        "customize.plugins.detail",
        "settings.section",
    );
    let (status, explicit) = ui(
        &client,
        &base,
        &name,
        "slot=workpane.panel&dsh_slot=sidebar.right.pane.tab",
    )
    .await?;
    assert_eq!(status, 200, "{explicit}");

    for (query, expected) in [
        ("slot=sidebar.section", (404, "plugin_ui_seat_not_admitted")),
        ("slot=command.row", (404, "plugin_ui_seat_not_admitted")),
        (
            "slot=workpane.panel&dsh_slot=main.page-menu",
            (404, "plugin_ui_seat_not_admitted"),
        ),
        (
            "slot=workpane.panel&dsh_slot=settings.section",
            (404, "plugin_ui_seat_not_admitted"),
        ),
        (
            "slot=workpane.panel&dsh_slot=contextMenu.icon",
            (422, "plugin_ui_seat_unsupported"),
        ),
        ("slot=chat.node", (400, "plugin_ui_seat_unknown")),
        ("dsh_slot=settings.section", (400, "plugin_ui_seat_unknown")),
        (
            "slot=workpane.panel&dsh_slot=..%2Fx",
            (400, "plugin_ui_dsh_slot_invalid"),
        ),
    ] {
        let (status, body) = ui(&client, &base, &name, query).await?;
        let (status, code) = refusal(status, &body);
        assert_eq!((status, code.as_str()), expected, "{query}: {body}");
        assert!(
            CONSUMER_REFUSALS.contains(&(status, code.as_str()))
                || code == "plugin_ui_dsh_slot_invalid",
            "{query}"
        );
    }

    let revision = panel["revision"].as_str().unwrap().to_string();
    let asset_url = format!(
        "{}{}",
        panel["base"].as_str().unwrap(),
        panel["entry"].as_str().unwrap()
    );
    let served = client
        .get(&asset_url)
        .header("If-Match", &revision)
        .send()
        .await?;
    assert_eq!(served.status(), StatusCode::OK);
    assert!(
        served
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.starts_with("text/javascript"))
    );
    let bootstrap = served.text().await?;
    assert!(bootstrap.contains("\"source/lib/util.js\""));
    assert!(!bootstrap.contains("Bearer"));
    match bootstrap_loads_in_node(&bootstrap) {
        Some(out) => {
            let out: serde_json::Value = serde_json::from_str(&out)?;
            assert_eq!(out["apply"], "function");
            assert_eq!(out["out"][0]["id"], "react");
            assert_eq!(out["out"][1], 1);
        }
        None => eprintln!("node is unavailable; the bootstrap execution check was skipped"),
    }

    let asset_base = panel["base"].as_str().unwrap().to_string();
    let missing = client.get(&asset_url).send().await?;
    assert_eq!(missing.status(), StatusCode::PRECONDITION_REQUIRED);
    let wrong = client
        .get(&asset_url)
        .header("If-Match", "\"not-a-revision\"")
        .send()
        .await?;
    assert_eq!(wrong.status(), StatusCode::PRECONDITION_FAILED);
    for outside in [
        "package.json",
        "source/package.json",
        "source/lib/index.cjs",
        "source/lib/util.js",
    ] {
        let response = client
            .get(format!("{asset_base}{outside}"))
            .header("If-Match", &revision)
            .send()
            .await?;
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{outside}");
        let body: serde_json::Value = response.json().await?;
        assert_eq!(body["error"]["code"], "plugin_ui_file_not_reviewed");
    }
    let traversal = client
        .get(format!("{asset_base}%2e%2e/%2e%2e/etc/passwd"))
        .header("If-Match", &revision)
        .send()
        .await?;
    assert!(traversal.status().is_client_error());

    let route = format!("{base}/{name}/routes/api/state");
    let routed = client
        .post(&route)
        .header("If-Match", &revision)
        .send()
        .await?;
    assert_eq!(routed.status(), StatusCode::SERVICE_UNAVAILABLE);
    let body: serde_json::Value = routed.json().await?;
    assert_eq!(body["error"]["code"], "plugin_host_unavailable");
    assert_eq!(
        client.post(&route).send().await?.status(),
        StatusCode::PRECONDITION_REQUIRED
    );
    assert_eq!(
        client
            .post(&route)
            .header("If-Match", "\"not-a-revision\"")
            .send()
            .await?
            .status(),
        StatusCode::PRECONDITION_FAILED
    );
    assert_eq!(
        client
            .post(format!("{base}/other/routes/api/state"))
            .header("If-Match", &revision)
            .send()
            .await?
            .status(),
        StatusCode::PRECONDITION_FAILED
    );
    assert!(
        client
            .post(format!("{base}/{name}/routes/%2e%2e/x"))
            .header("If-Match", &revision)
            .send()
            .await?
            .status()
            .is_client_error()
    );

    let (status, body) = mutate(&client, format!("{base}/{name}/disable")).await?;
    assert_eq!(status, StatusCode::OK, "{body}");
    for url in [&asset_url, &route] {
        let response = client.get(url).header("If-Match", &revision).send().await?;
        assert_eq!(response.status(), StatusCode::PRECONDITION_FAILED, "{url}");
    }
    let (status, body) = mutate(&client, format!("{base}/{name}/enable")).await?;
    assert_eq!(status, StatusCode::OK, "{body}");
    let stale = client
        .get(&asset_url)
        .header("If-Match", &revision)
        .send()
        .await?;
    assert_eq!(stale.status(), StatusCode::PRECONDITION_FAILED);

    let (status, again) = ui(&client, &base, &name, "slot=workpane.panel").await?;
    assert_eq!(status, 200, "{again}");
    let again_revision = again["revision"].as_str().unwrap().to_string();
    assert_ne!(again_revision, revision);
    let staged = PathBuf::from(installed["path"].as_str().unwrap()).join("source/lib/util.js");
    let live = client
        .get(&asset_url)
        .header("If-Match", &again_revision)
        .send()
        .await?;
    assert_eq!(live.status(), StatusCode::OK);
    fs::write(&staged, "exports.v = 2;\n")?;
    let tampered = client
        .get(&asset_url)
        .header("If-Match", &again_revision)
        .send()
        .await?;
    assert_eq!(tampered.status(), StatusCode::PRECONDITION_FAILED);

    handle.abort();
    Ok(())
}

#[tokio::test]
async fn plugin_ui_dsh_bootstrap_resolves_relative_requires_from_a_root_entry() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("runtime");
    let workspace = tmp.path().join("ws");
    fs::create_dir_all(&root)?;
    let package = write_dsh_root_entry_package(tmp.path(), "rootentry")?;

    let Some((addr, handle)) = spawn_plugin_api_server(root, workspace).await? else {
        return Ok(());
    };
    let client = codewhale_release::tls::reqwest_client();
    let base = format!("http://{addr}/v1/apps/plugins");
    let installed = install_active(&client, &base, format!("dsh:{}", package.display())).await?;
    let name = installed["name"].as_str().unwrap().to_string();

    let (status, panel) = ui(&client, &base, &name, "slot=workpane.panel").await?;
    assert_eq!(status, 200, "{panel}");
    let revision = panel["revision"].as_str().unwrap().to_string();
    let asset_url = format!(
        "{}{}",
        panel["base"].as_str().unwrap(),
        panel["entry"].as_str().unwrap()
    );
    let served = client
        .get(&asset_url)
        .header("If-Match", &revision)
        .send()
        .await?;
    assert_eq!(served.status(), StatusCode::OK);
    let bootstrap = served.text().await?;
    assert!(bootstrap.contains("\"source/util.js\""));
    match bootstrap_loads_in_node(&bootstrap) {
        Some(out) => {
            let out: serde_json::Value = serde_json::from_str(&out)?;
            assert_eq!(out["apply"], "function");
            assert_eq!(out["out"][0], 1);
        }
        None => eprintln!("node is unavailable; the bootstrap execution check was skipped"),
    }

    handle.abort();
    Ok(())
}

#[tokio::test]
async fn plugin_ui_dsh_client_with_unprovided_modules_or_ambient_dependencies_is_unsupported()
-> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("runtime");
    let workspace = tmp.path().join("ws");
    fs::create_dir_all(&root)?;
    let host_module = write_dsh_package(
        tmp.path(),
        "hostmod",
        "require(\"@deepseek-ai/dsh-unprovided-host-module\");\nconst k = \"sidebar.right.pane.tab\";\n",
    )?;
    let esm = write_dsh_package(
        tmp.path(),
        "esm",
        "const k = \"sidebar.right.pane.tab\";\nexport const apply = () => k;\n",
    )?;
    let ambient = write_dsh_package(
        tmp.path(),
        "ambient",
        "require(\"left-pad\");\nconst k = \"sidebar.right.pane.tab\";\n",
    )?;

    let Some((addr, handle)) = spawn_plugin_api_server(root, workspace).await? else {
        return Ok(());
    };
    let client = codewhale_release::tls::reqwest_client();
    let base = format!("http://{addr}/v1/apps/plugins");
    for package in [host_module, esm, ambient] {
        let installed =
            install_active(&client, &base, format!("dsh:{}", package.display())).await?;
        let name = installed["name"].as_str().unwrap();
        let (status, body) = ui(&client, &base, name, "slot=workpane.panel").await?;
        assert_eq!(
            refusal(status, &body),
            (400, "plugin_ui_unsupported".to_string()),
            "{name}: {body}"
        );
    }
    handle.abort();
    Ok(())
}

#[tokio::test]
async fn plugin_ui_native_client_serves_only_the_detail_seat_and_is_revoked() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("runtime");
    let workspace = tmp.path().join("ws");
    fs::create_dir_all(&root)?;
    let bundle = write_native_ui_bundle(tmp.path(), "nativeui")?;

    let Some((addr, handle)) = spawn_plugin_api_server(root.clone(), workspace.clone()).await?
    else {
        return Ok(());
    };
    let client = codewhale_release::tls::reqwest_client();
    let base = format!("http://{addr}/v1/apps/plugins");
    let installed = install_active(&client, &base, format!("path:{}", bundle.display())).await?;
    let name = installed["name"].as_str().unwrap().to_string();
    let recorded =
        isolated_plugin_discovery(&root, &workspace).inspect_registry_for_workspace(&workspace);
    let by_app = codewhale_plugins::host_services::PluginApprover::person(
        codewhale_plugins::host_services::PersonVia::App,
    );
    let plugin = recorded.get(&name).unwrap();
    assert_eq!(plugin.approved_by.as_ref(), Some(&by_app));
    assert_eq!(plugin.enabled_by.as_ref(), Some(&by_app));
    let listed = send_json_ok(client.get(format!("{base}/{name}")), "get plugin detail").await?;
    assert_eq!(
        listed["ui_slots"],
        serde_json::json!([{ "slot": "customize.plugins.detail" }]),
        "{listed}"
    );

    let (status, minted) = ui(&client, &base, &name, "slot=customize.plugins.detail").await?;
    assert_eq!(status, 200, "{minted}");
    assert!(minted.get("dsh_slot").is_none() && minted.get("bridge").is_none());
    assert_eq!(minted["entry"], "client.js");
    for query in [
        "slot=workpane.panel",
        "slot=sidebar.section",
        "slot=customize.plugins.detail&dsh_slot=settings.section",
    ] {
        let (status, body) = ui(&client, &base, &name, query).await?;
        assert_eq!(
            refusal(status, &body),
            (404, "plugin_ui_seat_not_admitted".to_string()),
            "{query}"
        );
    }

    let revision = minted["revision"].as_str().unwrap().to_string();
    let asset = format!("{}client.js", minted["base"].as_str().unwrap());
    let served = client
        .get(&asset)
        .header("If-Match", &revision)
        .send()
        .await?;
    assert_eq!(served.status(), StatusCode::OK);
    let unlisted = client
        .get(format!("{}nothing.js", minted["base"].as_str().unwrap()))
        .header("If-Match", &revision)
        .send()
        .await?;
    assert_eq!(unlisted.status(), StatusCode::NOT_FOUND);
    let body: serde_json::Value = unlisted.json().await?;
    assert_eq!(body["error"]["code"], "plugin_ui_file_not_reviewed");
    let routed = client
        .post(format!("{base}/{name}/routes/x"))
        .header("If-Match", &revision)
        .send()
        .await?;
    assert_eq!(routed.status(), StatusCode::FORBIDDEN);
    let body: serde_json::Value = routed.json().await?;
    assert_eq!(body["error"]["code"], "plugin_route_not_admitted");

    let (status, body) = mutate(&client, format!("{base}/{name}/revoke")).await?;
    assert_eq!(status, StatusCode::OK, "{body}");
    let after = client
        .get(&asset)
        .header("If-Match", &revision)
        .send()
        .await?;
    assert_eq!(after.status(), StatusCode::PRECONDITION_FAILED);
    let revoked = send_json_ok(client.get(format!("{base}/{name}")), "get plugin detail").await?;
    assert_eq!(revoked["ui_slots"], serde_json::json!([]), "{revoked}");
    assert!(
        revoked["ui_slots_unavailable"]["message"]
            .as_str()
            .is_some_and(|message| message.contains("must be active")),
        "{revoked}"
    );

    handle.abort();
    Ok(())
}

#[tokio::test]
async fn plugin_ui_dsh_serves_reviewed_static_assets_and_detail_slots() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("runtime");
    let workspace = tmp.path().join("ws");
    fs::create_dir_all(&root)?;
    let package = write_dsh_package(
        tmp.path(),
        "styled-detail",
        r#"const util = require('./util');
exports.apply = function (ctx) {
  ctx.slot.register('plugins.item', { id: 'item' });
  ctx.slot.register('plugins.detail.actions', { id: 'actions' });
  ctx.slot.register('plugins.detail.badge', { id: 'badge' });
  return util.one;
};"#,
    )?;
    fs::write(
        package.join("lib/style.css"),
        ".badge { color: #1976d2; }\n",
    )?;
    fs::write(
        package.join("lib/icon.svg"),
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 8 8\"></svg>",
    )?;

    let Some((addr, handle)) = spawn_plugin_api_server(root, workspace).await? else {
        return Ok(());
    };
    let client = codewhale_release::tls::reqwest_client();
    let base = format!("http://{addr}/v1/apps/plugins");
    let installed = install_active(&client, &base, format!("dsh:{}", package.display())).await?;
    let name = installed["name"].as_str().unwrap().to_string();

    for key in [
        "plugins.item",
        "plugins.detail.actions",
        "plugins.detail.badge",
    ] {
        let (status, body) = ui(
            &client,
            &base,
            &name,
            &format!("slot=customize.plugins.detail&dsh_slot={key}"),
        )
        .await?;
        assert_eq!(status, 200, "{key}: {body}");
        assert_consumer_contract(&name, &body, "customize.plugins.detail", key);
    }

    let (status, detail) = ui(
        &client,
        &base,
        &name,
        "slot=customize.plugins.detail&dsh_slot=plugins.item",
    )
    .await?;
    assert_eq!(status, 200, "{detail}");
    let revision = detail["revision"].as_str().unwrap().to_string();
    let asset_base = detail["base"].as_str().unwrap().to_string();

    let css = client
        .get(format!("{asset_base}source/lib/style.css"))
        .header("If-Match", &revision)
        .send()
        .await?;
    assert_eq!(css.status(), StatusCode::OK);
    assert_eq!(
        css.headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok()),
        Some("text/css; charset=utf-8")
    );
    let css_csp = css
        .headers()
        .get("content-security-policy")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let css_referrer = css
        .headers()
        .get("referrer-policy")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    assert!(css.text().await?.contains(".badge"));

    let svg = client
        .get(format!("{asset_base}source/lib/icon.svg"))
        .header("If-Match", &revision)
        .send()
        .await?;
    assert_eq!(svg.status(), StatusCode::OK);
    assert_eq!(
        svg.headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok()),
        Some("image/svg+xml")
    );
    assert!(
        svg.headers()
            .get("content-security-policy")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.contains("default-src 'none'"))
    );

    let raw_js = client
        .get(format!("{asset_base}source/lib/util.js"))
        .header("If-Match", &revision)
        .send()
        .await?;
    assert_eq!(raw_js.status(), StatusCode::NOT_FOUND);
    let body: serde_json::Value = raw_js.json().await?;
    assert_eq!(body["error"]["code"], "plugin_ui_file_not_reviewed");

    let css_via_query = client
        .get(format!(
            "{asset_base}source/lib/style.css?cw_rev={}",
            urlencoding::encode(&revision)
        ))
        .send()
        .await?;
    assert_eq!(css_via_query.status(), StatusCode::PRECONDITION_REQUIRED);

    assert_eq!(css_csp, "default-src 'none'; sandbox");
    assert_eq!(css_referrer.as_deref(), Some("no-referrer"));

    let oversized_route = client
        .post(format!("{base}/{name}/route/api/upload"))
        .header("If-Match", &revision)
        .body(vec![b'a'; 4 * 1024 * 1024 + 64])
        .send()
        .await?;
    assert_eq!(oversized_route.status(), StatusCode::PAYLOAD_TOO_LARGE);

    handle.abort();
    Ok(())
}

#[tokio::test]
async fn plugin_settings_round_trip_conflicts_and_security_boundaries() -> Result<()> {
    let _policy = codewhale_plugins::activation::TestPolicyGuard::extension_host(true);
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("runtime");
    let workspace = tmp.path().join("ws");
    fs::create_dir_all(&root)?;
    fs::write(
        root.join("config.toml"),
        "api_key = \"sk-host-secret\"\n\n[plugins.other.config]\nsecret = \"sibling-only\"\n",
    )?;

    let no_settings_pkg = tmp.path().join("nosettings");
    fs::create_dir_all(no_settings_pkg.join("skills/greet"))?;
    fs::write(
        no_settings_pkg.join("package.json"),
        serde_json::json!({
            "name": "dsh-no-settings",
            "version": "1.0.0",
            "main": "./index.js",
            "exports": { "./client": { "default": "./client.js" } },
            "dsh": {
                "engines": { "dsh": "^0.2.2-rc.1" },
                "bundle": { "patch": "./cordis.patch.yml" },
                "client": { "platform": "web" }
            }
        })
        .to_string(),
    )?;
    fs::write(
        no_settings_pkg.join("cordis.patch.yml"),
        "- insert:\n  - id: main\n    name: \"./index.js\"\n  - id: skills\n    name: \"@deepseek-ai/dsh-skill-filesystem\"\n    config:\n      customSkillDirs:\n        - ./skills\n",
    )?;
    fs::write(
        no_settings_pkg.join("skills/greet/SKILL.md"),
        "---\nname: greet\ndescription: Greets a person\n---\nSay hi.\n",
    )?;
    fs::write(
        no_settings_pkg.join("index.js"),
        "export const name = 'no-settings';\nexport function apply() {}\n",
    )?;
    fs::write(
        no_settings_pkg.join("client.js"),
        "exports.apply = function apply() {};\n",
    )?;
    let settings_pkg = tmp.path().join("withsettings");
    fs::create_dir_all(settings_pkg.join("skills/greet"))?;
    fs::write(
        settings_pkg.join("package.json"),
        serde_json::json!({
            "name": "dsh-with-settings",
            "version": "1.0.0",
            "main": "./index.js",
            "exports": { "./client": { "default": "./client.js" } },
            "dsh": {
                "engines": { "dsh": "^0.2.2-rc.1" },
                "bundle": { "patch": "./cordis.patch.yml" },
                "client": { "platform": "web" }
            }
        })
        .to_string(),
    )?;
    fs::write(
        settings_pkg.join("cordis.patch.yml"),
        "- insert:\n  - id: main\n    name: \"./index.js\"\n  - id: skills\n    name: \"@deepseek-ai/dsh-skill-filesystem\"\n    config:\n      customSkillDirs:\n        - ./skills\n",
    )?;
    fs::write(
        settings_pkg.join("skills/greet/SKILL.md"),
        "---\nname: greet\ndescription: Greets a person\n---\nSay hi.\n",
    )?;
    fs::write(
        settings_pkg.join("index.js"),
        "export const name = 'with-settings';\nexport const inject = ['settings'];\nexport function apply() {}\n",
    )?;
    fs::write(
        settings_pkg.join("client.js"),
        "exports.apply = function apply(ctx) { return ctx.settings; };\n",
    )?;

    let Some((addr, handle)) = spawn_plugin_api_server(root.clone(), workspace).await? else {
        return Ok(());
    };
    let client = codewhale_release::tls::reqwest_client();
    let base = format!("http://{addr}/v1/apps/plugins");

    // 1. Active plugin WITHOUT `settings` host-service grant is refused (403).
    let no_settings =
        install_active(&client, &base, format!("dsh:{}", no_settings_pkg.display())).await?;
    let no_settings_name = no_settings["name"].as_str().unwrap().to_string();
    let denied_grant = client
        .get(format!("{base}/{no_settings_name}/settings"))
        .send()
        .await?;
    assert_eq!(denied_grant.status(), StatusCode::FORBIDDEN);
    let denied_grant_body: serde_json::Value = denied_grant.json().await?;
    assert_eq!(
        denied_grant_body["error"]["code"],
        "plugin_settings_not_granted"
    );

    // 2. Installed but untrusted/disabled plugin with `settings` is refused (403).
    let installed = send_json_ok(
        client
            .post(format!("{base}/install"))
            .json(&serde_json::json!({ "source": format!("dsh:{}", settings_pkg.display()) })),
        "install settings plugin",
    )
    .await?;
    let name = installed["name"].as_str().unwrap().to_string();
    let denied_untrusted = client.get(format!("{base}/{name}/settings")).send().await?;
    assert_eq!(denied_untrusted.status(), StatusCode::FORBIDDEN);
    let denied_untrusted_body: serde_json::Value = denied_untrusted.json().await?;
    assert_eq!(
        denied_untrusted_body["error"]["code"],
        "plugin_settings_not_admitted"
    );

    // 3. Trust with host_services_token and enable.
    let detail = send_json_ok(client.get(format!("{base}/{name}")), "detail").await?;
    let review_token = detail["review"]["token"].as_str().unwrap().to_string();
    let hs_token = detail["review"]["host_services"]["token"]
        .as_str()
        .expect("settings host_services token")
        .to_string();
    let _ = send_json_ok(
        client
            .post(format!("{base}/{name}/trust"))
            .json(&serde_json::json!({ "token": review_token, "host_services_token": hs_token })),
        "trust settings plugin",
    )
    .await?;
    let _ = send_json_ok(client.post(format!("{base}/{name}/enable")), "enable").await?;

    // 3b. Each plugin has its own process, so an active plugin without the
    // grant neither switches `settings` off for this one nor gains it itself.
    let beside_peer = client.get(format!("{base}/{name}/settings")).send().await?;
    assert_eq!(beside_peer.status(), StatusCode::OK);
    let still_denied = client
        .get(format!("{base}/{no_settings_name}/settings"))
        .send()
        .await?;
    assert_eq!(still_denied.status(), StatusCode::FORBIDDEN);
    let still_denied_body: serde_json::Value = still_denied.json().await?;
    assert_eq!(
        still_denied_body["error"]["code"],
        "plugin_settings_not_granted"
    );

    let _ = send_json_ok(
        client.post(format!("{base}/{no_settings_name}/disable")),
        "disable no_settings",
    )
    .await?;

    // 4. GET returns empty namespace with zero host/sibling leakage.
    let initial =
        send_json_ok(client.get(format!("{base}/{name}/settings")), "get initial").await?;
    assert_eq!(initial["value"], serde_json::json!({}));
    assert_eq!(initial["writable"], true);
    let rev1 = initial["revision"].as_str().unwrap().to_string();

    // 5. PUT persists and GET reads back.
    let written = send_json_ok(
        client
            .put(format!("{base}/{name}/settings"))
            .json(&serde_json::json!({
                "value": { "theme": "ocean", "nested": { "count": 2 } },
                "expected_revision": rev1,
            })),
        "put settings",
    )
    .await?;
    assert_eq!(written["written"], true);
    assert_eq!(written["conflict"], false);
    let rev2 = written["revision"].as_str().unwrap().to_string();
    assert_ne!(rev1, rev2);

    let reread = send_json_ok(client.get(format!("{base}/{name}/settings")), "get reread").await?;
    assert_eq!(
        reread["value"],
        serde_json::json!({ "theme": "ocean", "nested": { "count": 2 } })
    );
    assert_eq!(reread["revision"], rev2);

    // 6. Stale expected_revision reports conflict without overwriting.
    let conflict = send_json_ok(
        client
            .put(format!("{base}/{name}/settings"))
            .json(&serde_json::json!({
                "value": { "theme": "forest" },
                "expected_revision": rev1,
            })),
        "put stale",
    )
    .await?;
    assert_eq!(conflict["written"], false);
    assert_eq!(conflict["conflict"], true);
    assert_eq!(conflict["revision"], rev2);

    // 7. Oversized payload and invalid key return 400.
    let oversized = client
        .put(format!("{base}/{name}/settings"))
        .json(&serde_json::json!({ "value": { "blob": "x".repeat(70 * 1024) } }))
        .send()
        .await?;
    assert_eq!(oversized.status(), StatusCode::BAD_REQUEST);
    let bad_key = client
        .put(format!("{base}/{name}/settings"))
        .json(&serde_json::json!({ "value": { "bad\nkey": "v" } }))
        .send()
        .await?;
    assert_eq!(bad_key.status(), StatusCode::BAD_REQUEST);

    // 8. Disabling the plugin immediately revokes settings access.
    let _ = send_json_ok(client.post(format!("{base}/{name}/disable")), "disable").await?;
    let after_disable = client.get(format!("{base}/{name}/settings")).send().await?;
    assert_eq!(after_disable.status(), StatusCode::FORBIDDEN);

    handle.abort();
    Ok(())
}

#[tokio::test]
async fn bundled_agent_teams_authorizes_workpane_ui_on_fresh_profile_and_revokes_on_disable()
-> Result<()> {
    let _policy = codewhale_plugins::activation::TestPolicyGuard::extension_host(true);
    let temp = tempfile::tempdir()?;
    let home = temp.path().join("home");
    let workspace = temp.path().join("workspace");
    fs::create_dir_all(&home)?;
    fs::create_dir_all(&workspace)?;

    let snapshot = codewhale_plugins::builtin::materialize_at_home(&home)?
        .context("bundled agent-teams snapshot")?;
    let discovery_config = codewhale_plugins::discovery::DiscoveryConfig {
        workspace: workspace.clone(),
        user_plugins_dir: home.join("plugins"),
        workspace_plugins_dir: workspace.join(".codewhale/plugins"),
        builtin_plugin_dirs: vec![snapshot],
        state_path: home.join("plugins/state.json"),
    };
    assert!(!discovery_config.state_path.exists());

    let mut config = Config::default();
    config.set_feature("extension_host", true)?;

    let (addr, _, handle) = spawn_test_server_with_root_token_mobile_workspace_and_overrides(
        temp.path().join("runtime"),
        temp.path().join("sessions"),
        None,
        false,
        workspace,
        TestServerOverrides {
            config: Some(config),
            plugin_discovery: Some(
                codewhale_plugins::PluginDiscoveryContext::from_config_and_environment(
                    &discovery_config,
                    codewhale_plugins::HostEnvironment::from_entries(Vec::new()),
                ),
            ),
            ..TestServerOverrides::default()
        },
    )
    .await?
    .context("bundled plugin UI test requires loopback")?;

    let client = codewhale_release::tls::reqwest_client_builder()
        .no_proxy()
        .build()?;
    let base = format!("http://{addr}/v1/apps/plugins");
    let (probe_status, probe_body) =
        ui(&client, &base, "agent-teams", "slot=workpane.panel").await?;
    assert_eq!(probe_status, 400, "{probe_body}");
    assert_eq!(probe_body["error"]["code"], "plugin_ui_dsh_slot_required");

    let (status, grant) = ui(
        &client,
        &base,
        "agent-teams",
        "slot=workpane.panel&dsh_slot=sidebar.right.pane.tab",
    )
    .await?;
    assert_eq!(status, 200, "{grant}");
    assert_eq!(grant["slot"], "workpane.panel");
    assert_eq!(grant["dsh_slot"], "sidebar.right.pane.tab");
    assert_eq!(grant["entry"], "__codewhale_dsh_bootstrap.js");
    assert_eq!(grant["bridge"]["kind"], "dsh-client");
    let revision = grant["revision"].as_str().context("grant revision")?;

    let bootstrap = client
        .get(format!(
            "{base}/agent-teams/ui/__codewhale_dsh_bootstrap.js"
        ))
        .header("If-Match", revision)
        .send()
        .await?;
    assert_eq!(bootstrap.status(), StatusCode::OK);
    let bootstrap_text = bootstrap.text().await?;
    assert!(bootstrap_text.contains("@nanmicoder/dsh-agent-teams"));

    let asset = client
        .get(format!(
            "{base}/agent-teams/ui/assets/agent-teams/team-lead-v2.png"
        ))
        .header("If-Match", revision)
        .send()
        .await?;
    assert_eq!(asset.status(), StatusCode::OK);
    assert!(!asset.bytes().await?.is_empty());

    let _ = send_json_ok(
        client.post(format!("{base}/agent-teams/disable")),
        "disable bundled agent-teams",
    )
    .await?;

    let after_disable = client
        .get(format!(
            "{base}/agent-teams/ui/assets/agent-teams/team-lead-v2.png"
        ))
        .header("If-Match", revision)
        .send()
        .await?;
    assert_eq!(after_disable.status(), StatusCode::PRECONDITION_FAILED);

    let (reopen_status, _) = ui(
        &client,
        &base,
        "agent-teams",
        "slot=workpane.panel&dsh_slot=sidebar.right.pane.tab",
    )
    .await?;
    assert_eq!(reopen_status, 400);

    handle.abort();
    Ok(())
}
