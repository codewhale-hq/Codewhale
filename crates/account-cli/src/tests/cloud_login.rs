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
