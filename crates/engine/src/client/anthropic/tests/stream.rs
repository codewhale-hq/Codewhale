use super::*;

async fn collect_anthropic_stream(body: &str) -> Vec<Result<StreamEvent>> {
    use futures_util::StreamExt;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/messages"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("Content-Type", "text/event-stream")
                .set_body_string(body),
        )
        .expect(1)
        .mount(&server)
        .await;
    let client = deepseek_test_client(&server.uri());
    let stream = client
        .handle_anthropic_stream(
            &client
                .prepare_outbound_request(request_with("deepseek-v4", None, None, None), true)
                .expect("anthropic request prepares"),
        )
        .await
        .expect("stream opens");
    tokio::time::timeout(std::time::Duration::from_secs(5), stream.collect())
        .await
        .expect("stream ends")
}

#[tokio::test]
async fn anthropic_stream_preserves_the_rejection_after_partial_text() {
    use crate::llm_client::RequestTransmission;
    use crate::llm_error_envelope::ProviderFailureCause;

    let delta = serde_json::json!({
        "type":"content_block_delta", "index":0, "delta":{"type":"text_delta","text":"partial"}
    });
    let stop = serde_json::json!({"type":"message_stop"});
    for (label, code) in [
        ("rate_limit_error", "llm_rate_limited"),
        ("billing_hard_limit_reached", "llm_quota_exhausted"),
        ("billing_error", "llm_billing_error"),
        ("invalid_api_key", "llm_auth_error"),
        ("unknown", "internal"),
    ] {
        let event = serde_json::json!({
            "type": "error", "error": {"type": label, "message": "Fixture refusal"}
        });
        let data = format!("data: {delta}\n\ndata: {event}\n\ndata: {stop}\n\n");
        let events = collect_anthropic_stream(&data).await;
        let [Ok(StreamEvent::ContentBlockDelta { .. }), Err(error)] = events.as_slice() else {
            panic!("expected the partial delta followed by a terminal error: {events:?}");
        };
        assert_eq!(
            error.to_string(),
            format!("Anthropic stream error ({label}): Fixture refusal")
        );
        let cause = ProviderFailureCause::from_llm_error(error, Some("stream"));
        assert_eq!(cause.code, code);
        assert_eq!(cause.phase.as_deref(), Some("stream"));
        assert_eq!(
            cause.transmission,
            Some(RequestTransmission::OutcomeUnknown)
        );
        assert_eq!(cause.http_status, None);
    }
}

#[tokio::test]
async fn anthropic_stream_joins_multiline_data_fields_into_one_event() {
    use codewhale_models::Delta;
    // One JSON payload split across two `data:` fields of a single event.
    let events = collect_anthropic_stream(concat!(
        "event: content_block_delta\n",
        "data: {\"type\":\"content_block_delta\",\"index\":0,\n",
        "data: \"delta\":{\"type\":\"text_delta\",\"text\":\"joined\"}}\n\n",
        "data: {\"type\":\"message_stop\"}\n\n",
    ))
    .await;
    assert!(
        events.iter().any(|event| matches!(
            event,
            Ok(StreamEvent::ContentBlockDelta {
                delta: Delta::TextDelta { text },
                ..
            }) if text == "joined"
        )),
        "the split event was lost: {events:?}"
    );
    assert!(matches!(events.last(), Some(Ok(StreamEvent::MessageStop))));
}

#[tokio::test]
async fn anthropic_stream_eof_without_message_stop_is_an_error() {
    let events = collect_anthropic_stream(
        "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"partial\"}}\n\n",
    )
    .await;
    let last = events.last().expect("the delta and a terminal item");
    assert!(
        last.as_ref()
            .is_err_and(|error| error.to_string().contains("closed before message_stop")),
        "a truncated stream must not end quietly: {events:?}"
    );
}
