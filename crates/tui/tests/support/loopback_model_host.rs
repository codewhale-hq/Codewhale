use std::io::Read;
use std::net::TcpListener;
use std::sync::{Arc, Mutex, mpsc};
use std::thread::JoinHandle;
use std::time::Duration;

use tiny_http::{Header, Method, Request, Response, Server};

const MAX_BODY: u64 = 256 * 1024;

#[derive(Clone)]
enum Host {
    Keyed {
        key: &'static str,
        model: &'static str,
        answer: &'static str,
    },
    Ollama {
        tag: &'static str,
    },
}

pub struct LoopbackHost {
    origin: String,
    requests: Arc<Mutex<Vec<String>>>,
    shutdown: mpsc::Sender<()>,
    handle: Option<JoinHandle<()>>,
}

impl LoopbackHost {
    pub fn keyed(key: &'static str, model: &'static str, answer: &'static str) -> Self {
        Self::start(Host::Keyed { key, model, answer })
    }

    pub fn ollama(tag: &'static str) -> Self {
        Self::start(Host::Ollama { tag })
    }

    fn start(host: Host) -> Self {
        let server = Server::http("127.0.0.1:0").expect("loopback model host");
        let origin = format!(
            "http://{}",
            server.server_addr().to_ip().expect("loopback address")
        );
        let requests = Arc::new(Mutex::new(Vec::new()));
        let (shutdown, stopped) = mpsc::channel();
        let seen = Arc::clone(&requests);
        let handle = std::thread::spawn(move || {
            loop {
                match server.recv_timeout(Duration::from_millis(50)) {
                    Ok(Some(request)) => {
                        seen.lock().expect("request log").push(format!(
                            "{} {}",
                            request.method(),
                            request.url()
                        ));
                        respond(&host, request);
                    }
                    Ok(None) if stopped.try_recv().is_err() => {}
                    _ => break,
                }
            }
        });
        Self {
            origin,
            requests,
            shutdown,
            handle: Some(handle),
        }
    }

    pub fn base_v1(&self) -> String {
        format!("{}/v1", self.origin)
    }

    pub fn requests(&self) -> Vec<String> {
        self.requests.lock().expect("request log").clone()
    }

    pub fn saw(&self, method: &str, path_suffix: &str) -> bool {
        self.requests().iter().any(|request| {
            request
                .strip_prefix(method)
                .is_some_and(|url| url.ends_with(path_suffix))
        })
    }
}

impl Drop for LoopbackHost {
    fn drop(&mut self) {
        let _ = self.shutdown.send(());
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

pub fn closed_loopback_base() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("reserve a loopback port");
    let address = listener.local_addr().expect("reserved address");
    drop(listener);
    format!("http://{address}/v1")
}

fn respond(host: &Host, mut request: Request) {
    let length = request.body_length().unwrap_or(0) as u64;
    let mut body = Vec::new();
    let _ = request
        .as_reader()
        .take(length.min(MAX_BODY))
        .read_to_end(&mut body);
    let url = request.url().to_string();
    let (status, content_type, text) = match host {
        Host::Keyed { key, .. } if !carries_key(&request, key) => (
            401,
            "application/json",
            serde_json::json!({"error": {"message": "Invalid API key", "code": 401}}).to_string(),
        ),
        Host::Keyed { model, .. } if request.method() == &Method::Get => (
            200,
            "application/json",
            serde_json::json!({
                "object": "list",
                "data": [{"id": model, "object": "model"}],
            })
            .to_string(),
        ),
        Host::Keyed { model, answer, .. } => (200, "text/event-stream", chat_sse(model, answer)),
        Host::Ollama { tag } => (
            200,
            "application/json",
            if url.ends_with("/api/tags") {
                serde_json::json!({"models": [{
                    "name": tag,
                    "model": tag,
                    "capabilities": ["completion"],
                }]})
            } else if url.ends_with("/api/show") {
                serde_json::json!({"capabilities": ["completion"]})
            } else {
                serde_json::json!({"object": "list", "data": [{"id": tag, "object": "model"}]})
            }
            .to_string(),
        ),
    };
    let response = Response::from_string(text)
        .with_status_code(status)
        .with_header(Header::from_bytes("content-type", content_type).expect("content type"))
        .with_header(Header::from_bytes("connection", "close").expect("close header"));
    let _ = request.respond(response);
}

fn carries_key(request: &Request, key: &str) -> bool {
    let expected = format!("Bearer {key}");
    request.headers().iter().any(|header| {
        header.field.equiv("authorization") && header.value.as_str() == expected.as_str()
    })
}

fn chat_sse(model: &str, answer: &str) -> String {
    let line = |choices: serde_json::Value| {
        format!(
            "data: {}\n\n",
            serde_json::json!({
                "id": "chatcmpl-first-run",
                "object": "chat.completion.chunk",
                "model": model,
                "choices": choices,
            })
        )
    };
    [
        line(serde_json::json!([
            {"index": 0, "delta": {"content": answer}, "finish_reason": null}
        ])),
        line(serde_json::json!([
            {"index": 0, "delta": {}, "finish_reason": "stop"}
        ])),
        "data: [DONE]\n\n".to_string(),
    ]
    .concat()
}
