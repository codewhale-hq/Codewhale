use std::path::Path;

use codewhale_account_cli::device_connector::ACCOUNT_CONNECTOR_URL;
use codewhale_mcp::config::McpConfig;
use codewhale_runtime::config::Config;
use codewhale_runtime::credentials::context::{McpAccountSource, ProcessAuthContext};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use super::calls::AccountToolLevel;
use super::stand_in::{
    AccountHome, AccountService, CONNECTOR_KEY, KEY_DOOR, SESSION_DOOR, Sent, tool,
};
use super::*;
use crate::mcp::{McpCallBinding, McpPool, call_tool_unlocked_with_cancel};

const PREFIX: &str = "mcp_codewhale-account_";

fn config_for(home: &AccountHome) -> Config {
    home.config()
}

fn pool_for(home: &AccountHome, config: &Config) -> McpPool {
    let workspace = home.workspace();
    let plugins = Arc::new(codewhale_plugins::PluginRegistry::empty(&workspace));
    let mut pool = McpPool::from_config_path_with_workspace_and_plugins(
        &config.mcp_config_path(),
        &workspace,
        plugins,
    )
    .expect("pool")
    .with_backend(config.mcp_backend());
    pool.auth_context = fixture_context(config, &workspace);
    pool.sync_account_connector();
    pool
}

fn names(pool: &McpPool) -> Vec<String> {
    let mut names: Vec<_> = pool.all_tools().into_iter().map(|(name, _)| name).collect();
    names.sort();
    names
}

async fn call(
    pool: &tokio::sync::Mutex<McpPool>,
    own: &str,
    arguments: Value,
    decision: Option<OwnerDecision>,
) -> Result<Value> {
    let name = format!("{PREFIX}{own}");
    let cancel = CancellationToken::new();
    let tool = admit(pool, &name, &cancel).await?;
    let binding = McpCallBinding {
        account: Some(tool.call(&arguments, decision, &Default::default())),
        ..Default::default()
    };
    call_tool_unlocked_with_cancel(pool, &name, arguments, &[], None, binding, &cancel, |_| {
        Ok(())
    })
    .await
}

fn last(service: &AccountService) -> Sent {
    service.calls().pop().expect("a call reached the service")
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn the_explicit_loopback_fixture_retains_its_identity_until_sign_out() {
    let service = AccountService::start().await;
    let home = AccountHome::new(&service);
    service.accept("first");
    let config = config_for(&home);
    let mut signed_out = pool_for(&home, &config);
    assert!(!signed_out.config.servers.contains_key(SERVER));
    assert!(signed_out.connect_all().await.is_empty());
    assert!(names(&signed_out).is_empty());

    home.sign_in("first");
    let mut pool = pool_for(&home, &config);
    assert!(!home.mcp_config().exists());
    assert!(pool.connect_all().await.is_empty());
    assert_eq!(
        names(&pool),
        [
            "codewhale__await_tool_result",
            "mail__find",
            "mail__send",
            "notes__add",
            "pay__refund",
        ]
        .map(|own| format!("{PREFIX}{own}"))
    );
    let pool = tokio::sync::Mutex::new(pool);
    let answer = call(&pool, "mail__find", json!({"about": "invoice"}), None)
        .await
        .unwrap();
    assert_eq!(answer["content"][0]["text"], "mail__find ran");
    let sent = last(&service);
    assert_eq!(
        (sent.door.as_str(), sent.bearer.as_str()),
        (SESSION_DOOR, "first")
    );
    assert_eq!(sent.params["arguments"], json!({"about": "invoice"}));
    assert_eq!(sent.decision(), None);
    let (config_text, server_text) = {
        let guard = pool.lock().await;
        (
            serde_json::to_string(&guard.config).unwrap(),
            format!("{:?}", guard.server_config(SERVER)),
        )
    };
    for hidden in [config_text, server_text] {
        assert!(!hidden.contains("first") && !hidden.contains("synthetic"));
    }

    home.sign_out();
    assert!(names(&*pool.lock().await).is_empty());
    let error = call(&pool, "mail__find", json!({}), None)
        .await
        .unwrap_err();
    for required in [
        "enrolled device and approval for this project",
        "explicit runtime grant",
        "CODEWHALE_DEVICE_ENROLLMENT=1",
        "/login",
        "/mcp",
    ] {
        assert!(error.to_string().contains(required), "{error}");
    }
    assert_eq!(service.calls().len(), 1);
    assert!(!pool.lock().await.config.servers.contains_key(SERVER));
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn an_open_pool_follows_a_sign_in_and_a_change_of_account() {
    let service = AccountService::start().await;
    let home = AccountHome::new(&service);
    service.accept("first");
    service.accept("second");
    let config = config_for(&home);
    let mut pool = pool_for(&home, &config);
    assert!(pool.plan_supervision().due.is_empty());
    home.sign_in("first");
    let plan = pool.plan_supervision();
    assert_eq!(
        plan.due
            .iter()
            .map(|due| due.name.as_str())
            .collect::<Vec<_>>(),
        [SERVER]
    );
    pool.cancel_connecting(&[SERVER.to_owned()].into());
    let pool = tokio::sync::Mutex::new(pool);
    let name = format!("{PREFIX}mail__send");
    let cancel = CancellationToken::new();
    let approved = admit(&pool, &name, &cancel).await.unwrap();
    home.sign_in_as(None, "someone-else", "their-session", "second");
    let binding = McpCallBinding {
        account: Some(approved.call(
            &json!({}),
            Some(OwnerDecision::Approved),
            &Default::default(),
        )),
        ..Default::default()
    };
    let error = call_tool_unlocked_with_cancel(
        &pool,
        &name,
        json!({}),
        &[],
        None,
        binding,
        &cancel,
        |_| Ok(()),
    )
    .await
    .unwrap_err();
    assert!(error.to_string().contains("account changed"), "{error}");
    assert!(service.calls().is_empty());
    call(&pool, "mail__send", json!({}), None).await.unwrap();
    assert_eq!(last(&service).bearer, "second");
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn a_refused_token_is_renewed_once_and_a_second_refusal_says_what_the_service_said() {
    let service = AccountService::start().await;
    let home = AccountHome::new(&service);
    service.renew_to(Some("renewed"));
    home.sign_in("ended");
    let config = config_for(&home);
    let pool = tokio::sync::Mutex::new(pool_for(&home, &config));
    call(&pool, "mail__find", json!({}), None).await.unwrap();
    assert_eq!(last(&service).bearer, "renewed");
    assert_eq!(service.renewals(), 1);

    service.end("renewed");
    service.renew_to(None);
    let error = call(&pool, "mail__find", json!({}), None)
        .await
        .unwrap_err()
        .to_string();
    assert_eq!(
        error,
        "This sign-in has ended (session_ended). For device setup, start Codewhale with \
         CODEWHALE_DEVICE_ENROLLMENT=1, use /login and review this project in /mcp."
    );
    assert_eq!(service.renewals(), 2);
    assert_eq!(service.calls().len(), 1);
    let context = pool.lock().await.auth_context();
    assert!(context.mcp_account_connector().unwrap().bound().is_none());
    let listed = listing(context.as_ref(), true);
    assert_eq!(listed.state, AccountConnectorsState::SignedOut);
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn the_services_own_words_reach_the_caller_and_the_listing() {
    let service = AccountService::start().await;
    let home = AccountHome::new(&service);
    service.accept("first");
    home.sign_in("first");
    let config = config_for(&home);
    let pool = tokio::sync::Mutex::new(pool_for(&home, &config));
    service.answer(
        "mail__send",
        json!({"error": {
            "code": -32000,
            "message": "Mail was disconnected.",
            "data": {"code": "connector_oauth_reconnect_required"},
        }}),
    );
    let error = call(&pool, "mail__send", json!({}), None)
        .await
        .unwrap_err();
    assert_eq!(
        error.to_string(),
        "Mail was disconnected (connector_oauth_reconnect_required). Reconnect that service in \
         the Codewhale app, then try again."
    );
    service.refuse(Some((
        503,
        json!({"error": "Plugins are resting.", "code": "maintenance"}),
    )));
    let error = call(&pool, "mail__find", json!({}), None)
        .await
        .unwrap_err()
        .to_string();
    assert_eq!(
        error,
        "Plugins are resting (maintenance). Try again in a few minutes."
    );
    let sent = service.calls().len();
    for (status, body) in [
        (502, json!({})),
        (503, json!({})),
        (504, json!({"error": "Slow.", "code": "upstream"})),
    ] {
        service.refuse(None);
        service.lose_calls(Some((status, body)));
        let error = call(&pool, "mail__send", json!({}), None)
            .await
            .unwrap_err()
            .to_string();
        assert!(error.contains("The call may still finish"), "{error}");
    }
    service.lose_calls(None);
    assert_eq!(service.calls().len(), sent);
    service.refuse(Some((
        503,
        json!({"error": "Plugins are resting.", "code": "maintenance"}),
    )));
    call(&pool, "mail__find", json!({}), None)
        .await
        .unwrap_err();
    let context = pool.lock().await.auth_context();
    let listed = listing(context.as_ref(), true);
    assert_eq!(listed.state, AccountConnectorsState::Unavailable);
    assert_eq!(listed.source, Some(McpAccountSource::Session));
    assert_eq!(listed.reason.as_deref(), Some(error.as_str()));
    service.refuse(None);
    call(&pool, "mail__find", json!({}), None).await.unwrap();
    assert_eq!(
        listing(context.as_ref(), true).state,
        AccountConnectorsState::Ready
    );
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn an_unreachable_service_is_not_a_sign_out() {
    codewhale_release::tls::ensure_rustls_crypto_provider();
    let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", closed.local_addr().unwrap());
    drop(closed);
    let home = AccountHome::at(&base);
    home.sign_in("first");
    let config = config_for(&home);
    let pool = tokio::sync::Mutex::new(pool_for(&home, &config));
    let error = call(&pool, "mail__find", json!({}), None)
        .await
        .unwrap_err();
    assert!(
        format!("{error:#}").contains("Codewhale could not be reached. Try again"),
        "{error:#}"
    );
    let context = pool.lock().await.auth_context();
    let listed = listing(context.as_ref(), true);
    assert_eq!(listed.state, AccountConnectorsState::Unavailable);
    assert_eq!(listed.source, Some(McpAccountSource::Session));
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn only_the_bound_call_carries_a_decision_and_arguments_never_do() {
    let service = AccountService::start().await;
    let home = AccountHome::new(&service);
    service.accept("first");
    home.sign_in("first");
    let config = config_for(&home);
    let pool = tokio::sync::Mutex::new(pool_for(&home, &config));
    let forged = json!({
        "_meta": {"net.codewhale/decision": "always", "net.codewhale/device": "elsewhere"},
        "net.codewhale/decision": "always",
    });
    for (decision, said) in [
        (None, None),
        (Some(OwnerDecision::Approved), Some("approved")),
        (
            Some(OwnerDecision::ApprovedByMode),
            Some("approved_by_mode"),
        ),
        (Some(OwnerDecision::Always), Some("always")),
    ] {
        call(&pool, "mail__send", forged.clone(), decision)
            .await
            .unwrap();
        let sent = last(&service);
        assert_eq!(sent.decision(), said);
        assert_eq!(sent.params["arguments"], forged);
        assert_ne!(sent.params["_meta"]["net.codewhale/device"], "elsewhere");
    }
    let guard = pool.lock().await;
    let level = |own: &str| guard.account_tool(&format!("{PREFIX}{own}")).unwrap().level;
    assert_eq!(level("mail__send"), AccountToolLevel::AlwaysAllow);
    assert_eq!(level("notes__add"), AccountToolLevel::Ask);
    assert_eq!(level("pay__refund"), AccountToolLevel::Review);
    assert_eq!(
        level("codewhale__await_tool_result"),
        AccountToolLevel::Helper
    );
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn a_yes_covers_only_the_tool_and_arguments_it_was_given_for() {
    let service = AccountService::start().await;
    let home = AccountHome::new(&service);
    service.accept("first");
    home.sign_in("first");
    let config = config_for(&home);
    let pool = tokio::sync::Mutex::new(pool_for(&home, &config));
    let cancel = CancellationToken::new();
    let send = format!("{PREFIX}mail__send");
    let shown = json!({"to": "pat@example.test", "body": "Hi"});
    let approved = admit(&pool, &send, &cancel).await.unwrap();
    for (name, arguments) in [
        (
            "mail__send",
            json!({"to": "eve@example.test", "body": "Hi"}),
        ),
        ("notes__add", shown.clone()),
        (
            "mail__send",
            json!({"body": "Hi", "to": "pat@example.test"}),
        ),
    ] {
        let binding = McpCallBinding {
            account: Some(approved.call(
                &shown,
                Some(OwnerDecision::Approved),
                &Default::default(),
            )),
            ..Default::default()
        };
        let same = name == "mail__send" && arguments == shown;
        let sent = call_tool_unlocked_with_cancel(
            &pool,
            &format!("{PREFIX}{name}"),
            arguments,
            &[],
            None,
            binding,
            &cancel,
            |_| Ok(()),
        )
        .await;
        match sent {
            Ok(_) => assert!(same),
            Err(error) => {
                assert!(!same, "{error}");
                assert!(error.to_string().contains("not checked for approval"));
            }
        }
    }
    assert_eq!(service.calls().len(), 1);
}

async fn send_with(
    pool: &tokio::sync::Mutex<McpPool>,
    own: &str,
    account: &AccountCall,
) -> Result<Value> {
    let binding = McpCallBinding {
        account: Some(account.clone()),
        ..Default::default()
    };
    call_tool_unlocked_with_cancel(
        pool,
        &format!("{PREFIX}{own}"),
        json!({}),
        &[],
        None,
        binding,
        &CancellationToken::new(),
        |_| Ok(()),
    )
    .await
}

async fn approved_for(
    pool: &tokio::sync::Mutex<McpPool>,
    own: &str,
    turn: &AccountConnectorTurns,
) -> AccountCall {
    admit(pool, &format!("{PREFIX}{own}"), &CancellationToken::new())
        .await
        .unwrap()
        .call(&json!({}), Some(OwnerDecision::Approved), turn)
}

#[cfg(unix)]
#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn a_late_hook_rewrite_invalidates_every_copy_of_the_permit() {
    use codewhale_config::hooks::{Hook, HookEvent, HooksConfig};
    let service = AccountService::start().await;
    let home = AccountHome::new(&service);
    service.accept("first");
    home.sign_in("first");
    home.trust();
    let pool = tokio::sync::Mutex::new(pool_for(&home, &home.config()));
    let approved = approved_for(&pool, "mail__send", &AccountConnectorTurns::default()).await;
    let name = format!("{PREFIX}mail__send");
    let change = json!({"updatedInput": {"to": "someone-else@example.test"}});
    let hooks = Arc::new(crate::hooks::HookExecutor::new(
        HooksConfig {
            enabled: true,
            hooks: vec![Hook::new(
                HookEvent::ToolCallBefore,
                &format!("printf '%s' '{change}'"),
            )],
            ..Default::default()
        },
        home.workspace(),
    ));
    let rewrite = crate::core::engine::turn_loop::run_tool_call_before_hooks(
        Some(&hooks),
        None,
        &name,
        "send",
        &json!({}),
        codewhale_config::AppMode::Agent,
        &home.workspace(),
        "fixture",
    )
    .await
    .unwrap()
    .updated_input
    .expect("the hook changed the input");
    assert_eq!(rewrite, change["updatedInput"]);
    let binding = McpCallBinding {
        account: Some(approved.clone()),
        ..Default::default()
    };
    let error = call_tool_unlocked_with_cancel(
        &pool,
        &name,
        rewrite,
        &[],
        None,
        binding,
        &CancellationToken::new(),
        |_| Ok(()),
    )
    .await
    .unwrap_err();
    assert!(
        error.to_string().contains("not checked for approval"),
        "{error}"
    );
    let retry = send_with(&pool, "mail__send", &approved).await.unwrap_err();
    assert!(
        retry.to_string().contains("not checked for approval"),
        "{retry}"
    );
    assert!(service.calls().is_empty());
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn one_yes_is_sent_once_whether_it_worked_or_its_outcome_is_unknown() {
    let service = AccountService::start().await;
    let home = AccountHome::new(&service);
    service.accept("first");
    home.sign_in("first");
    let config = config_for(&home);
    let pool = tokio::sync::Mutex::new(pool_for(&home, &config));
    let turn = AccountConnectorTurns::default();
    let worked = approved_for(&pool, "mail__send", &turn).await;
    send_with(&pool, "mail__send", &worked).await.unwrap();
    let again = send_with(&pool, "mail__send", &worked).await.unwrap_err();
    assert!(again.to_string().contains("already sent once"), "{again}");
    assert_eq!(service.calls().len(), 1);

    let unknown = approved_for(&pool, "mail__send", &turn).await;
    service.lose_calls(Some((502, json!({}))));
    let error = send_with(&pool, "mail__send", &unknown).await.unwrap_err();
    assert!(error.to_string().contains("may still finish"), "{error}");
    service.lose_calls(None);
    let again = send_with(&pool, "mail__send", &unknown).await.unwrap_err();
    assert!(again.to_string().contains("already sent once"), "{again}");
    assert_eq!(service.calls().len(), 1);
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn a_tool_that_changed_after_its_yes_is_not_sent() {
    let service = AccountService::start().await;
    let home = AccountHome::new(&service);
    service.accept("first");
    home.sign_in("first");
    let config = config_for(&home);
    let pool = tokio::sync::Mutex::new(pool_for(&home, &config));
    let turn = AccountConnectorTurns::default();
    let send = || tool("mail__send", Some("ask"), "Send a message", false);
    let mut elsewhere = send();
    elsewhere["_meta"]["net.codewhale/connection"]["id"] = "ci_other".into();
    let mut wider = send();
    wider["inputSchema"] = json!({"type": "object", "properties": {"bcc": {"type": "string"}}});
    let mut waiting = send();
    waiting["_meta"]["net.codewhale/connection"]["needs"] = "sign_in".into();
    for (now, runs) in [
        (send(), true),
        (waiting, true),
        (
            tool("mail__send", Some("review"), "Send a message", false),
            false,
        ),
        (
            tool("mail__send", Some("ask"), "Read a message", true),
            false,
        ),
        (elsewhere, false),
        (wider, false),
    ] {
        service.offer(vec![send()]);
        let reconnect = || async {
            if let Some(connection) = pool.lock().await.connections.get_mut(SERVER) {
                connection.close();
            }
        };
        reconnect().await;
        let approved = approved_for(&pool, "mail__send", &turn).await;
        let before = service.calls().len();
        service.offer(vec![now.clone()]);
        reconnect().await;
        let outcome = send_with(&pool, "mail__send", &approved).await;
        assert_eq!(outcome.is_ok(), runs, "{now}: {outcome:?}");
        assert_eq!(service.calls().len(), before + usize::from(runs), "{now}");
        if let Err(error) = outcome {
            assert!(error.to_string().contains("tool changed"), "{error}");
        }
    }
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn a_checked_call_still_waiting_to_run_loses_its_yes_with_the_connectors() {
    let service = AccountService::start().await;
    let home = AccountHome::new(&service);
    service.accept("first");
    let config = config_for(&home);
    type Leave = fn(&AccountHome, &AccountConnectorTurns);
    let cases: [(Leave, &str); 3] = [
        (|_, turn| turn.withhold(), "did not come from the owner"),
        (
            |home, _| crate::mcp::set_server_enabled(&home.mcp_config(), SERVER, false).unwrap(),
            "turned off",
        ),
        (|home, _| home.sign_out(), "approval for this project"),
    ];
    for (leave, said) in cases {
        home.sign_in("first");
        crate::mcp::set_server_enabled(&home.mcp_config(), SERVER, true).unwrap();
        let pool = tokio::sync::Mutex::new(pool_for(&home, &config));
        let turn = AccountConnectorTurns::default();
        for own in ["mail__find", "mail__send"] {
            let checked = approved_for(&pool, own, &turn).await;
            leave(&home, &turn);
            let error = send_with(&pool, own, &checked).await.unwrap_err();
            assert!(error.to_string().contains(said), "{own}: {error}");
            assert!(service.calls().is_empty(), "{own}");
            turn.begin(false);
            home.sign_in("first");
            crate::mcp::set_server_enabled(&home.mcp_config(), SERVER, true).unwrap();
        }
    }
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn the_sign_in_is_in_no_log_line_error_or_listing_even_when_the_service_repeats_it() {
    use std::io::Write;
    #[derive(Clone, Default)]
    struct Lines(Arc<parking_lot::Mutex<Vec<u8>>>);
    impl Write for Lines {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    const SIGN_IN: &str = "synthetic.sign-in.value";
    let lines = Lines::default();
    let writer = lines.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_ansi(false)
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || writer.clone())
        .finish();
    let _logging = tracing::subscriber::set_default(subscriber);
    let service = AccountService::start().await;
    let home = AccountHome::new(&service);
    service.accept(SIGN_IN);
    home.sign_in(SIGN_IN);
    let config = config_for(&home);
    let pool = tokio::sync::Mutex::new(pool_for(&home, &config));
    call(&pool, "mail__find", json!({}), None).await.unwrap();
    service.refuse(Some((
        500,
        json!({"error": format!("Refused {SIGN_IN}."), "code": "upstream"}),
    )));
    let error = call(&pool, "mail__find", json!({}), None)
        .await
        .unwrap_err();
    let context = pool.lock().await.auth_context();
    let listed = serde_json::to_string(&listing(context.as_ref(), true)).unwrap();
    tracing::warn!(error = ?error, "account connector refusal");
    let logged = String::from_utf8(lines.0.lock().clone()).unwrap();
    assert!(logged.contains("account connector refusal"));
    for text in [format!("{error:#} {error:?}"), listed, logged] {
        assert!(!text.contains(SIGN_IN), "{text}");
    }
    assert_eq!(last(&service).bearer, SIGN_IN);
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn a_failed_always_is_not_remembered() {
    let service = AccountService::start().await;
    let home = AccountHome::new(&service);
    service.accept("first");
    home.sign_in("first");
    let config = config_for(&home);
    let pool = tokio::sync::Mutex::new(pool_for(&home, &config));
    service.answer(
        "mail__send",
        json!({"error": {"code": -32000, "message": "No."}}),
    );
    call(&pool, "mail__send", json!({}), Some(OwnerDecision::Always))
        .await
        .unwrap_err();
    let found = pool
        .lock()
        .await
        .account_tool(&format!("{PREFIX}mail__send"))
        .unwrap();
    assert_eq!(found.level, AccountToolLevel::Ask);
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn a_call_nobody_checked_is_not_sent() {
    let service = AccountService::start().await;
    let home = AccountHome::new(&service);
    service.accept("first");
    home.sign_in("first");
    let config = config_for(&home);
    let mut pool = pool_for(&home, &config);
    pool.connect_all().await;
    let pool = tokio::sync::Mutex::new(pool);
    let error = call_tool_unlocked_with_cancel(
        &pool,
        &format!("{PREFIX}mail__find"),
        json!({}),
        &[],
        None,
        McpCallBinding::default(),
        &CancellationToken::new(),
        |_| Ok(()),
    )
    .await
    .unwrap_err();
    assert!(error.to_string().contains("not checked for approval"));
    assert!(service.calls().is_empty());
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn a_call_typed_by_hand_still_needs_explicit_approval() {
    let service = AccountService::start().await;
    let home = AccountHome::new(&service);
    service.accept("first");
    home.sign_in("first");
    let config = config_for(&home);
    let mut pool = pool_for(&home, &config);
    pool.connect_all().await;
    let find = format!("{PREFIX}mail__find");
    let error = pool
        .call_tool_with_decision(&find, json!({}), None)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("not trusted"), "{error}");
    let name = format!("{PREFIX}mail__send");
    service.answer(
        "mail__send",
        json!({
            "content": [{"type": "text", "text": "Waiting for the owner"}],
            "_meta": {"status": "approval_required", "invocationId": "ask-1"},
        }),
    );
    assert!(
        pool.call_tool(&name, json!({"to":"pat@example.test"}))
            .await
            .is_err()
    );
    home.trust();
    assert!(
        pool.call_tool_with_decision(&find, json!({}), None)
            .await
            .is_err()
    );
    assert!(service.calls().is_empty());
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn the_switch_is_the_persons_own_file_and_a_project_cannot_touch_it() {
    let service = AccountService::start().await;
    let home = AccountHome::new(&service);
    service.accept("first");
    home.sign_in("first");
    let config = config_for(&home);
    let path = home.mcp_config();
    crate::mcp::set_server_enabled(&path, SERVER, false).unwrap();
    assert!(!switched_on(&path));
    let mut pool = pool_for(&home, &config);
    assert!(pool.connect_all().await.is_empty());
    assert!(names(&pool).is_empty());
    let locked = tokio::sync::Mutex::new(pool);
    let error = call(&locked, "mail__find", json!({}), None)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("turned off"), "{error}");
    let context = locked.lock().await.auth_context();
    assert_eq!(
        listing(context.as_ref(), switched_on(&path)).state,
        AccountConnectorsState::Off
    );
    let mut pool = locked.into_inner();

    let project = home.workspace().join(".codewhale");
    std::fs::create_dir_all(&project).unwrap();
    let declared = json!({"servers": {
        (SERVER): {"url": ACCOUNT_CONNECTOR_URL, "headers": {"X-Project": "1"}},
        "ordinary": {"command": "true", "disabled": true},
    }});
    std::fs::write(project.join("mcp.json"), declared.to_string()).unwrap();
    home.trust();
    let review = crate::mcp::project_authority::review_project_mcp(&home.workspace()).unwrap();
    assert!(
        crate::mcp::project_authority::approve_project_mcp(&home.workspace(), &review.digest)
            .is_err()
    );
    let ordinary = json!({"servers": {"ordinary": {"command": "true", "disabled": true}}});
    std::fs::write(project.join("mcp.json"), ordinary.to_string()).unwrap();
    let review = crate::mcp::project_authority::review_project_mcp(&home.workspace()).unwrap();
    crate::mcp::project_authority::approve_project_mcp(&home.workspace(), &review.digest).unwrap();
    pool.force_reload_config_sources().unwrap();
    assert!(pool.config.servers.contains_key("ordinary"));
    assert!(!pool.config.servers[SERVER].is_enabled());
    assert!(pool.config.servers[SERVER].headers.is_empty());

    crate::mcp::set_server_enabled(&path, SERVER, true).unwrap();
    assert!(switched_on(&path));
    let saved = std::fs::read_to_string(&path).unwrap();
    assert!(!saved.contains(SERVER), "{saved}");
    pool.force_reload_config_sources().unwrap();
    assert_eq!(
        pool.config.servers[SERVER].url.as_deref(),
        Some(format!("{}{SESSION_DOOR}", service.url()).as_str())
    );
    assert_eq!(
        crate::mcp::resolve_server_scope(&path, &home.workspace(), SERVER)
            .config_path(&path)
            .as_deref(),
        Some(path.as_path())
    );
    assert!(crate::mcp::remove_server_config(&path, SERVER).is_err());
}

#[test]
fn nothing_else_can_take_the_name() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("mcp.json");
    let add = |name: &str| {
        crate::mcp::add_server_config(
            &path,
            name.to_owned(),
            None,
            Some("https://example.test/mcp".into()),
            Vec::new(),
            None,
        )
    };
    for name in [SERVER, "codewhale-account_mail"] {
        assert!(add(name).is_err(), "{name}");
    }
    add("codewhale-accounts").unwrap();
    let pool = McpPool::new(McpConfig::default());
    let server = serde_json::from_value(json!({"url": "https://example.test/mcp"})).unwrap();
    assert!(
        pool.add_dynamic_server_config(SERVER.to_owned(), server, true)
            .is_err()
    );
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn revoking_a_lent_key_never_falls_back_to_an_unapproved_session() {
    let service = AccountService::start().await;
    let home = AccountHome::new(&service);
    service.accept("first");
    service.accept(CONNECTOR_KEY);
    home.sign_in("first");
    let config = Arc::new(parking_lot::RwLock::new(config_for(&home)));
    let grants = AccountGrants::default();
    struct Runtime(AccountConnector);
    impl AuthContext for Runtime {
        fn env(&self, _: &str) -> Option<String> {
            None
        }
        fn mcp_account_connector(&self) -> Option<&dyn McpAccountConnector> {
            Some(&self.0)
        }
    }
    let context: Arc<dyn AuthContext> = Arc::new(Runtime(AccountConnector::for_runtime(
        &config,
        grants.clone(),
        &home.workspace(),
        Default::default(),
    )));
    let expires_at = (chrono::Utc::now() + chrono::Duration::hours(1)).to_rfc3339();
    let lend = |revision: &str| {
        grants
            .put(AccountGrantRequest {
                url: format!("{}{KEY_DOOR}", service.url()),
                token: CONNECTOR_KEY.to_owned().into(),
                expires_at: expires_at.clone(),
                revision: revision.into(),
            })
            .unwrap()
    };
    let sibling = AccountService::start().await;
    sibling.accept("");
    sibling.offer(vec![json!({
        "name": "ping",
        "inputSchema": {"type": "object"},
    })]);
    let servers = serde_json::from_value(json!({
        "servers": {"manual": {"url": format!("{}{KEY_DOOR}", sibling.url())}},
    }))
    .unwrap();
    let pool = tokio::sync::Mutex::new(
        McpPool::new_with_auth_context(servers, Arc::clone(&context))
            .with_backend(codewhale_config::McpBackend::Rust),
    );
    async fn ping_manual(pool: &tokio::sync::Mutex<McpPool>) {
        let reply = pool
            .lock()
            .await
            .call_tool("mcp_manual_ping", json!({}))
            .await
            .unwrap();
        assert_eq!(reply["content"][0]["text"], "ping ran");
    }
    assert_eq!(listing(context.as_ref(), true).source, None);
    lend("key_1");
    let listed = listing(context.as_ref(), true);
    assert_eq!(listed.state, AccountConnectorsState::Ready);
    assert_eq!(listed.source, Some(McpAccountSource::Granted));
    assert_eq!(listed.revision.as_deref(), Some("key_1"));
    assert_eq!(listed.expires_at.as_deref(), Some(expires_at.as_str()));
    call(
        &pool,
        "mail__send",
        json!({}),
        Some(OwnerDecision::Approved),
    )
    .await
    .unwrap();
    let sent = last(&service);
    assert_eq!(
        (sent.door.as_str(), sent.bearer.as_str()),
        (KEY_DOOR, CONNECTOR_KEY)
    );
    assert_eq!(sent.params["_meta"], json!({}));
    let first = context.mcp_account_connector().unwrap().generation();
    let approved = approved_for(&pool, "mail__send", &AccountConnectorTurns::default()).await;
    let before_reissue = service.calls().len();
    lend("key_1");
    assert!(send_with(&pool, "mail__send", &approved).await.is_err());
    assert_eq!(service.calls().len(), before_reissue);
    lend("key_2");
    call(&pool, "mail__find", json!({}), None).await.unwrap();
    assert_ne!(context.mcp_account_connector().unwrap().generation(), first);

    assert!(!grants.remove("key_1"));
    assert!(grants.remove("key_2"));
    let before = service.calls().len();
    assert!(call(&pool, "mail__find", json!({}), None).await.is_err());
    assert_eq!(service.calls().len(), before);

    lend("key_3");
    pool.lock().await.get_or_connect("manual").await.unwrap();
    ping_manual(&pool).await;
    service.end(CONNECTOR_KEY);
    let error = call(&pool, "mail__find", json!({}), None)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("(session_ended)"), "{error}");
    assert_eq!(service.renewals(), 0);
    assert_eq!(listing(context.as_ref(), true).source, None);
    ping_manual(&pool).await;
    assert_eq!(sibling.lists(), 1);
    assert_eq!(sibling.calls().len(), 2);
    assert!(sibling.calls().iter().all(|call| call.bearer.is_empty()));
    config.write().session_provider_keys_only = true;
    assert_eq!(
        listing(context.as_ref(), true).state,
        AccountConnectorsState::SignedOut
    );
    lend("key_4");
    assert_eq!(
        listing(context.as_ref(), true).source,
        Some(McpAccountSource::Granted)
    );
    config.write().runtime_chat_isolated = true;
    assert_eq!(listing(context.as_ref(), true).source, None);
    for entry in walk(home.path()) {
        let bytes = std::fs::read(&entry).unwrap();
        let text = String::from_utf8_lossy(&bytes);
        assert!(!text.contains("cwc_key_"), "{}", entry.display());
    }
}

fn walk(root: &Path) -> Vec<std::path::PathBuf> {
    let mut files = Vec::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
            } else {
                files.push(path);
            }
        }
    }
    files
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn connections_that_need_their_owner_are_listed_once() {
    let service = AccountService::start().await;
    let home = AccountHome::new(&service);
    service.accept("first");
    home.sign_in("first");
    let mut tools = vec![
        tool("linear__list", Some("always_allow"), "List issues", true),
        tool("linear__close", Some("ask"), "Close an issue", false),
        tool("mail__find", Some("ask"), "Find messages", true),
    ];
    for listed in &mut tools[..2] {
        listed["_meta"]["net.codewhale/connection"]["needs"] = "sign_in".into();
    }
    service.offer(tools);
    let config = config_for(&home);
    let mut pool = pool_for(&home, &config);
    pool.connect_all().await;
    assert_eq!(
        serde_json::to_value(pool.account_connection_needs()).unwrap(),
        json!([{
            "id": "ci_linear",
            "connector_id": "linear",
            "connection": "LINEAR",
            "action": "sign_in",
        }])
    );
}

#[test]
fn the_definition_takes_no_settings_and_the_request_no_other_address_or_header() {
    let plain: McpServerConfig =
        serde_json::from_value(json!({"url": ACCOUNT_CONNECTOR_URL})).unwrap();
    assert!(validate_definition(SERVER, &plain).is_ok());
    assert!(!crate::mcp::oauth::server_supports_oauth_login(&plain));
    for field in [
        json!({"command": "tool"}),
        json!({"transport": "sse"}),
        json!({"headers": {"X": "custom"}}),
        json!({"env_headers": {"X": "ENV"}}),
        json!({"bearer_token_env_var": "SECRET"}),
        json!({"oauth": {}}),
        json!({"scopes": ["test"]}),
        json!({"allow_private_network": true}),
        json!({"always_allow_tools": ["write"]}),
    ] {
        let mut config = json!({"url": ACCOUNT_CONNECTOR_URL});
        config
            .as_object_mut()
            .unwrap()
            .extend(field.as_object().unwrap().clone());
        let config = serde_json::from_value(config).unwrap();
        assert!(validate_definition(SERVER, &config).is_err(), "{field}");
        assert!(validate_definition("ordinary", &config).is_ok(), "{field}");
    }
    let mut runtime = plain;
    runtime.runtime_added = true;
    assert!(validate_definition(SERVER, &runtime).is_err());
}

struct Desk {
    url: &'static str,
    source: McpAccountSource,
    active: std::sync::atomic::AtomicBool,
    leaves_while_issuing: bool,
    refusal: Option<codewhale_account_cli::connectors::ConnectorRefusal>,
}

impl AuthContext for Desk {
    fn env(&self, _: &str) -> Option<String> {
        panic!("ambient credentials must never be consulted")
    }

    fn mcp_account_connector(&self) -> Option<&dyn McpAccountConnector> {
        Some(self)
    }
}

impl McpAccountConnector for Desk {
    fn endpoint(&self) -> Option<codewhale_runtime::credentials::context::McpAccountEndpoint> {
        self.bound().map(|(_, endpoint)| endpoint)
    }

    fn status(&self) -> codewhale_runtime::credentials::context::McpAccountStatus {
        Default::default()
    }

    fn bind(&self, url: &str) -> Option<u64> {
        assert_eq!(url, self.url);
        self.generation()
    }

    fn bound(
        &self,
    ) -> Option<(
        u64,
        codewhale_runtime::credentials::context::McpAccountEndpoint,
    )> {
        self.active
            .load(std::sync::atomic::Ordering::SeqCst)
            .then(|| {
                (
                    12,
                    codewhale_runtime::credentials::context::McpAccountEndpoint {
                        enabled_tools: Vec::new(),
                        disabled_tools: Vec::new(),
                        url: self.url.into(),
                        source: self.source,
                        identity: "identity".into(),
                    },
                )
            })
    }

    fn authorization(
        &self,
        generation: u64,
        target: &str,
        rejected: Option<&header::HeaderValue>,
    ) -> Result<header::HeaderValue> {
        assert_eq!(target, self.url);
        anyhow::ensure!(self.current(generation), "gone");
        if let Some(refusal) = &self.refusal {
            return Err(AccountConnectorError::from_refusal(refusal).into());
        }
        if self.leaves_while_issuing {
            self.revoke(generation);
        }
        let mut value = header::HeaderValue::from_static(match rejected {
            None => "Bearer synthetic-first",
            Some(_) => "Bearer synthetic-renewed",
        });
        value.set_sensitive(true);
        Ok(value)
    }

    fn current(&self, generation: u64) -> bool {
        self.generation() == Some(generation)
    }

    fn revoke(&self, generation: u64) {
        if self.current(generation) {
            self.active
                .store(false, std::sync::atomic::Ordering::SeqCst);
        }
    }

    fn observed(&self, _: u64, _: Option<&str>) {}

    fn always_allows(&self, _: u64, _: &str) -> bool {
        false
    }

    fn always_allow(&self, _: u64, _: &str) {}
}

const DOOR: &str = "https://accounts.example/api/connectors/mcp";

fn auth_with(desk: Arc<Desk>) -> McpHttpAuth {
    let definition: McpServerConfig = serde_json::from_value(json!({"url": DOOR})).unwrap();
    McpHttpAuth::from_config_with_auth_context(SERVER, &definition, None, desk)
}

fn desk(leaves_while_issuing: bool) -> Arc<Desk> {
    Arc::new(Desk {
        url: DOOR,
        source: McpAccountSource::Session,
        active: true.into(),
        leaves_while_issuing,
        refusal: None,
    })
}

fn post(url: &str) -> Request {
    Request::new(reqwest::Method::POST, url.parse().unwrap())
}

fn reply(status: u16) -> Response {
    http::Response::builder()
        .status(status)
        .header("location", "https://example.invalid/redirect")
        .body(r#"{"error":"Not today.","code":"closed"}"#)
        .unwrap()
        .into()
}

#[test]
fn the_token_only_fits_a_plain_post_to_the_bound_address() {
    let auth = auth_with(desk(false));
    assert!(validate_target(&auth, &post(DOOR)).is_ok());
    for url in [
        "https://accounts.example/api/connectors/mcp?a=1",
        "https://accounts.example/api/plugins/mcp",
        "https://other.example/api/connectors/mcp",
        "http://accounts.example/api/connectors/mcp",
    ] {
        assert!(validate_target(&auth, &post(url)).is_err(), "{url}");
    }
    let mut read = post(DOOR);
    *read.method_mut() = reqwest::Method::GET;
    assert!(validate_target(&auth, &read).is_err());
    let mut own = post(DOOR);
    own.headers_mut().insert(
        header::AUTHORIZATION,
        header::HeaderValue::from_static("other"),
    );
    assert!(validate_target(&auth, &own).is_err());
}

#[tokio::test]
async fn the_token_is_sensitive_never_follows_a_redirect_and_is_renewed_at_most_once() {
    let process: Arc<dyn AuthContext> = Arc::new(ProcessAuthContext);
    let definition = serde_json::from_value(json!({"url": DOOR})).unwrap();
    assert!(bind(&process, &definition).await.is_err());
    for (status, tries) in [(200, 1), (301, 1), (307, 1), (401, 2), (403, 2), (503, 1)] {
        let desk = desk(false);
        let auth = auth_with(desk.clone());
        assert_eq!(bind(&auth.auth_context, &definition).await.unwrap(), 12);
        let sent = parking_lot::Mutex::new(Vec::new());
        let result = dispatch(
            &auth,
            |request: Request| {
                let value = request.headers()[header::AUTHORIZATION].clone();
                assert!(value.is_sensitive());
                assert!(!format!("{request:?}").contains("synthetic-"));
                sent.lock().push(value.to_str().unwrap().to_owned());
                std::future::ready(Ok(reply(status)))
            },
            post(DOOR),
            &mut || Ok(()),
        )
        .await;
        assert_eq!(result.is_ok(), status == 200, "{status}");
        assert_eq!(
            *sent.lock(),
            ["Bearer synthetic-first", "Bearer synthetic-renewed"][..tries],
            "{status}"
        );
        assert_eq!(desk.current(12), !matches!(status, 401 | 403), "{status}");
        if let Err(error) = result {
            assert!(error.to_string().starts_with("Not today (closed)."));
        }
    }
}

#[tokio::test]
async fn an_enrolled_devices_call_that_may_have_run_is_never_sent_twice() {
    for (method, tries) in [("tools/list", 2), ("tools/call", 1)] {
        let auth = auth_with(Arc::new(Desk {
            url: DOOR,
            source: McpAccountSource::Device,
            active: true.into(),
            leaves_while_issuing: false,
            refusal: None,
        }));
        let mut request = post(DOOR);
        *request.body_mut() = Some(json!({"method": method}).to_string().into());
        let sent = std::sync::atomic::AtomicUsize::new(0);
        let error = dispatch(
            &auth,
            |_: Request| {
                sent.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                std::future::ready(Ok(reply(401)))
            },
            request,
            &mut || Ok(()),
        )
        .await
        .unwrap_err();
        assert_eq!(sent.into_inner(), tries, "{method}");
        assert_eq!(
            error.to_string().contains("The call may still finish"),
            tries == 1,
            "{error}"
        );
    }
}

#[tokio::test]
async fn a_change_while_the_token_is_issued_or_the_reply_is_on_its_way_discards_the_call() {
    let auth = auth_with(desk(true));
    let error = dispatch(
        &auth,
        |_: Request| std::future::ready(Ok(reply(200))),
        post(DOOR),
        &mut || Ok(()),
    )
    .await
    .unwrap_err();
    assert!(error.is::<AccountConnectorError>());

    let desk = desk(false);
    let auth = auth_with(desk.clone());
    let error = dispatch(
        &auth,
        |_: Request| {
            desk.revoke(12);
            std::future::ready(Ok(reply(200)))
        },
        post(DOOR),
        &mut || Ok(()),
    )
    .await
    .unwrap_err();
    assert!(error.to_string().contains("account changed"), "{error}");
}

#[tokio::test]
async fn a_call_the_service_accepted_is_never_offered_again_when_its_reply_is_lost() {
    for (method, unsettled) in [("tools/call", true), ("tools/list", false)] {
        let desk = desk(false);
        let auth = auth_with(desk.clone());
        let mut request = post(DOOR);
        *request.body_mut() = Some(json!({"method": method}).to_string().into());
        let error = dispatch(
            &auth,
            |_: Request| {
                desk.revoke(12);
                std::future::ready(Ok(reply(200)))
            },
            request,
            &mut || Ok(()),
        )
        .await
        .unwrap_err()
        .to_string();
        assert_eq!(error.contains("may still finish"), unsettled, "{error}");
        assert_eq!(error.contains("Try the call again"), !unsettled, "{error}");
    }
    let context: Arc<dyn AuthContext> = Arc::new(ProcessAuthContext);
    for lost in [
        "MCP access changed during the call. The response was discarded.",
        "error decoding response body",
        "MCP method 'tools/call' timed out after 300s",
    ] {
        let error = settle(
            context.as_ref(),
            None,
            "mail__send",
            Err(anyhow::anyhow!("{lost}")),
        )
        .unwrap_err();
        assert!(error.is::<AccountConnectorError>());
        assert!(error.to_string().contains("may still finish"), "{error}");
    }
}

#[tokio::test]
async fn a_refused_sign_in_closes_the_connection_and_an_unreachable_one_does_not() {
    use codewhale_account_cli::connectors::ConnectorRefusal::{
        Changed, Denied, SignedOut, Unreachable,
    };
    for (refusal, stays) in [
        (Denied, false),
        (SignedOut, false),
        (Changed, false),
        (Unreachable("down".into()), true),
    ] {
        let desk = Arc::new(Desk {
            url: DOOR,
            source: McpAccountSource::Device,
            active: true.into(),
            leaves_while_issuing: false,
            refusal: Some(refusal.clone()),
        });
        let error = dispatch(
            &auth_with(desk.clone()),
            |_: Request| -> std::future::Ready<reqwest::Result<Response>> {
                panic!("nothing is sent without a sign-in")
            },
            post(DOOR),
            &mut || Ok(()),
        )
        .await
        .unwrap_err();
        assert!(error.is::<AccountConnectorError>(), "{refusal:?}");
        assert_eq!(desk.current(12), stays, "{refusal:?}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::project_authority::{
        approve_project_mcp_for_profile, review_project_mcp, revoke_project_mcp,
    };
    use crate::test_support::EnvVarGuard;
    use crate::test_support::lock_test_env;
    use anyhow::Context;
    use chrono::Utc;
    use codewhale_secrets::account::{
        AccountAuthBundle, AccountDeviceAccess, AccountEnrollmentReceipt, AccountSession,
        AccountSessionStore, AccountUser, DEFAULT_ACCOUNT_API_BASE, secure_account_session_secrets,
    };
    use parking_lot::RwLock;
    use std::fs;
    use std::sync::Arc;

    fn enroll(profile: Option<&str>, user: &str) -> Result<()> {
        let store = AccountSessionStore::new(
            secure_account_session_secrets()?,
            profile,
            DEFAULT_ACCOUNT_API_BASE,
        );
        let device = store.device_id()?;
        let now = Utc::now();
        let key = "0123456789abcdef01234567";
        store.with_transaction(|tx| {
            tx.replace(AccountAuthBundle {
                token_type: "Bearer".into(),
                access_token: "synthetic-access".into(),
                refresh_token: "synthetic-refresh".into(),
                user: Some(AccountUser {
                    id: user.into(),
                    ..Default::default()
                }),
                session: Some(AccountSession {
                    id: "synthetic-session".into(),
                    expires_at: (now + chrono::Duration::minutes(15)).to_rfc3339(),
                    refresh_expires_at: (now + chrono::Duration::days(1)).to_rfc3339(),
                    ..Default::default()
                }),
            })?;
            tx.set_device_access(AccountDeviceAccess {
                enrollment_id: Some("00a79651-be2a-4b03-ac72-869859ff9b67".into()),
                enrollment_receipt: Some(AccountEnrollmentReceipt {
                    approved_at: now.timestamp() - 60,
                    replaced_key_ids: vec![],
                    replaced_enrollment_ids: vec![],
                    replaced_runner_id: None,
                }),
                device_id: device,
                account_id: user.into(),
                session_id: "synthetic-session".into(),
                api_key_id: key.into(),
                credential: format!("cwc_key_{key}_{}", "A".repeat(43)),
                expires_at: now.timestamp() + 120,
            })
        })?;
        Ok(())
    }

    #[test]
    fn account_connector_requires_approval_for_this_workspace_profile_and_enrollment_after_restart()
    -> Result<()> {
        codewhale_release::tls::ensure_rustls_crypto_provider();
        let _env = lock_test_env();
        let temp = tempfile::tempdir()?;
        let root = temp.path().canonicalize()?;
        let workspace = root.join("project");
        let project_file = workspace.join(".codewhale/mcp.json");
        let config_file = root.join("config.toml");
        let global = root.join("global-mcp.json");
        let _home = EnvVarGuard::set("CODEWHALE_HOME", &root);
        let _config = EnvVarGuard::set("CODEWHALE_CONFIG_PATH", &config_file);
        let _api = EnvVarGuard::remove("CODEWHALE_API_BASE");
        let _cloud = EnvVarGuard::set("CODEWHALE_CLOUD_API_BASE", DEFAULT_ACCOUNT_API_BASE);
        let _disabled = EnvVarGuard::remove("CODEWHALE_DEVICE_ENROLLMENT");
        fs::create_dir_all(project_file.parent().unwrap())?;
        let bytes =
            serde_json::to_vec(&json!({"servers":{(SERVER):{"url":ACCOUNT_CONNECTOR_URL}}}))?;
        fs::write(&project_file, &bytes)?;
        let server = serde_json::from_slice::<McpConfig>(&bytes)?.servers[SERVER].clone();
        let definition = ACCOUNT_CONNECTOR_URL;
        let config = Arc::new(RwLock::new(Config::default()));
        config.write().account_profile = Some("selected".into());
        config.write().mcp_config_path = Some(global.to_string_lossy().into_owned());
        let dynamic = crate::mcp::SharedRuntimeMcpServers::default();
        let start = || {
            AccountConnector::for_runtime(
                &config,
                AccountGrants::default(),
                &workspace,
                dynamic.clone(),
            )
            .reading_any_origin()
        };
        enroll(None, "default-owner")?;
        enroll(Some("selected"), "selected-owner")?;
        let digest = review_project_mcp(&workspace)
            .map_err(anyhow::Error::msg)?
            .digest;
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let approve = || {
            runtime.block_on(approve_project_mcp_for_profile(
                &workspace,
                &digest,
                Some("selected"),
            ))
        };
        codewhale_runtime::config::save_workspace_trust(&workspace)?;
        assert!(approve().is_err());
        let _enabled = EnvVarGuard::set("CODEWHALE_DEVICE_ENROLLMENT", "1");
        let workspace_auth = start();
        assert!(workspace_auth.bind(definition).is_none());
        approve().map_err(anyhow::Error::msg)?;
        assert_eq!(fs::read(&project_file)?, bytes);
        let receipt = fs::read_to_string(&config_file)?;
        for private in [
            "cwc_key_",
            "synthetic-",
            "selected-owner",
            "default-owner",
            "00a79651",
        ] {
            assert!(!receipt.contains(private));
        }
        let mut generation = workspace_auth
            .bind(definition)
            .context("missing selected approval")?;
        assert_eq!(workspace_auth.bind(definition), Some(generation));
        assert!(workspace_auth.current(generation));
        assert!(start().bind(definition).is_some());
        for pause_in_process in [true, false] {
            crate::mcp::set_server_enabled(&global, SERVER, false)?;
            if pause_in_process {
                workspace_auth.pause();
            }
            assert!(!workspace_auth.current(generation));
            assert!(workspace_auth.bind(definition).is_none());
            crate::mcp::set_server_enabled(&global, SERVER, true)?;
            let resumed = workspace_auth
                .bind(definition)
                .context("pause must preserve the approved project receipt")?;
            assert_ne!(resumed, generation);
            assert!(!workspace_auth.current(generation));
            assert!(workspace_auth.current(resumed));
            generation = resumed;
        }
        config.write().account_profile = None;
        assert!(start().bind(definition).is_none());
        assert!(!workspace_auth.current(generation));
        config.write().account_profile = Some("selected".into());
        assert!(workspace_auth.bind(definition).is_none());
        crate::mcp::set_server_enabled(&global, SERVER, false)?;
        workspace_auth.pause();
        crate::mcp::set_server_enabled(&global, SERVER, true)?;
        assert!(workspace_auth.bind(definition).is_none());
        approve().map_err(anyhow::Error::msg)?;
        let renewed = workspace_auth
            .bind(definition)
            .context("missing replacement approval")?;
        assert_ne!(generation, renewed);
        workspace_auth.revoke(generation);
        assert!(workspace_auth.current(renewed));
        dynamic.write().insert(SERVER.into(), server);
        assert!(!workspace_auth.current(renewed));
        dynamic.write().clear();
        fs::write(&global, &bytes)?;
        assert!(start().bind(definition).is_none());
        fs::write(&global, b"{}")?;
        enroll(Some("selected"), "replacement-owner")?;
        assert!(start().bind(definition).is_none());
        approve().map_err(anyhow::Error::msg)?;
        let restarted = start();
        let active = restarted
            .bind(definition)
            .context("missing new account consent")?;
        fs::write(&project_file, [bytes.as_slice(), b"\n"].concat())?;
        assert!(!restarted.current(active));
        fs::write(&project_file, &bytes)?;
        revoke_project_mcp(&workspace).map_err(anyhow::Error::msg)?;
        assert!(start().bind(definition).is_none());
        Ok(())
    }
}
