use super::*;

async fn collect_anthropic_stream(body: &'static str) -> Vec<Result<StreamEvent>> {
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
