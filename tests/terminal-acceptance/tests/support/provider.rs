use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};

pub const MODEL: &str = "deepseek-v4-pro";
pub const OTHER_MODEL: &str = "deepseek-v4-flash";
pub const FOLLOW_UP: &str = "Check the fixture:answer followup";
pub const PROMPT_TOKENS: u64 = 250_000;

#[derive(Default)]
struct Shared {
    stop: AtomicBool,
    gate_open: AtomicBool,
    requests: Mutex<Vec<Value>>,
}

pub struct Provider {
    address: SocketAddr,
    shared: Arc<Shared>,
    acceptor: Option<std::thread::JoinHandle<()>>,
}

impl Provider {
    pub fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind the fixture provider");
        let address = listener.local_addr().expect("fixture provider address");
        let shared = Arc::new(Shared::default());
        let served = Arc::clone(&shared);
        let acceptor = std::thread::spawn(move || {
            for stream in listener.incoming() {
                if served.stop.load(Ordering::Acquire) {
                    break;
                }
                let Ok(stream) = stream else { continue };
                let served = Arc::clone(&served);
                std::thread::spawn(move || {
                    let _ = serve(stream, &served);
                });
            }
        });
        Self {
            address,
            shared,
            acceptor: Some(acceptor),
        }
    }

    pub fn origin(&self) -> String {
        format!("http://{}", self.address)
    }

    pub fn open_gate(&self) {
        self.shared.gate_open.store(true, Ordering::Release);
    }

    pub fn suggestion_count(&self) -> usize {
        self.shared
            .requests
            .lock()
            .expect("fixture request log")
            .iter()
            .filter(|request| is_suggestion(request))
            .count()
    }

    pub fn summary_requests(&self) -> usize {
        self.shared
            .requests
            .lock()
            .expect("fixture request log")
            .iter()
            .filter(|request| summarizes_history(request))
            .count()
    }

    pub fn turns(&self) -> Vec<Value> {
        self.shared
            .requests
            .lock()
            .expect("fixture request log")
            .iter()
            .filter(|request| offers_tools(request))
            .cloned()
            .collect()
    }

    pub fn last_prompt(&self) -> String {
        self.turns().last().map(last_user_text).unwrap_or_default()
    }

    pub fn tool_results(&self) -> Vec<String> {
        self.turns()
            .iter()
            .flat_map(|request| request["messages"].as_array().cloned().unwrap_or_default())
            .filter(|message| message["role"] == "tool")
            .map(|message| content_text(&message["content"]))
            .collect()
    }

    pub fn turns_with(&self, text: &str) -> usize {
        self.turns()
            .iter()
            .filter(|request| last_user_text(request).contains(text))
            .count()
    }
}

impl Drop for Provider {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Release);
        let _ = TcpStream::connect(self.address);
        if let Some(acceptor) = self.acceptor.take() {
            let _ = acceptor.join();
        }
    }
}

fn is_suggestion(request: &Value) -> bool {
    !offers_tools(request)
        && request["stream"] == false
        && request["max_tokens"] == 64
        && last_user_text(request).contains("fixture:answer predict")
}

fn summarizes_history(request: &Value) -> bool {
    request["messages"]
        .to_string()
        .contains("retired-fixture-paragraph")
}

fn offers_tools(request: &Value) -> bool {
    request["tools"]
        .as_array()
        .is_some_and(|tools| !tools.is_empty())
}

fn content_text(content: &Value) -> String {
    match content {
        Value::String(text) => text.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|part| part["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

fn last_user_text(request: &Value) -> String {
    request["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .rev()
        .filter(|message| message["role"] == "user")
        .map(|message| content_text(&message["content"]))
        .find(|text| text.contains("fixture:"))
        .unwrap_or_default()
}

fn directive(request: &Value) -> (String, String) {
    let text = last_user_text(request);
    let Some((_, rest)) = text.split_once("fixture:") else {
        return ("answer".to_string(), String::new());
    };
    let mut words = rest.split_whitespace();
    (
        words.next().unwrap_or("answer").to_string(),
        words.next().unwrap_or_default().to_string(),
    )
}

fn serve(stream: TcpStream, shared: &Shared) -> std::io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut stream = stream;
    let mut request_line = String::new();
    if reader.read_line(&mut request_line)? == 0 {
        return Ok(());
    }
    let mut length = 0usize;
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header)? == 0 || header.trim_end().is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':')
            && name.eq_ignore_ascii_case("content-length")
        {
            length = value.trim().parse().unwrap_or(0);
        }
    }
    let mut body = vec![0u8; length.min(32 * 1024 * 1024)];
    reader.read_exact(&mut body)?;
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or_default();
    let path = parts.next().unwrap_or_default();
    if method == "GET" && path.ends_with("/models") {
        let models = [MODEL, OTHER_MODEL].map(|id| json!({"id": id, "object": "model"}));
        return respond(
            &mut stream,
            "200 OK",
            &json!({"object": "list", "data": models}),
        );
    }
    if method != "POST" || !path.ends_with("/chat/completions") {
        return respond(
            &mut stream,
            "404 Not Found",
            &json!({"error": "not served by the fixture provider"}),
        );
    }
    let request: Value = serde_json::from_slice(&body).unwrap_or_default();
    shared
        .requests
        .lock()
        .expect("fixture request log")
        .push(request.clone());
    if !request["stream"].as_bool().unwrap_or(false) {
        let content = if is_suggestion(&request) {
            FOLLOW_UP
        } else {
            "Fixture summary"
        };
        return respond(
            &mut stream,
            "200 OK",
            &json!({
                "id": "fixture", "object": "chat.completion", "model": MODEL,
                "choices": [{"index": 0, "message": {"role": "assistant", "content": content},
                             "finish_reason": "stop"}],
                "usage": usage(100)
            }),
        );
    }
    stream.write_all(
        b"HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n",
    )?;
    stream.flush()?;
    if summarizes_history(&request) {
        delta(&mut stream, &json!({"content": "Fixture summary"}))?;
        return finish(&mut stream, "stop", 100);
    }
    if !offers_tools(&request) {
        delta(&mut stream, &json!({"content": "Fixture side answer"}))?;
        return finish(&mut stream, "stop", 100);
    }
    let after_tool = request["messages"]
        .as_array()
        .and_then(|messages| messages.last())
        .is_some_and(|message| message["role"] == "tool");
    let (verb, argument) = directive(&request);
    match verb.as_str() {
        "write" if !after_tool => call_tools(
            &mut stream,
            &[(
                "write",
                json!({"path": argument, "content": "written by the fixture\n"}),
            )],
        ),
        "conflict" if !after_tool => {
            let start = |name: &str, root: &str| {
                json!({"action": "start", "type": "implement", "name": name, "write_roots": [root],
                       "prompt": format!("fixture:gate {name}")})
            };
            call_tools(
                &mut stream,
                &[
                    ("agent", start("first-writer", "shared")),
                    ("agent", start("second-writer", "shared/nested")),
                ],
            )
        }
        "short" => {
            delta(&mut stream, &json!({"content": "ZX9"}))?;
            finish(&mut stream, "stop", PROMPT_TOKENS)
        }
        "stream" | "resize" => {
            let lines: usize = argument.parse().unwrap_or(40);
            for line in 1..=lines {
                while verb == "resize" && line == 10 && !shared.gate_open.load(Ordering::Acquire) {
                    if shared.stop.load(Ordering::Acquire) {
                        return Ok(());
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
                if shared.stop.load(Ordering::Acquire) {
                    return Ok(());
                }
                delta(
                    &mut stream,
                    &json!({"content": format!("streamed line {line} of {lines}\n\n")}),
                )?;
                std::thread::sleep(Duration::from_millis(15));
            }
            finish(&mut stream, "stop", PROMPT_TOKENS)
        }
        "gate" => {
            delta(&mut stream, &json!({"content": "fixture is waiting\n\n"}))?;
            while !shared.gate_open.load(Ordering::Acquire) {
                if shared.stop.load(Ordering::Acquire) {
                    return Ok(());
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            delta(&mut stream, &json!({"content": "fixture gate opened"}))?;
            finish(&mut stream, "stop", PROMPT_TOKENS)
        }
        _ => {
            let answer = if argument.is_empty() {
                "fixture answer".to_string()
            } else {
                format!("fixture answer {argument}")
            };
            delta(&mut stream, &json!({"content": answer}))?;
            finish(&mut stream, "stop", PROMPT_TOKENS)
        }
    }
}

fn call_tools(stream: &mut TcpStream, calls: &[(&str, Value)]) -> std::io::Result<()> {
    let calls: Vec<_> = calls
        .iter()
        .enumerate()
        .map(|(index, (name, arguments))| {
            json!({"index": index, "id": format!("call_fixture_{index}"), "type": "function",
                   "function": {"name": name, "arguments": arguments.to_string()}})
        })
        .collect();
    delta(stream, &json!({"tool_calls": calls}))?;
    finish(stream, "tool_calls", PROMPT_TOKENS)
}

fn usage(prompt: u64) -> Value {
    json!({"prompt_tokens": prompt, "completion_tokens": 10, "total_tokens": prompt + 10})
}

fn chunk(stream: &mut TcpStream, choice: &Value, usage: Option<Value>) -> std::io::Result<()> {
    let mut chunk = json!({
        "id": "fixture", "object": "chat.completion.chunk", "model": MODEL, "choices": [choice]
    });
    if let Some(usage) = usage {
        chunk["usage"] = usage;
    }
    stream.write_all(format!("data: {chunk}\n\n").as_bytes())?;
    stream.flush()
}

fn delta(stream: &mut TcpStream, delta: &Value) -> std::io::Result<()> {
    chunk(
        stream,
        &json!({"index": 0, "delta": delta, "finish_reason": null}),
        None,
    )
}

fn finish(stream: &mut TcpStream, reason: &str, prompt: u64) -> std::io::Result<()> {
    chunk(
        stream,
        &json!({"index": 0, "delta": {}, "finish_reason": reason}),
        Some(usage(prompt)),
    )?;
    stream.write_all(b"data: [DONE]\n\n")?;
    stream.flush()
}

fn respond(stream: &mut TcpStream, status: &str, body: &Value) -> std::io::Result<()> {
    let body = body.to_string();
    stream.write_all(
        format!(
            "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        )
        .as_bytes(),
    )?;
    stream.flush()
}
