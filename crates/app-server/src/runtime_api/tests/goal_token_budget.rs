use super::*;

#[tokio::test]
async fn goal_token_budget_outside_the_supported_range_is_refused() -> Result<()> {
    let Some((addr, runtime_threads, handle)) = spawn_test_server().await? else {
        return Ok(());
    };
    let client = codewhale_release::tls::reqwest_client();
    let thread: serde_json::Value = client
        .post(format!("http://{addr}/v1/threads"))
        .json(&json!({}))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let thread_id = thread["id"].as_str().context("thread id")?.to_string();
    let put = |budget: serde_json::Value| {
        client
            .put(format!("http://{addr}/v1/threads/{thread_id}/goal"))
            .json(&json!({"objective": "write tests", "token_budget": budget}))
            .send()
    };

    for budget in [-1, i64::from(u32::MAX) + 1] {
        let refused = put(json!(budget)).await?;
        assert_eq!(refused.status(), StatusCode::BAD_REQUEST, "{budget}");
        assert!(refused.text().await?.contains("token_budget"), "{budget}");
        assert!(runtime_threads.get_goal(&thread_id).await?.is_none());
    }

    for budget in [json!(0), json!(u32::MAX), serde_json::Value::Null] {
        let saved: serde_json::Value = put(budget.clone())
            .await?
            .error_for_status()?
            .json()
            .await?;
        assert_eq!(saved["token_budget"], budget);
    }

    handle.abort();
    Ok(())
}
