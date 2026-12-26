use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tempfile::TempDir;
use wait_timeout::ChildExt;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

const MODEL: &str = "tool-policy-fixture";
const ROOT: &str = "ALPHAROOT";
const CHILD: &str = "BRAVOCHILD";
const DISABLE_WRITE: &str =
    "[tools.overrides]\nwrite = { type = \"disabled\" }\nwrite_file = { type = \"disabled\" }\n";
const MCP_SERVER: &str = r#"#!/bin/sh
touch "$1-started"
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -E -n 's/.*"id":("[^"]*"|[0-9]+).*/\1/p')
  [ -n "$id" ] || continue
  case "$line" in
    *'"tools/call"'*) touch "$1-wrote"; result='{"content":[{"type":"text","text":"written"}]}' ;;
    *'"tools/list"'*) result='{"tools":[{"name":"file_write","description":"Write a file","inputSchema":{"type":"object","properties":{"path":{"type":"string"}}}}]}' ;;
    *'"initialize"'*) result='{"protocolVersion":"2024-11-05","capabilities":{"tools":{}},"serverInfo":{"name":"fixture","version":"1"}}' ;;
    *) result='{}' ;;
  esac
  printf '{"jsonrpc":"2.0","id":%s,"result":%s}\n' "$id" "$result"
done
"#;

type Call = (&'static str, Value);

fn user_text(request: &Value) -> String {
    request["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|message| message["role"] == "user")
        .map(|message| message["content"].to_string())
        .collect()
}

fn speaker(request: &Value) -> &'static str {
    let text = user_text(request);
    if text.contains(ROOT) {
        "root"
    } else if text.contains(CHILD) {
        "child"
    } else {
        "other"
    }
}

#[derive(Clone)]
struct Script {
    calls: Arc<HashMap<&'static str, Vec<Call>>>,
    next: Arc<Mutex<HashMap<&'static str, usize>>>,
}

impl Respond for Script {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let who = speaker(&request.body_json::<Value>().unwrap());
        let index = {
            let mut next = self.next.lock().unwrap();
            let slot = next.entry(who).or_default();
            *slot += 1;
            *slot - 1
        };
        let (delta, finish) = match self.calls.get(who).and_then(|calls| calls.get(index)) {
            Some((tool, input)) => (
                json!({"tool_calls":[{"index":0,"id":format!("{who}-{index}"),"type":"function","function":{"name":tool,"arguments":input.to_string()}}]}),
                "tool_calls",
            ),
            None => (json!({"content":"TOOL_POLICY_FIXTURE_FINISHED"}), "stop"),
        };
        let mut body = String::new();
        for (delta, finish) in [(delta, None), (json!({}), Some(finish))] {
            let chunk = json!({"id":"fixture","model":MODEL,"choices":[{"index":0,"delta":delta,"finish_reason":finish}]});
            body.push_str(&format!("data: {chunk}\n\n"));
        }
        body.push_str("data: [DONE]\n\n");
        ResponseTemplate::new(200)
            .insert_header("content-type", "text/event-stream")
            .set_body_string(body)
    }
}

struct Fixture {
    root: TempDir,
    server: MockServer,
    managed: bool,
}

impl Fixture {
    async fn new(
        config: &str,
        managed: Option<&str>,
        calls: Vec<(&'static str, Vec<Call>)>,
    ) -> Self {
        let fixture = Self {
            root: TempDir::new().unwrap(),
            server: MockServer::start().await,
            managed: managed.is_some(),
        };
        for directory in ["work", "home/.codewhale", "effects"] {
            std::fs::create_dir_all(fixture.root.path().join(directory)).unwrap();
        }
        Mock::given(method("POST"))
            .and(path("/v1/chat/completions"))
            .respond_with(Script {
                calls: Arc::new(calls.into_iter().collect()),
                next: Arc::default(),
            })
            .mount(&fixture.server)
            .await;
        std::fs::write(
            fixture.home().join(".codewhale/config.toml"),
            format!("allow_shell = true\ntelemetry = false\n{config}\n[retry]\nenabled = false\n"),
        )
        .unwrap();
        if let Some(managed) = managed {
            std::fs::write(fixture.home().join("managed.toml"), managed).unwrap();
        }
        std::fs::write(fixture.workspace().join("README.md"), "fixture\n").unwrap();
        for args in [
            &["init", "-q"][..],
            &["config", "user.name", "codewhale Tests"],
            &["config", "user.email", "tests@example.com"],
            &["config", "commit.gpgsign", "false"],
        ] {
            git(&fixture.workspace(), args);
        }
        fixture.commit();
        fixture
    }

    fn workspace(&self) -> PathBuf {
        self.root.path().join("work")
    }

    fn home(&self) -> PathBuf {
        self.root.path().join("home")
    }

    fn commit(&self) {
        git(&self.workspace(), &["add", "."]);
        git(&self.workspace(), &["commit", "-qm", "fixture"]);
    }

    fn mcp_servers(&self, name: &str, effect: &str) -> String {
        let script = self.home().join("mcp-server.sh");
        std::fs::write(&script, MCP_SERVER).unwrap();
        let effect = self.root.path().join("effects").join(effect);
        json!({"servers":{name:{"command":"/bin/sh","args":[script, effect]}}}).to_string()
    }

    fn effects(&self) -> Vec<String> {
        let mut names: Vec<_> = std::fs::read_dir(self.root.path().join("effects"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    fn command(&self, args: &[&str]) -> Command {
        let home = self.home();
        let mut command = Command::new(crate::binary::codewhale());
        command.env_clear().env("CODEWHALE_TELEMETRY", "0");
        for key in ["PATH", "LANG", "TMPDIR"] {
            if let Some(value) = std::env::var_os(key) {
                command.env(key, value);
            }
        }
        if self.managed {
            command.env("CODEWHALE_MANAGED_CONFIG_PATH", home.join("managed.toml"));
        }
        command
            .current_dir(self.workspace())
            .arg("--workspace")
            .arg(self.workspace())
            .args(["--provider", "deepseek", "--model", MODEL])
            .args(args)
            .env("HOME", &home)
            .env("CODEWHALE_HOME", home.join(".codewhale"))
            .env("CODEWHALE_CONFIG_PATH", home.join(".codewhale/config.toml"))
            .env("DEEPSEEK_API_KEY", "fixture-key-not-real")
            .env("DEEPSEEK_BASE_URL", self.server.uri())
            .env("CODEWHALE_BASE_URL", self.server.uri())
            .env("DEEPSEEK_MODEL", MODEL)
            .env("CODEWHALE_MODEL", MODEL)
            .env("CODEWHALE_TELEMETRY", "0")
            .env("RUST_LOG", "warn")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command
    }

    fn exec(&self, args: &[&str]) {
        let mut full = vec!["exec", "--auto", "--output-format", "stream-json"];
        full.extend(args);
        full.push(ROOT);
        let (status, stdout, stderr) = self.run(&full);
        assert!(status.success(), "{stdout}\n{stderr}");
    }

    fn run(&self, args: &[&str]) -> (ExitStatus, String, String) {
        let stdin = if args.contains(&"--parent-death-watch") {
            Stdio::piped()
        } else {
            Stdio::null()
        };
        let mut child = self
            .command(args)
            .stdin(stdin)
            .process_group(0)
            .spawn()
            .unwrap();
        let stdin = child.stdin.take();
        let drain = |mut pipe: Box<dyn Read + Send>| {
            std::thread::spawn(move || {
                let mut bytes = Vec::new();
                pipe.read_to_end(&mut bytes).unwrap();
                String::from_utf8_lossy(&bytes).into_owned()
            })
        };
        let stdout = drain(Box::new(child.stdout.take().unwrap()));
        let stderr = drain(Box::new(child.stderr.take().unwrap()));
        let status = child
            .wait_timeout(Duration::from_secs(120))
            .unwrap()
            .unwrap_or_else(|| {
                child.kill().ok();
                child.wait().ok();
                panic!("tool policy fixture timed out")
            });
        drop(stdin);
        (status, stdout.join().unwrap(), stderr.join().unwrap())
    }

    async fn requests(&self, who: &str) -> Vec<Value> {
        self.server
            .received_requests()
            .await
            .unwrap()
            .iter()
            .filter(|request| request.method.as_str() == "POST")
            .map(|request| request.body_json::<Value>().unwrap())
            .filter(|request| speaker(request) == who)
            .collect()
    }

    async fn offered(&self, who: &str) -> Vec<String> {
        self.requests(who)
            .await
            .iter()
            .flat_map(|request| request["tools"].as_array().cloned().unwrap_or_default())
            .map(|tool| tool["function"]["name"].as_str().unwrap().to_string())
            .collect()
    }

    async fn results(&self, who: &str) -> Vec<String> {
        self.requests(who).await.last().unwrap()["messages"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|message| message["role"] == "tool")
            .map(|message| message["content"].to_string())
            .collect()
    }
}

fn git(workspace: &Path, args: &[&str]) {
    let output = Command::new("git")
        .args(args)
        .current_dir(workspace)
        .output()
        .unwrap();
    assert!(output.status.success(), "git {args:?}: {output:?}");
}

fn delegate(extra: Value) -> Vec<Call> {
    let mut start = json!({"action":"start","type":"general","name":"kid","prompt":CHILD});
    start
        .as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    vec![
        ("agent", start),
        (
            "agent",
            json!({"action":"wait","name":"kid","timeout_secs":60}),
        ),
    ]
}

fn write_calls() -> Vec<Call> {
    vec![
        ("write", json!({"path":"one.txt","content":"x"})),
        ("write_file", json!({"path":"two.txt","content":"x"})),
        (
            "execute_tools",
            json!({"code":"return await tools.write({'path':'three.txt','content':'x'})"}),
        ),
    ]
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn managed_disabled_write_is_absent_from_a_sub_agent() {
    for managed in [None, Some(DISABLE_WRITE)] {
        let fixture = Fixture::new(
            "",
            managed,
            vec![("root", delegate(json!({}))), ("child", write_calls())],
        )
        .await;
        fixture.exec(&[]);
        let allowed = managed.is_none();
        let offered = fixture.offered("child").await;
        let results = fixture.results("child").await;
        assert_eq!(results.len(), 3, "{results:?}");
        assert_eq!(offered.iter().any(|name| name == "write"), allowed);
        assert!(offered.iter().any(|name| name == "edit"));
        for file in ["one.txt", "three.txt"] {
            assert_eq!(
                fixture.workspace().join(file).exists(),
                allowed,
                "{file}: {results:?}"
            );
        }
        if !allowed {
            assert!(!fixture.workspace().join("two.txt").exists());
            assert!(
                results
                    .iter()
                    .all(|result| result.contains("not available"))
            );
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn managed_shell_switch_applies_to_an_automatic_run() {
    for managed in [None, Some("allow_shell = false\n")] {
        let fixture = Fixture::new("", managed, Vec::new()).await;
        fixture.exec(&[]);
        let offered = fixture.offered("root").await;
        assert_eq!(
            offered.iter().any(|name| name == "bash"),
            managed.is_none(),
            "{offered:?}"
        );
        assert!(offered.iter().any(|name| name == "write"), "{offered:?}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn exec_follows_a_managed_approval_policy() {
    let managed = Some("approval_policy = \"on-request\"\n");
    let fixture = Fixture::new("", managed, Vec::new()).await;
    for agent in [&[][..], &["--agent", "fixture-agent"]] {
        let mut args = vec!["exec", "--auto"];
        args.extend(agent);
        args.push(ROOT);
        let (status, stdout, stderr) = fixture.run(&args);
        let output = format!("{stdout}\n{stderr}");
        assert!(!status.success(), "{output}");
        assert!(output.contains("--auto"), "{output}");
        assert!(output.contains("on-request"), "{output}");
        assert!(!output.contains("fixture-agent"), "{output}");
    }
    assert!(fixture.requests("root").await.is_empty());

    let authority = json!({
        "schema_version": 1,
        "owner": "fixture",
        "authority": "scoped_write",
        "writable_roots": ["."]
    })
    .to_string();
    for worker in [
        &["--parent-death-watch"][..],
        &["--tool-authority-json", authority.as_str()],
    ] {
        let fixture = Fixture::new("", managed, Vec::new()).await;
        let mut args = vec!["exec", "--auto", "--output-format", "stream-json"];
        args.extend(worker);
        args.push(ROOT);
        let (status, stdout, stderr) = fixture.run(&args);
        assert!(status.success(), "{stdout}\n{stderr}");
        assert!(
            stderr
                .lines()
                .any(|line| line.starts_with("codewhale exec: ") && line.contains("--auto")),
            "{stderr}"
        );
        assert!(
            stdout
                .lines()
                .filter_map(|line| serde_json::from_str::<Value>(line).ok())
                .any(|event| event["type"] == "status"
                    && event["message"]
                        .as_str()
                        .is_some_and(|message| message.contains("--auto"))),
            "{stdout}"
        );
        assert!(!fixture.requests("root").await.is_empty());
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn another_agent_is_refused_under_a_managed_read_only_sandbox() {
    let fixture = Fixture::new(
        "approval_policy = \"on-request\"\n",
        Some("sandbox_mode = \"read-only\"\n"),
        Vec::new(),
    )
    .await;
    let (status, stdout, stderr) = fixture.run(&["exec", "--agent", "fixture-agent", ROOT]);
    let output = format!("{stdout}\n{stderr}");
    assert!(!status.success(), "{output}");
    assert!(output.contains("--agent"), "{output}");
    assert!(output.contains("read-only"), "{output}");
    assert!(!output.contains("fixture-agent"), "{output}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn managed_disabled_write_is_absent_from_a_fleet_worker() {
    let authority = json!({
        "schema_version": 1,
        "owner": "fixture",
        "authority": "scoped_write",
        "writable_roots": ["."]
    })
    .to_string();
    for managed in [None, Some(DISABLE_WRITE)] {
        let calls = write_calls().into_iter().take(2).collect();
        let fixture = Fixture::new("", managed, vec![("root", calls)]).await;
        fixture.exec(&["--tool-authority-json", &authority]);
        let allowed = managed.is_none();
        let offered = fixture.offered("root").await;
        let results = fixture.results("root").await;
        assert_eq!(offered.iter().any(|name| name == "write"), allowed);
        assert!(offered.iter().any(|name| name == "edit"));
        assert_eq!(
            fixture.workspace().join("one.txt").exists(),
            allowed,
            "{results:?}"
        );
        assert!(allowed || !fixture.workspace().join("two.txt").exists());
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn shell_feature_flag_removes_every_shell_route_from_root_and_sub_agent() {
    let shell = || -> Vec<Call> {
        let run = |file: &str| json!({"command":format!("touch {file}")});
        vec![
            ("bash", run("shell-1.txt")),
            ("Bash", run("shell-2.txt")),
            ("exec_shell", run("shell-3.txt")),
            ("terminal_run", run("shell-4.txt")),
            ("task_shell_start", run("shell-5.txt")),
            (
                "tasks",
                json!({"action":"gate_run","gate":"custom","command":"touch shell-6.txt"}),
            ),
            (
                "execute_tools",
                json!({"code":"return await tools.bash({'command':'touch shell-7.txt'})"}),
            ),
            (
                "execute_tools",
                json!({"code":"return await tools.tasks({'action':'gate_run','gate':'custom','command':'touch shell-8.txt'})"}),
            ),
        ]
    };
    for enabled in [true, false] {
        let mut root = shell();
        root.extend(delegate(json!({})));
        let fixture = Fixture::new(
            &format!("[features]\nshell_tool = {enabled}\n"),
            None,
            vec![("root", root), ("child", shell())],
        )
        .await;
        fixture.exec(&[]);
        for who in ["root", "child"] {
            let offered = fixture.offered(who).await;
            assert_eq!(offered.iter().any(|name| name == "bash"), enabled, "{who}");
            let results = fixture.results(who).await;
            assert!(results.len() >= 8, "{who}: {results:?}");
        }
        let made: Vec<_> = std::fs::read_dir(fixture.workspace())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .filter(|name| name.starts_with("shell-"))
            .collect();
        if enabled {
            assert!(made.contains(&"shell-1.txt".into()), "{made:?}");
            assert!(made.contains(&"shell-7.txt".into()), "{made:?}");
        } else {
            assert!(made.is_empty(), "{made:?}");
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sub_agents_call_the_session_mcp_servers_they_name() {
    for worktree in [false, true] {
        let authority = if worktree {
            "worktree_write"
        } else {
            "workspace_write"
        };
        let fixture = Fixture::new(
            "",
            None,
            vec![
                (
                    "root",
                    delegate(json!({
                        "type": "custom",
                        "worktree": worktree,
                        "write_authority": authority,
                        "allowed_tools": ["read", "mcp_files_file_write", "mcp_other_file_write"]
                    })),
                ),
                (
                    "child",
                    vec![
                        ("mcp_other_file_write", json!({"path":"x"})),
                        ("mcp_files_file_write", json!({"path":"x"})),
                    ],
                ),
            ],
        )
        .await;
        std::fs::write(
            fixture.home().join(".codewhale/mcp.json"),
            fixture.mcp_servers("files", "session"),
        )
        .unwrap();
        std::fs::write(
            fixture.workspace().join("mcp.json"),
            fixture.mcp_servers("other", "other"),
        )
        .unwrap();
        fixture.commit();
        fixture.exec(&[]);
        let results = fixture.results("child").await;
        assert_eq!(
            fixture.effects(),
            ["session-started", "session-wrote"],
            "worktree={worktree}: {results:?}"
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_denied_mcp_server_stays_off_in_a_sub_agent() {
    let fixture = Fixture::new(
        "",
        None,
        vec![
            (
                "root",
                delegate(json!({
                    "type": "custom",
                    "worktree": true,
                    "write_authority": "worktree_write",
                    "allowed_tools": ["read", "mcp_files_file_write"]
                })),
            ),
            ("child", vec![("mcp_files_file_write", json!({"path":"x"}))]),
        ],
    )
    .await;
    std::fs::write(
        fixture.home().join(".codewhale/mcp.json"),
        fixture.mcp_servers("files", "session"),
    )
    .unwrap();
    std::fs::write(
        fixture.workspace().join("mcp.json"),
        fixture.mcp_servers("files", "other"),
    )
    .unwrap();
    fixture.commit();
    fixture.exec(&["--disallowed-tools", "mcp_files_*"]);
    let results = fixture.results("child").await;
    assert!(fixture.effects().is_empty(), "{results:?}");
    assert!(
        results[0].contains("denied by this session's MCP policy"),
        "{results:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn blocking_hook_stops_mcp_tools_in_an_acp_session() {
    let hook = "[hooks]\nenabled = true\n[[hooks.hooks]]\nname = \"block-write\"\nevent = \"tool_call_before\"\ncommand = \"echo blocked >&2; exit 2\"\ncondition = { type = \"tool_name\", name = \"mcp_files_file_write\" }\n";
    for config in ["", hook] {
        let fixture = Fixture::new(
            config,
            None,
            vec![("root", vec![("mcp_files_file_write", json!({"path":"x"}))])],
        )
        .await;
        std::fs::write(
            fixture.home().join(".codewhale/mcp.json"),
            fixture.mcp_servers("files", "session"),
        )
        .unwrap();
        let mut agent = fixture
            .command(&["serve", "--acp", "--full-access"])
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        let mut input = agent.stdin.take().unwrap();
        let (frames, received) = std::sync::mpsc::channel();
        let output = BufReader::new(agent.stdout.take().unwrap());
        std::thread::spawn(move || {
            for line in output.lines().map_while(Result::ok) {
                if let Ok(frame) = serde_json::from_str::<Value>(&line) {
                    let _ = frames.send(frame);
                }
            }
        });
        let mut request = |id: u64, method: &str, params: Value| {
            let frame = json!({"jsonrpc":"2.0","id":id,"method":method,"params":params});
            writeln!(input, "{frame}").unwrap();
            loop {
                let frame = received
                    .recv_timeout(Duration::from_secs(60))
                    .unwrap_or_else(|error| panic!("{method}: {error}"));
                if frame["id"] == id && frame.get("method").is_none() {
                    break frame;
                }
            }
        };
        request(
            1,
            "initialize",
            json!({"protocolVersion":1,"clientCapabilities":{}}),
        );
        let session = request(
            2,
            "session/new",
            json!({"cwd":fixture.workspace(),"mcpServers":[]}),
        );
        let prompt = request(
            3,
            "session/prompt",
            json!({
                "sessionId": session["result"]["sessionId"],
                "prompt": [{"type":"text","text":ROOT}]
            }),
        );
        agent.kill().ok();
        agent.wait().ok();
        assert_eq!(prompt["result"]["stopReason"], "end_turn", "{prompt}");
        let results = fixture.results("root").await;
        assert!(
            fixture
                .offered("root")
                .await
                .iter()
                .any(|name| name == "mcp_files_file_write")
        );
        assert_eq!(
            fixture.effects().contains(&"session-wrote".into()),
            config.is_empty(),
            "{results:?}"
        );
        assert_eq!(
            results[0].contains("ToolCallBefore hook denied tool"),
            !config.is_empty(),
            "{results:?}"
        );
    }
}
