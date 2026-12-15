use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};
use std::time::Duration;

use anyhow::{Result, ensure};
use axum::body::Bytes;
use axum::extract::{Path, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware::{Next, from_fn};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
pub use codewhale_engine::fleet::build::history::{BuildComparison, BuildRecord};
use codewhale_engine::fleet::build::{self, Build, history};
use codewhale_engine::fleet::manager::FleetManager;
use serde::Serialize;
use tokio::sync::{Mutex, Notify, Semaphore, watch};
use uuid::Uuid;

pub const LIFETIME: Duration = Duration::from_secs(30 * 60);
static SERVERS: Mutex<Vec<Weak<Session>>> = Mutex::const_new(Vec::new());
static READERS: Semaphore = Semaphore::const_new(2);

#[derive(Debug, Clone, Serialize)]
pub struct Preview {
    pub id: String,
    pub run_id: String,
    pub project: String,
    pub files: usize,
    pub tasks: Vec<String>,
    pub unscored: Vec<String>,
    pub layered: bool,
    pub source: &'static str,
    pub url: Option<String>,
    #[serde(skip)]
    stopped: Option<watch::Receiver<()>>,
}

impl Preview {
    pub async fn wait_until_closed(&self) {
        if let Some(mut stopped) = self.stopped.clone() {
            let _ = stopped.changed().await;
        }
    }

    #[must_use]
    pub fn summary(&self) -> String {
        let project = codewhale_lane::control::sanitize_label(&self.project, 64);
        let run = codewhale_lane::control::sanitize_label(&self.run_id, 64);
        let scope = if self.layered {
            "worker folders"
        } else {
            "shared workspace"
        };
        let source = match self.source {
            "completion" => "matches mission finish",
            "edited" => "edited after mission finish",
            "history" => "saved snapshot · workspace unchanged",
            _ => "current workspace",
        };
        let mut summary = format!(
            "Fleet build · {project} · {run}\n{} tasks · {} files · {scope} · {source}\nBuild ID  {}",
            self.tasks.len(),
            self.files,
            self.id
        );
        if !self.unscored.is_empty() {
            summary.push_str(&format!(
                "\nBuild ready · {} unchecked assignments",
                self.unscored.len()
            ));
        }
        if let Some(url) = &self.url {
            summary.push_str(&format!(
                "\nTry locally for up to 30 minutes while Codewhale is running\n{url}"
            ));
        }
        summary
    }
}

async fn assemble(workspace: PathBuf, run_id: String) -> Result<Build> {
    let permit = READERS.acquire().await?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        codewhale_engine::fleet::manager::FleetManager::require_workspace_trust(&workspace)?;
        build::prepare(&workspace, &run_id)
    })
    .await?
}

pub async fn prepare(
    workspace: PathBuf,
    run_id: String,
    expected_id: Option<String>,
    serve: bool,
) -> Result<Preview> {
    if let Some(expected) = &expected_id {
        ensure!(
            expected.len() == 64
                && expected
                    .bytes()
                    .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f')),
            "Enter the full lowercase Fleet build ID"
        );
    }
    let build = assemble(workspace.clone(), run_id.clone()).await?;
    ensure!(
        expected_id
            .as_ref()
            .is_none_or(|expected| expected == &build.id),
        "This build is out of date. Rebuild to try the current project"
    );
    let location = workspace.clone();
    let mission = run_id.clone();
    let build = tokio::task::spawn_blocking(move || {
        if let Err(err) = history::remember(&location, &mission, &build) {
            tracing::warn!(%err, "Could not save Fleet build history");
        }
        build
    })
    .await?;
    open_preview(workspace, run_id, build, serve).await
}

pub async fn list_builds(workspace: PathBuf, run_id: Option<String>) -> Result<Vec<BuildRecord>> {
    tokio::task::spawn_blocking(move || {
        FleetManager::require_workspace_trust(&workspace)?;
        history::list(&workspace, run_id.as_deref())
    })
    .await?
}

pub async fn compare_builds(
    workspace: PathBuf,
    before: String,
    after: String,
) -> Result<BuildComparison> {
    let permit = READERS.acquire().await?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        FleetManager::require_workspace_trust(&workspace)?;
        history::compare(&workspace, &before, &after)
    })
    .await?
}

pub async fn restore(workspace: PathBuf, id: String) -> Result<Preview> {
    restore_for_run(workspace, id, None).await
}

pub(crate) async fn restore_for_run(
    workspace: PathBuf,
    id: String,
    run: Option<String>,
) -> Result<Preview> {
    let permit = READERS.acquire().await?;
    let location = workspace.clone();
    let (record, build) = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        FleetManager::require_workspace_trust(&location)?;
        history::load(&location, &id)
    })
    .await??;
    ensure!(
        run.is_none_or(|run| run == record.run_id),
        "This build belongs to another mission"
    );
    open_preview(workspace, record.run_id, build, true).await
}

async fn open_preview(
    workspace: PathBuf,
    run_id: String,
    build: Build,
    serve: bool,
) -> Result<Preview> {
    let mut preview = Preview {
        id: build.id.clone(),
        project: build.project.clone(),
        files: build.files.len(),
        tasks: build.tasks.clone(),
        unscored: build.unscored.clone(),
        layered: build.layered,
        source: build.source,
        run_id: run_id.clone(),
        url: None,
        stopped: None,
    };
    if serve {
        let mut servers = SERVERS.lock().await;
        servers.retain(|weak| {
            weak.upgrade()
                .is_some_and(|s| !s.closed.load(Ordering::Acquire))
        });
        if let Some(open) = servers
            .iter()
            .filter_map(Weak::upgrade)
            .find(|s| s.build.id == build.id && s.build.source == build.source)
        {
            preview.url = Some(open.url.clone());
            preview.stopped = Some(open.stopped.clone());
            return Ok(preview);
        }
        ensure!(
            servers.len() < 6,
            "Six previews are open. Stop a preview before opening another"
        );
        let (done, stopped) = watch::channel(());
        preview.stopped = Some(stopped.clone());
        let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let host = socket.local_addr()?.to_string();
        let root = format!("/{}/{}/", Uuid::new_v4().simple(), build.id);
        let url = format!("http://{host}{root}");
        let site = format!("{url}site/");
        let csp = format!(
            "default-src 'none'; script-src 'unsafe-inline' {site}; style-src 'unsafe-inline' {site}; img-src data: blob: {site}; font-src data: {site}; media-src data: blob: {site}; base-uri 'none'; form-action 'none'; frame-ancestors 'self'; sandbox allow-scripts"
        );
        let shared = Arc::new(Session {
            opened_at: std::time::Instant::now(),
            workspace,
            run_id,
            build,
            csp: HeaderValue::from_str(&csp)?,
            checking: Mutex::new(()),
            closed: AtomicBool::new(false),
            stop: Notify::new(),
            url: url.clone(),
            stopped,
        });
        servers.push(Arc::downgrade(&shared));
        drop(servers);
        let guarded = shared.clone();
        let app = Router::new()
            .route(&root, get(shell))
            .route(&format!("{root}status"), get(status))
            .route(&format!("{root}stop"), post(stop))
            .route(&format!("{root}latest"), post(latest))
            .route(&format!("{root}brand/{{file}}"), get(brand))
            .route(&format!("{root}site/{{*file}}"), get(asset))
            .with_state(shared.clone())
            .layer(from_fn(move |req: Request, next: Next| {
                let host = host.clone();
                let session = guarded.clone();
                async move {
                    if req
                        .headers()
                        .get(header::HOST)
                        .and_then(|value| value.to_str().ok())
                        != Some(&host)
                    {
                        return StatusCode::NOT_FOUND.into_response();
                    }
                    let project = session.workspace.clone();
                    let trusted = tokio::task::spawn_blocking(move || {
                        FleetManager::require_workspace_trust(&project).is_ok()
                    })
                    .await
                    .unwrap_or(false);
                    if !trusted {
                        session.closed.store(true, Ordering::Release);
                        session.stop.notify_one();
                        return StatusCode::FORBIDDEN.into_response();
                    }
                    let mut res = next.run(req).await;
                    let headers = res.headers_mut();
                    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
                    headers.insert(
                        header::REFERRER_POLICY,
                        HeaderValue::from_static("no-referrer"),
                    );
                    headers.insert(
                        header::X_CONTENT_TYPE_OPTIONS,
                        HeaderValue::from_static("nosniff"),
                    );
                    res
                }
            }));
        tokio::spawn(async move {
            let shutdown = async move {
                tokio::select! {
                    () = shared.stop.notified() => {},
                    () = tokio::time::sleep(LIFETIME) => {},
                }
                shared.closed.store(true, Ordering::Release);
            };
            if let Err(error) = axum::serve(socket, app)
                .with_graceful_shutdown(shutdown)
                .await
            {
                tracing::warn!(%error,"Fleet preview closed");
            }
            drop(done);
        });
        preview.url = Some(url);
    }
    Ok(preview)
}

struct Session {
    opened_at: std::time::Instant,
    workspace: PathBuf,
    run_id: String,
    build: Build,
    csp: HeaderValue,
    checking: Mutex<()>,
    closed: AtomicBool,
    stop: Notify,
    url: String,
    stopped: watch::Receiver<()>,
}

async fn stop(State(session): State<Arc<Session>>, headers: HeaderMap) -> StatusCode {
    if headers
        .get("x-codewhale-stop")
        .and_then(|v| v.to_str().ok())
        != Some("1")
    {
        return StatusCode::FORBIDDEN;
    }
    session.closed.store(true, Ordering::Release);
    session.stop.notify_one();
    StatusCode::NO_CONTENT
}

async fn brand(Path(file): Path<String>) -> Response {
    let bytes: &'static [u8] = match file.as_str() {
        "tokens.css" => include_bytes!("fleet_preview/tokens.css"),
        "mark.svg" => include_bytes!("fleet_preview/mark.svg"),
        "Geist-Variable.woff2" => include_bytes!("fleet_preview/Geist-Variable.woff2"),
        "GeistMono-Variable.woff2" => include_bytes!("fleet_preview/GeistMono-Variable.woff2"),
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    (
        [(
            header::CONTENT_TYPE,
            build::media_type(&file).unwrap_or("application/octet-stream"),
        )],
        bytes,
    )
        .into_response()
}

async fn shell() -> Response {
    let mut res = Html(include_str!("fleet_preview.html")).into_response();
    res.headers_mut().insert(header::CONTENT_SECURITY_POLICY,HeaderValue::from_static("default-src 'none'; style-src 'self' 'unsafe-inline'; font-src 'self'; img-src 'self'; script-src 'unsafe-inline'; connect-src 'self'; frame-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'"));
    res
}

async fn status(State(session): State<Arc<Session>>) -> Response {
    let _guard = session.checking.lock().await;
    if session.closed.load(Ordering::Acquire) {
        return StatusCode::GONE.into_response();
    }
    let Ok(now) = assemble(session.workspace.clone(), session.run_id.clone()).await else {
        if session.build.source == "history"
            && FleetManager::require_workspace_trust(&session.workspace).is_ok()
        {
            return Json(serde_json::json!({
                "current":null,"current_id":"","changed_files":[], "age_seconds":session.opened_at.elapsed().as_secs(),
                "project":session.build.project,"run_id":session.run_id,"id":session.build.id,
                "unscored":session.build.unscored.len(), "tasks":session.build.tasks.len(),"source":"history"
            })).into_response();
        }
        return StatusCode::CONFLICT.into_response();
    };
    let current = now.id == session.build.id;
    let changed: Vec<_> = session
        .build
        .files
        .keys()
        .chain(
            now.files
                .keys()
                .filter(|path| !session.build.files.contains_key(*path)),
        )
        .filter(|path| session.build.files.get(*path) != now.files.get(*path))
        .take(20)
        .map(|path| codewhale_lane::control::sanitize_label(path, 160))
        .collect();
    Json(serde_json::json!({
        "changed_files":changed, "current_id":now.id, "age_seconds":session.opened_at.elapsed().as_secs(),
        "current":current, "project":session.build.project,"run_id":session.run_id,"id":session.build.id,
        "unscored":session.build.unscored.len(), "tasks":session.build.tasks.len(),"source":session.build.source
    })).into_response()
}

fn latest(
    State(session): State<Arc<Session>>,
    headers: HeaderMap,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = Response> + Send>> {
    Box::pin(open_latest(session, headers))
}

async fn open_latest(session: Arc<Session>, headers: HeaderMap) -> Response {
    let Some(expected) = headers
        .get("x-codewhale-expected")
        .and_then(|value| value.to_str().ok())
    else {
        return StatusCode::FORBIDDEN.into_response();
    };
    if session.closed.load(Ordering::Acquire) || expected == session.build.id {
        return StatusCode::CONFLICT.into_response();
    }
    match prepare(
        session.workspace.clone(),
        session.run_id.clone(),
        Some(expected.to_owned()),
        true,
    )
    .await
    {
        Ok(preview) => Json(serde_json::json!({"id":preview.id,"url":preview.url})).into_response(),
        Err(_) => StatusCode::CONFLICT.into_response(),
    }
}

async fn asset(State(session): State<Arc<Session>>, Path(file): Path<String>) -> Response {
    let Some(bytes) = session.build.files.get(&file) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Some(kind) = build::media_type(&file) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let mut res = Bytes::copy_from_slice(bytes).into_response();
    let headers = res.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(kind));
    headers.insert(header::CONTENT_SECURITY_POLICY, session.csp.clone());
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_ORIGIN,
        HeaderValue::from_static("null"),
    );
    res
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    use std::fs;

    fn finished_mission() -> Result<tempfile::TempDir> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().to_path_buf();
        let store = root.join(".codewhale");
        fs::create_dir(&store)?;
        fs::write(store.join("fleet.lock"), "")?;
        let at = "2026-12-13T08:00:00Z";
        let records = [
            json!({"record":"run_created","run":{"id":"demo","name":"App","created_at":at,"status":"completed","target":"this_computer","task_specs":[{"id":"page","name":"Home","instructions":"Build"}]}}),
            json!({"record":"task_enqueued","entry":{"run_id":"demo","task_id":"page","enqueued_at":at,"priority":0}}),
            json!({"record":"task_leased","run_id":"demo","task_id":"page","worker_id":"a","leased_at":at}),
            json!({"record":"task_completed_or_failed","run_id":"demo","task_id":"page","worker_id":"a","timestamp":at,"status":"completed"}),
            json!({"record":"receipt_recorded","receipt":{"run_id":"demo","task_id":"page","worker_id":"a","completed_at":at,"attempt":1,"result":"partial","artifacts":[]}}),
        ];
        fs::write(
            store.join("fleet.jsonl"),
            records.iter().map(|r| format!("{r}\n")).collect::<String>(),
        )?;
        fs::write(root.join("index.html"), "original")?;
        Ok(dir)
    }

    #[tokio::test]
    async fn an_open_preview_closes_when_project_permission_is_withdrawn() -> Result<()> {
        let dir = finished_mission()?;
        let root = dir.path().to_path_buf();
        codewhale_engine::test_support::trust_workspace(&root);
        let running = prepare(root.clone(), "demo".to_owned(), None, true).await?;
        let url = running.url.clone().unwrap();
        crate::install_test_crypto_provider();
        let client = codewhale_release::tls::reqwest_client_builder()
            .no_proxy()
            .timeout(Duration::from_secs(5))
            .build()?;
        let page = client.get(format!("{url}site/index.html")).send().await?;
        assert_eq!(page.text().await?, "original");
        codewhale_runtime::config::set_workspace_trust(&root, false)?;
        for suffix in ["site/index.html", "status", ""] {
            let Ok(refused) = client.get(format!("{url}{suffix}")).send().await else {
                continue;
            };
            assert_eq!(refused.status(), StatusCode::FORBIDDEN, "{suffix}");
        }
        tokio::time::timeout(Duration::from_secs(5), running.wait_until_closed()).await?;
        assert!(prepare(root, "demo".to_owned(), None, true).await.is_err());
        Ok(())
    }

    #[tokio::test]
    async fn verifies_the_snapshot_and_reuses_a_stoppable_loopback_preview() -> Result<()> {
        let dir = finished_mission()?;
        let root = dir.path().to_path_buf();
        let file = root.join("index.html");
        let build = |id, serve| prepare(root.clone(), "demo".to_owned(), id, serve);
        assert!(build(None, true).await.is_err());
        codewhale_engine::test_support::trust_workspace(&root);
        let first = build(None, false).await?;
        assert!(first.url.is_none());
        assert_eq!(first.unscored, ["page"]);
        let running = build(Some(first.id.clone()), true).await?;
        let url = running.url.as_deref().unwrap();
        assert!(url.starts_with("http://127.0.0.1:"));
        assert_eq!(build(None, true).await?.url, running.url);
        crate::install_test_crypto_provider();
        let client = codewhale_release::tls::reqwest_client_builder()
            .no_proxy()
            .timeout(Duration::from_secs(5))
            .build()?;
        let get = |suffix: &str| client.get(format!("{url}{suffix}")).send();
        assert_eq!(get("status").await?.json::<Value>().await?["current"], true);
        let page = get("").await?.text().await?;
        assert!(page.contains("Codewhale") && page.contains("brand/tokens.css"));
        assert_eq!(get("brand/mark.svg").await?.status(), StatusCode::OK);
        assert_eq!(
            get("site/.codewhale/fleet.jsonl").await?.status(),
            StatusCode::NOT_FOUND
        );
        fs::write(&file, "modified")?;
        assert!(build(Some(first.id), true).await.is_err());
        assert_eq!(
            get("status").await?.json::<Value>().await?["current"],
            false
        );
        fs::remove_file(&file)?;
        assert_eq!(get("status").await?.status(), StatusCode::CONFLICT);
        let old = get("site/index.html").await?;
        assert_eq!(old.headers()[header::CACHE_CONTROL], "no-store");
        assert!(
            old.headers()[header::CONTENT_SECURITY_POLICY]
                .to_str()?
                .contains("sandbox allow-scripts")
        );
        assert_eq!(old.text().await?, "original");
        let stop = || client.post(format!("{url}stop"));
        assert_eq!(stop().send().await?.status(), StatusCode::FORBIDDEN);
        assert_eq!(
            stop()
                .header("X-Codewhale-Stop", "1")
                .send()
                .await?
                .status(),
            StatusCode::NO_CONTENT
        );
        tokio::time::timeout(Duration::from_secs(5), running.wait_until_closed()).await?;
        assert!(get("status").await.is_err());
        Ok(())
    }
}
