//! HTTP-surface coverage for session roles: `POST /v1/threads` carries a role
//! into the thread record, and an unknown role refuses creation.

use super::*;

#[tokio::test]
async fn threads_accept_inline_roles_and_refuse_unknown_ids() -> Result<()> {
    let Some((addr, _threads, handle)) = spawn_test_server().await? else {
        return Ok(());
    };
    let client = codewhale_release::tls::reqwest_client();
    let base = format!("http://{addr}");

    let created: Value = client
        .post(format!("{base}/v1/threads"))
        .json(&json!({"role_text": "You are the reviewer.", "prompt": "review this"}))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(created["session_role"]["id"], "session-role");
    assert_eq!(created["session_role"]["text"], "You are the reviewer.");

    let unknown = client
        .post(format!("{base}/v1/threads"))
        .json(&json!({"role": "definitely-missing", "prompt": "hi"}))
        .send()
        .await?;
    assert_eq!(unknown.status(), reqwest::StatusCode::BAD_REQUEST);

    handle.abort();
    Ok(())
}
