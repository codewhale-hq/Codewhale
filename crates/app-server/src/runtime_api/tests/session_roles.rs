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

#[tokio::test]
async fn a_role_survives_resume_export_and_fork() -> Result<()> {
    let _env = lock_test_env();
    let dir = tempfile::tempdir()?;
    let _home = EnvVarGuard::set("CODEWHALE_HOME", dir.path());
    let sessions_dir = dir.path().join("sessions");
    fs::create_dir_all(&sessions_dir)?;
    write_resumable_session_fixture(&sessions_dir, "sess_with_role")?;
    let role = codewhale_engine::session_roles::from_inline("reviewer", "Read diffs only.")?;
    let path = sessions_dir.join("sess_with_role.json");
    let mut saved: Value = serde_json::from_slice(&fs::read(&path)?)?;
    saved["session_role"] = serde_json::to_value(&role)?;
    fs::write(&path, serde_json::to_vec(&saved)?)?;

    let Some((addr, threads, handle)) =
        spawn_test_server_with_root(dir.path().join("server"), sessions_dir.clone()).await?
    else {
        return Ok(());
    };
    let client = codewhale_release::tls::reqwest_client();
    let post = |path: String, body: Value| {
        let request = client.post(format!("http://{addr}{path}")).json(&body);
        async move {
            anyhow::Ok(
                request
                    .send()
                    .await?
                    .error_for_status()?
                    .json::<Value>()
                    .await?,
            )
        }
    };
    let text = |value: &Value| value["text"].as_str().map(str::to_string);
    let on_disk = |id: &str| -> Result<Value> {
        let raw = fs::read(sessions_dir.join(format!("{id}.json")))?;
        Ok(serde_json::from_slice::<Value>(&raw)?["session_role"].clone())
    };

    let resumed = post(
        "/v1/sessions/sess_with_role/resume-thread".into(),
        json!({}),
    )
    .await?;
    let thread_id = resumed["thread_id"].as_str().context("thread id")?;
    let thread = threads.get_thread(thread_id).await?;
    assert_eq!(thread.session_role.as_ref(), Some(&role));

    let exported = post("/v1/sessions".into(), json!({ "thread_id": thread_id })).await?;
    let exported_id = exported["session_id"].as_str().context("session id")?;
    assert_ne!(exported_id, "sess_with_role");
    assert_eq!(
        text(&on_disk(exported_id)?).as_deref(),
        Some("Read diffs only.")
    );

    let forked = post(format!("/v1/threads/{thread_id}/fork"), json!({})).await?;
    assert_eq!(
        text(&forked["session_role"]).as_deref(),
        Some("Read diffs only.")
    );
    let fork_session = forked["session_id"].as_str().context("fork session id")?;
    assert_eq!(
        text(&on_disk(fork_session)?).as_deref(),
        Some("Read diffs only.")
    );

    handle.abort();
    Ok(())
}
