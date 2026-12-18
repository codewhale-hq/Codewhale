use super::*;
use crate::model_routing::classifier_admission::{
    AFTER_PREFLIGHT as CLASSIFIER_PREFLIGHT, ENABLED,
};
use wiremock::matchers::method;
use wiremock::{Mock, MockServer, ResponseTemplate};

tokio::task_local! {
    static AFTER_PREFLIGHT: mpsc::UnboundedSender<oneshot::Sender<()>>;
}

pub(super) async fn pause_after_preflight() {
    let (resume, paused) = oneshot::channel();
    if AFTER_PREFLIGHT
        .try_with(|hook| hook.send(resume).is_ok())
        .unwrap_or(false)
    {
        paused.await.expect("resume turn admission");
    }
}

#[tokio::test]
async fn session_key_revisions_refuse_revocation_between_preflight_and_admission() -> Result<()> {
    let mut config = Config::default();
    config.provider = Some("deepseek".to_owned());
    config.session_provider_keys_only = true;
    let identity = config
        .active_provider_identity()
        .map_err(anyhow::Error::msg)?;
    let revision = "mrev_11111111111111111111111111111111";
    let keys = config.session_provider_keys.clone();
    assert!(keys.insert(
        identity.clone(),
        config.base_url_for_route(&identity),
        codewhale_runtime::credentials::Credential::ApiKey {
            key: "fixture-session-key".to_owned()
        },
        Some(revision.to_owned()),
    ));
    let data_dir = crate::test_support::test_scratch_dir("codewhale-turn-session-key-admission");
    let manager = RuntimeThreadManager::open(
        config,
        PathBuf::from("."),
        RuntimeThreadManagerConfig {
            mcp_auth_context: Default::default(),
            task_data_dir: data_dir.clone(),
            sessions_dir: None,
            data_dir,
            max_active_threads: 4,
        },
    )?;
    let thread = manager
        .create_thread(CreateThreadRequest::default())
        .await?;
    let mut engine = install_mock_engine(&manager, &thread.id).await;
    let (pause, mut preflight_done) = mpsc::unbounded_channel();
    let turn = AFTER_PREFLIGHT.scope(
        pause,
        manager.start_turn(
            &thread.id,
            StartTurnRequest {
                prompt: "start with explicit provider".to_owned(),
                model_provider: Some("deepseek".to_owned()),
                model: Some("deepseek-v4-pro".to_owned()),
                ..StartTurnRequest::default()
            },
        ),
    );
    let (result, race) = tokio::join!(turn, async {
        let resume =
            tokio::time::timeout(std::time::Duration::from_secs(10), preflight_done.recv())
                .await?
                .context("explicit-provider preflight completed")?;
        assert!(keys.revoke(&identity, revision.to_owned()));
        resume.send(()).expect("resume admission after revocation");
        Ok::<_, anyhow::Error>(())
    });
    race?;
    assert!(
        matches!(
            engine.rx_op.try_recv(),
            Err(mpsc::error::TryRecvError::Empty)
        ),
        "revoked key reached the Engine mailbox"
    );
    let error = result.expect_err("turn preflighted with a revoked revision must be refused");
    assert!(
        error.to_string().contains("session provider key changed"),
        "{error}"
    );
    assert!(manager.store.list_turns_for_thread(&thread.id)?.is_empty());
    Ok(())
}

async fn auto_fixture() -> Result<(
    MockServer,
    Config,
    ProviderIdentity,
    RuntimeThreadManager,
    ThreadRecord,
    StartTurnRequest,
)> {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": "chatcmpl-auto-session-key",
            "object": "chat.completion",
            "model": "deepseek-v4-pro",
            "choices": [{
                "index": 0,
                "message": {"role": "assistant", "content": "{\"provider\":\"deepseek\",\"model\":\"deepseek-v4-pro\",\"thinking\":\"off\"}"},
                "finish_reason": "stop"
            }],
            "usage": {"prompt_tokens": 7, "completion_tokens": 3, "total_tokens": 10}
        })))
        .mount(&server)
        .await;
    let mut config = Config::default();
    config.provider = Some("deepseek".to_owned());
    config.default_text_model = Some("deepseek-v4-pro".to_owned());
    config.session_provider_keys_only = true;
    config.providers = Some(codewhale_runtime::config::ProvidersConfig {
        deepseek: codewhale_runtime::config::ProviderConfig {
            base_url: Some(server.uri()),
            auth_mode: Some("api_key".to_owned()),
            ..Default::default()
        },
        ..Default::default()
    });
    config.auto = Some(codewhale_runtime::config::AutoConfig {
        router: Some(codewhale_runtime::config::AutoRouterConfig {
            provider: Some("deepseek".to_owned()),
            model: Some("deepseek-v4-pro".to_owned()),
            ..Default::default()
        }),
        ..Default::default()
    });
    let identity = config
        .active_provider_identity()
        .map_err(anyhow::Error::msg)?;
    install_revision(&config, &identity, OLD_REVISION);
    let data_dir = crate::test_support::test_scratch_dir("codewhale-auto-session-key-admission");
    let manager = RuntimeThreadManager::open(
        config.clone(),
        PathBuf::from("."),
        RuntimeThreadManagerConfig {
            mcp_auth_context: Default::default(),
            task_data_dir: data_dir.clone(),
            sessions_dir: None,
            data_dir,
            max_active_threads: 4,
        },
    )?;
    let thread = manager
        .create_thread(CreateThreadRequest::default())
        .await?;
    let request = StartTurnRequest {
        prompt: format!("Review the auto-route admission for {}", thread.id),
        operation_key: Some("auto-session-key-admission".to_owned()),
        model_provider: Some("deepseek".to_owned()),
        model: Some("auto".to_owned()),
        ..Default::default()
    };
    Ok((server, config, identity, manager, thread, request))
}

const OLD_REVISION: &str = "mrev_11111111111111111111111111111111";
const NEW_REVISION: &str = "mrev_22222222222222222222222222222222";

fn install_revision(config: &Config, identity: &ProviderIdentity, revision: &str) {
    assert!(config.session_provider_keys.insert(
        identity.clone(),
        config.base_url_for_route(identity),
        codewhale_runtime::credentials::Credential::ApiKey {
            key: "fixture-session-key".to_owned()
        },
        Some(revision.to_owned()),
    ));
}

async fn revoke_at_pause(
    config: &Config,
    identity: &ProviderIdentity,
    mut paused: mpsc::UnboundedReceiver<oneshot::Sender<()>>,
) -> Result<()> {
    let resume = tokio::time::timeout(Duration::from_secs(10), paused.recv())
        .await?
        .context("preflight did not reach the admission seam")?;
    assert!(
        config
            .session_provider_keys
            .revoke(identity, OLD_REVISION.to_owned())
    );
    resume.send(()).expect("resume admission after revocation");
    Ok(())
}

#[tokio::test]
async fn session_key_revisions_refuse_revoked_chat_classifier_before_request() -> Result<()> {
    let (server, config, identity, manager, thread, request) = auto_fixture().await?;
    let mut engine = install_mock_engine(&manager, &thread.id).await;
    let key = request.operation_key.clone().unwrap();
    let (pause, paused) = mpsc::unbounded_channel();
    let (result, race) = tokio::join!(
        ENABLED.scope(
            (),
            CLASSIFIER_PREFLIGHT.scope(pause, manager.start_turn(&thread.id, request))
        ),
        revoke_at_pause(&config, &identity, paused)
    );
    race?;
    assert!(
        server.received_requests().await.unwrap().is_empty(),
        "revoked key reached the classifier provider"
    );
    assert!(matches!(
        engine.rx_op.try_recv(),
        Err(mpsc::error::TryRecvError::Empty)
    ));
    let error = result.expect_err("revoked classifier client must be refused");
    assert!(
        error.to_string().contains("session provider key changed"),
        "{error:#}"
    );
    assert!(manager.lookup_turn_operation(&thread.id, &key)?.is_none());
    Ok(())
}

#[tokio::test]
async fn session_key_revisions_retry_refused_auto_parent_and_keep_classifier_usage() -> Result<()> {
    let (server, config, identity, manager, thread, request) = auto_fixture().await?;
    let mut engine = install_mock_engine(&manager, &thread.id).await;
    let reserved_id = "turn_reserved_auto_session_key";
    let (pause, paused) = mpsc::unbounded_channel();
    let (result, race) = tokio::join!(
        ENABLED.scope(
            (),
            AFTER_PREFLIGHT.scope(
                pause,
                manager.start_turn_with_reserved_id(&thread.id, request.clone(), reserved_id)
            )
        ),
        revoke_at_pause(&config, &identity, paused)
    );
    race?;
    let error = result.expect_err("revoked parent client must be refused");
    assert!(
        error.to_string().contains("session provider key changed"),
        "{error:#}"
    );
    assert_eq!(server.received_requests().await.unwrap().len(), 1);
    assert!(matches!(
        engine.rx_op.try_recv(),
        Err(mpsc::error::TryRecvError::Empty)
    ));

    install_revision(&config, &identity, NEW_REVISION);
    let retried = tokio::time::timeout(
        Duration::from_secs(10),
        ENABLED.scope(
            (),
            manager.start_turn_with_reserved_id(&thread.id, request, reserved_id),
        ),
    )
    .await?
    .context("exact retry after refusal must be admitted")?;
    assert_eq!(retried.id, reserved_id);
    assert!(matches!(engine.rx_op.try_recv(), Ok(Op::SendMessage(_))));
    let turns = manager.store.list_turns_for_thread(&thread.id)?;
    assert_eq!(turns.len(), 2);
    let settlement = turns
        .iter()
        .find(|turn| turn.routing_settlement)
        .context("classifier settlement was lost")?;
    assert_eq!(settlement.source_usage_records.len(), 1);
    assert_eq!(
        settlement.source_usage_origin_turn_id.as_deref(),
        Some(settlement.id.as_str())
    );
    Ok(())
}

#[tokio::test]
async fn session_key_revisions_refuse_stored_client_requests_after_revoke() -> Result<()> {
    use crate::llm_client::LlmClient;
    let (server, config, identity, _manager, _thread, _request) = auto_fixture().await?;
    let client = crate::client::CodewhaleClient::new(&config)?;
    let request = || codewhale_models::MessageRequest {
        model: "deepseek-v4-pro".to_string(),
        messages: Vec::new(),
        max_tokens: 16,
        system: None,
        tools: None,
        tool_choice: None,
        metadata: None,
        thinking: None,
        reasoning_effort: None,
        stream: None,
        temperature: None,
        top_p: None,
        safety_check: None,
        title: None,
    };
    client.create_message(request()).await?;
    let sent = server.received_requests().await.unwrap().len();
    assert!(
        config
            .session_provider_keys
            .revoke(&identity, OLD_REVISION.to_owned())
    );
    let error = client
        .create_message(request())
        .await
        .expect_err("a stored client must not send a revoked key");
    assert!(
        error.to_string().contains("revoked or replaced"),
        "{error:#}"
    );
    assert_eq!(server.received_requests().await.unwrap().len(), sent);
    Ok(())
}

fn plain_request() -> codewhale_models::MessageRequest {
    codewhale_models::MessageRequest {
        model: "deepseek-v4-pro".to_string(),
        messages: Vec::new(),
        max_tokens: 16,
        system: None,
        tools: None,
        tool_choice: None,
        metadata: None,
        thinking: None,
        reasoning_effort: None,
        stream: None,
        temperature: None,
        top_p: None,
        safety_check: None,
        title: None,
    }
}

#[tokio::test]
async fn session_key_revisions_refuse_a_retry_after_revocation_during_backoff() -> Result<()> {
    use crate::llm_client::LlmClient;
    let (_unused, config, identity, _manager, _thread, _request) = auto_fixture().await?;
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(429).insert_header("retry-after", "1"))
        .mount(&server)
        .await;
    let mut config = config;
    config
        .providers
        .as_mut()
        .expect("fixture providers")
        .deepseek
        .base_url = Some(server.uri());
    install_revision(&config, &identity, OLD_REVISION);
    let client = crate::client::CodewhaleClient::new(&config)?;
    let send = client.create_message(plain_request());
    let revoke = async {
        tokio::time::timeout(Duration::from_secs(10), async {
            while server.received_requests().await.unwrap().is_empty() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("first attempt reached the provider");
        assert!(
            config
                .session_provider_keys
                .revoke(&identity, OLD_REVISION.to_owned())
        );
    };
    let (result, ()) = tokio::join!(send, revoke);
    assert!(
        format!("{:#}", result.expect_err("revoked retry must be refused"))
            .contains("revoked or replaced")
    );
    assert_eq!(server.received_requests().await.unwrap().len(), 1);
    Ok(())
}

#[tokio::test]
async fn session_key_revisions_refuse_health_and_speech_after_revoke() -> Result<()> {
    use crate::llm_client::LlmClient;
    let (server, config, identity, _manager, _thread, _request) = auto_fixture().await?;
    let client = crate::client::CodewhaleClient::new(&config)?;
    assert!(
        config
            .session_provider_keys
            .revoke(&identity, OLD_REVISION.to_owned())
    );
    let health = client.health_check().await;
    assert!(!matches!(health, Ok(true)), "{health:?}");
    let speech = client
        .synthesize_speech(crate::client::SpeechSynthesisRequest {
            model: "deepseek-tts".into(),
            text: "hello".into(),
            instruction: None,
            audio_format: "wav".into(),
            voice: None,
        })
        .await;
    assert!(
        format!(
            "{:#}",
            speech.expect_err("speech after revoke must be refused")
        )
        .contains("revoked or replaced")
    );
    assert!(server.received_requests().await.unwrap().is_empty());
    Ok(())
}

#[tokio::test]
async fn session_key_revisions_keep_a_client_usable_when_the_same_revision_is_pushed_again()
-> Result<()> {
    use crate::llm_client::LlmClient;
    let (server, config, identity, _manager, _thread, _request) = auto_fixture().await?;
    let client = crate::client::CodewhaleClient::new(&config)?;
    install_revision(&config, &identity, OLD_REVISION);
    client.create_message(plain_request()).await?;
    install_revision(&config, &identity, NEW_REVISION);
    let error = client
        .create_message(plain_request())
        .await
        .expect_err("a different revision replaces the captured key");
    assert!(format!("{error:#}").contains("revoked or replaced"));
    assert_eq!(server.received_requests().await.unwrap().len(), 1);
    Ok(())
}
