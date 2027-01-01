#[test]
fn stream_read_scenario() {
    // Scenario consolidation of: stream_read_error_message_explains_retry_before_output, stream_read_error_message_explains_no_replay_after_output
    // from stream_read_error_message_explains_retry_before_output
    {
        let message = super::stream_read_error_user_message(
            "Stream read error: error decoding response body",
            false,
        );

        assert!(message.contains("Provider stream connection dropped"));
        assert!(message.contains("No output had streamed yet"));
        assert!(message.contains("will not replay it automatically"));
        assert!(message.contains("Stream read error: error decoding response body"));
    }
    // from stream_read_error_message_explains_no_replay_after_output
    {
        let message = super::stream_read_error_user_message(
            "Stream read error: error decoding response body",
            true,
        );

        assert!(message.contains("Provider stream connection dropped"));
        assert!(message.contains("Some output had already streamed"));
        assert!(message.contains("risking duplicated output"));
        assert!(message.contains("Stream read error: error decoding response body"));
        assert_eq!(
            codewhale_error_taxonomy::classify_error_message(&message),
            codewhale_error_taxonomy::ErrorCategory::Network
        );
    }
}

/// Model client whose first `failures` streams emit partial content and then
/// die with the network-class read error reqwest reports for a dropped
/// chunked-transfer body; later streams complete a normal text turn.
/// Exercises the headless mid-stream network-drop resume through the real
/// turn loop.
struct FlakyNetworkDropModelClient {
    calls: std::sync::atomic::AtomicUsize,
    failures: usize,
    terminal_before_drop: bool,
    content_before_drop: bool,
    /// #6699: fail the request itself, before any stream exists, in the
    /// given shape.
    open_failure: Option<StreamOpenFailure>,
}

/// #6699/#6711: how a request fails before any stream exists.
#[derive(Clone, Copy, Debug)]
enum StreamOpenFailure {
    /// The typed transport error `open_sse_response` returns on a header
    /// stall.
    HeaderStall,
    /// A reqwest connect error under the Anthropic adapter's outer context,
    /// as an HTTP/1.1-pinned open returns it: the outer message names no
    /// transport cause.
    WrappedConnectError,
    /// The Responses adapter shape: the typed retry-layer network error
    /// under the adapter's outer context.
    WrappedTypedNetworkError,
    /// A provider answered with an HTTP rejection whose body mentions a
    /// connection reset, as the Anthropic adapter reports it (untyped).
    HttpRejectionMentioningConnection,
    /// A typed 5xx refusal, the shape `stream.server_error_retries` reads.
    TypedServerError503,
    ServerErrorAskingToWait(u64),
    ServerErrorRefusingRetry,
}

impl StreamOpenFailure {
    async fn error(self) -> anyhow::Error {
        use anyhow::Context as _;
        match self {
            Self::HeaderStall => anyhow::Error::new(crate::llm_client::LlmError::HeaderTimeout {
                waited: std::time::Duration::from_secs(45),
                http1: false,
                retried: 0,
            }),
            Self::WrappedConnectError => {
                // A port that was just released refuses the connection.
                let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
                let addr = listener.local_addr().expect("local addr");
                drop(listener);
                let client = crate::platform_client_builder()
                    .no_proxy()
                    .build()
                    .expect("client");
                let send = client
                    .post(format!("http://{addr}/v1/messages"))
                    .send()
                    .await;
                let err = send
                    .context("Anthropic Messages API request failed")
                    .expect_err("closed port must refuse the connection");
                assert_eq!(err.to_string(), "Anthropic Messages API request failed");
                err
            }
            Self::WrappedTypedNetworkError => Err::<(), _>(anyhow::Error::new(
                crate::llm_client::LlmError::NetworkError(
                    "Connection failed: error sending request".to_string(),
                ),
            ))
            .context("Responses API request failed")
            .expect_err("wrapped network error"),
            Self::HttpRejectionMentioningConnection => anyhow::anyhow!(
                "Anthropic API error (HTTP 500 Internal Server Error api_error): \
                 upstream connection reset"
            ),
            Self::TypedServerError503 => {
                anyhow::Error::new(crate::llm_client::LlmError::from_http_response(503, "upstream connect error or disconnect/reset before headers"))
            }
            Self::ServerErrorAskingToWait(seconds) => {
                anyhow::Error::new(crate::llm_client::LlmError::from_http_response_with_retry_hints(
                    503,
                    "overloaded",
                    Some(std::time::Duration::from_secs(seconds)),
                    None,
                ))
            }
            Self::ServerErrorRefusingRetry => anyhow::Error::new(
                crate::llm_client::LlmError::from_http_response(503, "overloaded")
                    .into_non_retryable(),
            ),
        }
    }
}

#[async_trait::async_trait]
impl crate::core::model_client::ModelClient for FlakyNetworkDropModelClient {
    fn provider_name(&self) -> &str {
        "flaky-network"
    }

    fn model(&self) -> &str {
        "local-model"
    }

    async fn create_message(
        &self,
        _request: codewhale_models::MessageRequest,
    ) -> anyhow::Result<codewhale_models::MessageResponse> {
        anyhow::bail!("flaky-network regression uses the streaming model boundary")
    }

    async fn create_message_stream(
        &self,
        _request: codewhale_models::MessageRequest,
    ) -> anyhow::Result<crate::llm_client::StreamEventBox> {
        use crate::llm_client::mock::canned;
        let call = self
            .calls
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
            .saturating_add(1);
        if call <= self.failures {
            if let Some(open_failure) = self.open_failure {
                return Err(open_failure.error().await);
            }
            if self.terminal_before_drop {
                let start_usage = Usage {
                    input_tokens: 31,
                    ..Default::default()
                };
                let delta_usage = Usage {
                    output_tokens: 8,
                    ..Default::default()
                };
                let mut message_start = canned::message_start("terminal_then_drop");
                if let StreamEvent::MessageStart { message } = &mut message_start {
                    message.usage = start_usage;
                }
                let events: Vec<anyhow::Result<codewhale_models::StreamEvent>> = vec![
                    Ok(message_start),
                    Ok(canned::text_block_start(0)),
                    Ok(canned::text_delta(0, "billed truncated fragment")),
                    Ok(canned::block_stop(0)),
                    Ok(canned::message_delta("max_tokens", Some(delta_usage))),
                    Err(anyhow::anyhow!(
                        "Stream read error: error decoding response body"
                    )),
                ];
                return Ok(Box::pin(futures_util::stream::iter(events)));
            }
            if !self.content_before_drop {
                return Ok(Box::pin(futures_util::stream::iter(vec![
                    Ok(canned::message_start("empty_then_drop")),
                    Err(anyhow::anyhow!(
                        "Stream read error: error decoding response body"
                    )),
                ])));
            }
            // Partial content first — this flips `any_content_received` so
            // the #103 transparent retry cannot fire — then the transport
            // dies the way the 0.9.4 Terminal-Bench crashes did.
            let events: Vec<anyhow::Result<codewhale_models::StreamEvent>> = vec![
                Ok(canned::message_start("flaky_msg")),
                Ok(canned::text_block_start(0)),
                Ok(canned::text_delta(
                    0,
                    "partial answer that must be discarded",
                )),
                Err(anyhow::anyhow!(
                    "Stream read error: error decoding response body"
                )),
            ];
            return Ok(Box::pin(futures_util::stream::iter(events)));
        }
        let events = canned::simple_text_turn("recovered after retry")
            .into_iter()
            .map(Ok);
        Ok(Box::pin(futures_util::stream::iter(events)))
    }

    async fn health_check(&self) -> anyhow::Result<bool> {
        Ok(true)
    }
}

/// Drive one headless (`terminal_chrome_enabled = false`, the exec /
/// stream-json posture) turn against the flaky client and collect every
/// event through the terminal TurnComplete.
async fn run_headless_turn_with_flaky_network(
    failures: usize,
) -> (std::sync::Arc<FlakyNetworkDropModelClient>, Vec<Event>) {
    let model = std::sync::Arc::new(FlakyNetworkDropModelClient {
        calls: std::sync::atomic::AtomicUsize::new(0),
        failures,
        terminal_before_drop: false,
        content_before_drop: true,
        open_failure: None,
    });
    let client: crate::core::model_client::SharedModelClient = model.clone();
    let config = Config::default();
    let engine_config = EngineConfig {
        max_steps: 4,
        snapshots_enabled: false,
        subagents_enabled: false,
        terminal_chrome_enabled: false,
        ..EngineConfig::default()
    };
    let (engine, handle) = Engine::new_with_model_client(engine_config, &config, client);
    let run_task = tokio::spawn(engine.run());

    handle
        .send(Op::SendMessage(TurnSpec {
            profile_constitution: None,
            max_output_tokens: None,
            content: "solve the task".to_string(),
            images: Vec::new(),
            mode: AppMode::Agent,
            route: resolved_route_for_test(
                &config,
                codewhale_config::descriptors::defaults::DEFAULT_TEXT_MODEL,
            ),
            compaction: Box::new(CompactionConfig::default()),
            initial_routed_usage: Box::default(),
            goal_objective: None,
            goal_token_budget: None,
            goal_status: crate::tools::goal::GoalStatus::Active,
            reasoning_effort: None,
            reasoning_effort_auto: false,
            auto_model: false,
            allow_shell: false,
            trust_mode: false,
            auto_approve: false,
            approval_mode: ApprovalMode::Suggest,
            translation_enabled: false,
            allowed_tools: None,
            dynamic_tools: Vec::new(),
            hook_executor: None,
            verbosity: None,
            provenance: UserInputProvenance::ExternalUser,
            input_authorship: crate::core::ops::TurnInputAuthorship::NotPerson,
            submission_id: None,
        }))
        .await
        .expect("send flaky-network turn");

    let mut events = Vec::new();
    loop {
        let event = tokio::time::timeout(model_turn_event_timeout(), async {
            handle.rx_event.write().await.recv().await
        })
        .await
        .expect("flaky-network event timeout")
        .expect("flaky-network event");
        let terminal = matches!(event, Event::TurnComplete { .. });
        events.push(event);
        if terminal {
            break;
        }
    }
    handle.send(Op::Shutdown).await.expect("shutdown engine");
    run_task.await.expect("engine task");
    (model, events)
}

#[tokio::test]
async fn headless_turn_retries_mid_stream_network_drop_and_recovers() {
    let (model, events) = run_headless_turn_with_flaky_network(1).await;

    let terminal = events
        .iter()
        .find_map(|event| match event {
            Event::ToolRequestSnapshot { snapshot } => snapshot.terminal.as_ref(),
            _ => None,
        })
        .expect("terminal diagnostics through existing event authority");
    assert_eq!(terminal.model_requests_started, 2);
    assert_eq!(terminal.stream_resumes, 1);
    assert_eq!(terminal.transparent_stream_retries, 0);

    assert_eq!(
        model.calls.load(std::sync::atomic::Ordering::SeqCst),
        2,
        "the dropped stream continues in a fresh request; it is not replayed"
    );
    let (status, error) = events
        .iter()
        .find_map(|event| match event {
            Event::TurnComplete { status, error, .. } => Some((status, error)),
            _ => None,
        })
        .expect("terminal TurnComplete");
    assert_eq!(
        *status,
        TurnOutcomeStatus::Completed,
        "an unattended session must continue past the drop: {error:?}"
    );
    assert!(
        events.iter().any(|event| matches!(
            event,
            Event::Status { message } if message.contains("stream-partial-output 1/")
        )),
        "the resume must name itself: {events:?}"
    );
    assert!(
        !events.iter().any(|event| matches!(
            event,
            Event::Status { message } if message.starts_with("Retry attempt: stream-resume 1/")
        )),
        "the request body must not be re-sent verbatim: {events:?}"
    );
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, Event::Error { .. })),
        "a recovered drop must not emit a terminal error: {events:?}"
    );
    let transcript_text = events
        .iter()
        .filter_map(|event| match event {
            Event::SessionUpdated {
                source: _,
                messages,
                ..
            } => Some(messages),
            _ => None,
        })
        .flat_map(|messages| messages.iter())
        .flat_map(|message| message.content.iter())
        .filter_map(|block| match block {
            ContentBlock::Text { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert_eq!(
        transcript_text.matches("recovered after retry").count(),
        1,
        "the resumed turn supplies the answer the drop cut off: {transcript_text}"
    );
    assert!(
        transcript_text.contains("partial answer that must be discarded"),
        "the dropped attempt's fragment must be retained: {transcript_text}"
    );
}

#[tokio::test]
async fn terminal_diagnostics_count_transparent_stream_requests_without_extra_snapshots() {
    let workspace = tempdir().expect("tempdir");
    let model = std::sync::Arc::new(FlakyNetworkDropModelClient {
        calls: std::sync::atomic::AtomicUsize::new(0),
        failures: 1,
        terminal_before_drop: false,
        content_before_drop: false,
        open_failure: None,
    });
    let client: crate::core::model_client::SharedModelClient = model.clone();
    let (mut engine, handle) = Engine::new_with_model_client(
        deterministic_engine_config(workspace.path()),
        &Config::default(),
        client,
    );
    let registry = crate::tools::ToolRegistry::new(crate::tools::ToolContext::new(
        workspace.path().to_path_buf(),
    ));
    let surface = test_tool_surface(&engine, registry, None, AppMode::Agent);
    let mut turn = crate::core::turn::TurnContext::new(4);
    let (status, error) = engine.run_turn(&mut turn, surface, None, None).await;
    assert_eq!(status, TurnOutcomeStatus::Failed, "{error:?}");
    assert_eq!(model.calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    let snapshot = turn
        .terminal_request_snapshot(status)
        .expect("terminal snapshot");
    let terminal = snapshot.terminal.expect("terminal facts");
    assert_eq!(terminal.model_requests_started, 1);
    assert_eq!(terminal.transparent_stream_retries, 0);
    assert_eq!(terminal.stream_resumes, 0);
    assert_eq!(terminal.model_step_index, 0);
    let mut receiver = handle.rx_event.write().await;
    let events = std::iter::from_fn(|| receiver.try_recv().ok()).collect::<Vec<_>>();
    assert!(!events.iter().any(|event| matches!(event,
        Event::Status { message } if message.starts_with("Retry attempt: transparent-stream 1/")
    )));
    assert!(!events.iter().any(|event| matches!(event,
        Event::Status { message } if message == "Retry recovery: transparent stream recovered after 1 retries"
    )));
    let snapshots = events
        .iter()
        .filter(|event| matches!(event, Event::ToolRequestSnapshot { .. }))
        .count();
    assert_eq!(
        snapshots, 1,
        "request construction is distinct from stream retries"
    );
}

/// #6699: drive one interactive turn whose first `failures` requests fail
/// before a stream opens, with `max_resumes` and `open_retries` as the
/// configured budgets.
async fn run_turn_with_stream_open_failures(
    failures: usize,
    max_resumes: Option<u32>,
    open_retries: Option<u32>,
    server_error_retries: Option<u32>,
    open_failure: StreamOpenFailure,
) -> (
    std::sync::Arc<FlakyNetworkDropModelClient>,
    TurnOutcomeStatus,
    Option<String>,
    crate::tool_inspection::TurnStopDiagnostics,
    Vec<Event>,
) {
    run_turn_with_stream_open_config(
        failures,
        max_resumes,
        open_retries,
        server_error_retries,
        open_failure,
        &Config::default(),
    )
    .await
}

async fn run_turn_with_stream_open_config(
    failures: usize,
    max_resumes: Option<u32>,
    open_retries: Option<u32>,
    server_error_retries: Option<u32>,
    open_failure: StreamOpenFailure,
    api: &Config,
) -> (
    std::sync::Arc<FlakyNetworkDropModelClient>,
    TurnOutcomeStatus,
    Option<String>,
    crate::tool_inspection::TurnStopDiagnostics,
    Vec<Event>,
) {
    let workspace = tempdir().expect("tempdir");
    let model = std::sync::Arc::new(FlakyNetworkDropModelClient {
        calls: std::sync::atomic::AtomicUsize::new(0),
        failures,
        terminal_before_drop: false,
        content_before_drop: false,
        open_failure: Some(open_failure),
    });
    let client: crate::core::model_client::SharedModelClient = model.clone();
    let engine_config = EngineConfig {
        terminal_chrome_enabled: true,
        stream_retry_limits: turn_budget::resolve_stream_retry_limits(
            max_resumes,
            None,
            None,
            open_retries,
            None,
            server_error_retries,
            None,
        ),
        ..deterministic_engine_config(workspace.path())
    };
    let (mut engine, handle) = Engine::new_with_model_client(engine_config, api, client);
    let registry = crate::tools::ToolRegistry::new(crate::tools::ToolContext::new(
        workspace.path().to_path_buf(),
    ));
    let surface = test_tool_surface(&engine, registry, None, AppMode::Agent);
    let mut turn = crate::core::turn::TurnContext::new(4);
    let (status, error) = engine.run_turn(&mut turn, surface, None, None).await;
    let terminal = turn
        .terminal_request_snapshot(status)
        .expect("terminal snapshot")
        .terminal
        .expect("terminal facts");
    let mut rx = handle.rx_event.write().await;
    let events = std::iter::from_fn(|| rx.try_recv().ok()).collect();
    (model, status, error, terminal, events)
}

#[tokio::test]
async fn header_timeout_is_retried_once_and_the_turn_recovers() {
    let (model, status, error, terminal, events) =
        run_turn_with_stream_open_failures(1, Some(0), None, None, StreamOpenFailure::HeaderStall).await;
    assert_eq!(status, TurnOutcomeStatus::Completed, "{error:?}");
    assert_eq!(
        model.calls.load(std::sync::atomic::Ordering::SeqCst),
        2,
        "a request that received no response headers must be re-sent once"
    );
    assert_eq!(terminal.model_requests_started, 2);
    assert_eq!(terminal.stream_resumes, 1);
    let statuses = events
        .iter()
        .filter_map(|event| match event {
            Event::Status { message } if message.contains("stream-open-timeout") => {
                Some(message.as_str())
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        statuses,
        [
            "Retry attempt: stream-open-timeout 1/1; provider sent no response headers in 45s; sending the request again",
            "Retry recovery: stream-open-timeout recovered after 1 retries",
        ]
    );
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, Event::Error { .. })),
        "a recovered header timeout must not surface an error event: {events:?}"
    );
}

#[tokio::test]
async fn header_timeout_fails_the_turn_when_the_retry_also_times_out() {
    let (model, status, error, terminal, events) =
        run_turn_with_stream_open_failures(usize::MAX, None, None, None, StreamOpenFailure::HeaderStall)
            .await;
    assert_eq!(status, TurnOutcomeStatus::Failed);
    assert_eq!(
        model.calls.load(std::sync::atomic::Ordering::SeqCst),
        2,
        "the initial request plus the one default retry, then the turn fails"
    );
    assert_eq!(terminal.stream_resumes, 1);
    let error = error.expect("the header timeout must surface");
    assert!(
        error.contains("did not receive response headers after 45s"),
        "{error}"
    );
    assert!(
        error.contains("already retried once automatically"),
        "{error}"
    );
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(event, Event::Error { .. }))
            .count(),
        1,
        "only the exhausted attempt emits an error event: {events:?}"
    );
}

#[tokio::test]
async fn header_timeout_is_not_retried_when_open_retries_is_zero() {
    let (model, status, error, terminal, events) = run_turn_with_stream_open_failures(
        usize::MAX,
        None,
        Some(0),
        None,
        StreamOpenFailure::HeaderStall,
    )
    .await;
    assert_eq!(status, TurnOutcomeStatus::Failed);
    assert_eq!(
        model.calls.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "`stream.open_retries = 0` disables the header-timeout retry"
    );
    assert_eq!(terminal.stream_resumes, 0);
    assert!(
        !error.unwrap_or_default().contains("already retried"),
        "no retry was attempted"
    );
    assert!(
        !events.iter().any(|event| matches!(
            event,
            Event::Status { message } if message.contains("stream-open-timeout")
        )),
        "{events:?}"
    );
}

/// #6711: an HTTP/1.1-pinned Anthropic open returns the reqwest connect
/// error under an outer context that names no transport cause. The retry gate
/// must read the error chain, not the outer message.
#[tokio::test]
async fn stream_open_failure_behind_adapter_context_is_retried() {
    for open_failure in [
        StreamOpenFailure::WrappedConnectError,
        StreamOpenFailure::WrappedTypedNetworkError,
    ] {
        let (model, status, error, terminal, _events) =
            run_turn_with_stream_open_failures(1, None, None, None, open_failure).await;
        let safe = matches!(open_failure, StreamOpenFailure::WrappedConnectError);
        assert_eq!(
            status,
            if safe {
                TurnOutcomeStatus::Completed
            } else {
                TurnOutcomeStatus::Failed
            },
            "{open_failure:?}: {error:?}"
        );
        assert_eq!(
            model.calls.load(std::sync::atomic::Ordering::SeqCst),
            if safe { 2 } else { 1 },
            "only proven connect failure may be reissued"
        );
        assert_eq!(terminal.stream_resumes, u32::from(safe), "{open_failure:?}");
    }
}

/// #6711: a provider that answered with an HTTP rejection is not an open
/// failure, even when its body mentions a connection or a timeout. The request
/// must not be re-issued through the resume budget.
#[tokio::test]
async fn stream_open_http_rejection_mentioning_connection_is_not_retried() {
    let (model, status, _error, terminal, events) = run_turn_with_stream_open_failures(
        usize::MAX,
        None,
        None,
        None,
        StreamOpenFailure::HttpRejectionMentioningConnection,
    )
    .await;
    assert_eq!(status, TurnOutcomeStatus::Failed);
    assert_eq!(
        model.calls.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "a provider rejection must fail the turn on the first answer"
    );
    assert_eq!(terminal.stream_resumes, 0);
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(event, Event::Error { .. }))
            .count(),
        1,
        "{events:?}"
    );
}

/// A gateway that answers 503 for a moment used to end the turn. With
/// `stream.server_error_retries` set, the request is re-sent and the turn
/// finishes.
#[tokio::test]
async fn stream_open_server_error_is_retried_when_configured() {
    let (model, status, error, terminal, events) = run_turn_with_stream_open_failures(
        1,
        None,
        None,
        Some(1),
        StreamOpenFailure::TypedServerError503,
    )
    .await;
    assert_eq!(status, TurnOutcomeStatus::Completed, "{error:?}");
    assert_eq!(
        model.calls.load(std::sync::atomic::Ordering::SeqCst),
        2,
        "the 5xx answer plus the one configured re-send"
    );
    assert_eq!(terminal.stream_resumes, 1);
    assert!(
        events.iter().any(|event| matches!(
            event,
            Event::Status { message } if message.contains("stream-server-error 1/1")
        )),
        "the re-send must name the configured limit, not just any limit: {events:?}"
    );
}

/// Off by default: a model that is listed but not serving answers 503 to every
/// attempt, and re-sending would only spend turns and money.
#[tokio::test]
async fn stream_open_server_error_is_not_retried_by_default() {
    let (model, status, _error, terminal, _events) = run_turn_with_stream_open_failures(
        usize::MAX,
        None,
        None,
        None,
        StreamOpenFailure::TypedServerError503,
    )
    .await;
    assert_eq!(status, TurnOutcomeStatus::Failed);
    assert_eq!(
        model.calls.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "an opt-in budget that nobody set must not re-send"
    );
    assert_eq!(terminal.stream_resumes, 0);
}

/// The budget bounds the re-sends: past it the turn fails with a receipt that
/// says so, rather than looping on a gateway that never recovers.
#[tokio::test]
async fn stream_open_server_error_stops_after_the_configured_budget() {
    let (model, status, error, _terminal, events) = run_turn_with_stream_open_failures(
        usize::MAX,
        None,
        None,
        Some(2),
        StreamOpenFailure::TypedServerError503,
    )
    .await;
    assert_eq!(status, TurnOutcomeStatus::Failed);
    assert_eq!(
        model.calls.load(std::sync::atomic::Ordering::SeqCst),
        3,
        "the initial request plus exactly two configured re-sends"
    );
    assert!(
        events.iter().any(|event| matches!(
            event,
            Event::Status { message }
                if message.contains("Retry exhaustion: stream-server-error stopped after 2 retries")
        )),
        "the exhausted budget must say so: {events:?}"
    );
    let error = error.expect("the 5xx must surface once the budget is spent");
    assert!(
        error.contains("503"),
        "the surfaced error must keep the upstream status: {error}"
    );
}

#[tokio::test]
async fn stream_open_server_error_waits_as_long_as_the_provider_asks() {
    let started = std::time::Instant::now();
    let (model, status, error, _terminal, events) = run_turn_with_stream_open_failures(
        1,
        None,
        None,
        Some(1),
        StreamOpenFailure::ServerErrorAskingToWait(3),
    )
    .await;
    assert_eq!(status, TurnOutcomeStatus::Completed, "{error:?}");
    assert_eq!(model.calls.load(std::sync::atomic::Ordering::SeqCst), 2);
    assert!(started.elapsed() >= std::time::Duration::from_secs(3));
    assert!(
        events.iter().any(|event| matches!(
            event,
            Event::Status { message } if message.contains("waiting 3.0s")
        )),
        "{events:?}"
    );
}

#[tokio::test]
async fn stream_open_server_error_refuses_more_than_one_hour_even_with_a_longer_budget() {
    let mut api = Config::default();
    api.retry = Some(
        serde_json::from_value(serde_json::json!({
            "rate_limit": { "recovery_budget_secs": 7200 }
        }))
        .unwrap(),
    );
    let (model, status, _, terminal, _) = tokio::time::timeout(
        std::time::Duration::from_secs(10),
        run_turn_with_stream_open_config(
            1,
            None,
            None,
            Some(1),
            StreamOpenFailure::ServerErrorAskingToWait(3700),
            &api,
        ),
    )
    .await
    .expect("an over-cap provider minimum must fail immediately");
    assert_eq!(status, TurnOutcomeStatus::Failed);
    assert_eq!(model.calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert_eq!(terminal.stream_resumes, 0);
}

#[tokio::test]
async fn stream_open_server_error_is_not_resent_when_the_provider_rules_it_out() {
    for failure in [
        StreamOpenFailure::ServerErrorAskingToWait(86_400),
        StreamOpenFailure::ServerErrorRefusingRetry,
    ] {
        let (model, status, _error, terminal, _events) =
            run_turn_with_stream_open_failures(usize::MAX, None, None, Some(3), failure).await;
        assert_eq!(status, TurnOutcomeStatus::Failed);
        assert_eq!(model.calls.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert_eq!(terminal.stream_resumes, 0);
    }
}

#[tokio::test]
async fn terminal_output_limit_followed_by_stream_error_is_charged_and_not_retried() {
    let model = std::sync::Arc::new(FlakyNetworkDropModelClient {
        calls: std::sync::atomic::AtomicUsize::new(0),
        failures: 1,
        terminal_before_drop: true,
        content_before_drop: true,
        open_failure: None,
    });
    let client: crate::core::model_client::SharedModelClient = model.clone();
    let config = Config::default();
    let engine_config = EngineConfig {
        max_steps: 1,
        snapshots_enabled: false,
        subagents_enabled: false,
        terminal_chrome_enabled: false,
        ..EngineConfig::default()
    };
    let (engine, handle) = Engine::new_with_model_client(engine_config, &config, client);
    let run_task = tokio::spawn(engine.run());

    handle
        .send(Op::SendMessage(TurnSpec {
            profile_constitution: None,
            max_output_tokens: None,
            content: "solve the task".to_string(),
            images: Vec::new(),
            mode: AppMode::Agent,
            route: resolved_route_for_test(
                &config,
                codewhale_config::descriptors::defaults::DEFAULT_TEXT_MODEL,
            ),
            compaction: Box::new(CompactionConfig::default()),
            initial_routed_usage: Box::default(),
            goal_objective: None,
            goal_token_budget: None,
            goal_status: crate::tools::goal::GoalStatus::Active,
            reasoning_effort: None,
            reasoning_effort_auto: false,
            auto_model: false,
            allow_shell: false,
            trust_mode: false,
            auto_approve: false,
            approval_mode: ApprovalMode::Suggest,
            translation_enabled: false,
            allowed_tools: None,
            dynamic_tools: Vec::new(),
            hook_executor: None,
            verbosity: None,
            provenance: UserInputProvenance::ExternalUser,
            input_authorship: crate::core::ops::TurnInputAuthorship::NotPerson,
            submission_id: None,
        }))
        .await
        .expect("send terminal-then-drop turn");

    let mut events = Vec::new();
    loop {
        let event = tokio::time::timeout(model_turn_event_timeout(), async {
            handle.rx_event.write().await.recv().await
        })
        .await
        .expect("terminal-then-drop event timeout")
        .expect("terminal-then-drop event");
        let terminal = matches!(event, Event::TurnComplete { .. });
        events.push(event);
        if terminal {
            break;
        }
    }

    assert_eq!(
        model.calls.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "a provider-declared terminal response must never be re-issued"
    );
    assert!(events.iter().any(|event| matches!(
        event,
        Event::TurnUsage { usage, .. }
            if usage.input_tokens == 31 && usage.output_tokens == 8
    )));
    let (status, error) = events
        .iter()
        .find_map(|event| match event {
            Event::TurnComplete { status, error, .. } => Some((status, error)),
            _ => None,
        })
        .expect("terminal TurnComplete");
    assert_eq!(*status, TurnOutcomeStatus::Failed);
    assert!(
        error
            .as_deref()
            .is_some_and(|error| error.contains("max_tokens")),
        "{error:?}"
    );
    assert!(!events.iter().any(|event| matches!(
        event,
        Event::Status { message } if crate::core::events::is_retry_status_receipt(message)
    )));

    handle.send(Op::Shutdown).await.expect("shutdown engine");
    run_task.await.expect("engine task");
}

/// Run one user turn against scripted streams; returns its events and how
/// many model requests were made.
async fn error_frame_turn_events(turns: Vec<Vec<StreamEvent>>) -> (Vec<Event>, usize) {
    let model = std::sync::Arc::new(crate::llm_client::mock::MockLlmClient::new(turns));
    let client: crate::core::model_client::SharedModelClient = model.clone();
    let config = Config::default();
    let engine_config = EngineConfig {
        max_steps: 1,
        snapshots_enabled: false,
        subagents_enabled: false,
        terminal_chrome_enabled: false,
        ..EngineConfig::default()
    };
    let (engine, handle) = Engine::new_with_model_client(engine_config, &config, client);
    let run_task = tokio::spawn(engine.run());
    handle
        .send(Op::SendMessage(TurnSpec {
            profile_constitution: None,
            max_output_tokens: None,
            content: "solve the task".to_string(),
            images: Vec::new(),
            mode: AppMode::Agent,
            route: resolved_route_for_test(
                &config,
                codewhale_config::descriptors::defaults::DEFAULT_TEXT_MODEL,
            ),
            compaction: Box::new(CompactionConfig::default()),
            initial_routed_usage: Box::default(),
            goal_objective: None,
            goal_token_budget: None,
            goal_status: crate::tools::goal::GoalStatus::Active,
            reasoning_effort: None,
            reasoning_effort_auto: false,
            auto_model: false,
            allow_shell: false,
            trust_mode: false,
            auto_approve: false,
            approval_mode: ApprovalMode::Suggest,
            translation_enabled: false,
            allowed_tools: None,
            dynamic_tools: Vec::new(),
            hook_executor: None,
            verbosity: None,
            provenance: UserInputProvenance::ExternalUser,
            input_authorship: crate::core::ops::TurnInputAuthorship::NotPerson,
            submission_id: None,
        }))
        .await
        .expect("send turn");
    let mut events = Vec::new();
    loop {
        let event = tokio::time::timeout(model_turn_event_timeout(), async {
            handle.rx_event.write().await.recv().await
        })
        .await
        .expect("turn event timeout")
        .expect("turn event");
        let terminal = matches!(event, Event::TurnComplete { .. });
        events.push(event);
        if terminal {
            break;
        }
    }
    handle.send(Op::Shutdown).await.expect("shutdown engine");
    run_task.await.expect("engine task");
    (events, model.call_count())
}

#[tokio::test]
async fn stream_error_frame_receipts_keep_typed_causes_without_replay_or_credential_actions() {
    use crate::llm_client::mock::canned;
    use serde_json::json;

    let guidance = "You exceeded your current quota. Check plan and billing";
    for (error, code, category) in [
        (
            json!({"code": "invalid_api_key", "message": "synthetic SSE error"}),
            "llm_auth_error",
            "authentication",
        ),
        (
            json!({"type": "authentication_error", "message": "synthetic SSE error"}),
            "llm_auth_error",
            "authentication",
        ),
        (
            json!({"code": "billing_hard_limit_reached", "message": "Fixture upstream error"}),
            "llm_quota_exhausted",
            "rate_limit",
        ),
        (
            json!({"type": "credit_balance_exhausted", "message": "Fixture upstream error"}),
            "llm_quota_exhausted",
            "rate_limit",
        ),
        (
            json!({"error_code": "usage_not_included", "message": "Fixture upstream error"}),
            "llm_quota_exhausted",
            "rate_limit",
        ),
        (
            json!({"code": "quota_exhausted", "message": "Fixture upstream error"}),
            "llm_quota_exhausted",
            "rate_limit",
        ),
        (
            json!({
                "code": "quota_exhausted",
                "type": "authentication_error",
                "message": "Fixture upstream error"
            }),
            "llm_auth_error",
            "authentication",
        ),
        (
            json!({"code": "insufficient_quota", "message": "Credit balance exhausted"}),
            "llm_quota_exhausted",
            "rate_limit",
        ),
        (
            json!({"code": "insufficient_quota", "message": "TPM exceeded"}),
            "llm_rate_limited",
            "rate_limit",
        ),
        (
            json!({"code": "insufficient_quota", "message": guidance, "retry_after": 30}),
            "llm_rate_limited",
            "rate_limit",
        ),
        (
            json!({"code": "insufficient_quota", "message": guidance}),
            "llm_quota_exhausted",
            "rate_limit",
        ),
        (
            json!({"code": "unknown_relay_error", "message": "synthetic SSE error"}),
            "internal",
            "internal",
        ),
    ] {
        let message = error["message"].as_str().unwrap().to_string();
        let original = codewhale_error_taxonomy::ErrorEnvelope::classify(&message, false);
        let (events, requests) = error_frame_turn_events(vec![
            vec![StreamEvent::Error { error }],
            canned::simple_text_turn("must never be requested"),
        ])
        .await;
        assert_eq!(requests, 1, "{code}");
        assert!(events.iter().any(|event| matches!(event,
            Event::Error { envelope, .. }
                if envelope.message == message && envelope.category == original.category
                    && envelope.code == original.code && !envelope.recoverable
        )));
        assert!(events.iter().any(|event| matches!(
            event,
            Event::TurnComplete {
                status: TurnOutcomeStatus::Failed,
                ..
            }
        )));
        let receipt = events
            .iter()
            .find_map(|event| match event {
                Event::ProviderRequestReceipt { receipt } => Some(receipt),
                _ => None,
            })
            .expect("incomplete request receipt");
        assert_eq!(receipt["outcome"], "incomplete");
        let cause = &receipt["cause"];
        assert_eq!(cause["code"], code);
        assert_eq!(cause["category"], category);
        assert_eq!(cause["phase"], "stream");
        assert!(cause["http_status"].is_null());
        assert!(cause["transmission"].is_null());
    }
}

/// #6795: a transient upstream failure delivered as an error frame inside a
/// successful response, before anything streamed, is retried like every other
/// no-content stream death. A terminal-class frame still fails on the first
/// request.
#[tokio::test]
async fn transient_error_frame_with_no_content_is_retried_and_terminal_frame_is_not() {
    use crate::llm_client::mock::canned;
    let frame = |message: &str| {
        vec![StreamEvent::Error {
            error: serde_json::json!({ "message": message }),
        }]
    };

    let (events, requests) = error_frame_turn_events(vec![
        frame("Provider returned an empty response"),
        canned::simple_text_turn("recovered answer"),
    ])
    .await;
    assert_eq!(
        requests, 1,
        "an admitted error frame must not trigger another POST"
    );
    assert!(!events.iter().any(|event| matches!(event,
        Event::Status { message } if message.starts_with("Retry attempt: stream-resume 1/")
    )));
    assert!(!events.iter().any(|event| matches!(event,
        Event::Status { message } if message == "Retry recovery: stream recovered after 1 retries"
    )));
    assert!(
        events.iter().any(|event| matches!(
            event,
            Event::TurnComplete {
                status: TurnOutcomeStatus::Failed,
                ..
            }
        )),
        "a successful retry completes the turn"
    );
    assert!(
        events
            .iter()
            .any(|event| matches!(event, Event::Error { .. })),
        "a retried frame leaves no error card behind"
    );

    let (events, requests) = error_frame_turn_events(vec![
        frame("Model not exist."),
        canned::simple_text_turn("must never be requested"),
    ])
    .await;
    assert_eq!(requests, 1, "a terminal-class frame is never retried");
    assert!(events.iter().any(|event| matches!(
        event,
        Event::TurnComplete {
            status: TurnOutcomeStatus::Failed,
            ..
        }
    )));
    assert!(events.iter().any(|event| matches!(
        event,
        Event::Error { envelope, .. }
            if envelope.message.contains("Model not exist.") && !envelope.recoverable
    )));
}

/// #6795: when the retry budget is spent on a transient error frame, the turn
/// fails once with the provider's reason, and the one card it posts is an
/// error that does not promise a retry.
#[tokio::test]
async fn exhausted_transient_error_frame_posts_one_error_envelope() {
    let frame = || {
        vec![StreamEvent::Error {
            error: serde_json::json!({ "message": "Provider returned an empty response" }),
        }]
    };
    let (events, requests) = error_frame_turn_events((0..8).map(|_| frame()).collect()).await;
    assert_eq!(requests, 1, "an unknown error frame must not be replayed");
    let cards: Vec<_> = events
        .iter()
        .filter_map(|event| match event {
            Event::Error { envelope, .. } => Some(envelope),
            _ => None,
        })
        .collect();
    assert_eq!(cards.len(), 1, "one card, after the budget: {cards:?}");
    assert_eq!(
        cards[0].severity,
        codewhale_error_taxonomy::ErrorSeverity::Error
    );
    assert!(!cards[0].recoverable);
    assert!(
        cards[0]
            .message
            .contains("Provider returned an empty response")
    );
    assert!(events.iter().any(|event| matches!(event,
        Event::TurnComplete { status: TurnOutcomeStatus::Failed, error: Some(error), .. }
            if error.contains("Provider returned an empty response")
    )));
}

/// #6843: a frame whose whole message is a placeholder is not retried and the
/// transcript says the upstream error was unreadable.
#[tokio::test]
async fn placeholder_error_frame_is_reported_as_unreadable_and_not_retried() {
    use crate::llm_client::mock::canned;
    let (events, requests) = error_frame_turn_events(vec![
        vec![StreamEvent::Error {
            error: serde_json::json!({ "message": "ERROR" }),
        }],
        canned::simple_text_turn("must never be requested"),
    ])
    .await;
    assert_eq!(requests, 1, "an unreadable error is not retryable");
    assert!(events.iter().any(|event| matches!(event,
        Event::Error { envelope, .. }
            if envelope.category == codewhale_error_taxonomy::ErrorCategory::Parse
                && envelope.severity == codewhale_error_taxonomy::ErrorSeverity::Error
                && envelope.message.contains("unreadable error")
    )));
    assert!(events.iter().any(|event| matches!(event,
        Event::TurnComplete { status: TurnOutcomeStatus::Failed, error: Some(error), .. }
            if error.contains("unreadable error")
    )));
}

#[tokio::test]
async fn midstream_error_frame_stops_the_stream_and_drops_trailing_deltas() {
    // The reported incident: a provider delivered a chunk-level error
    // object ("Model not exist.") mid-stream, and the stream kept parsing
    // later frames as deltas — so reasoning/text rendered *after* the
    // failure. The `StreamEvent::Error` arm must surface a terminal error
    // event, stop consuming the stream, and never forward deltas that
    // arrive after the failure frame.
    let model = std::sync::Arc::new(crate::llm_client::mock::MockLlmClient::new(vec![vec![
        crate::llm_client::mock::canned::message_start("midstream-error"),
        crate::llm_client::mock::canned::text_block_start(0),
        StreamEvent::Error {
            error: serde_json::json!({ "message": "Model not exist." }),
        },
        // Everything after the error frame must never reach the UI.
        crate::llm_client::mock::canned::text_delta(0, "TRAILING-DELTA-AFTER-FAILURE"),
        crate::llm_client::mock::canned::block_stop(0),
    ]]));
    let client: crate::core::model_client::SharedModelClient = model.clone();
    let config = Config::default();
    let engine_config = EngineConfig {
        max_steps: 1,
        snapshots_enabled: false,
        subagents_enabled: false,
        terminal_chrome_enabled: false,
        ..EngineConfig::default()
    };
    let (engine, handle) = Engine::new_with_model_client(engine_config, &config, client);
    let run_task = tokio::spawn(engine.run());

    handle
        .send(Op::SendMessage(TurnSpec {
            profile_constitution: None,
            max_output_tokens: None,
            content: "solve the task".to_string(),
            images: Vec::new(),
            mode: AppMode::Agent,
            route: resolved_route_for_test(
                &config,
                codewhale_config::descriptors::defaults::DEFAULT_TEXT_MODEL,
            ),
            compaction: Box::new(CompactionConfig::default()),
            initial_routed_usage: Box::default(),
            goal_objective: None,
            goal_token_budget: None,
            goal_status: crate::tools::goal::GoalStatus::Active,
            reasoning_effort: None,
            reasoning_effort_auto: false,
            auto_model: false,
            allow_shell: false,
            trust_mode: false,
            auto_approve: false,
            approval_mode: ApprovalMode::Suggest,
            translation_enabled: false,
            allowed_tools: None,
            dynamic_tools: Vec::new(),
            hook_executor: None,
            verbosity: None,
            provenance: UserInputProvenance::ExternalUser,
            input_authorship: crate::core::ops::TurnInputAuthorship::NotPerson,
            submission_id: None,
        }))
        .await
        .expect("send midstream-error turn");

    let mut events = Vec::new();
    loop {
        let event = tokio::time::timeout(model_turn_event_timeout(), async {
            handle.rx_event.write().await.recv().await
        })
        .await
        .expect("midstream-error event timeout")
        .expect("midstream-error event");
        let terminal = matches!(event, Event::TurnComplete { .. });
        events.push(event);
        if terminal {
            break;
        }
    }

    // The failure is surfaced as a typed error event at Error severity.
    assert!(events.iter().any(|event| matches!(
        event,
        Event::Error { envelope, .. }
            if envelope.message.contains("Model not exist.")
                && envelope.category == codewhale_error_taxonomy::ErrorCategory::InvalidInput
                && envelope.severity == codewhale_error_taxonomy::ErrorSeverity::Error
    )));
    // Deltas after the failure frame never reach the UI.
    assert!(
        !events.iter().any(|event| matches!(
            event,
            Event::MessageDelta { content, .. } if content.contains("TRAILING-DELTA")
        )),
        "deltas after a mid-stream failure must be dropped: {events:?}"
    );
    // The turn fails with the provider's message, not a generic truncation.
    let (status, error) = events
        .iter()
        .find_map(|event| match event {
            Event::TurnComplete { status, error, .. } => Some((status, error)),
            _ => None,
        })
        .expect("midstream-error TurnComplete");
    assert_eq!(*status, TurnOutcomeStatus::Failed);
    assert!(
        error
            .as_deref()
            .is_some_and(|e| e.contains("Model not exist.")),
        "{error:?}"
    );
    // The stream is consumed exactly once — no re-issue of a terminal
    // rejection.
    assert_eq!(model.call_count(), 1);

    handle.send(Op::Shutdown).await.expect("shutdown engine");
    run_task.await.expect("engine task");
}

/// Emits a full billed response, then cancels the engine's own token while
/// yielding the final stream event — modeling Esc arriving right after the
/// provider finished charging for the response.
struct CancelAfterTerminalUsageModelClient {
    calls: std::sync::atomic::AtomicUsize,
    // The engine mints a fresh token per turn; read the live one through the
    // engine's shared cell at stream time.
    token: std::sync::Mutex<Option<Arc<StdMutex<handle::TurnCancelSlot>>>>,
}

#[async_trait::async_trait]
impl crate::core::model_client::ModelClient for CancelAfterTerminalUsageModelClient {
    fn provider_name(&self) -> &str {
        "mock"
    }

    fn model(&self) -> &str {
        "mock-model"
    }

    async fn create_message(
        &self,
        _request: codewhale_models::MessageRequest,
    ) -> anyhow::Result<codewhale_models::MessageResponse> {
        anyhow::bail!("unused")
    }

    async fn create_message_stream(
        &self,
        _request: codewhale_models::MessageRequest,
    ) -> anyhow::Result<crate::llm_client::StreamEventBox> {
        use crate::llm_client::mock::canned;

        self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let shared = self
            .token
            .lock()
            .expect("token cell")
            .clone()
            .expect("token installed before turn");
        let token = shared
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .token
            .clone();
        let mut message_start = canned::message_start("cancel_after_usage");
        if let StreamEvent::MessageStart { message } = &mut message_start {
            message.usage = Usage {
                input_tokens: 47,
                ..Default::default()
            };
        }
        let events = vec![
            message_start,
            canned::text_block_start(0),
            canned::text_delta(0, "answer the user was billed for"),
            canned::block_stop(0),
            canned::message_delta(
                "end_turn",
                Some(Usage {
                    output_tokens: 9,
                    ..Default::default()
                }),
            ),
            canned::message_stop(),
        ];
        let last = events.len() - 1;
        let stream = futures_util::stream::iter(events.into_iter().enumerate().map(
            move |(index, event)| {
                if index == last {
                    token.cancel();
                }
                Ok(event)
            },
        ));
        Ok(Box::pin(stream))
    }

    async fn health_check(&self) -> anyhow::Result<bool> {
        Ok(true)
    }
}

#[tokio::test]
async fn cancellation_after_terminal_usage_still_charges_the_turn() {
    let model = std::sync::Arc::new(CancelAfterTerminalUsageModelClient {
        calls: std::sync::atomic::AtomicUsize::new(0),
        token: std::sync::Mutex::new(None),
    });
    let client: crate::core::model_client::SharedModelClient = model.clone();
    let config = Config::default();
    let workspace = tempdir().expect("tempdir");
    let (engine, handle) = Engine::new_with_model_client(
        deterministic_engine_config(workspace.path()),
        &config,
        client,
    );
    *model.token.lock().expect("token cell") = Some(engine.shared_cancel_token.clone());
    let run_task = tokio::spawn(engine.run());

    handle
        .send(external_user_message_op(
            "solve the task",
            AppMode::Agent,
            &config,
        ))
        .await
        .expect("send cancel-after-usage turn");

    let mut events = Vec::new();
    loop {
        let event = tokio::time::timeout(model_turn_event_timeout(), async {
            handle.rx_event.write().await.recv().await
        })
        .await
        .expect("cancel-after-usage event timeout")
        .expect("cancel-after-usage event");
        let terminal = matches!(event, Event::TurnComplete { .. });
        events.push(event);
        if terminal {
            break;
        }
    }

    assert_eq!(model.calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert!(
        events.iter().any(|event| matches!(
            event,
            Event::TurnUsage { usage, .. }
                if usage.input_tokens == 47 && usage.output_tokens == 9
        )),
        "billed usage must be accounted even though the turn was cancelled"
    );
    let status = events
        .iter()
        .find_map(|event| match event {
            Event::TurnComplete { status, .. } => Some(*status),
            _ => None,
        })
        .expect("terminal TurnComplete");
    assert_eq!(status, TurnOutcomeStatus::Interrupted);

    handle.send(Op::Shutdown).await.expect("shutdown engine");
    run_task.await.expect("engine task");
}

/// Drive one interactive (`terminal_chrome_enabled = true`) turn against the
/// flaky client and collect every event through the terminal TurnComplete.
async fn run_interactive_turn_with_flaky_network(
    failures: usize,
) -> (std::sync::Arc<FlakyNetworkDropModelClient>, Vec<Event>) {
    let _environment = lock_test_env();
    let workspace = tempdir().expect("owned stream recovery workspace");
    let fixture_state = workspace.path().join(".codewhale");
    fs::create_dir_all(&fixture_state).unwrap();
    fs::write(
        fixture_state.join("AGENTS.md"),
        "Preserve the exact operator input.\n",
    )
    .unwrap();
    let _state_home = EnvVarGuard::set("CODEWHALE_HOME", &fixture_state);
    let model = std::sync::Arc::new(FlakyNetworkDropModelClient {
        calls: std::sync::atomic::AtomicUsize::new(0),
        failures,
        terminal_before_drop: false,
        content_before_drop: true,
        open_failure: None,
    });
    let client: crate::core::model_client::SharedModelClient = model.clone();
    let config = Config::default();
    let engine_config = EngineConfig {
        max_steps: 4,
        snapshots_enabled: false,
        subagents_enabled: false,
        terminal_chrome_enabled: true,
        ..deterministic_engine_config(workspace.path())
    };
    let (mut engine, handle) = Engine::new_with_model_client(engine_config, &config, client);
    engine.instruction_settings.home = Some(workspace.path().to_path_buf());
    engine.refresh_system_prompt();
    let run_task = tokio::spawn(engine.run());

    handle
        .send(Op::SendMessage(TurnSpec {
            profile_constitution: None,
            max_output_tokens: None,
            content: "solve the task".to_string(),
            images: Vec::new(),
            mode: AppMode::Agent,
            route: resolved_route_for_test(
                &config,
                codewhale_config::descriptors::defaults::DEFAULT_TEXT_MODEL,
            ),
            compaction: Box::new(CompactionConfig::default()),
            initial_routed_usage: Box::default(),
            goal_objective: None,
            goal_token_budget: None,
            goal_status: crate::tools::goal::GoalStatus::Active,
            reasoning_effort: None,
            reasoning_effort_auto: false,
            auto_model: false,
            allow_shell: false,
            trust_mode: false,
            auto_approve: false,
            approval_mode: ApprovalMode::Suggest,
            translation_enabled: false,
            allowed_tools: None,
            dynamic_tools: Vec::new(),
            hook_executor: None,
            verbosity: None,
            provenance: UserInputProvenance::ExternalUser,
            input_authorship: crate::core::ops::TurnInputAuthorship::NotPerson,
            submission_id: None,
        }))
        .await
        .expect("send interactive flaky-network turn");

    let mut events = Vec::new();
    loop {
        let event = tokio::time::timeout(model_turn_event_timeout(), async {
            handle.rx_event.write().await.recv().await
        })
        .await
        .expect("interactive flaky-network event timeout")
        .expect("interactive flaky-network event");
        let terminal = matches!(event, Event::TurnComplete { .. });
        events.push(event);
        if terminal {
            break;
        }
    }
    handle.send(Op::Shutdown).await.expect("shutdown engine");
    run_task.await.expect("engine task");
    (model, events)
}

#[tokio::test]
async fn interactive_turn_preserves_partial_reply_and_recovers_after_network_drop() {
    let (model, events) = run_interactive_turn_with_flaky_network(1).await;

    assert_eq!(
        model.calls.load(std::sync::atomic::Ordering::SeqCst),
        2,
        "the dropped stream continues in a fresh request; it is not replayed"
    );
    let (status, error) = events
        .iter()
        .find_map(|event| match event {
            Event::TurnComplete { status, error, .. } => Some((status, error)),
            _ => None,
        })
        .expect("terminal TurnComplete");
    assert_eq!(
        *status,
        TurnOutcomeStatus::Completed,
        "an unattended session must continue past the drop: {error:?}"
    );
    assert!(
        events.iter().any(|event| matches!(
            event,
            Event::Status { message } if message.contains("stream-partial-output 1/")
        )),
        "the resume must name itself: {events:?}"
    );
    assert!(
        !events.iter().any(|event| matches!(
            event,
            Event::Status { message } if message.starts_with("Retry attempt: stream-resume 1/")
        )),
        "an uncertain opened stream must not resume automatically: {events:?}"
    );
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, Event::Error { .. })),
        "a recovered drop must not emit a terminal error: {events:?}"
    );

    let transcript = events
        .iter()
        .rev()
        .find_map(|event| match event {
            Event::SessionUpdated {
                source: _,
                messages,
                ..
            } => Some(messages.clone()),
            _ => None,
        })
        .expect("final SessionUpdated");
    assert!(
        transcript
            .iter()
            .flat_map(|message| message.content.iter())
            .all(|block| match block {
                ContentBlock::Text { text, .. } => !text.contains("[runtime]"),
                _ => true,
            }),
        "a failed turn must not insert a synthetic [runtime] user message: {transcript:?}"
    );
    assert_eq!(
        transcript
            .iter()
            .filter(|message| {
                message.role == "user"
                    && !crate::runtime_handoff::is_internal_runtime_handoff(message)
            })
            .count(),
        1,
        "the operator's own turn must be the only user message: {transcript:?}"
    );
    let interrupted_assistant_cells = transcript
        .iter()
        .filter(|message| message.role == Role::InterruptedAssistant)
        .count();
    assert_eq!(
        interrupted_assistant_cells, 1,
        "one preserved incomplete fragment: {transcript:?}"
    );
    let transcript_text = transcript
        .iter()
        .flat_map(|message| message.content.iter())
        .filter_map(|block| match block {
            ContentBlock::Text { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        transcript_text.contains("partial answer that must be discarded"),
        "the visible partial reply must be preserved in the session: {transcript_text}"
    );
    assert_eq!(
        transcript_text.matches("recovered after retry").count(),
        1,
        "the resumed turn supplies the answer the drop cut off: {transcript_text}"
    );
}

/// Streams only hidden reasoning and then dies with the network-class read
/// error; later streams complete a normal text turn. This is the shape of the
/// 0.9.10 regression: a thinking-only drop used to persist a synthetic
/// `[runtime]` user message claiming a partial answer had been preserved.
struct ThinkingOnlyDropModelClient {
    calls: std::sync::atomic::AtomicUsize,
    failures: usize,
}

#[async_trait::async_trait]
impl crate::core::model_client::ModelClient for ThinkingOnlyDropModelClient {
    fn provider_name(&self) -> &str {
        "flaky-network"
    }

    fn model(&self) -> &str {
        "local-model"
    }

    async fn create_message(
        &self,
        _request: codewhale_models::MessageRequest,
    ) -> anyhow::Result<codewhale_models::MessageResponse> {
        anyhow::bail!("thinking-only drop regression uses the streaming model boundary")
    }

    async fn create_message_stream(
        &self,
        _request: codewhale_models::MessageRequest,
    ) -> anyhow::Result<crate::llm_client::StreamEventBox> {
        use crate::llm_client::mock::canned;
        let call = self
            .calls
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
            .saturating_add(1);
        if call <= self.failures {
            // Hidden reasoning only — no text block is ever opened, so nothing
            // visible streams before the transport dies. This still flips
            // `any_content_received`, which is what routes the drop to the
            // interactive resume path instead of the transparent retry.
            let events: Vec<anyhow::Result<codewhale_models::StreamEvent>> = vec![
                Ok(canned::message_start("thinking_only_msg")),
                Ok(StreamEvent::ContentBlockStart {
                    index: 0,
                    content_block: codewhale_models::ContentBlockStart::Thinking {
                        thinking: String::new(),
                    },
                }),
                Ok(canned::thinking_delta(
                    0,
                    "hidden reasoning that no operator ever saw",
                )),
                Err(anyhow::anyhow!(
                    "Stream read error: error decoding response body"
                )),
            ];
            return Ok(Box::pin(futures_util::stream::iter(events)));
        }
        let events = canned::simple_text_turn("the one authoritative answer")
            .into_iter()
            .map(Ok);
        Ok(Box::pin(futures_util::stream::iter(events)))
    }

    async fn health_check(&self) -> anyhow::Result<bool> {
        Ok(true)
    }
}

struct TransportRetryModelClient {
    attempts: std::sync::atomic::AtomicUsize,
    failures: usize,
}

#[async_trait::async_trait]
impl crate::core::model_client::ModelClient for TransportRetryModelClient {
    fn provider_name(&self) -> &str {
        "custom"
    }
    fn model(&self) -> &str {
        codewhale_config::descriptors::defaults::DEFAULT_TEXT_MODEL
    }
    async fn create_message(
        &self,
        _: codewhale_models::MessageRequest,
    ) -> anyhow::Result<codewhale_models::MessageResponse> {
        anyhow::bail!("streaming fixture only")
    }
    async fn create_message_stream(
        &self,
        _: codewhale_models::MessageRequest,
    ) -> anyhow::Result<crate::llm_client::StreamEventBox> {
        crate::llm_client::with_retry(
            &crate::llm_client::RetryConfig {
                max_retries: 2,
                initial_delay: 0.0,
                jitter: false,
                rate_limit: codewhale_runtime::config::RateLimitRetryPolicy {
                    max_attempts: 3,
                    initial_delay_secs: 1,
                    max_delay_secs: 1,
                    ..Default::default()
                },
                ..Default::default()
            },
            || async {
                let attempt = self
                    .attempts
                    .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                if attempt < self.failures {
                    Err(crate::llm_client::LlmError::RateLimited {
                        retry_after: None,
                        message: "RAW-ENGINE-RETRY-FAILURE".into(),
                    })
                } else {
                    Ok(())
                }
            },
            None,
        )
        .await
        .map_err(|error| anyhow::Error::new(error.last_error))?;
        Ok(Box::pin(futures_util::stream::iter(
            crate::llm_client::mock::canned::simple_text_turn("transport recovered answer")
                .into_iter()
                .map(Ok),
        )))
    }
    async fn health_check(&self) -> anyhow::Result<bool> {
        Ok(true)
    }
}

#[tokio::test]
async fn engine_transport_retry_receipts_and_counts_match_actual_scripted_attempts() {
    for (failures, quiet) in [(1, false), (3, false), (1, true)] {
        let workspace = tempdir().unwrap();
        let model = std::sync::Arc::new(TransportRetryModelClient {
            attempts: std::sync::atomic::AtomicUsize::new(0),
            failures,
        });
        let config = {
            let __cw_config_init_0_0 = Some(codewhale_config::notifications::NotificationsConfig {
                quiet,
                ..Default::default()
            });
            let mut __cw_config_init_0_value: Config = Config::default();
            __cw_config_init_0_value.notifications = __cw_config_init_0_0;
            __cw_config_init_0_value
        };
        let (mut engine, handle) = Engine::new_with_model_client(
            deterministic_engine_config(workspace.path()),
            &config,
            model.clone(),
        );
        let surface = test_tool_surface(
            &engine,
            crate::tools::ToolRegistry::new(crate::tools::ToolContext::new(
                workspace.path().to_path_buf(),
            )),
            None,
            AppMode::Agent,
        );
        let mut turn = crate::core::turn::TurnContext::new(1);
        let (status, error) = engine.run_turn(&mut turn, surface, None, None).await;
        let expected_retries = failures.min(2) as u32;
        assert_eq!(
            model.attempts.load(std::sync::atomic::Ordering::SeqCst),
            (expected_retries + 1) as usize
        );
        assert_eq!(turn.stop_diagnostics.model_requests_started, 1);
        assert_eq!(turn.stop_diagnostics.transport_retries, expected_retries);
        assert_eq!(turn.stop_diagnostics.stream_resumes, 0);
        assert_eq!(turn.stop_diagnostics.transparent_stream_retries, 0);
        let mut receiver = handle.rx_event.write().await;
        let events = std::iter::from_fn(|| receiver.try_recv().ok()).collect::<Vec<_>>();
        if quiet {
            assert!(
                !events.iter().any(|event| matches!(event,
                    Event::Status { message } if message.starts_with("Retry attempt:")
                )),
                "quiet suppresses attempt lines, not actual counts or completed summaries"
            );
        } else {
            for attempt in 1..=expected_retries {
                assert!(events.iter().any(|event| matches!(event,
                    Event::Status { message } if message.starts_with(&format!("Retry attempt: HTTP {attempt};"))
                )));
            }
        }
        assert!(
            !events.iter().any(|event| matches!(event,
                Event::Status { message } if message.contains("RAW-ENGINE-RETRY-FAILURE")
            )),
            "remote payload belongs to the original error, never a retry receipt"
        );
        if failures == 1 {
            assert_eq!(status, TurnOutcomeStatus::Completed, "{error:?}");
            assert!(events.iter().any(|event| matches!(event,
                Event::Status { message } if message == "Retry recovery: HTTP operation recovered after 2 attempts"
            )));
        } else {
            assert_eq!(status, TurnOutcomeStatus::Failed);
            assert!(error.unwrap().contains("RAW-ENGINE-RETRY-FAILURE"));
            assert!(events.iter().any(|event| matches!(event,
                Event::Status { message } if message.starts_with("Retry exhaustion: transport request stopped after 2 retries;")
            )));
        }
        assert!(engine.session.messages.iter().all(|message| message.content.iter().all(|block|
            !matches!(block, ContentBlock::Text { text, .. } if crate::core::events::is_retry_status_receipt(text))
        )), "receipts must never join the provider prompt or session message graph");
    }
}

#[tokio::test]
async fn full_retry_receipt_queue_cancellation_does_not_dispatch_an_extra_request() {
    let workspace = tempdir().unwrap();
    let (engine, _handle) = Engine::new_with_model_client(
        deterministic_engine_config(workspace.path()),
        &Config::default(),
        std::sync::Arc::new(TransportRetryModelClient {
            attempts: std::sync::atomic::AtomicUsize::new(0),
            failures: 0,
        }),
    );
    while engine.tx_event.try_send(Event::status("occupied")).is_ok() {}
    let observation = engine.request_retry_observation();
    let count = observation.retries.clone();
    let mut calls = 0;
    let policy = crate::llm_client::RetryConfig {
        max_retries: 2,
        initial_delay: 0.0,
        jitter: false,
        ..Default::default()
    };
    let outcome = {
        let request = crate::llm_client::observe_request_retries(
            Some(observation),
            crate::llm_client::with_retry(
                &policy,
                || {
                    calls += 1;
                    async {
                        Err::<(), _>(crate::llm_client::LlmError::RateLimited {
                            retry_after: None,
                            message: "private".into(),
                        })
                    }
                },
                None,
            ),
        );
        tokio::pin!(request);
        assert!(
            futures_util::poll!(request.as_mut()).is_pending(),
            "the receipt waits on the one full queue"
        );
        engine.cancel_token.cancel();
        tokio::time::timeout(Duration::from_secs(1), async {
            tokio::select! {
                biased;
                () = engine.cancel_token.cancelled() => None,
                result = request.as_mut() => Some(result),
            }
        })
        .await
        .unwrap()
    };
    assert!(outcome.is_none());
    assert_eq!(calls, 1);
    assert_eq!(
        count.load(std::sync::atomic::Ordering::Relaxed),
        0,
        "a scheduled retry cancelled before dispatch is not spent"
    );
}

#[derive(Clone, Copy, Debug)]
enum UnknownOutcomeTestCase {
    OpenNetworkError,
    StreamClosedBeforeDone,
    StreamClosedAfterPartialOutput,
    QuotaExhaustedOpen,
    QuotaWindowOpen,
    Auth401Open,
    Auth403Open,
    Billing402Open,
    WrappedBillingNetworkErrorOpen,
    QuotaExhaustedStream,
    BillingStream,
    BillingAfterPartial,
    AnthropicStreamErrorFrame,
    ResponsesApiStreamErrorFrame,
}

struct UnknownOutcomeScriptedClient {
    calls: std::sync::atomic::AtomicUsize,
    failures: usize,
    case: UnknownOutcomeTestCase,
}

#[async_trait::async_trait]
impl crate::core::model_client::ModelClient for UnknownOutcomeScriptedClient {
    fn provider_name(&self) -> &str {
        "scripted-unknown-outcome"
    }

    fn model(&self) -> &str {
        "local-model"
    }

    async fn create_message(
        &self,
        _request: codewhale_models::MessageRequest,
    ) -> anyhow::Result<codewhale_models::MessageResponse> {
        anyhow::bail!("streaming fixture only")
    }

    async fn create_message_stream(
        &self,
        _request: codewhale_models::MessageRequest,
    ) -> anyhow::Result<crate::llm_client::StreamEventBox> {
        use crate::llm_client::mock::canned;
        let call = self
            .calls
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
            .saturating_add(1);
        if call <= self.failures {
            match self.case {
                UnknownOutcomeTestCase::OpenNetworkError => {
                    return Err(anyhow::Error::new(
                        crate::llm_client::LlmError::NetworkError(
                            "Request failed: error sending request".to_string(),
                        ),
                    ));
                }
                UnknownOutcomeTestCase::StreamClosedBeforeDone => {
                    return Ok(Box::pin(futures_util::stream::iter(vec![
                        Ok(canned::message_start("eof_before_done")),
                        Err(anyhow::anyhow!(
                            "Chat Completions stream closed before [DONE] or finish_reason"
                        )),
                    ])));
                }
                UnknownOutcomeTestCase::StreamClosedAfterPartialOutput => {
                    return Ok(Box::pin(futures_util::stream::iter(vec![
                        Ok(canned::message_start("partial_then_eof")),
                        Ok(canned::text_block_start(0)),
                        Ok(canned::text_delta(0, "partial streamed answer")),
                        Err(anyhow::anyhow!(
                            "Chat Completions stream closed before [DONE] or finish_reason"
                        )),
                    ])));
                }
                UnknownOutcomeTestCase::QuotaExhaustedOpen => {
                    let quota = crate::llm_client::LlmError::from_http_response(
                        429,
                        r#"{"error":{"code":"insufficient_quota","message":"You exceeded your current quota"}}"#,
                    );
                    assert!(matches!(
                        quota,
                        crate::llm_client::LlmError::QuotaExhausted(_)
                    ));
                    return Err(anyhow::Error::new(quota));
                }
                UnknownOutcomeTestCase::QuotaWindowOpen => {
                    return Err(anyhow::Error::new(
                        crate::llm_client::LlmError::QuotaWindow {
                            message: "Weekly subscription plan limit reached".to_string(),
                            retry_after: None,
                            transmission: crate::llm_client::RequestTransmission::Rejected,
                        },
                    ));
                }
                UnknownOutcomeTestCase::Auth401Open => {
                    return Err(anyhow::Error::new(
                        crate::llm_client::LlmError::AuthenticationError(
                            crate::llm_client::AuthenticationErrorDetail::new(
                                "HTTP 401 Unauthorized: invalid API key",
                            ),
                        ),
                    ));
                }
                UnknownOutcomeTestCase::Auth403Open => {
                    return Err(anyhow::Error::new(
                        crate::llm_client::LlmError::AuthorizationError(
                            "HTTP 403 Forbidden: access denied".to_string(),
                        ),
                    ));
                }
                UnknownOutcomeTestCase::Billing402Open => {
                    return Err(anyhow::Error::new(crate::llm_client::LlmError::Other(
                        "HTTP 402 Payment Required: insufficient credits for subscription plan"
                            .to_string(),
                    )));
                }
                UnknownOutcomeTestCase::WrappedBillingNetworkErrorOpen => {
                    use anyhow::Context as _;
                    return Err(Err::<(), _>(anyhow::Error::new(
                        crate::llm_client::LlmError::NetworkError(
                            "HTTP 402 Payment Required: insufficient credits".to_string(),
                        ),
                    ))
                    .context("Responses API request failed")
                    .expect_err("wrapped billing error"));
                }
                UnknownOutcomeTestCase::QuotaExhaustedStream => {
                    let quota = crate::llm_client::LlmError::from_http_response(
                        429,
                        r#"{"error":{"code":"insufficient_quota","message":"You exceeded your current quota"}}"#,
                    );
                    return Ok(Box::pin(futures_util::stream::iter(vec![
                        Ok(canned::message_start("quota_stream")),
                        Err(anyhow::Error::new(quota)),
                    ])));
                }
                UnknownOutcomeTestCase::BillingAfterPartial => {
                    return Ok(Box::pin(futures_util::stream::iter(vec![
                        Ok(canned::message_start("partial_billing_stream")),
                        Ok(canned::text_block_start(0)),
                        Ok(canned::text_delta(0, "partial streamed answer")),
                        Err(anyhow::anyhow!(
                            "Stream read error: HTTP 402 Payment Required: billing credit exhausted"
                        )),
                    ])));
                }
                UnknownOutcomeTestCase::BillingStream => {
                    return Ok(Box::pin(futures_util::stream::iter(vec![
                        Ok(canned::message_start("billing_stream")),
                        Err(anyhow::anyhow!(
                            "HTTP 402 Payment Required: billing credit exhausted"
                        )),
                    ])));
                }
                UnknownOutcomeTestCase::AnthropicStreamErrorFrame => {
                    return Ok(Box::pin(futures_util::stream::iter(vec![
                        Ok(canned::message_start("anthropic_sse_err")),
                        Err(anyhow::anyhow!(
                            "Anthropic stream error (overloaded_error): upstream connection reset"
                        )),
                    ])));
                }
                UnknownOutcomeTestCase::ResponsesApiStreamErrorFrame => {
                    return Ok(Box::pin(futures_util::stream::iter(vec![
                        Ok(canned::message_start("responses_sse_err")),
                        Err(anyhow::anyhow!(
                            "Responses API error [server_error]: upstream connection reset"
                        )),
                    ])));
                }
            }
        }
        let events = canned::simple_text_turn("recovered after unknown-outcome retry")
            .into_iter()
            .map(Ok);
        Ok(Box::pin(futures_util::stream::iter(events)))
    }

    async fn health_check(&self) -> anyhow::Result<bool> {
        Ok(true)
    }
}

async fn run_turn_with_unknown_outcome_case(
    failures: usize,
    unknown_outcome_retries: Option<u32>,
    case: UnknownOutcomeTestCase,
) -> (
    std::sync::Arc<UnknownOutcomeScriptedClient>,
    TurnOutcomeStatus,
    Option<String>,
    crate::tool_inspection::TurnStopDiagnostics,
    Vec<Event>,
) {
    let workspace = tempdir().expect("tempdir");
    let model = std::sync::Arc::new(UnknownOutcomeScriptedClient {
        calls: std::sync::atomic::AtomicUsize::new(0),
        failures,
        case,
    });
    let client: crate::core::model_client::SharedModelClient = model.clone();
    let engine_config = EngineConfig {
        terminal_chrome_enabled: true,
        stream_retry_limits: turn_budget::resolve_stream_retry_limits(
            None,
            None,
            None,
            None,
            unknown_outcome_retries,
            None,
            None,
        ),
        ..deterministic_engine_config(workspace.path())
    };
    let (mut engine, handle) =
        Engine::new_with_model_client(engine_config, &Config::default(), client);
    let registry = crate::tools::ToolRegistry::new(crate::tools::ToolContext::new(
        workspace.path().to_path_buf(),
    ));
    let surface = test_tool_surface(&engine, registry, None, AppMode::Agent);
    let mut turn = crate::core::turn::TurnContext::new(4);
    let (status, error) = engine.run_turn(&mut turn, surface, None, None).await;
    let terminal = turn
        .terminal_request_snapshot(status)
        .expect("terminal snapshot")
        .terminal
        .expect("terminal facts");
    let mut rx = handle.rx_event.write().await;
    let events = std::iter::from_fn(|| rx.try_recv().ok()).collect();
    (model, status, error, terminal, events)
}

#[tokio::test]
async fn unknown_outcome_pre_output_transport_and_eof_failures_retry_and_recover() {
    for case in [
        UnknownOutcomeTestCase::OpenNetworkError,
        UnknownOutcomeTestCase::StreamClosedBeforeDone,
    ] {
        let (model, status, error, terminal, events) =
            run_turn_with_unknown_outcome_case(1, Some(2), case).await;
        assert_eq!(status, TurnOutcomeStatus::Completed, "{case:?}: {error:?}");
        assert_eq!(
            model.calls.load(std::sync::atomic::Ordering::SeqCst),
            2,
            "{case:?}"
        );
        assert_eq!(terminal.model_requests_started, 2, "{case:?}");
        assert_eq!(terminal.stream_resumes, 1, "{case:?}");
        assert!(
            events.iter().any(|event| matches!(
                event,
                Event::Status { message }
                    if message.starts_with("Retry attempt: stream-unknown-outcome 1/2;")
            )),
            "{case:?}: {events:?}"
        );
        assert!(
            events.iter().any(|event| matches!(
                event,
                Event::Status { message }
                    if message == "Retry recovery: stream-unknown-outcome recovered after 1 retries"
            )),
            "{case:?}: {events:?}"
        );
        assert!(
            !events
                .iter()
                .any(|event| matches!(event, Event::Error { .. })),
            "{case:?}: recovered retry must not emit an error card: {events:?}"
        );
    }
}

#[tokio::test]
async fn unknown_outcome_retry_exhaustion_stops_at_configured_limit() {
    let (model, status, error, terminal, events) = run_turn_with_unknown_outcome_case(
        usize::MAX,
        Some(2),
        UnknownOutcomeTestCase::StreamClosedBeforeDone,
    )
    .await;
    assert_eq!(status, TurnOutcomeStatus::Failed);
    assert!(error.is_some());
    assert_eq!(model.calls.load(std::sync::atomic::Ordering::SeqCst), 3);
    assert_eq!(terminal.stream_resumes, 2);
    assert!(events.iter().any(|event| matches!(
        event,
        Event::Status { message } if message.starts_with("Retry attempt: stream-unknown-outcome 1/2;")
    )));
    assert!(events.iter().any(|event| matches!(
        event,
        Event::Status { message } if message.starts_with("Retry attempt: stream-unknown-outcome 2/2;")
    )));
    assert!(events.iter().any(|event| matches!(
        event,
        Event::Status { message }
            if message.starts_with("Retry exhaustion: stream-unknown-outcome stopped after 2 retries;")
    )));
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(event, Event::Error { .. }))
            .count(),
        1
    );
}

#[tokio::test]
async fn partial_output_drop_continues_instead_of_replaying() {
    let (model, status, error, terminal, events) = run_turn_with_unknown_outcome_case(
        1,
        Some(2),
        UnknownOutcomeTestCase::StreamClosedAfterPartialOutput,
    )
    .await;
    // The request is not replayed from the start: the partial text is kept as
    // context and the response continues from it. The unknown-outcome budget,
    // which re-sends the same POST, stays untouched.
    assert_eq!(status, TurnOutcomeStatus::Completed, "{error:?}");
    assert_eq!(model.calls.load(std::sync::atomic::Ordering::SeqCst), 2);
    assert_eq!(terminal.stream_resumes, 1);
    assert!(events.iter().any(|event| matches!(
        event,
        Event::Status { message } if message.contains("stream-partial-output 1/")
    )));
    assert!(!events.iter().any(|event| matches!(
        event,
        Event::Status { message } if message.contains("stream-unknown-outcome")
    )));
    assert!(events.iter().any(|event| matches!(
        event,
        Event::MessageDelta { content, .. } if content.contains("partial streamed answer")
    )));
}

#[tokio::test]
async fn unknown_outcome_retry_never_retries_quota_billing_or_auth_4xx() {
    for case in [
        UnknownOutcomeTestCase::QuotaExhaustedOpen,
        UnknownOutcomeTestCase::QuotaWindowOpen,
        UnknownOutcomeTestCase::Auth401Open,
        UnknownOutcomeTestCase::Auth403Open,
        UnknownOutcomeTestCase::Billing402Open,
        UnknownOutcomeTestCase::WrappedBillingNetworkErrorOpen,
        UnknownOutcomeTestCase::QuotaExhaustedStream,
        UnknownOutcomeTestCase::BillingStream,
        UnknownOutcomeTestCase::BillingAfterPartial,
        UnknownOutcomeTestCase::AnthropicStreamErrorFrame,
        UnknownOutcomeTestCase::ResponsesApiStreamErrorFrame,
    ] {
        let (model, status, error, terminal, events) =
            run_turn_with_unknown_outcome_case(usize::MAX, Some(2), case).await;
        assert_eq!(status, TurnOutcomeStatus::Failed, "{case:?}");
        assert!(error.is_some(), "{case:?}");
        assert_eq!(
            model.calls.load(std::sync::atomic::Ordering::SeqCst),
            1,
            "{case:?} must stay terminal without retry"
        );
        assert_eq!(terminal.stream_resumes, 0, "{case:?}");
        assert!(
            !events.iter().any(|event| matches!(
                event,
                Event::Status { message } if message.contains("stream-unknown-outcome")
            )),
            "{case:?}: {events:?}"
        );
    }
}

#[tokio::test]
async fn unknown_outcome_retries_zero_disables_retry() {
    for configured in [None, Some(0)] {
        for case in [
            UnknownOutcomeTestCase::OpenNetworkError,
            UnknownOutcomeTestCase::StreamClosedBeforeDone,
        ] {
            let (model, status, error, terminal, events) =
                run_turn_with_unknown_outcome_case(1, configured, case).await;
            assert_eq!(status, TurnOutcomeStatus::Failed, "{configured:?} {case:?}");
            assert!(
                error.as_deref().is_some_and(|message| message.contains("unknown_outcome_retries")),
                "{configured:?} {case:?}: {error:?}"
            );
            assert_eq!(
                model.calls.load(std::sync::atomic::Ordering::SeqCst),
                1,
                "{configured:?} {case:?}: default/0 unknown_outcome_retries must not auto-replay"
            );
            assert_eq!(terminal.stream_resumes, 0, "{configured:?} {case:?}");
            assert!(
                !events.iter().any(|event| matches!(
                    event,
                    Event::Status { message } if message.contains("stream-unknown-outcome")
                )),
                "{configured:?} {case:?}: {events:?}"
            );
            assert_eq!(
                events
                    .iter()
                    .filter(|event| matches!(event, Event::Error { .. }))
                    .count(),
                1,
                "{configured:?} {case:?}"
            );
        }
    }
}
