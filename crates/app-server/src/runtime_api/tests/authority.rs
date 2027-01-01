use super::*;
use axum::http::header;
use codewhale_engine::automation_manager::SharedAutomationManager;
use codewhale_engine::task_manager::{
    ExecutionTask, TaskExecutionEvent, TaskExecutionResult, TaskExecutor, TaskStatus,
    TaskTerminalReason,
};

const OWNER: &str = "owner-token";

struct HeldExecutor;

#[async_trait::async_trait]
impl TaskExecutor for HeldExecutor {
    async fn execute(
        &self,
        _task: ExecutionTask,
        _events: mpsc::Sender<TaskExecutionEvent>,
        cancel: tokio_util::sync::CancellationToken,
    ) -> TaskExecutionResult {
        cancel.cancelled().await;
        TaskExecutionResult {
            status: TaskStatus::Canceled,
            result_text: None,
            error: None,
            terminal_reason: TaskTerminalReason::Canceled,
        }
    }
}

struct Rig {
    threads: SharedRuntimeThreadManager,
    origin: String,
    client: reqwest::Client,
    automations: SharedAutomationManager,
    callers: Vec<(&'static str, Vec<(&'static str, String)>)>,
    host: Vec<(&'static str, String)>,
    server: tokio::task::JoinHandle<()>,
    _root: tempfile::TempDir,
}

impl Drop for Rig {
    fn drop(&mut self) {
        self.server.abort();
    }
}

impl Rig {
    async fn new(token: Option<&str>) -> Result<Option<Self>> {
        Self::with_executor(token, None).await
    }

    async fn with_executor(
        token: Option<&str>,
        task_executor: Option<Arc<dyn TaskExecutor>>,
    ) -> Result<Option<Self>> {
        Self::with_config(token, task_executor, None).await
    }

    async fn with_config(
        token: Option<&str>,
        task_executor: Option<Arc<dyn TaskExecutor>>,
        config: Option<Config>,
    ) -> Result<Option<Self>> {
        let root = tempfile::tempdir()?;
        let (automation_tx, automation_rx) = oneshot::channel();
        let (web, web_nonce) = web::RuntimeWebState::new();
        let (web_cookie, web_proof) = web
            .consume(&web_nonce, "127.0.0.1".parse()?)
            .map_err(|error| anyhow::anyhow!("web session: {error:?}"))?;
        let (mobile, _nonce) = mobile::RuntimeMobileState::new();
        let phone = mobile.issue_session();
        let Some((addr, threads, server)) =
            spawn_test_server_with_root_token_mobile_workspace_and_overrides(
                root.path().to_path_buf(),
                root.path().join("sessions"),
                token.map(str::to_string),
                true,
                root.path().join("workspace"),
                TestServerOverrides {
                    automation_handles: Some(automation_tx),
                    web: Some(web),
                    mobile: Some(mobile),
                    task_executor,
                    config,
                    ..Default::default()
                },
            )
            .await?
        else {
            return Ok(None);
        };
        let (automations, _tasks) = automation_rx.await?;
        let origin = format!("http://{addr}");
        let client = codewhale_release::tls::reqwest_client();
        let page = |cookie: String, proof_header, proof: String| {
            vec![
                ("cookie", cookie),
                (proof_header, proof),
                ("origin", origin.clone()),
                ("sec-fetch-site", "same-origin".to_string()),
            ]
        };
        let mut callers = vec![(
            "web",
            page(
                format!("{}={web_cookie}", web::WEB_SESSION_COOKIE_NAME),
                web::WEB_REQUEST_HEADER,
                web_proof,
            ),
        )];
        match token {
            Some(token) => {
                callers.push((
                    "mobile",
                    page(
                        format!(
                            "{}={}",
                            mobile::MOBILE_SESSION_COOKIE_NAME,
                            phone.session_cookie
                        ),
                        mobile::MOBILE_REQUEST_HEADER,
                        phone.request_proof.clone(),
                    ),
                ));
                let minted: Value = client
                    .post(format!("{origin}/v1/auth/client-tokens"))
                    .bearer_auth(token)
                    .json(&json!({"device_id": "device", "intent": "drive"}))
                    .send()
                    .await?
                    .error_for_status()?
                    .json()
                    .await?;
                let bearer = format!("Bearer {}", minted["token"].as_str().context("token")?);
                callers.push(("device", vec![("authorization", bearer)]));
            }
            None => callers.push(("unauthenticated", Vec::new())),
        }
        Ok(Some(Self {
            threads,
            origin,
            client,
            automations,
            callers,
            host: token
                .map(|token| ("authorization", format!("Bearer {token}")))
                .into_iter()
                .collect(),
            server,
            _root: root,
        }))
    }

    async fn call(
        &self,
        headers: &[(&'static str, String)],
        method: &str,
        path: &str,
        body: Value,
    ) -> Result<(StatusCode, Value)> {
        let mut request = self
            .client
            .request(method.parse()?, format!("{}{path}", self.origin))
            .json(&body);
        for (name, value) in headers {
            request = request.header(*name, value);
        }
        let response = request.send().await?;
        let status = response.status();
        Ok((status, response.json().await.unwrap_or(Value::Null)))
    }

    async fn refused(
        &self,
        label: &str,
        headers: &[(&'static str, String)],
        method: &str,
        path: &str,
        body: Value,
    ) -> Result<String> {
        let (status, answer) = self.call(headers, method, path, body.clone()).await?;
        assert_eq!(
            status,
            StatusCode::FORBIDDEN,
            "{label} {method} {path} {body}"
        );
        assert_eq!(answer["error"]["code"], "owner_required", "{label} {path}");
        Ok(answer["error"]["message"]
            .as_str()
            .context("message")?
            .to_string())
    }

    async fn refused_for_destination(
        &self,
        label: &str,
        headers: &[(&'static str, String)],
        method: &str,
        path: &str,
        body: Value,
    ) -> Result<()> {
        let message = self.refused(label, headers, method, path, body).await?;
        assert!(message.contains("destination_thread_id"), "{message}");
        Ok(())
    }

    async fn thread(&self, settings: Value) -> Result<String> {
        if settings["trust_mode"] == true {
            let mut request: CreateThreadRequest = serde_json::from_value(settings)?;
            request.workspace = Some(self._root.path().join("workspace"));
            return Ok(self.threads.create_thread(request).await?.id);
        }
        let (status, thread) = self
            .call(&self.host, "POST", "/v1/threads", settings.clone())
            .await?;
        assert_eq!(status, StatusCode::CREATED, "{settings}: {thread}");
        for (name, value) in settings.as_object().context("settings")? {
            assert_eq!(&thread[name], value, "{name}");
        }
        Ok(thread["id"].as_str().context("thread id")?.to_string())
    }

    async fn saved_to(&self, destination: &str) -> Result<String> {
        let record = self
            .automations
            .lock()
            .await
            .create_automation(serde_json::from_value(automation(
                json!({"destination_thread_id": destination}),
            ))?)?;
        Ok(format!("/v1/automations/{}", record.id))
    }

    async fn saved(&self, elevated: bool) -> Result<String> {
        let record = self
            .automations
            .lock()
            .await
            .create_automation(serde_json::from_value(json!({
                "name": "saved",
                "prompt": "summarize",
                "rrule": "FREQ=HOURLY;INTERVAL=1",
                "auto_approve": elevated,
                "trust_mode": elevated,
                "allow_shell": elevated,
            }))?)?;
        Ok(record.id)
    }
}

fn automation(extra: Value) -> Value {
    let mut body = json!({
        "name": "scheduled",
        "prompt": "summarize",
        "rrule": "FREQ=HOURLY;INTERVAL=1",
        "status": "paused"
    });
    body.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    body
}

#[tokio::test]
async fn only_the_runtime_token_starts_elevated_tasks() -> Result<()> {
    for token in [Some(OWNER), None] {
        let Some(rig) = Rig::new(token).await? else {
            return Ok(());
        };
        let elevations = [
            json!({"auto_approve": true}),
            json!({"trust_mode": true}),
            json!({"allow_shell": true}),
            json!({"permission_posture": "full-access"}),
            json!({"permission_posture": "full_access", "auto_approve": false}),
            json!({"permission_posture": "auto_review"}),
            json!({"mode": "yolo"}),
            json!({"mode": " Bypass "}),
        ];
        for (label, headers) in &rig.callers {
            for elevation in &elevations {
                let mut body = elevation.clone();
                body["prompt"] = json!("hello");
                rig.refused(label, headers, "POST", "/v1/tasks", body)
                    .await?;
            }
            for ordinary in [
                json!({"prompt": "hello"}),
                json!({"prompt": "hello", "permission_posture": "ask", "allow_shell": false,
                       "trust_mode": false, "auto_approve": false}),
                json!({"prompt": "hello", "permission_posture": "accept-edits"}),
                json!({"prompt": "hello", "permission_posture": "ask", "mode": "yolo"}),
            ] {
                let (status, task) = rig
                    .call(headers, "POST", "/v1/tasks", ordinary.clone())
                    .await?;
                assert_eq!(status, StatusCode::CREATED, "{label} {ordinary}: {task}");
                assert_eq!(task["auto_approve"], false);
                assert_eq!(task["allow_shell"], false);
                assert_eq!(task["trust_mode"], false);
            }
        }
        if token.is_some() {
            let owner = [("authorization", format!("Bearer {OWNER}"))];
            let (status, task) = rig
                .call(
                    &owner,
                    "POST",
                    "/v1/tasks",
                    json!({"prompt": "hello", "auto_approve": true, "trust_mode": true,
                           "allow_shell": true, "permission_posture": "full_access"}),
                )
                .await?;
            assert_eq!(status, StatusCode::CREATED);
            assert_eq!(task["permission_posture"], "full_access");
            assert_eq!(task["allow_shell"], true);
        }
    }
    Ok(())
}

#[tokio::test]
async fn only_the_runtime_token_saves_or_moves_elevated_automations() -> Result<()> {
    for token in [Some(OWNER), None] {
        let Some(rig) = Rig::new(token).await? else {
            return Ok(());
        };
        let elevated = rig.saved(true).await?;
        for (label, headers) in &rig.callers {
            for flag in ["auto_approve", "trust_mode", "allow_shell"] {
                let body = automation(json!({flag: true}));
                rig.refused(label, headers, "POST", "/v1/automations", body)
                    .await?;
            }
            let (status, own) = rig
                .call(headers, "POST", "/v1/automations", automation(json!({})))
                .await?;
            assert_eq!(status, StatusCode::CREATED, "{label}");
            let own = format!("/v1/automations/{}", own["id"].as_str().context("id")?);
            for flag in ["auto_approve", "trust_mode", "allow_shell"] {
                rig.refused(label, headers, "PATCH", &own, json!({flag: true}))
                    .await?;
            }
            let (status, _) = rig
                .call(headers, "PATCH", &own, json!({"prompt": "count files"}))
                .await?;
            assert_eq!(status, StatusCode::OK, "{label}");
            let (status, _) = rig
                .call(headers, "POST", &format!("{own}/run"), json!({}))
                .await?;
            assert_eq!(status, StatusCode::OK, "{label}");

            let saved = format!("/v1/automations/{elevated}");
            for (method, path, body) in [
                ("PATCH", saved.clone(), json!({"prompt": "replaced"})),
                ("PATCH", saved.clone(), json!({"auto_approve": false})),
                ("POST", format!("{saved}/run"), json!({})),
                ("POST", format!("{saved}/resume"), json!({})),
                ("POST", format!("{saved}/adopt"), json!({})),
                ("POST", format!("{saved}/missed/run"), json!({})),
                (
                    "PUT",
                    format!("{saved}/missed/policy"),
                    json!({"policy": "run_once"}),
                ),
            ] {
                rig.refused(label, headers, method, &path, body).await?;
            }
            let stored = rig.automations.lock().await.get_automation(&elevated)?;
            assert_eq!(stored.prompt, "summarize");

            let (status, _) = rig
                .call(headers, "POST", &format!("{saved}/pause"), json!({}))
                .await?;
            assert_eq!(status, StatusCode::OK, "{label} may stop it");

            let lowered = format!("/v1/automations/{}", rig.saved(true).await?);
            let (status, record) = rig
                .call(
                    headers,
                    "PATCH",
                    &lowered,
                    json!({"auto_approve": false, "trust_mode": false, "allow_shell": false}),
                )
                .await?;
            assert_eq!(status, StatusCode::OK, "{label} may lower it: {record}");
            let (status, _) = rig.call(headers, "DELETE", &lowered, json!({})).await?;
            assert_eq!(status, StatusCode::OK, "{label} may delete it");
        }
    }
    Ok(())
}

fn ordinary_thread() -> Value {
    json!({"permission_posture": "accept_edits", "trust_mode": false, "allow_shell": true})
}

fn full_access_thread() -> Value {
    json!({"permission_posture": "full_access", "trust_mode": false, "allow_shell": true})
}

fn reminder(thread: &str) -> Value {
    json!({"message": "check the build", "delay_minutes": 600, "thread_id": thread})
}

#[tokio::test]
async fn sessions_cannot_send_new_work_to_a_thread_with_more_access() -> Result<()> {
    for token in [Some(OWNER), None] {
        let Some(rig) = Rig::new(token).await? else {
            return Ok(());
        };
        let ordinary = rig.thread(ordinary_thread()).await?;
        let mut raised = vec![rig.thread(full_access_thread()).await?];
        for (name, value) in [
            ("permission_posture", json!("auto_review")),
            ("trust_mode", json!(true)),
        ] {
            let mut settings = ordinary_thread();
            settings[name] = value;
            raised.push(rig.thread(settings).await?);
        }
        for (label, headers) in &rig.callers {
            for thread in &raised {
                for destination in [thread.clone(), format!(" {thread} ")] {
                    for (path, body) in [
                        (
                            "/v1/tasks",
                            json!({"prompt": "hello", "destination_thread_id": destination}),
                        ),
                        (
                            "/v1/automations",
                            automation(json!({"destination_thread_id": destination})),
                        ),
                        ("/v1/triggers", reminder(&destination)),
                    ] {
                        rig.refused_for_destination(label, headers, "POST", path, body)
                            .await?;
                    }
                }
            }
            for (path, body) in [
                (
                    "/v1/tasks",
                    json!({"prompt": "hello", "destination_thread_id": ordinary}),
                ),
                (
                    "/v1/automations",
                    automation(json!({"destination_thread_id": ordinary})),
                ),
                ("/v1/triggers", reminder(&ordinary)),
            ] {
                let (status, answer) = rig.call(headers, "POST", path, body).await?;
                assert_eq!(status, StatusCode::CREATED, "{label} {path}: {answer}");
            }
            for (path, body) in [
                (
                    "/v1/automations",
                    automation(json!({"destination_thread_id": "thr_missing"})),
                ),
                ("/v1/triggers", reminder("thr_missing")),
            ] {
                let (status, _) = rig.call(headers, "POST", path, body).await?;
                assert_eq!(status, StatusCode::NOT_FOUND, "{label} {path}");
            }
        }
    }
    Ok(())
}

#[tokio::test]
async fn sessions_cannot_move_saved_automations_into_a_thread_with_more_access() -> Result<()> {
    for token in [Some(OWNER), None] {
        let Some(rig) = Rig::new(token).await? else {
            return Ok(());
        };
        let ordinary = rig.thread(ordinary_thread()).await?;
        let full = rig.thread(full_access_thread()).await?;
        for (label, headers) in &rig.callers {
            let saved = rig.saved_to(&full).await?;
            for (method, path, body) in [
                ("PATCH", saved.clone(), json!({"prompt": "replaced"})),
                ("POST", format!("{saved}/run"), json!({})),
                ("POST", format!("{saved}/resume"), json!({})),
                ("POST", format!("{saved}/adopt"), json!({})),
                ("POST", format!("{saved}/missed/run"), json!({})),
                (
                    "PUT",
                    format!("{saved}/missed/policy"),
                    json!({"policy": "run_once"}),
                ),
            ] {
                rig.refused_for_destination(label, headers, method, &path, body)
                    .await?;
            }
            let (status, _) = rig
                .call(headers, "POST", &format!("{saved}/pause"), json!({}))
                .await?;
            assert_eq!(status, StatusCode::OK, "{label} may stop it");
            for destination in ["", ordinary.as_str()] {
                let moved = rig.saved_to(&full).await?;
                let (status, answer) = rig
                    .call(
                        headers,
                        "PATCH",
                        &moved,
                        json!({"destination_thread_id": destination}),
                    )
                    .await?;
                assert_eq!(status, StatusCode::OK, "{label} may lower it: {answer}");
            }

            let own = rig.saved_to(&ordinary).await?;
            rig.refused_for_destination(
                label,
                headers,
                "PATCH",
                &own,
                json!({"destination_thread_id": full}),
            )
            .await?;
            for (method, path, body) in [
                ("PATCH", own.clone(), json!({"prompt": "count files"})),
                ("POST", format!("{own}/adopt"), json!({})),
                (
                    "PUT",
                    format!("{own}/missed/policy"),
                    json!({"policy": "run_once"}),
                ),
                ("POST", format!("{own}/resume"), json!({})),
                ("POST", format!("{own}/run"), json!({})),
            ] {
                let (status, answer) = rig.call(headers, method, &path, body).await?;
                assert_eq!(status, StatusCode::OK, "{label} {path}: {answer}");
            }
            let (status, _) = rig
                .call(headers, "POST", &format!("{own}/missed/run"), json!({}))
                .await?;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{label} has none missed");
        }
    }
    Ok(())
}

#[tokio::test]
async fn a_destination_raised_after_the_save_is_refused_on_the_next_request() -> Result<()> {
    let Some(rig) = Rig::new(Some(OWNER)).await? else {
        return Ok(());
    };
    let thread = rig.thread(ordinary_thread()).await?;
    let saved = rig.saved_to(&thread).await?;
    let (status, answer) = rig
        .call(
            &rig.host,
            "PATCH",
            &format!("/v1/threads/{thread}"),
            json!({"permission_posture": "full_access"}),
        )
        .await?;
    assert_eq!(status, StatusCode::OK, "{answer}");
    for (label, headers) in &rig.callers {
        for action in ["run", "resume"] {
            let path = format!("{saved}/{action}");
            rig.refused_for_destination(label, headers, "POST", &path, json!({}))
                .await?;
        }
    }
    Ok(())
}

const RAISES: [(&str, &str); 5] = [
    ("permission_posture", "\"full_access\""),
    ("permission_posture", "\"auto_review\""),
    ("auto_approve", "true"),
    ("trust_mode", "true"),
    ("mode", "\"yolo\""),
];

async fn assert_only_the_owner_raises(rig: &Rig, thread: &str) -> Result<()> {
    let path = format!("/v1/threads/{thread}");
    for (label, headers) in &rig.callers {
        for (name, value) in RAISES {
            let body = json!({name: serde_json::from_str::<Value>(value)?});
            let message = rig.refused(label, headers, "PATCH", &path, body).await?;
            assert!(message.contains(thread), "{message}");
        }
        let whale = json!({"whale_id": "helper"});
        rig.refused(label, headers, "PATCH", &path, whale).await?;
        let resume = codewhale_protocol::CanonicalThreadMutationRequest {
            version: 1,
            operation_key: "raise".into(),
            expected_data_dir: "unused".into(),
            expected_execution_scope: "unused".into(),
            workspace: "unused".into(),
            mutation: codewhale_protocol::CanonicalThreadMutation::Resume {
                source: codewhale_protocol::CanonicalHistorySource::Thread {
                    runtime_thread_id: thread.to_string(),
                    expected_document_digest: "unused".into(),
                },
                options: codewhale_protocol::CanonicalHistoryOptions {
                    overrides: json!({"approval_policy": "never"}),
                    ..Default::default()
                },
            },
        };
        rig.refused(
            label,
            headers,
            "POST",
            "/v1/thread-history/mutate",
            serde_json::to_value(&resume)?,
        )
        .await?;
    }
    let (_, stored) = rig.call(&rig.host, "GET", &path, Value::Null).await?;
    assert_eq!(stored["thread"]["permission_posture"], "accept_edits");
    assert_eq!(stored["thread"]["trust_mode"], false);
    if !rig.host.is_empty() {
        let body = json!({"permission_posture": "full_access"});
        let (status, answer) = rig.call(&rig.host, "PATCH", &path, body).await?;
        assert_eq!(status, StatusCode::OK, "{answer}");
        assert_eq!(answer["permission_posture"], "full_access");
    }
    Ok(())
}

#[tokio::test]
async fn sessions_cannot_raise_a_thread_that_scheduled_work_runs_in() -> Result<()> {
    for token in [Some(OWNER), None] {
        let Some(rig) = Rig::new(token).await? else {
            return Ok(());
        };
        let (_, creator) = &rig.callers[0];
        for (path, extra) in [
            ("/v1/automations", json!({"status": "active"})),
            ("/v1/automations", json!({"status": "paused"})),
            ("/v1/triggers", Value::Null),
        ] {
            let thread = rig.thread(ordinary_thread()).await?;
            let body = if path == "/v1/triggers" {
                reminder(&thread)
            } else {
                let mut body = automation(extra);
                body["destination_thread_id"] = json!(thread);
                body
            };
            let (status, answer) = rig.call(creator, "POST", path, body).await?;
            assert_eq!(status, StatusCode::CREATED, "{path}: {answer}");
            assert_only_the_owner_raises(&rig, &thread).await?;
        }
    }
    Ok(())
}

#[tokio::test]
async fn sessions_cannot_raise_a_thread_that_an_unfinished_task_runs_in() -> Result<()> {
    for token in [Some(OWNER), None] {
        let held = Some(Arc::new(HeldExecutor) as Arc<dyn TaskExecutor>);
        let Some(rig) = Rig::with_executor(token, held).await? else {
            return Ok(());
        };
        let (_, creator) = &rig.callers[0];
        for _ in ["running", "queued"] {
            let thread = rig.thread(ordinary_thread()).await?;
            let body = json!({"prompt": "hello", "destination_thread_id": thread});
            let (status, task) = rig.call(creator, "POST", "/v1/tasks", body).await?;
            assert_eq!(status, StatusCode::CREATED, "{task}");
            assert_only_the_owner_raises(&rig, &thread).await?;
        }
    }
    Ok(())
}

#[tokio::test]
async fn sessions_may_lower_rename_and_archive_a_thread_with_scheduled_work() -> Result<()> {
    for token in [Some(OWNER), None] {
        let Some(rig) = Rig::new(token).await? else {
            return Ok(());
        };
        for (label, headers) in &rig.callers {
            let mut settings = full_access_thread();
            settings["trust_mode"] = json!(true);
            let thread = rig.thread(settings).await?;
            rig.saved_to(&thread).await?;
            let path = format!("/v1/threads/{thread}");
            for body in [
                json!({"title": "renamed"}),
                json!({"mode": "plan"}),
                json!({"permission_posture": "full_access"}),
                json!({"trust_mode": false}),
                json!({"permission_posture": "auto_review"}),
                json!({"permission_posture": "ask", "allow_shell": false}),
                json!({"permission_posture": "accept_edits"}),
                json!({"archived": true}),
            ] {
                let (status, answer) = rig.call(headers, "PATCH", &path, body.clone()).await?;
                assert_eq!(status, StatusCode::OK, "{label} {body}: {answer}");
            }
            let body = json!({"permission_posture": "full_access"});
            rig.refused(label, headers, "PATCH", &path, body).await?;

            let free = rig.thread(ordinary_thread()).await?;
            let (status, answer) = rig
                .call(
                    headers,
                    "PATCH",
                    &format!("/v1/threads/{free}"),
                    json!({"permission_posture": "full_access"}),
                )
                .await?;
            assert_eq!(status, StatusCode::OK, "{label}: {answer}");
        }
    }
    Ok(())
}

#[tokio::test]
async fn the_owner_may_send_work_to_a_full_access_thread() -> Result<()> {
    let Some(rig) = Rig::new(Some(OWNER)).await? else {
        return Ok(());
    };
    let full = rig.thread(full_access_thread()).await?;
    for (path, body) in [
        (
            "/v1/tasks",
            json!({"prompt": "hello", "destination_thread_id": full}),
        ),
        (
            "/v1/automations",
            automation(json!({"destination_thread_id": full})),
        ),
        ("/v1/triggers", reminder(&full)),
    ] {
        let (status, answer) = rig.call(&rig.host, "POST", path, body).await?;
        assert_eq!(status, StatusCode::CREATED, "{path}: {answer}");
    }
    let saved = rig.saved_to(&full).await?;
    for (method, path, body) in [
        ("PATCH", saved.clone(), json!({"prompt": "count files"})),
        ("POST", format!("{saved}/adopt"), json!({})),
        (
            "PUT",
            format!("{saved}/missed/policy"),
            json!({"policy": "run_once"}),
        ),
        ("POST", format!("{saved}/resume"), json!({})),
        ("POST", format!("{saved}/run"), json!({})),
    ] {
        let (status, answer) = rig.call(&rig.host, method, &path, body).await?;
        assert_eq!(status, StatusCode::OK, "{path}: {answer}");
    }
    let (status, _) = rig
        .call(&rig.host, "POST", &format!("{saved}/missed/run"), json!({}))
        .await?;
    assert_eq!(status, StatusCode::BAD_REQUEST, "none was missed");
    Ok(())
}

#[tokio::test]
async fn a_stale_revision_from_a_session_is_still_a_conflict() -> Result<()> {
    let Some(rig) = Rig::new(Some(OWNER)).await? else {
        return Ok(());
    };
    let id = rig.saved(false).await?;
    let (_, headers) = &rig.callers[0];
    for (method, path) in [
        ("PATCH", format!("/v1/automations/{id}?expected_revision=9")),
        (
            "POST",
            format!("/v1/automations/{id}/run?expected_revision=9"),
        ),
    ] {
        let (status, body) = rig.call(headers, method, &path, json!({})).await?;
        assert_eq!(status, StatusCode::CONFLICT, "{method} {path}");
        assert_eq!(body["error"]["code"], "revision_conflict");
        assert_eq!(body["error"]["current_revision"], 1);
    }
    Ok(())
}

#[tokio::test]
async fn an_unauthenticated_runtime_answers_only_its_own_and_listed_pages() -> Result<()> {
    use tower::ServiceExt as _;

    let root = tempfile::tempdir()?;
    for (token, listed) in [
        (None, vec![]),
        (None, vec!["http://localhost:3000".to_string()]),
        (Some(OWNER.to_string()), vec![]),
    ] {
        let (state_tx, state_rx) = oneshot::channel();
        let dir = root.path().join(Uuid::new_v4().to_string());
        let Some((_addr, _threads, server)) =
            spawn_test_server_with_root_token_mobile_workspace_and_overrides(
                dir.clone(),
                dir.join("sessions"),
                token.clone(),
                false,
                dir.join("workspace"),
                TestServerOverrides {
                    state_handle: Some(state_tx),
                    ..Default::default()
                },
            )
            .await?
        else {
            return Ok(());
        };
        let mut state = state_rx.await?;
        state.cors_origins = listed.clone();
        let app = build_router(state);
        let send = |method: Method, path: &str, headers: &[(&str, &str)]| {
            let mut request = Request::builder()
                .method(method)
                .uri(path)
                .header(header::HOST, "127.0.0.1:7878")
                .header(header::CONTENT_TYPE, "application/json");
            for (name, value) in headers {
                request = request.header(*name, *value);
            }
            let request = request.body(axum::body::Body::from("{}")).unwrap();
            let app = app.clone();
            async move { app.oneshot(request).await.unwrap() }
        };

        let preflight = send(
            Method::OPTIONS,
            "/v1/threads",
            &[
                ("origin", "http://localhost:3000"),
                ("access-control-request-method", "POST"),
                ("access-control-request-headers", "content-type"),
            ],
        )
        .await;
        let trusted = token.is_some() || !listed.is_empty();
        assert_eq!(
            preflight
                .headers()
                .contains_key(header::ACCESS_CONTROL_ALLOW_ORIGIN),
            trusted
        );
        if token.is_some() {
            server.abort();
            continue;
        }

        for origin in [
            "http://localhost:3000",
            "http://127.0.0.1:3000",
            "http://localhost:1420",
            "http://127.0.0.1:1420",
            "https://example.com",
            "https://127.0.0.1:7878",
            "null",
        ] {
            let allowed = listed.iter().any(|entry| entry == origin);
            for path in ["/v1/threads", "/v1/automations/none/run"] {
                let status = send(Method::POST, path, &[("origin", origin)])
                    .await
                    .status();
                assert_eq!(status != StatusCode::FORBIDDEN, allowed, "{origin} {path}");
            }
            let status = send(Method::GET, "/v1/threads", &[("origin", origin)])
                .await
                .status();
            assert_eq!(status == StatusCode::OK, allowed, "{origin}");
        }
        for site in ["cross-site", "same-site"] {
            for headers in [
                vec![("sec-fetch-site", site)],
                vec![("sec-fetch-site", site), ("sec-fetch-mode", "navigate")],
            ] {
                let status = send(Method::GET, "/v1/threads", &headers).await.status();
                assert_eq!(status, StatusCode::FORBIDDEN, "{headers:?}");
            }
        }
        for headers in [
            vec![],
            vec![("origin", "http://127.0.0.1:7878")],
            vec![("sec-fetch-site", "none")],
            vec![("sec-fetch-mode", "cors")],
        ] {
            let status = send(Method::POST, "/v1/threads", &headers).await.status();
            assert_eq!(status, StatusCode::CREATED, "{headers:?}");
        }
        server.abort();
    }
    Ok(())
}

#[tokio::test]
async fn a_policy_refuses_only_an_explicit_raise_and_keeps_the_saved_permission() -> Result<()> {
    let policy = tempfile::tempdir()?;
    let requirements = policy.path().join("requirements.toml");
    let mut config = Config::default().with_legacy_root(
        Some("runtime-api-test-key".to_string()),
        Some("http://127.0.0.1:1/v1".to_string()),
    );
    config.requirements_path = Some(requirements.display().to_string());
    let Some(rig) = Rig::with_config(Some(OWNER), None, Some(config)).await? else {
        return Ok(());
    };
    let path = format!("/v1/threads/{}", rig.thread(full_access_thread()).await?);
    let rename = |title: &str| json!({"title": title});
    let (status, answer) = rig
        .call(&rig.host, "PATCH", &path, rename("before"))
        .await?;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert!(answer.get("allowed_permission_posture").is_none());

    fs::write(
        &requirements,
        "allowed_approval_policies = ['on-request']\n",
    )?;
    let (status, answer) = rig.call(&rig.host, "PATCH", &path, rename("after")).await?;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["permission_posture"], "full_access");
    assert_eq!(answer["allowed_permission_posture"], "ask");

    let (status, answer) = rig
        .call(
            &rig.host,
            "PATCH",
            &path,
            json!({"permission_posture": "ask"}),
        )
        .await?;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["permission_posture"], "ask");
    assert!(answer.get("allowed_permission_posture").is_none());

    let (status, answer) = rig
        .call(
            &rig.host,
            "PATCH",
            &path,
            json!({"permission_posture": "full_access"}),
        )
        .await?;
    assert_eq!(status, StatusCode::FORBIDDEN, "{answer}");
    assert_eq!(answer["error"]["code"], "managed_policy");
    let (_, thread) = rig.call(&rig.host, "GET", &path, Value::Null).await?;
    let thread = thread.get("thread").unwrap_or(&thread);
    assert_eq!(thread["permission_posture"], "ask");
    Ok(())
}

#[tokio::test]
async fn a_turn_is_refused_when_the_reviewed_files_changed() -> Result<()> {
    use codewhale_dependencies::{ExternalTool as _, Git};

    let tmp = tempfile::tempdir()?;
    let server_workspace = tmp.path().join("server");
    let workspace = tmp.path().join("workspace");
    fs::create_dir_all(&server_workspace)?;
    fs::create_dir_all(&workspace)?;
    fs::write(workspace.join("notes.txt"), "one\n")?;
    for args in [
        &["init", "-b", "main"][..],
        &["config", "user.email", "runtime-api@example.test"],
        &["config", "user.name", "Runtime API Test"],
        &["config", "core.autocrlf", "false"],
        &["add", "notes.txt"],
        &["commit", "-m", "initial"],
    ] {
        assert!(Git::output(args, &workspace)?.status.success(), "{args:?}");
    }
    let Some((addr, runtime_threads, handle)) = spawn_test_server_with_root_token_mobile_workspace(
        tmp.path().join("runtime"),
        tmp.path().join("sessions"),
        Some("revision-token".to_string()),
        false,
        server_workspace,
    )
    .await?
    else {
        return Ok(());
    };
    let client = codewhale_release::tls::reqwest_client();
    let base = format!("http://{addr}");
    let info: Value = client
        .get(format!("{base}/v1/runtime/info"))
        .bearer_auth("revision-token")
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(info["capabilities"]["thread_turn_expected_revision"], true);
    let thread: Value = client
        .post(format!("{base}/v1/threads"))
        .bearer_auth("revision-token")
        .json(&json!({ "workspace": workspace }))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let thread_id = thread["id"].as_str().context("thread id")?.to_string();
    let _harness = install_mock_engine(&runtime_threads, &thread_id).await;
    let read = async || -> Result<String> {
        let detail: Value = client
            .get(format!("{base}/v1/git?thread_id={thread_id}"))
            .bearer_auth("revision-token")
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        Ok(detail["revision"].as_str().context("revision")?.to_string())
    };
    let send = async |body: Value| -> Result<(StatusCode, Value)> {
        let response = client
            .post(format!("{base}/v1/threads/{thread_id}/turns"))
            .bearer_auth("revision-token")
            .json(&body)
            .send()
            .await?;
        Ok((response.status(), response.json().await?))
    };
    let turns = || -> Result<usize> {
        Ok(runtime_threads
            .test_store()
            .list_turns_for_thread(&thread_id)?
            .len())
    };

    let reviewed = read().await?;
    fs::write(workspace.join("notes.txt"), "two\n")?;
    let (status, refused) =
        send(json!({ "prompt": "change line 1", "expected_revision": reviewed })).await?;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(refused["error"]["code"], "workspace_revision_changed");
    assert_eq!(turns()?, 0);

    let (status, refused) =
        send(json!({ "prompt": "change line 1", "expectedRevision": reviewed })).await?;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    let (status, _) = send(json!({
        "prompt": "change line 1",
        "operation_key": " padded ",
        "expected_revision": read().await?,
    }))
    .await?;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(turns()?, 0);

    for invalid in [Value::Null, json!("head"), json!(7)] {
        let (status, _) =
            send(json!({ "prompt": "change line 1", "expected_revision": invalid })).await?;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }
    assert_eq!(turns()?, 0);

    let body = json!({
        "prompt": "change line 1",
        "operation_key": "feedback-1",
        "expected_revision": read().await?,
    });
    let (status, first) = send(body.clone()).await?;
    assert_eq!(status, StatusCode::CREATED, "{first}");
    fs::write(workspace.join("notes.txt"), "three\n")?;
    let (status, replay) = send(body).await?;
    assert_eq!(status, StatusCode::OK, "{replay}");
    assert_eq!(replay["turn"]["id"], first["turn"]["id"]);
    assert_eq!(turns()?, 1);

    fs::remove_dir_all(&workspace)?;
    let (status, gone) =
        send(json!({ "prompt": "change line 1", "expected_revision": reviewed })).await?;
    assert!(status.is_client_error(), "{gone}");
    assert_eq!(
        gone["error"]["code"], "thread_workspace_unavailable",
        "{status} {gone}"
    );
    assert_eq!(turns()?, 1);
    handle.abort();
    Ok(())
}

#[tokio::test]
async fn account_model_access_requires_the_host_token() -> Result<()> {
    let path = "/v1/account/model-access";
    for token in [Some(OWNER), None] {
        let Some(rig) = Rig::new(token).await? else {
            return Ok(());
        };
        for (label, headers) in &rig.callers {
            for method in ["GET", "PUT", "DELETE"] {
                let (status, _) = rig.call(headers, method, path, json!({})).await?;
                assert_eq!(status, StatusCode::UNAUTHORIZED, "{label} {method}");
            }
        }
        if token.is_some() {
            let (status, _) = rig.call(&rig.host, "GET", path, json!({})).await?;
            assert_eq!(status, StatusCode::OK);
        }
    }
    Ok(())
}

#[tokio::test]
async fn unauthenticated_runtime_rejects_owner_surface_claims() -> Result<()> {
    let Some(rig) = Rig::new(None).await? else {
        return Ok(());
    };
    for surface in ["desktop", "web", "tui"] {
        for (path, body) in [
            (
                "/v1/approvals/pending",
                json!({"decision":"allow","client":surface}),
            ),
            (
                "/v1/permissions/rules/remove",
                json!({"token":"pending","client":surface}),
            ),
            (
                "/v1/threads/pending/auto-review/approve",
                json!({"target":"pending","client":surface}),
            ),
        ] {
            rig.refused(surface, &[], "POST", path, body).await?;
        }
    }
    Ok(())
}

#[tokio::test]
async fn only_the_owner_opens_the_machine_and_only_after_confirming() -> Result<()> {
    let machine = json!({"scope": "machine", "confirm_machine": true});
    for token in [Some(OWNER), None] {
        let Some(rig) = Rig::new(token).await? else {
            return Ok(());
        };
        let path = format!(
            "/v1/threads/{}/file-scope",
            rig.thread(full_access_thread()).await?
        );
        let (status, report) = rig.call(&rig.host, "GET", &path, Value::Null).await?;
        assert_eq!(status, StatusCode::OK, "{report}");
        assert_eq!(report["selected"], "project");
        assert_eq!(report["effective"], "project");

        for (label, headers) in &rig.callers {
            rig.refused(label, headers, "PUT", &path, machine.clone())
                .await?;
        }
        if token.is_none() {
            rig.refused("no token", &rig.host, "PUT", &path, machine.clone())
                .await?;
            continue;
        }

        let (status, answer) = rig
            .call(&rig.host, "PUT", &path, json!({"scope": "machine"}))
            .await?;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
        assert_eq!(answer["error"]["code"], "confirmation_required");

        let (status, answer) = rig.call(&rig.host, "PUT", &path, machine.clone()).await?;
        assert_eq!(status, StatusCode::FORBIDDEN, "{answer}");
        assert_eq!(answer["error"]["code"], "workspace_untrusted");

        let (status, answer) = rig
            .call(
                &rig.host,
                "POST",
                "/v1/workspace/trust",
                json!({"trusted": true}),
            )
            .await?;
        assert_eq!(status, StatusCode::OK, "{answer}");
        let (status, report) = rig.call(&rig.host, "PUT", &path, machine.clone()).await?;
        assert_eq!(status, StatusCode::OK, "{report}");
        assert_eq!(report["selected"], "machine");
        assert_eq!(report["effective"], "machine");
        assert!(report.get("limited_by").is_none(), "{report}");

        let (status, report) = rig
            .call(&rig.host, "PUT", &path, json!({"scope": "project"}))
            .await?;
        assert_eq!(status, StatusCode::OK, "{report}");
        assert_eq!(report["effective"], "project");
    }
    Ok(())
}

#[tokio::test]
async fn generic_requests_cannot_grant_machine_file_scope() -> Result<()> {
    let Some(rig) = Rig::new(Some(OWNER)).await? else {
        return Ok(());
    };
    let id = rig.thread(full_access_thread()).await?;
    let path = format!("/v1/threads/{id}");
    let turn = format!("{path}/turns");
    for headers in std::iter::once(&rig.host).chain(rig.callers.iter().map(|(_, headers)| headers))
    {
        for (method, route, body) in [
            ("POST", "/v1/threads", json!({"trust_mode":true})),
            ("PATCH", path.as_str(), json!({"trust_mode":true})),
            (
                "POST",
                turn.as_str(),
                json!({"prompt":"hello","trust_mode":true}),
            ),
            (
                "POST",
                "/v1/stream",
                json!({"prompt":"hello","trust_mode":true}),
            ),
        ] {
            let (status, reply) = rig.call(headers, method, route, body).await?;
            assert_eq!(status, StatusCode::FORBIDDEN, "{route} {reply}");
            assert_eq!(
                reply["error"]["code"], "confirmation_required",
                "{route} {reply}"
            );
        }
    }
    let (_, reply) = rig
        .call(&rig.host, "GET", &format!("{path}/file-scope"), Value::Null)
        .await?;
    assert_eq!(reply["selected"], "project");
    Ok(())
}

#[tokio::test]
async fn a_patch_that_asks_for_machine_scope_saves_none_of_its_fields() -> Result<()> {
    let Some(rig) = Rig::new(Some(OWNER)).await? else {
        return Ok(());
    };
    let legacy = json!({
        "mode": "agent", "permission_posture": "full_access", "trust_mode": true
    });
    let mixed_ask = json!({"permission_posture": "ask", "trust_mode": true});
    let (status, answer) = rig
        .call(
            &rig.host,
            "POST",
            "/v1/workspace/trust",
            json!({"trusted": true}),
        )
        .await?;
    assert_eq!(status, StatusCode::OK, "{answer}");

    for (settings, body, scope) in [
        (
            json!({"mode": "plan", "permission_posture": "ask"}),
            &legacy,
            "project",
        ),
        (full_access_thread(), &mixed_ask, "project"),
        (full_access_thread(), &mixed_ask, "machine"),
    ] {
        let path = format!("/v1/threads/{}", rig.thread(settings).await?);
        let scope_path = format!("{path}/file-scope");
        if scope == "machine" {
            let (status, report) = rig
                .call(
                    &rig.host,
                    "PUT",
                    &scope_path,
                    json!({"scope": "machine", "confirm_machine": true}),
                )
                .await?;
            assert_eq!(status, StatusCode::OK, "{report}");
        }
        let (status, before) = rig.call(&rig.host, "GET", &path, Value::Null).await?;
        assert_eq!(status, StatusCode::OK, "{before}");
        assert_eq!(before["thread"]["trust_mode"], scope == "machine");

        for headers in
            std::iter::once(&rig.host).chain(rig.callers.iter().map(|(_, headers)| headers))
        {
            let (status, answer) = rig.call(headers, "PATCH", &path, body.clone()).await?;
            assert_eq!(status, StatusCode::FORBIDDEN, "{body} {answer}");
            assert_eq!(
                answer["error"]["code"], "confirmation_required",
                "{body} {answer}"
            );
        }

        let (status, after) = rig.call(&rig.host, "GET", &path, Value::Null).await?;
        assert_eq!(status, StatusCode::OK, "{after}");
        assert_eq!(after["thread"], before["thread"], "{body}");
        let (status, report) = rig.call(&rig.host, "GET", &scope_path, Value::Null).await?;
        assert_eq!(status, StatusCode::OK, "{report}");
        assert_eq!(report["selected"], scope, "{report}");
    }
    Ok(())
}

#[tokio::test]
async fn choosing_ask_over_http_clears_confirmed_machine_access() -> Result<()> {
    let Some(rig) = Rig::new(Some(OWNER)).await? else {
        return Ok(());
    };
    let path = format!("/v1/threads/{}", rig.thread(full_access_thread()).await?);
    let scope_path = format!("{path}/file-scope");
    let (status, answer) = rig
        .call(
            &rig.host,
            "POST",
            "/v1/workspace/trust",
            json!({"trusted": true}),
        )
        .await?;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let (status, report) = rig
        .call(
            &rig.host,
            "PUT",
            &scope_path,
            json!({"scope": "machine", "confirm_machine": true}),
        )
        .await?;
    assert_eq!(status, StatusCode::OK, "{report}");
    let (status, report) = rig.call(&rig.host, "GET", &scope_path, Value::Null).await?;
    assert_eq!(status, StatusCode::OK, "{report}");
    assert_eq!(report["selected"], "machine", "{report}");
    assert_eq!(report["effective"], "machine", "{report}");

    for posture in ["ask", "full_access"] {
        let (status, thread) = rig
            .call(
                &rig.host,
                "PATCH",
                &path,
                json!({"permission_posture": posture}),
            )
            .await?;
        assert_eq!(status, StatusCode::OK, "{thread}");
        assert_eq!(thread["permission_posture"], posture);
        assert_eq!(thread["trust_mode"], false, "{posture}");
        let (status, report) = rig.call(&rig.host, "GET", &scope_path, Value::Null).await?;
        assert_eq!(status, StatusCode::OK, "{report}");
        assert_eq!(report["selected"], "project", "{posture} {report}");
        assert_eq!(report["effective"], "project", "{posture} {report}");
        assert!(
            report.get("machine_refused").is_none(),
            "{posture} {report}"
        );
    }
    Ok(())
}
