//! HTTP-surface coverage for session roles: `POST /v1/threads` carries a role
//! into the thread record, an unknown role refuses creation, and the role
//! discovery API lists and resolves what a workspace and the personal
//! folders offer.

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
    write_resumable_session_fixture(&sessions_dir, "sess_without_role")?;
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

    // The detail read reports the saved role for a session that has one and
    // omits the field for a session without one (the older documents included).
    let with_role: Value = client
        .get(format!("http://{addr}/v1/sessions/sess_with_role"))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(with_role["session_role"]["id"], "reviewer");
    assert_eq!(with_role["session_role"]["text"], "Read diffs only.");
    let without_role: Value = client
        .get(format!("http://{addr}/v1/sessions/sess_without_role"))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert!(
        without_role.get("session_role").is_none(),
        "a session without a role must omit the field: {without_role}"
    );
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

#[tokio::test]
async fn roles_api_lists_and_resolves_workspace_and_personal_roles() -> Result<()> {
    let _env = lock_test_env();
    let dir = tempfile::tempdir()?;
    let _home = EnvVarGuard::set("CODEWHALE_HOME", dir.path());
    let workspace = dir.path().join("workspace");
    let roles = workspace.join(".codewhale/roles");
    fs::create_dir_all(&roles)?;
    fs::write(
        roles.join("reviewer.md"),
        "# Code Reviewer\nRead diffs only.\n",
    )?;
    let personal = dir.path().join("roles");
    fs::create_dir_all(&personal)?;
    fs::write(personal.join("planner.md"), "# Planner\nPlan the work.\n")?;

    let Some((addr, _threads, handle)) = spawn_test_server_with_root_token_mobile_workspace(
        dir.path().join("server"),
        dir.path().join("sessions"),
        None,
        false,
        workspace,
    )
    .await?
    else {
        return Ok(());
    };
    let client = codewhale_release::tls::reqwest_client();
    let base = format!("http://{addr}");

    let listed: Value = client
        .get(format!("{base}/v1/roles"))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let roles = listed["roles"].as_array().context("roles array")?;
    let reviewer = roles
        .iter()
        .find(|role| role["id"] == "reviewer")
        .context("workspace role missing")?;
    assert_eq!(reviewer["display_name"], "Code Reviewer");
    assert_eq!(reviewer["scope"], "workspace");
    assert_eq!(reviewer["kind"], "role");
    assert_eq!(reviewer["text"], "# Code Reviewer\nRead diffs only.");
    let planner = roles
        .iter()
        .find(|role| role["id"] == "planner")
        .context("personal role missing")?;
    assert_eq!(planner["scope"], "personal");
    assert_eq!(listed["warnings"], json!([]));

    let detail: Value = client
        .get(format!("{base}/v1/roles/reviewer"))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(detail["id"], "reviewer");
    assert_eq!(detail["text"], "# Code Reviewer\nRead diffs only.");
    assert_eq!(detail["scope"], "workspace");

    let missing = client
        .get(format!("{base}/v1/roles/missing"))
        .send()
        .await?;
    assert_eq!(missing.status(), reqwest::StatusCode::NOT_FOUND);

    let info: Value = client
        .get(format!("{base}/v1/runtime/info"))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(info["capabilities"]["session_roles"], true);

    handle.abort();
    Ok(())
}

#[tokio::test]
async fn roles_api_creates_replaces_and_deletes_role_files() -> Result<()> {
    let _env = lock_test_env();
    let dir = tempfile::tempdir()?;
    let _home = EnvVarGuard::set("CODEWHALE_HOME", dir.path());
    let workspace = dir.path().join("workspace");
    let Some((addr, _threads, handle)) = spawn_test_server_with_root_token_mobile_workspace(
        dir.path().join("server"),
        dir.path().join("sessions"),
        None,
        false,
        workspace.clone(),
    )
    .await?
    else {
        return Ok(());
    };
    let client = codewhale_release::tls::reqwest_client();
    let base = format!("http://{addr}");

    // PUT creates a workspace role file (scope defaults to workspace).
    let created: Value = client
        .put(format!("{base}/v1/roles/reviewer"))
        .json(&json!({"text": "# Code Reviewer\nRead diffs only."}))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(created["id"], "reviewer");
    assert_eq!(created["display_name"], "Code Reviewer");
    assert_eq!(created["scope"], "workspace");
    assert_eq!(created["kind"], "role");
    assert_eq!(
        fs::read_to_string(workspace.join(".codewhale/roles/reviewer.md"))?,
        "# Code Reviewer\nRead diffs only.\n"
    );

    // PUT replaces it; the listing sees the updated display name.
    let replaced: Value = client
        .put(format!("{base}/v1/roles/reviewer"))
        .json(&json!({"text": "# Updated\nNew text.", "scope": "workspace"}))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(replaced["display_name"], "Updated");
    let listed: Value = client
        .get(format!("{base}/v1/roles"))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let row = listed["roles"]
        .as_array()
        .context("roles array")?
        .iter()
        .find(|role| role["id"] == "reviewer")
        .context("saved role missing from listing")?;
    assert_eq!(row["display_name"], "Updated");

    // A personal role goes under $CODEWHALE_HOME/roles.
    let personal: Value = client
        .put(format!("{base}/v1/roles/planner"))
        .json(&json!({"text": "# Planner\nPlan the work.", "scope": "personal"}))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(personal["scope"], "personal");
    assert!(dir.path().join("roles/planner.md").is_file());

    // Invalid ids and text are refused without writing anything.
    let bad_id = client
        .put(format!("{base}/v1/roles/bad%20id"))
        .json(&json!({"text": "Text."}))
        .send()
        .await?;
    assert_eq!(bad_id.status(), reqwest::StatusCode::BAD_REQUEST);
    let empty = client
        .put(format!("{base}/v1/roles/empty"))
        .json(&json!({"text": "   "}))
        .send()
        .await?;
    assert_eq!(empty.status(), reqwest::StatusCode::BAD_REQUEST);
    let oversized = client
        .put(format!("{base}/v1/roles/big"))
        .json(&json!({"text": "x".repeat(4097)}))
        .send()
        .await?;
    assert_eq!(oversized.status(), reqwest::StatusCode::BAD_REQUEST);
    assert!(!workspace.join(".codewhale/roles/empty.md").exists());

    // DELETE removes the file; a second DELETE is 404.
    let deleted = client
        .delete(format!("{base}/v1/roles/reviewer"))
        .send()
        .await?;
    assert_eq!(deleted.status(), reqwest::StatusCode::NO_CONTENT);
    assert!(!workspace.join(".codewhale/roles/reviewer.md").exists());
    let again = client
        .delete(format!("{base}/v1/roles/reviewer"))
        .send()
        .await?;
    assert_eq!(again.status(), reqwest::StatusCode::NOT_FOUND);

    let deleted_personal = client
        .delete(format!("{base}/v1/roles/planner?scope=personal"))
        .send()
        .await?;
    assert_eq!(deleted_personal.status(), reqwest::StatusCode::NO_CONTENT);
    assert!(!dir.path().join("roles/planner.md").exists());

    handle.abort();
    Ok(())
}
