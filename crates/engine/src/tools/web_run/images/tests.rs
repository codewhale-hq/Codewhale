use super::*;
use wiremock::matchers::{body_json, header, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn query(q: &str) -> Query {
    Query::parse(
        &json!({"q":q}),
        Provider::DuckDuckGo,
        ResponseLength::Medium,
    )
    .unwrap()
}

fn transport<'a>(
    ctx: &'a ToolContext,
    url: &'a str,
    provider: Provider,
) -> transport::Transport<'a> {
    transport::Transport {
        context: ctx,
        provider,
        client: codewhale_release::tls::reqwest_client_builder()
            .no_proxy()
            .build()
            .unwrap(),
        endpoint: Some(url),
    }
}

fn paid_context() -> ToolContext {
    let mut ctx = ToolContext::new(".");
    ctx.search_provider = SearchProvider::DeepSeek;
    ctx.search_api_key = Some("test-image-key".into());
    ctx.image_search_provider = Some("deepseek_search".into());
    ctx
}

#[test]
fn image_provider_is_independent_and_filters_are_checked_before_dispatch() {
    let mut ctx = paid_context();
    ctx.image_search_provider = None;
    assert_eq!(
        Provider::selected(ctx.image_search_provider.as_deref()).unwrap(),
        Provider::DuckDuckGo
    );
    ctx.search_provider = SearchProvider::Tavily;
    ctx.image_search_provider = Some("deepseek_search".into());
    assert_eq!(
        Provider::selected(ctx.image_search_provider.as_deref()).unwrap(),
        Provider::DeepSeek
    );
    for input in [
        json!({"q":"bird","recency":1}),
        json!({"q":"bird","image":"file.png"}),
        json!({"q":"bird","locale":"unknown"}),
        json!({"q":"bird","domains":[null]}),
    ] {
        assert!(Query::parse(&input, Provider::DuckDuckGo, ResponseLength::Short).is_err());
    }
    let jp = Query::parse(
        &json!({"q":"bird","locale":"ja-JP"}),
        Provider::DuckDuckGo,
        ResponseLength::Short,
    )
    .unwrap();
    assert_eq!(jp.market.as_deref(), Some("jp-jp"));
    assert_eq!(query("bird").market, None);
    assert!(!Failure::http(401, None).retryable);
    assert!(Failure::http(402, None).reason.contains("balance"));
}

#[tokio::test]
async fn scoped_query_filters_unverified_and_duplicate_sources_before_truncation() {
    let server = MockServer::start().await;
    let url = server.uri();
    let ctx = ToolContext::new(".").with_state_namespace("image-filter");
    Mock::given(path("/"))
        .respond_with(ResponseTemplate::new(200).set_body_string("vqd='seed'"))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(path("/i.js"))
        .and(query_param("l", "jp-jp"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"results":[
            {"image":"https://example.org/unknown"},
            {"image":"https://example.org/outside","url":"https://wrong.example/item"},
            {"image":"https://images.example/asset","url":"https://shop.example.org/a"},
            {"image":"https://images.example/asset","url":"https://shop.example.org/b"}
        ]})))
        .expect(1)
        .mount(&server)
        .await;
    let q = Query::parse(
        &json!({"q":"bird","locale":"ja-JP","domains":["example.org"],"max_results":1}),
        Provider::DuckDuckGo,
        ResponseLength::Medium,
    )
    .unwrap();
    let result = run_batch(vec![q], &transport(&ctx, &url, Provider::DuckDuckGo)).await;
    assert_eq!(result[0].count, 1, "{result:?}");
    let entry = &result[0].results[0];
    assert_eq!(entry.url.as_deref(), Some("https://shop.example.org/a"));
    assert_eq!(
        citations::resolve("image-filter", &entry.ref_id)
            .unwrap()
            .url,
        "https://shop.example.org/a"
    );
}

#[tokio::test]
async fn successful_queries_survive_a_refused_batch_and_only_outstanding_items_move() {
    let server = MockServer::start().await;
    let url = server.uri();
    let ctx = ToolContext::new(".").with_state_namespace("image-refused");
    let ddg = transport(&ctx, &url, Provider::DuckDuckGo);
    Mock::given(method("GET"))
        .and(path("/"))
        .respond_with(ResponseTemplate::new(200).set_body_string("vqd='seed'"))
        .expect(3)
        .mount(&server)
        .await;
    let images:Vec<_>=(0..8).map(|index|json!({"url":format!("https://shop.example/{index}"),"image":format!("https://images.example/{index}")})).collect();
    Mock::given(path("/i.js"))
        .and(query_param("q", "first"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"results":images})))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(path("/i.js"))
        .and(query_param("q", "second"))
        .respond_with(ResponseTemplate::new(403))
        .expect(2)
        .mount(&server)
        .await;
    let labels = ["first", "second", "third", "fourth", "fifth"];
    let batch = run_batch(labels.iter().map(|q| query(q)).collect(), &ddg).await;
    assert_eq!(batch[0].count, 8, "{batch:?}");
    assert_eq!(batch[1].attempts, 1);
    assert_eq!(batch[1].failure.as_ref().unwrap().http_status, Some(403));
    assert!(
        batch[2..]
            .iter()
            .all(|r| r.status == "unsent" && r.attempts == 0)
    );
    let receipt = recovery(&batch).unwrap();
    assert_eq!(receipt["outstanding_indices"], json!([1, 2, 3, 4]));
    let retry = run_batch(vec![query("second")], &ddg).await;
    assert_eq!(retry[0].status, "failed");
    assert_eq!(retry[0].attempts, 1);
    let paid = paid_context();
    for label in &labels[1..] {
        Mock::given(method("POST")).and(header("Authorization","Bearer test-image-key"))
            .and(body_json(json!({"type":"text_to_image","query":label,"count":8})))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"results":[{"url":"https://shop.example/a","title":"caption","image":{"url":null,"thumbnail_url":null,"alt":"blue"}}]}))).expect(1).mount(&server).await;
    }
    let missed = receipt["outstanding_indices"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| query(labels[i.as_u64().unwrap() as usize]))
        .collect();
    let after = run_batch(missed, &transport(&paid, &url, Provider::DeepSeek)).await;
    assert!(recovery(&after).is_none(), "{after:?}");
    let first = &after[0].results[0];
    assert_eq!(first.original_url, None);
    assert_eq!(first.thumbnail, None);
    assert_eq!(first.alt.as_deref(), Some("blue"));
    assert_eq!(first.ref_id, after[3].results[0].ref_id);
    assert_eq!(first.preview_lifetime_days, Some(7));
    let result = super::super::WebRunOutput {
        image_query: Some(batch),
        ..Default::default()
    }
    .into_result(&ctx)
    .unwrap();
    assert!(!result.success);
    assert_eq!(result.metadata.unwrap()["image_search_failure"], receipt);
    let expanded: Value = serde_json::from_str(&result.content).unwrap();
    assert_eq!(expanded["image_recovery"], receipt);
    assert_eq!(
        expanded["image_query"][0]["results"][0]["url"],
        "https://shop.example/0"
    );
}

#[tokio::test]
async fn image_retries_respect_retry_after_turn_budget_cancellation_and_network_policy() {
    use codewhale_net::network_policy::{Decision, NetworkPolicy, NetworkPolicyDecider};
    let server = MockServer::start().await;
    let url = server.uri();
    let paid = paid_context();
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(429).insert_header("Retry-After", "120"))
        .expect(2)
        .mount(&server)
        .await;
    let route = transport(&paid, &url, Provider::DeepSeek);
    let (a, b) = tokio::join!(
        run_batch(vec![query("one")], &route),
        run_batch(vec![query("two")], &route)
    );
    for output in [a, b] {
        assert_eq!(output[0].attempts, 1);
        assert_eq!(
            output[0].failure.as_ref().unwrap().retry_after_seconds,
            Some(120)
        );
    }
    let token = tokio_util::sync::CancellationToken::new();
    token.cancel();
    let cancelled = paid.clone().with_cancel_token(token);
    let results = run_batch(
        vec![query("no")],
        &transport(&cancelled, &url, Provider::DeepSeek),
    )
    .await;
    assert_eq!(results[0].attempts, 0);
    let denied = paid.with_network_policy(NetworkPolicyDecider::new(
        NetworkPolicy {
            default: Decision::Deny.into(),
            allow: vec![],
            deny: vec![],
            proxy: vec![],
            proxy_fake_ip_cidrs: vec![],
            audit: false,
        },
        None,
    ));
    assert!(matches!(
        run(&[json!({"q":"no"})], ResponseLength::Short, &denied).await,
        Err(ToolError::PermissionDenied { .. })
    ));
}

#[test]
fn expired_temporary_image_keeps_the_page_citation_and_original() {
    let ctx = paid_context().with_state_namespace("temporary-image");
    let parsed: transport::DeepSeekResult = serde_json::from_value(json!({
        "url": "https://shop.example/a", "title":"blue",
        "image":{"url":"https://cdn.example/tmp","thumbnail_url":"https://cdn.example/thumbnail","originurl":"https://shop.example/original"}
    })).unwrap();
    let entries = select_entries(vec![parsed.into()], &query("blue"), &ctx);
    let entry = &entries[0];
    let unavailable = super::super::source_failure(
        "temporary-image",
        entry.image.as_deref().unwrap(),
        ToolError::execution_failed("Web request to https://cdn.example/tmp failed: HTTP 410"),
    )
    .unwrap();
    assert_eq!(unavailable.status, super::super::SourceStatus::Unavailable);
    assert_eq!(
        entry.original_url.as_deref(),
        Some("https://shop.example/original")
    );
    assert_eq!(
        entry.thumbnail.as_deref(),
        Some("https://cdn.example/thumbnail")
    );
    assert_eq!(
        citations::resolve("temporary-image", &entry.ref_id)
            .unwrap()
            .url,
        "https://shop.example/a"
    );
}

#[tokio::test]
async fn transient_failures_retry_once_and_stop_the_batch() {
    let server = MockServer::start().await;
    let url = server.uri();
    let paid = paid_context();
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(503).insert_header("Retry-After", "0"))
        .expect(2)
        .mount(&server)
        .await;
    let batch = run_batch(
        vec![query("blue"), query("green")],
        &transport(&paid, &url, Provider::DeepSeek),
    )
    .await;
    assert_eq!(batch[0].attempts, 2);
    assert_eq!(batch[0].status, "failed");
    assert_eq!(batch[1].status, "unsent");
}

#[tokio::test]
async fn deepseek_credential_balance_and_malformed_replies_are_sent_once() {
    let paid = paid_context();
    for (response, status, reason) in [
        (ResponseTemplate::new(401), Some(401), "credentials"),
        (ResponseTemplate::new(402), Some(402), "balance"),
        (
            ResponseTemplate::new(200).set_body_string("test-image-key"),
            None,
            "invalid image search data",
        ),
    ] {
        let server = MockServer::start().await;
        let url = server.uri();
        Mock::given(method("POST"))
            .respond_with(response)
            .expect(1)
            .mount(&server)
            .await;
        let batch = run_batch(
            vec![query("blue"), query("green")],
            &transport(&paid, &url, Provider::DeepSeek),
        )
        .await;
        let failure = batch[0].failure.as_ref().unwrap();
        assert_eq!(failure.http_status, status);
        assert!(!failure.retryable);
        assert!(failure.reason.contains(reason), "{}", failure.reason);
        assert!(!failure.reason.contains("test-image-key"));
        assert_eq!((batch[0].attempts, batch[1].attempts), (1, 0));
        assert_eq!(batch[1].status, "unsent");
    }
}
