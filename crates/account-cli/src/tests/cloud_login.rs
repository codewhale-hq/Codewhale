use super::*;
use codewhale_config::credentials::prepare_provider_api_key_metadata;
use codewhale_config::descriptors::defaults::DEFAULT_STEPFUN_PLAN_BASE_URL;

fn step_plan(config: &mut ConfigStore) {
    prepare_provider_api_key_metadata(config, ProviderKind::Stepfun);
    config
        .config
        .providers
        .for_provider_mut(ProviderKind::Stepfun)
        .base_url = Some(DEFAULT_STEPFUN_PLAN_BASE_URL.into());
    config.save().unwrap();
}

fn directory() -> serde_json::Value {
    json!({
        "accountId": "acct-one", "enabled": true,
        "supportedProviders": ["stepfun", "stepfun-plan", "opencode-go"],
        "credentials": []
    })
}

fn credential(provider: &str) -> serde_json::Value {
    json!({
        "id":"mcred_0123456789abcdef0123456789abcdef", "provider":provider, "status":"active",
        "credentialRevision":"mrev_123456789abcdef0123456789abcdef0"
    })
}

fn receipt(provider: &str) -> CloudResponse {
    response(201, json!({"credential":credential(provider)}))
}

fn invoke(
    config: &ConfigStore,
    transport: &FakeTransport,
    base: &str,
    input: &str,
) -> (Result<()>, String) {
    let (secrets, _) = test_secrets();
    for (kind, key) in [
        (ProviderKind::Stepfun, "secret-step"),
        (ProviderKind::OpencodeGo, "secret-go"),
    ] {
        secrets.set(kind.secret_store_slot(), key).unwrap();
    }
    let client = CloudClient::new(transport, &secrets, "default", base);
    client
        .save_auth(auth("secret-access", "secret-refresh", "acct-one"))
        .unwrap();
    let mut output = Vec::new();
    let result = cloud_keys::offer(
        &client,
        "acct-one",
        config,
        &secrets,
        &mut input.as_bytes(),
        &mut output,
    );
    let text = String::from_utf8(output).unwrap();
    assert!(!text.contains("secret-"));
    (result, text)
}

#[test]
fn selected_plan_only_reaches_the_account_vault() {
    let (_dir, mut config) = test_config();
    prepare_provider_api_key_metadata(&mut config, ProviderKind::OpencodeGo);
    step_plan(&mut config);
    let transport = FakeTransport::new(vec![response(200, directory()), receipt("opencode-go")]);
    let index = ProviderKind::all()
        .iter()
        .filter(|&&kind| matches!(kind, ProviderKind::Stepfun | ProviderKind::OpencodeGo))
        .position(|&kind| kind == ProviderKind::OpencodeGo)
        .unwrap()
        + 1;
    let (result, text) = invoke(
        &config,
        &transport,
        DEFAULT_API_BASE,
        &format!("{index}\nsave\n"),
    );
    result.unwrap();
    assert!(text.contains("Step Plan"));
    assert!(text.contains("saved OpenCode Go key"));
    assert!(text.contains("acct-one"));
    let requests = transport.requests();
    assert_eq!(requests.len(), 2);
    for req in requests.iter() {
        assert_eq!(req.path, "/api/account/model-credentials");
        assert_eq!(req.bearer.as_deref(), Some("secret-access"));
    }
    assert!(matches!(requests[0].method, HttpMethod::Get));
    assert!(requests[0].body.is_none());
    assert!(matches!(requests[1].method, HttpMethod::Post));
    let body: serde_json::Value =
        serde_json::from_slice(requests[1].body.as_ref().unwrap()).unwrap();
    assert_eq!(body["expectedAccountId"], "acct-one");
    assert_eq!(body["provider"], "opencode-go");
    assert_eq!(body["secret"], "secret-go");
    assert!(body["idempotencyKey"].as_str().unwrap().starts_with("cli-"));
    assert_eq!(body.as_object().unwrap().len(), 5);
}

#[test]
fn account_and_service_must_support_the_selected_plan() {
    let (_dir, mut config) = test_config();
    step_plan(&mut config);
    for (field, value) in [
        ("enabled", json!(false)),
        ("accountId", json!("someone-else")),
        ("supportedProviders", json!(["stepfun"])),
        ("credentials", json!([credential("stepfun")])),
        ("credentials", json!([credential("stepfun-plan")])),
    ] {
        let mut list = directory();
        list[field] = value;
        let transport = FakeTransport::new(vec![response(200, list)]);
        let (_, text) = invoke(&config, &transport, DEFAULT_API_BASE, "1\nsave\n");
        assert!(!text.contains("Choose numbers"));
        assert_eq!(transport.requests().len(), 1);
    }
    let transport = FakeTransport::new(vec![response(200, json!({"credentials":[]}))]);
    assert!(
        invoke(&config, &transport, DEFAULT_API_BASE, "1\nsave\n")
            .0
            .is_err()
    );
    assert_eq!(transport.requests().len(), 1);
}

#[test]
fn unsupported_or_changed_routes_do_not_send_keys() {
    let (_dir, mut config) = test_config();
    step_plan(&mut config);
    let transport = FakeTransport::new(vec![]);
    assert!(
        invoke(&config, &transport, "https://other.example", "1\nsave\n")
            .0
            .is_err()
    );
    assert!(transport.requests().is_empty());
    let mut changed = ConfigStore::load(Some(config.path().to_path_buf())).unwrap();
    changed
        .config
        .providers
        .for_provider_mut(ProviderKind::Stepfun)
        .base_url = Some("https://other.example".into());
    changed.save().unwrap();
    let transport = FakeTransport::new(vec![response(200, directory())]);
    assert!(
        invoke(&config, &transport, DEFAULT_API_BASE, "1\nsave\n")
            .0
            .is_err()
    );
    assert_eq!(transport.requests().len(), 1);
    for mode in ["api_key", "oauth"] {
        let row = changed
            .config
            .providers
            .for_provider_mut(ProviderKind::Stepfun);
        row.auth_mode = Some(mode.into());
        if mode == "oauth" {
            row.base_url = None;
        }
        let transport = FakeTransport::new(vec![response(200, directory())]);
        invoke(&changed, &transport, DEFAULT_API_BASE, "1\nsave\n")
            .0
            .unwrap();
        assert_eq!(transport.requests().len(), 1);
    }
}

#[test]
fn no_confirmation_or_bad_response_never_claims_success() {
    let (_dir, mut config) = test_config();
    step_plan(&mut config);
    for input in ["\n", "1\n\n", "1\nyes\n", "1\nsave", "1,1\nsave\n"] {
        let transport = FakeTransport::new(vec![response(200, directory())]);
        let (_, text) = invoke(&config, &transport, DEFAULT_API_BASE, input);
        assert!(!text.contains("Your account now has"));
        assert_eq!(transport.requests().len(), 1);
    }
    for reply in [
        receipt("stepfun"),
        response(409, json!({"message":"secret-step"})),
    ] {
        let transport = FakeTransport::new(vec![response(200, directory()), reply]);
        let (result, text) = invoke(&config, &transport, DEFAULT_API_BASE, "1\nsave\n");
        assert!(result.is_err());
        assert!(!text.contains("Your account now has"));
        let requests = transport.requests();
        assert_eq!(requests.len(), 2);
        let body: serde_json::Value =
            serde_json::from_slice(requests[1].body.as_ref().unwrap()).unwrap();
        assert_eq!(body["provider"], "stepfun-plan");
    }
}

#[test]
fn remove_is_separate_revision_bound_and_works_with_storage_disabled() {
    let (_dir, config) = test_config();
    let mut list = directory();
    list["enabled"] = json!(false);
    list["supportedProviders"] = json!([]);
    let mut key = credential("stepfun-plan");
    list["credentials"] = json!([key]);
    for input in [
        "1\nsave\n",
        "remove\n1\n\n",
        "remove\n1\nsave\n",
        "remove\n2\nremove\n",
    ] {
        let transport = FakeTransport::new(vec![response(200, list.clone())]);
        invoke(&config, &transport, DEFAULT_API_BASE, input)
            .0
            .unwrap();
        assert_eq!(transport.requests().len(), 1);
    }
    key["status"] = json!("revoked");
    let transport = FakeTransport::new(vec![
        response(200, list),
        response(200, json!({"credential":key})),
    ]);
    let (result, text) = invoke(&config, &transport, DEFAULT_API_BASE, "remove\n1\nremove\n");
    result.unwrap();
    assert!(text.contains("running session"));
    assert!(text.contains("--clear-key stepfun"));
    assert!(!text.contains("--clear-key stepfun-plan"));
    assert!(text.contains("Removed Step Plan"));
    assert!(text.contains("Step Plan (abcdef)"));
    assert!(!text.contains("mcred_"));
    let requests = transport.requests();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[1].method, HttpMethod::Post);
    assert_eq!(
        requests[1].path,
        "/api/account/model-credentials/mcred_0123456789abcdef0123456789abcdef/revoke"
    );
    let body: serde_json::Value =
        serde_json::from_slice(requests[1].body.as_ref().unwrap()).unwrap();
    assert_eq!(body, json!({"expectedRevision":key["credentialRevision"]}));
}

#[test]
fn normal_provider_saves_round_trip_without_a_custom_auth_source() {
    let (_dir, mut config) = test_config();
    let (secrets, _) = test_secrets();
    config.config.providers.stepfun.base_url = Some(DEFAULT_STEPFUN_PLAN_BASE_URL.into());
    for kind in [ProviderKind::Stepfun, ProviderKind::OpencodeGo] {
        assert!(
            codewhale_config::credentials::set_provider_api_key(
                &mut config,
                &secrets,
                kind,
                "synthetic-secret"
            )
            .unwrap()
        );
    }
    let config = ConfigStore::load(Some(config.path().to_path_buf())).unwrap();
    for kind in [ProviderKind::Stepfun, ProviderKind::OpencodeGo] {
        let row = config.config.providers.for_provider(kind);
        assert_eq!(row.auth_mode.as_deref(), Some("api_key"));
        assert!(row.mode.is_none() && row.api_key_env.is_none() && row.api_key.is_none());
    }
    let transport = FakeTransport::new(vec![response(200, directory())]);
    let (result, text) = invoke(&config, &transport, DEFAULT_API_BASE, "\n");
    result.unwrap();
    assert!(text.contains("Step Plan") && text.contains("OpenCode Go"));
    assert_eq!(transport.requests().len(), 1);
}

#[test]
fn login_requires_interactive_input_and_authenticated_account_before_setup() {
    for interactive in [false, true] {
        let (_dir, mut config) = test_config();
        step_plan(&mut config);
        let (secrets, _) = test_secrets();
        secrets
            .set(ProviderKind::Stepfun.secret_store_slot(), "secret-step")
            .unwrap();
        let mut responses = login_responses();
        let mut list = directory();
        list["accountId"] = json!("acct-123");
        responses.extend([response(200, list), receipt("stepfun-plan")]);
        let transport = FakeTransport::new(responses);
        let mut output = Vec::new();
        let mut input = "1\nsave\n".as_bytes();
        run_with(
            interactive.then_some(&mut input),
            command(&["codewhale", "account", "login", "--no-open"]),
            "default",
            DEFAULT_API_BASE,
            &mut config,
            &secrets,
            &secrets,
            &machine::MachineKeyEnv::default(),
            &transport,
            &mut output,
            &mut |_| bail!("Unexpected secret prompt"),
            &mut |_| false,
            &mut |_| {},
        )
        .unwrap();
        let text = String::from_utf8(output).unwrap();
        assert!(text.contains("Signed in to Codewhale."));
        assert!(!text.contains("secret-step") && !text.contains("never-print"));
        assert_eq!(
            text.contains("Your account now has a saved Step Plan key."),
            interactive
        );
        let requests = transport.requests();
        assert_eq!(requests.len(), if interactive { 5 } else { 3 });
        assert_eq!(requests[2].path, "/api/me");
        if interactive {
            assert_eq!(requests[3].path, "/api/account/model-credentials");
            let body: serde_json::Value =
                serde_json::from_slice(requests[4].body.as_ref().unwrap()).unwrap();
            assert_eq!(body["expectedAccountId"], "acct-123");
            assert_eq!(body["provider"], "stepfun-plan");
        }
    }
}

#[test]
fn revoked_key_advances_retry_generation() {
    let (_dir, mut config) = test_config();
    step_plan(&mut config);
    let mut list = directory();
    let mut revoked = credential("stepfun-plan");
    revoked["status"] = json!("revoked");
    list["credentials"] = json!([revoked]);
    for _ in 0..2 {
        let transport =
            FakeTransport::new(vec![response(200, list.clone()), receipt("stepfun-plan")]);
        invoke(&config, &transport, DEFAULT_API_BASE, "1\nsave\n")
            .0
            .unwrap();
        let requests = transport.requests();
        let body: serde_json::Value =
            serde_json::from_slice(requests[1].body.as_ref().unwrap()).unwrap();
        assert_eq!(body["idempotencyKey"], "cli-save-stepfun-plan-1");
    }
}

#[test]
fn clear_requires_thread_and_excludes_other_actions() {
    let base = ["codewhale", "account", "session", "--clear-key", "stepfun"];
    assert!(Cli::try_parse_from(base).is_err());
    for flag in [
        "--stop",
        "--key-stdin",
        "--prepare-model",
        "--configured-model",
    ] {
        assert!(Cli::try_parse_from(base.into_iter().chain(["--thread", "t", flag])).is_err());
    }
}

#[test]
fn clear_only_accepts_bound_running_owner_and_exact_memory_receipt() {
    for case in [
        "ok",
        "other",
        "stopped",
        "unbound",
        "wrong-provider",
        "wrong-scope",
        "wrong-runtime",
        "not-cleared",
    ] {
        let (secrets, _) = test_secrets();
        let binding =
            json!({"state":"bound","threadId":"t","computerId":"c","runtimeThreadId":"r"});
        let mut reply = binding.clone();
        reply["result"] =
            json!({"backend":"memory","scope":"session","provider":"stepfun","cleared":true});
        match case {
            "wrong-provider" => reply["result"]["provider"] = json!("opencode-go"),
            "wrong-scope" => reply["result"]["scope"] = json!("account"),
            "wrong-runtime" => reply["runtimeThreadId"] = json!("other"),
            "not-cleared" => reply["result"]["cleared"] = json!(false),
            _ => {}
        }
        let mut machine = computer(
            "c",
            if case == "stopped" {
                "suspended"
            } else {
                "running"
            },
        );
        if case == "other" {
            machine["ownerId"] = json!("acct-other");
        }
        let mut read = binding.clone();
        read["result"] = json!({"thread":{"id":"r"},"turns":[],"items":[]});
        let transport = FakeTransport::new(vec![
            response(200, account("acct-123")),
            response(
                200,
                json!({"thread":{"id":"t","userId":"acct-123","computerId":"c"}}),
            ),
            response(200, json!({"computer":machine})),
            response(
                200,
                if case == "unbound" {
                    json!({"state":"missing"})
                } else {
                    binding
                },
            ),
            response(200, read),
            response(200, reply),
        ]);
        CloudClient::new(&transport, &secrets, "default", "https://api.codewhale.net")
            .save_auth(auth("secret-access", "secret-refresh", "acct-123"))
            .unwrap();
        let (result, text) = run_account(
            &[
                "codewhale",
                "account",
                "session",
                "--thread",
                "t",
                "--clear-key",
                "stepfun",
            ],
            &machine::MachineKeyEnv::default(),
            &secrets,
            &transport,
        );
        assert_eq!(result.is_ok(), case == "ok", "{case}: {result:?}");
        assert_eq!(text.contains("every session"), case == "ok");
        let posted: Vec<_> = transport
            .requests()
            .iter()
            .filter_map(|req| req.body.as_ref())
            .map(|body| serde_json::from_slice::<serde_json::Value>(body).unwrap())
            .collect();
        if matches!(case, "other" | "stopped" | "unbound") {
            assert!(posted.is_empty());
        } else {
            assert_eq!(posted.len(), 2);
            assert_eq!(posted[0]["operation"]["kind"], "read");
            assert_eq!(
                posted[1],
                json!({"computerId":"c","operation":{"kind":"clear-key","request":{"provider":"stepfun"}}})
            );
        }
    }
}

#[test]
fn unified_sign_in_binds_the_device_and_version_without_a_silent_downgrade() {
    let (secrets, _) = test_secrets();
    let base = "https://api.codewhale.net";
    let profile = "test";
    let store = AccountSessionStore::new(secrets.clone(), Some(profile), base);
    let id = store.device_id().unwrap();
    let url = "https://app.codewhale.net/cli/authorize";
    let code = "ABCD-EFGH-JKLM";
    for (enroll, version, device, suffix, ok) in [
        (true, Some(1), Some(id.as_str()), "&enrollment=1", true),
        (false, None, None, "", true),
        (true, None, None, "", false),
        (false, Some(1), Some(id.as_str()), "&enrollment=1", false),
        (true, Some(1), Some("different"), "&enrollment=1", false),
        (true, Some(1), Some(id.as_str()), "", false),
        (true, Some(2), Some(id.as_str()), "&enrollment=1", false),
        (
            true,
            Some(1),
            Some(id.as_str()),
            "&enrollment=1&next=evil",
            false,
        ),
    ] {
        let transport = FakeTransport::new(vec![response(
            200,
            json!({
                "deviceCode": "a".repeat(43), "userCode": code, "verificationUri": url,
                "verificationUriComplete": format!("{url}?user_code={code}{suffix}"),
                "expiresIn": 600, "interval": 5, "enrollmentVersion": version, "deviceId": device,
            }),
        )]);
        let client = CloudClient::new(&transport, &secrets, profile, base);
        let result = client.request_device(enroll);
        assert_eq!(result.is_ok(), ok);
        if let Ok(start) = result {
            validate_verification_url(&start.verification_uri_complete, base, code, true).unwrap();
        }
        let requests = transport.requests();
        assert_eq!(requests.len(), 1);
        assert!(requests[0].bearer.is_none());
        let sent: serde_json::Value =
            serde_json::from_slice(requests[0].body.as_ref().unwrap()).unwrap();
        assert_eq!(
            sent,
            if enroll {
                json!({"deviceId": id, "enrollmentVersion": 1})
            } else {
                json!({})
            }
        );
    }
}

const ENROLLMENT_ID: &str = "1f0628ce-ab71-4868-a695-7b3ec736ebc1";
const MODEL_KEY: &str = "0123456789abcdef01234567";

fn scoped_start(id: &str) -> serde_json::Value {
    json!({
        "deviceCode": "d".repeat(43), "userCode": "ABCD-EFGH-JKLM",
        "verificationUri": "https://app.codewhale.net/cli/authorize",
        "verificationUriComplete": "https://app.codewhale.net/cli/authorize?user_code=ABCD-EFGH-JKLM&enrollment=1",
        "expiresIn": 600, "interval": 5, "enrollmentVersion": 1, "deviceId": id
    })
}

fn scoped_bundle(now: chrono::DateTime<chrono::Utc>) -> AuthBundle {
    let mut bundle = auth("approved-access", "approved-refresh", "acct-one");
    let session = bundle.session.as_mut().unwrap();
    session.expires_at = (now + chrono::Duration::minutes(15)).to_rfc3339();
    session.refresh_expires_at = (now + chrono::Duration::days(30)).to_rfc3339();
    bundle
}

fn scoped_receipt(id: &str, now: chrono::DateTime<chrono::Utc>, ttl: i64) -> serde_json::Value {
    let expires = now + chrono::Duration::seconds(ttl);
    let mut bytes = [0_u8; 32];
    bytes[..4].copy_from_slice(b"CWD\x01");
    bytes[4..8].copy_from_slice(&(expires.timestamp() as u32).to_be_bytes());
    let alphabet = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut encoded = String::new();
    let mut n = 0_u16;
    let mut bits = 0;
    for byte in bytes {
        n = (n << 8) | u16::from(byte);
        bits += 8;
        while bits >= 6 {
            bits -= 6;
            encoded.push(alphabet[((n >> bits) & 63) as usize] as char);
        }
    }
    encoded.push(alphabet[((n << (6 - bits)) & 63) as usize] as char);
    json!({
        "secret":format!("cwc_key_{MODEL_KEY}_{encoded}"),
        "sessionBound":true, "audience":"codewhale.device.v1", "capability":"models",
        "apiKey":{
            "id":MODEL_KEY, "expiresAt":expires.to_rfc3339(), "scopes":["models:infer"], "revokedAt":null,
            "context":{"kind":"device","sessionId":"session-1","deviceId":id}
        },
        "enrollment":{
            "id":ENROLLMENT_ID,"deviceId":id,"deviceName":"Codewhale",
            "approvedAt":now.to_rfc3339(),"lastUsedAt":now.to_rfc3339(),
            "expiresAt":(now + chrono::Duration::days(30)).to_rfc3339(),"revokedAt":null
        },
        "replacedKeyIds":["abcdef0123456789abcdef01"],
        "replacedEnrollmentIds":["acec28ce-ab71-4868-a695-7b3ec736ebc1"]
    })
}

#[test]
fn scoped_login_links_models_with_the_approved_bearer_and_keeps_consent_across_logout() {
    let (secrets, _) = test_secrets();
    let store = AccountSessionStore::new(secrets.clone(), Some("test"), DEFAULT_API_BASE);
    let id = store.device_id().unwrap();
    let now = chrono::Utc::now();
    let bundle = scoped_bundle(now);
    let reply = scoped_receipt(&id, now, 240);
    let transport = FakeTransport::new(vec![
        response(200, scoped_start(&id)),
        response(200, json!(bundle)),
        response(201, reply.clone()),
        response(200, scoped_start(&id)),
        response(200, scoped_start(&id)),
    ]);
    let client = CloudClient::new(&transport, &secrets, "test", DEFAULT_API_BASE);
    let expected = store.begin_login().unwrap();
    let start = client.request_device(true).unwrap();
    client
        .poll_device(&start, &expected, Duration::from_secs(60), &mut |_| {})
        .unwrap();
    let saved = store.snapshot().unwrap();
    assert!(saved.requires_device_enrollment());
    assert_eq!(
        client.sign_in_refusal(),
        Some(CloudRefusalReason::SignInLimited { enrolled: true })
    );
    assert_eq!(
        saved.load().unwrap().unwrap().bundle.access_token,
        "approved-access"
    );
    let access = saved.device_access().unwrap().unwrap();
    assert_eq!(access.enrollment_id.as_deref(), Some(ENROLLMENT_ID));
    let receipt = access.enrollment_receipt.unwrap();
    assert_eq!(receipt.approved_at, now.timestamp());
    assert_eq!(receipt.replaced_key_ids, ["abcdef0123456789abcdef01"]);
    assert_eq!(
        receipt.replaced_enrollment_ids,
        ["acec28ce-ab71-4868-a695-7b3ec736ebc1"]
    );
    assert_eq!(access.api_key_id, MODEL_KEY);
    assert_eq!(access.credential, reply["secret"]);
    assert_eq!(access.expires_at, now.timestamp() + 240);
    client.start_device().unwrap();
    assert!(store.clear_if_unchanged(&saved).unwrap());
    let signed_out = store.begin_login().unwrap();
    assert!(signed_out.load().unwrap().is_none());
    assert!(signed_out.device_access().unwrap().is_none());
    client.start_device().unwrap();
    let requests = transport.requests();
    assert_eq!(requests.len(), 5);
    assert_eq!(requests[1].path, "/api/cli/device/token");
    assert_eq!(requests[2].path, "/api/account/device-link");
    assert!(matches!(requests[2].method, HttpMethod::Post));
    assert_eq!(requests[2].bearer.as_deref(), Some("approved-access"));
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(requests[2].body.as_ref().unwrap()).unwrap(),
        json!({"action":"access","enrollmentVersion":1,"capability":"models",
            "deviceId":id,"deviceName":"Codewhale","expectedAccountId":"acct-one"})
    );
    for request in &requests[3..] {
        assert_eq!(request.body, requests[0].body);
    }
}

#[test]
fn scoped_login_rejects_inconsistent_receipts_without_replacing_previous_credentials() {
    let (secrets, _) = test_secrets();
    let store = AccountSessionStore::new(secrets.clone(), Some("test"), DEFAULT_API_BASE);
    let id = store.device_id().unwrap();
    let now = chrono::Utc::now();
    let start = serde_json::from_value(scoped_start(&id)).unwrap();
    let bundle = scoped_bundle(now);
    store
        .save(auth("before", "old-refresh", "old-account"))
        .unwrap();
    let expected = store.begin_login().unwrap();
    for (pointer, value) in [
        ("/audience", json!("other")),
        ("/sessionBound", json!(false)),
        ("/capability", json!("connectors")),
        ("/apiKey/id", json!("aaaaaaaaaaaaaaaaaaaaaaaa")),
        ("/apiKey/context/deviceId", json!("other")),
        ("/apiKey/context/sessionId", json!("other")),
        ("/apiKey/context/kind", json!("personal")),
        ("/apiKey/scopes", json!(["models:infer", "agent:run"])),
        ("/apiKey/revokedAt", json!(now.to_rfc3339())),
        (
            "/apiKey/expiresAt",
            json!((now + chrono::Duration::seconds(100)).to_rfc3339()),
        ),
        (
            "/secret",
            json!(format!("cwc_key_{MODEL_KEY}_{}", "A".repeat(43))),
        ),
        ("/enrollment", json!(null)),
        ("/enrollment/id", json!("bad")),
        ("/enrollment/deviceId", json!("other")),
        ("/enrollment/revokedAt", json!(now.to_rfc3339())),
        (
            "/enrollment/approvedAt",
            json!((now - chrono::Duration::days(91)).to_rfc3339()),
        ),
        (
            "/enrollment/expiresAt",
            json!((now + chrono::Duration::days(31)).to_rfc3339()),
        ),
        ("/replacedKeyIds", json!([MODEL_KEY])),
        ("/replacedEnrollmentIds", json!([ENROLLMENT_ID])),
        ("/replacedEnrollmentIds", json!(null)),
    ] {
        let mut reply = scoped_receipt(&id, now, 240);
        *reply.pointer_mut(pointer).unwrap() = value;
        let transport = FakeTransport::new(vec![response(201, reply)]);
        let client = CloudClient::new(&transport, &secrets, "test", DEFAULT_API_BASE);
        let err = if store
            .snapshot()
            .unwrap()
            .pending_enrollment()
            .unwrap()
            .is_none()
        {
            client
                .commit_login(&start, &expected, &bundle, || false)
                .unwrap_err()
        } else {
            client.resume_enrollment().err().unwrap()
        };
        assert!(device_start::activation_pending(&err));
        assert!(!format!("{err:#}").contains("cwc_key_"), "{pointer}");
        assert_eq!(transport.requests().len(), 1, "{pointer}");
        let staged = store.snapshot().unwrap();
        assert!(staged.load().is_err());
        let (pending, previous) = staged.pending_enrollment().unwrap().unwrap();
        assert_eq!(pending.bundle.refresh_token, "approved-refresh");
        assert_eq!(
            previous.load().unwrap().unwrap().bundle.access_token,
            "before"
        );
    }
    for ttl in [-1, 600] {
        let transport = FakeTransport::new(vec![response(201, scoped_receipt(&id, now, ttl))]);
        let client = CloudClient::new(&transport, &secrets, "test", DEFAULT_API_BASE);
        assert!(client.resume_enrollment().is_err());
        assert_eq!(transport.requests().len(), 1);
    }
    assert!(store.begin_login().is_err());
    assert!(store.save(bundle).is_err());
}

#[test]
fn scoped_login_fences_stale_or_expired_sessions_and_commits_after_activation() {
    let (secrets, _) = test_secrets();
    let store = AccountSessionStore::new(secrets.clone(), Some("test"), DEFAULT_API_BASE);
    let id = store.device_id().unwrap();
    let now = chrono::Utc::now();
    let mut bundle = scoped_bundle(now);
    let start = serde_json::from_value(scoped_start(&id)).unwrap();
    store
        .save(auth("previous", "old-refresh", "acct-one"))
        .unwrap();
    let stale = store.begin_login().unwrap();
    let expected = store.begin_login().unwrap();
    let transport = FakeTransport::new(vec![response(201, scoped_receipt(&id, now, 240))]);
    let client = CloudClient::new(&transport, &secrets, "test", DEFAULT_API_BASE);
    assert!(
        !client
            .commit_login(&start, &stale, &bundle, || false)
            .unwrap()
    );
    assert!(
        !client
            .commit_login(&start, &expected, &bundle, || true)
            .unwrap()
    );
    bundle.session.as_mut().unwrap().expires_at = (now - chrono::Duration::seconds(1)).to_rfc3339();
    assert!(
        client
            .commit_login(&start, &expected, &bundle, || false)
            .is_err()
    );
    assert!(transport.requests().is_empty());
    assert_eq!(
        store.snapshot().unwrap().fingerprint(),
        expected.fingerprint()
    );
    assert!(
        client
            .commit_login(&start, &expected, &scoped_bundle(now), || !transport
                .requests()
                .is_empty())
            .unwrap()
    );
    assert_eq!(transport.requests().len(), 1);
    assert_eq!(
        store.load().unwrap().unwrap().bundle.access_token,
        "approved-access"
    );
    assert!(
        store
            .snapshot()
            .unwrap()
            .pending_enrollment()
            .unwrap()
            .is_none()
    );
}

#[test]
fn scoped_login_restores_prior_credentials_only_after_confirmed_initial_denial() {
    let (secrets, _) = test_secrets();
    let store = AccountSessionStore::new(secrets.clone(), Some("test"), DEFAULT_API_BASE);
    let id = store.device_id().unwrap();
    let now = chrono::Utc::now();
    let start = serde_json::from_value(scoped_start(&id)).unwrap();
    let issued = FakeTransport::new(vec![response(201, scoped_receipt(&id, now, 240))]);
    let client = CloudClient::new(&issued, &secrets, "test", DEFAULT_API_BASE);
    assert!(
        client
            .commit_login(
                &start,
                &store.begin_login().unwrap(),
                &scoped_bundle(now),
                || false
            )
            .unwrap()
    );
    let mut candidate = scoped_bundle(now);
    candidate.session.as_mut().unwrap().id = "replacement-session".into();
    candidate.refresh_token = "replacement-refresh".into();
    candidate.access_token = "replacement-access".into();
    for (status, code) in [
        (403, "device_enrollment_consent_required"),
        (409, "api_key_limit_reached"),
        (409, "device_enrollment_stale"),
    ] {
        let previous = store.begin_login().unwrap();
        let denied = FakeTransport::new(vec![
            response(200, json!(candidate)),
            response(status, json!({"error":{"code":code}})),
            response(200, json!({})),
        ]);
        let client = CloudClient::new(&denied, &secrets, "test", DEFAULT_API_BASE);
        let error = client
            .poll_device(&start, &previous, Duration::from_secs(60), &mut |_| {})
            .err()
            .unwrap();
        assert!(!device_start::activation_pending(&error));
        assert_eq!(
            error.downcast_ref::<CloudHttpError>().unwrap().code(),
            Some(code)
        );
        let saved = store.snapshot().unwrap();
        assert_eq!(saved.fingerprint(), previous.fingerprint());
        assert!(saved.pending_enrollment().unwrap().is_none());
        assert_eq!(
            saved
                .device_access()
                .unwrap()
                .unwrap()
                .enrollment_id
                .as_deref(),
            Some(ENROLLMENT_ID)
        );
        let requests = denied.requests();
        assert_eq!(requests.len(), 3);
        assert_eq!(requests[2].path, "/api/auth/logout");
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(requests[2].body.as_ref().unwrap())
                .unwrap(),
            json!({"refreshToken":"replacement-refresh"})
        );
    }
}

#[test]
fn scoped_login_keeps_ambiguous_failures_and_replayed_denials_recoverable() {
    for first in [
        response(
            409,
            json!({"code":"api_key_limit_reached", "reconciliationRequired": true}),
        ),
        response(403, json!({"code":"unknown_denial"})),
        response(503, json!({})),
    ] {
        let (secrets, _) = test_secrets();
        let store = AccountSessionStore::new(secrets.clone(), Some("test"), DEFAULT_API_BASE);
        let id = store.device_id().unwrap();
        let now = chrono::Utc::now();
        let start = serde_json::from_value(scoped_start(&id)).unwrap();
        let transport = FakeTransport::new(vec![
            first,
            response(403, json!({"code":"device_enrollment_consent_required"})),
            response(409, json!({"code":"api_key_limit_reached"})),
            response(201, scoped_receipt(&id, now, 240)),
        ]);
        let client = CloudClient::new(&transport, &secrets, "test", DEFAULT_API_BASE);
        let first_error = client
            .commit_login(
                &start,
                &store.begin_login().unwrap(),
                &scoped_bundle(now),
                || false,
            )
            .unwrap_err();
        assert!(device_start::activation_pending(&first_error));
        let original = store.snapshot().unwrap();
        for _ in 0..2 {
            let error = client.resume_enrollment().err().unwrap();
            assert!(device_start::activation_pending(&error));
            let staged = store.snapshot().unwrap();
            assert_ne!(staged.fingerprint(), original.fingerprint());
            assert!(staged.pending_enrollment().unwrap().is_some());
        }
        assert!(client.resume_enrollment().unwrap().is_some());
        assert!(store.snapshot().unwrap().device_access().unwrap().is_some());
        assert_eq!(transport.requests().len(), 4);
    }
}

#[test]
fn scoped_login_resumes_uncertain_activation_without_a_second_approval_or_logout() {
    let (secrets, _) = test_secrets();
    let store = AccountSessionStore::new(secrets.clone(), Some("test"), DEFAULT_API_BASE);
    let id = store.device_id().unwrap();
    let now = chrono::Utc::now();
    let mut previous = auth("previous", "old-refresh", "acct-one");
    previous.session.as_mut().unwrap().id = "previous-session".into();
    store.save(previous).unwrap();
    let start = serde_json::from_value(scoped_start(&id)).unwrap();
    let expected = store.begin_login().unwrap();
    let lost = FakeTransport::new(vec![response(200, json!(scoped_bundle(now)))]);
    let client = CloudClient::new(&lost, &secrets, "test", DEFAULT_API_BASE);
    let error = client
        .poll_device(&start, &expected, Duration::from_secs(60), &mut |_| {})
        .err()
        .unwrap();
    assert!(device_start::activation_pending(&error));
    assert_eq!(lost.requests().len(), 2);
    let staged = store.snapshot().unwrap();
    assert!(staged.requires_device_enrollment());
    assert!(staged.device_access().is_err());
    assert!(!store.clear_if_unchanged(&expected).unwrap());
    assert!(
        store
            .save_if_unchanged(&staged, scoped_bundle(now))
            .is_err()
    );
    let recovered = FakeTransport::new(vec![
        response(201, scoped_receipt(&id, now, 300)),
        response(200, json!({"ok":true})),
    ]);
    let client = CloudClient::new(&recovered, &secrets, "test", DEFAULT_API_BASE);
    let (bundle, enrolled) = client
        .login_or_resume(
            &CloudLoginArgs {
                no_open: false,
                timeout_seconds: 60,
            },
            DEFAULT_API_BASE,
            "test",
            &mut Vec::new(),
            &mut |_| panic!("unexpected browser prompt"),
            &mut |_| panic!("unexpected poll"),
        )
        .unwrap();
    assert!(enrolled);
    assert_eq!(bundle.refresh_token, "approved-refresh");
    let requests = recovered.requests();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0].path, "/api/account/device-link");
    assert_eq!(requests[0].bearer, lost.requests()[1].bearer);
    assert_eq!(requests[0].body, lost.requests()[1].body);
    assert_eq!(requests[1].path, "/api/auth/logout");
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(requests[1].body.as_ref().unwrap()).unwrap(),
        json!({"refreshToken":"old-refresh"})
    );
    let saved = store.snapshot().unwrap();
    assert!(saved.pending_enrollment().unwrap().is_none());
    assert_eq!(
        saved
            .device_access()
            .unwrap()
            .unwrap()
            .enrollment_id
            .as_deref(),
        Some(ENROLLMENT_ID)
    );
    assert!(client.resume_enrollment().unwrap().is_none());
}

#[test]
fn scoped_login_recovery_persists_rotated_refresh_before_retry_and_supports_logout() {
    let (secrets, _) = test_secrets();
    let store = AccountSessionStore::new(secrets.clone(), Some("test"), DEFAULT_API_BASE);
    let id = store.device_id().unwrap();
    let now = chrono::Utc::now();
    let mut pending = scoped_bundle(now);
    pending.session.as_mut().unwrap().expires_at =
        (now - chrono::Duration::seconds(1)).to_rfc3339();
    store
        .save(auth("previous", "old-refresh", "acct-one"))
        .unwrap();
    store
        .with_transaction(|transaction| transaction.stage_enrollment(&id, pending))
        .unwrap();
    let mut rotated = scoped_bundle(now);
    rotated.user = None;
    rotated.refresh_token = "rotated-refresh".into();
    rotated.access_token = "rotated-access".into();
    let transport = FakeTransport::new(vec![
        response(200, json!(rotated)),
        response(503, json!({})),
        response(200, json!({})),
        response(200, json!({})),
    ]);
    let client = CloudClient::new(&transport, &secrets, "test", DEFAULT_API_BASE);
    assert!(client.resume_enrollment().is_err());
    let staged = store.snapshot().unwrap();
    let (pending, original) = staged.pending_enrollment().unwrap().unwrap();
    assert_eq!(pending.bundle.refresh_token, "rotated-refresh");
    assert_eq!(
        original.load().unwrap().unwrap().bundle.refresh_token,
        "old-refresh"
    );
    assert!(client.logout().unwrap());
    let requests = transport.requests();
    assert_eq!(requests.len(), 4);
    assert_eq!(requests[0].path, "/api/auth/refresh");
    assert_eq!(requests[1].bearer.as_deref(), Some("rotated-access"));
    for (request, token) in requests[2..].iter().zip(["rotated-refresh", "old-refresh"]) {
        assert_eq!(request.path, "/api/auth/logout");
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(request.body.as_ref().unwrap()).unwrap(),
            json!({"refreshToken": token})
        );
    }
    assert!(store.load().unwrap().is_none());
    assert!(client.resume_enrollment().unwrap().is_none());
    assert!(store.snapshot().unwrap().requires_device_enrollment());
}

#[test]
fn scoped_renewal_preserves_enrollment_and_key_identity_after_proof_expiry() {
    let (secrets, _) = test_secrets();
    let store = AccountSessionStore::new(secrets.clone(), Some("test"), DEFAULT_API_BASE);
    let id = store.device_id().unwrap();
    let now = chrono::Utc::now();
    let bundle = scoped_bundle(now);
    let mut other = scoped_receipt(&id, now, 240);
    other["enrollment"]["id"] = json!("0f0628ce-ab71-4868-a695-7b3ec736ebc1");
    let transport = FakeTransport::new(vec![
        response(201, scoped_receipt(&id, now, 60)),
        response(201, scoped_receipt(&id, now, 240)),
        response(201, other),
        response(401, json!({"code":"device_enrollment_expired"})),
    ]);
    let client = CloudClient::new(&transport, &secrets, "test", DEFAULT_API_BASE);
    let mut old = client.scoped_model_access(&bundle, &id, None).unwrap();
    old.expires_at = now.timestamp() - 1;
    let renewed = client
        .scoped_model_access(&bundle, &id, Some(&old))
        .unwrap();
    assert_eq!(renewed.expires_at, now.timestamp() + 240);
    assert_eq!(renewed.enrollment_id, old.enrollment_id);
    assert_eq!(renewed.api_key_id, old.api_key_id);
    assert_ne!(renewed.credential, old.credential);
    for _ in 0..2 {
        assert!(
            client
                .scoped_model_access(&bundle, &id, Some(&old))
                .is_err()
        );
    }
    let requests = transport.requests();
    assert_eq!(requests.len(), 4);
    assert!(requests.iter().all(|req| req.body == requests[0].body));
}

#[test]
fn interactive_login_prompts_for_a_legacy_upgrade_and_recovers_staged_approval() {
    let (secrets, _) = test_secrets();
    let store = AccountSessionStore::new(secrets.clone(), Some("test"), DEFAULT_API_BASE);
    let id = store.device_id().unwrap();
    let now = chrono::Utc::now();
    let transport = FakeTransport::new(vec![
        response(201, scoped_receipt(&id, now, 300)),
        response(200, json!({"ok":true})),
    ]);
    let client = CloudClient::new(&transport, &secrets, "test", DEFAULT_API_BASE);
    assert!(client.interactive_login_required(false).unwrap());
    let mut previous = scoped_bundle(now);
    previous.session.as_mut().unwrap().id = "previous-session".into();
    previous.refresh_token = "previous-refresh".into();
    previous.access_token = "previous-access".into();
    store.save(previous).unwrap();
    let original = store.snapshot().unwrap();
    assert!(!client.interactive_login_required(false).unwrap());
    assert!(client.interactive_login_required(true).unwrap());
    assert_eq!(
        original.fingerprint(),
        store.snapshot().unwrap().fingerprint()
    );
    assert!(transport.requests().is_empty());
    store
        .with_transaction(|transaction| transaction.stage_enrollment(&id, scoped_bundle(now)))
        .unwrap();
    assert!(!client.interactive_login_required(true).unwrap());
    assert!(!client.interactive_login_required(false).unwrap());
    let requests = transport.requests();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0].path, "/api/account/device-link");
    assert_eq!(requests[1].path, "/api/auth/logout");
    assert_eq!(
        store
            .snapshot()
            .unwrap()
            .device_access()
            .unwrap()
            .unwrap()
            .enrollment_id
            .as_deref(),
        Some(ENROLLMENT_ID)
    );
}

#[test]
fn scoped_account_switch_keeps_both_sessions_staged_until_previous_logout_is_acknowledged() {
    let (secrets, _) = test_secrets();
    let store = AccountSessionStore::new(secrets.clone(), Some("test"), DEFAULT_API_BASE);
    let id = store.device_id().unwrap();
    let now = chrono::Utc::now();
    let mut previous = auth("old-access", "old-refresh", "different-account");
    previous.session.as_mut().unwrap().id = "old-session".into();
    store.save(previous).unwrap();
    let start = serde_json::from_value(scoped_start(&id)).unwrap();
    let transport = FakeTransport::new(vec![
        response(200, json!(scoped_bundle(now))),
        response(201, scoped_receipt(&id, now, 300)),
        response(502, json!({"code":"auth_session_runtime_revoke_pending"})),
        response(201, scoped_receipt(&id, now, 300)),
        response(200, json!({"ok":false})),
        response(201, scoped_receipt(&id, now, 300)),
        response(200, json!({"ok":true,"revoked":0})),
    ]);
    let client = CloudClient::new(&transport, &secrets, "test", DEFAULT_API_BASE);
    let error = client
        .poll_device(
            &start,
            &store.begin_login().unwrap(),
            Duration::from_secs(60),
            &mut |_| {},
        )
        .err()
        .unwrap();
    assert!(device_start::activation_pending(&error));
    let staged = store.snapshot().unwrap();
    assert!(staged.load().is_err());
    let (pending, original) = staged.pending_enrollment().unwrap().unwrap();
    assert_eq!(pending.bundle.refresh_token, "approved-refresh");
    assert_eq!(
        original.load().unwrap().unwrap().bundle.refresh_token,
        "old-refresh"
    );
    assert_eq!(transport.requests().len(), 3);
    let resumed = CloudClient::new(&transport, &secrets, "test", DEFAULT_API_BASE);
    assert!(resumed.interactive_login_required(true).is_err());
    assert!(store.snapshot().unwrap().load().is_err());
    assert!(!resumed.interactive_login_required(true).unwrap());
    let requests = transport.requests();
    assert_eq!(requests.len(), 7);
    for i in [2, 4, 6] {
        assert_eq!(requests[i].path, "/api/auth/logout");
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(requests[i].body.as_ref().unwrap())
                .unwrap(),
            json!({"refreshToken":"old-refresh"})
        );
    }
    assert_eq!(
        store
            .snapshot()
            .unwrap()
            .device_access()
            .unwrap()
            .unwrap()
            .account_id,
        "acct-one"
    );
}

const RUNNER_SLOT: &str = "cwc-remote-control-enrollment-v1";
const RUNNER_ID: &str = "enrollment_80a1805c-c8e8-4a91-97cd-0fabb885bb95";
const DEVICE_ID: &str = "53462187-c2d2-4b2f-b866-3f792871ab23";

fn legacy_runner_fixture() -> serde_json::Value {
    json!({
        "schemaVersion":1, "controlPlaneBase":"https://api.codewhale.net/",
        "accountRef":"acct-one", "runnerEnrollmentId":RUNNER_ID, "deviceId":"device-old",
        "targetRef":"folder-a", "targetGrantRef":"grant-a", "runtimeVersion":"0.10.5",
        "runtimeCommit":"a".repeat(40), "bootstrapSecret":"A".repeat(43),
    })
}

#[test]
fn scoped_login_migrates_runner_once_and_recovers_the_exact_receipt() {
    let now = chrono::Utc::now();
    let (secrets, _) = test_secrets();
    let store = AccountSessionStore::new(secrets.clone(), None, DEFAULT_API_BASE);
    let slot = codewhale_secrets::account::account_auth_slot("default", DEFAULT_API_BASE);
    secrets
        .set(
            &slot.replace("codewhale-cloud-auth-v1-", "codewhale-device-id-v1-"),
            DEVICE_ID,
        )
        .unwrap();
    let raw = legacy_runner_fixture().to_string();
    secrets.set(RUNNER_SLOT, &raw).unwrap();
    let start = serde_json::from_value(scoped_start(DEVICE_ID)).unwrap();
    let mut accepted = scoped_receipt(DEVICE_ID, now, 240);
    let missing = accepted.clone();
    accepted["replacedRunnerId"] = json!(RUNNER_ID);
    let mut mismatch = accepted.clone();
    mismatch["replacedRunnerId"] = json!("enrollment_1547c4ff-19f7-48cf-adde-54f29ac17706");
    let transport = FakeTransport::new(vec![
        response(201, missing.clone()),
        response(201, mismatch.clone()),
        response(201, accepted.clone()),
        response(201, accepted),
        response(201, mismatch),
        response(201, missing),
    ]);
    let client = CloudClient::new(&transport, &secrets, "default", DEFAULT_API_BASE);
    let bundle = scoped_bundle(now);
    let error = client
        .commit_login(&start, &store.begin_login().unwrap(), &bundle, || false)
        .unwrap_err();
    assert!(device_start::activation_pending(&error));
    let pin = "716453697f67c10dba1c8a49abed492f8f1c5df3769964c7f60d0088fd81478f";
    let saved = secrets.get(&slot).unwrap().unwrap();
    assert!(!saved.contains(pin) && !saved.contains(&"A".repeat(43)));
    let mut rotated = legacy_runner_fixture();
    rotated["bootstrapSecret"] = json!("E".repeat(43));
    secrets.set(RUNNER_SLOT, &rotated.to_string()).unwrap();
    assert!(client.resume_enrollment().is_err());
    assert_eq!(transport.requests().len(), 1);
    secrets.set(RUNNER_SLOT, &raw).unwrap();
    assert!(client.resume_enrollment().is_err());
    assert!(
        store
            .snapshot()
            .unwrap()
            .pending_enrollment()
            .unwrap()
            .is_some()
    );
    assert!(client.resume_enrollment().unwrap().is_some());
    let active = store.snapshot().unwrap().device_access().unwrap().unwrap();
    assert_eq!(
        active
            .enrollment_receipt
            .as_ref()
            .unwrap()
            .replaced_runner_id
            .as_deref(),
        Some(RUNNER_ID)
    );
    let renew = || client.scoped_model_access(&bundle, DEVICE_ID, Some(&active));
    assert!(renew().is_ok());
    assert!(renew().is_err());
    assert!(renew().is_err());
    let requests = transport.requests();
    assert_eq!(requests.len(), 6);
    for (index, request) in requests.iter().enumerate() {
        let body = request.body.as_deref().unwrap();
        let value: serde_json::Value = serde_json::from_slice(body).unwrap();
        assert!(!String::from_utf8_lossy(body).contains(&"A".repeat(43)));
        if index < 3 {
            assert!(value["legacyRunner"] == json!({"id":RUNNER_ID,"proof":pin}));
        } else {
            assert!(value.get("legacyRunner").is_none());
        }
    }
    assert!(secrets.get(RUNNER_SLOT).unwrap().as_deref() == Some(raw.as_str()));
}

#[test]
fn scoped_login_runner_proof_rejects_malformed_records_and_ignores_foreign_slots() {
    let (secrets, _) = test_secrets();
    let bundle = scoped_bundle(chrono::Utc::now());
    let store = AccountSessionStore::new(secrets.clone(), None, DEFAULT_API_BASE);
    let id = store.device_id().unwrap();
    let proof = || store.legacy_runner_proof(&bundle, &id);
    assert!(proof().unwrap().is_none());
    secrets
        .set(RUNNER_SLOT, &legacy_runner_fixture().to_string())
        .unwrap();
    for (profile, base) in [
        ("work", DEFAULT_API_BASE),
        ("default", "https://example.test"),
    ] {
        let other = AccountSessionStore::new(secrets.clone(), Some(profile), base);
        assert!(
            other
                .legacy_runner_proof(&bundle, &other.device_id().unwrap())
                .unwrap()
                .is_none()
        );
    }
    for (field, value) in [
        ("controlPlaneBase", "https://example.test/"),
        ("accountRef", "acct-other"),
    ] {
        let mut raw = legacy_runner_fixture();
        raw[field] = json!(value);
        secrets.set(RUNNER_SLOT, &raw.to_string()).unwrap();
        assert!(proof().unwrap().is_none());
    }
    for (field, value) in [
        ("runnerEnrollmentId", json!("enrollment_bad")),
        ("bootstrapSecret", json!("B".repeat(43))),
        ("bootstrapSecret", json!("A".repeat(42))),
        ("schemaVersion", json!(2)),
    ] {
        let mut raw = legacy_runner_fixture();
        raw[field] = value;
        secrets.set(RUNNER_SLOT, &raw.to_string()).unwrap();
        assert!(proof().is_err());
    }
}
