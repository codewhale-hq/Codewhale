use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use codewhale_workflow_py::testing::{FakeDriver, FakeReply};
use codewhale_workflow_py::{
    DriverError, ProgressEvent, SpawnedTask, TaskCompletion, TaskRequest, WorkflowDriver,
    WorkflowPyError, WorkflowRunCancel, WorkflowVm, normalize_task_cwd, normalize_task_cwd_in,
    validate_workflow_source,
};
use serde_json::{Value, json};
use tokio::sync::oneshot;

#[tokio::test]
async fn basic_task_and_args_with_main_entrypoint() {
    let driver = Arc::new(FakeDriver::new());
    driver.on(
        "Audit auth",
        FakeReply::Complete("hello from worker".into()),
    );

    let script = r#"
async def main(args):
    phase("Scout")
    print("starting", args["topic"])
    res = await task(prompt=f"Audit {args['topic']}", label="scout", role="explore")
    return {"topic": args["topic"], "reply": res}
"#;
    let out = WorkflowVm::new()
        .run_script(script, json!({"topic": "auth"}), driver.clone())
        .await
        .expect("workflow should succeed");

    assert_eq!(out, json!({"topic": "auth", "reply": "hello from worker"}));
    let events = driver.events();
    assert!(events.contains(&ProgressEvent::Phase {
        title: "Scout".to_string()
    }));
    assert!(events.contains(&ProgressEvent::Log {
        message: "starting auth".to_string()
    }));
    assert_eq!(driver.requests().len(), 1);
    assert_eq!(driver.requests()[0].role.as_deref(), Some("explore"));
}

#[tokio::test]
async fn top_level_await_and_result_variable() {
    let driver = Arc::new(FakeDriver::new());
    driver.on("first", FakeReply::Complete("a".into()));
    driver.on("second", FakeReply::Complete("b".into()));

    let script = r#"
a, b = await parallel([
    task(prompt="first", label="a", role="explore"),
    task(prompt="second", label="b", role="explore"),
])
result = {"a": a, "b": b}
"#;
    let out = WorkflowVm::new()
        .run_script(script, Value::Null, driver.clone())
        .await
        .expect("top-level await should succeed");
    assert_eq!(out, json!({"a": "a", "b": "b"}));
}

#[tokio::test]
async fn parallel_settled_drops_failed_slot_and_reports_event() {
    let driver = Arc::new(FakeDriver::new());
    driver.on("slot-1", FakeReply::Complete("ok-1".into()));
    driver.on("slot-2", FakeReply::Fail("boom".into()));
    driver.on("slot-3", FakeReply::Complete("ok-3".into()));

    let script = r#"
async def main(_args):
    return await parallel([
        task(prompt="slot-1", label="s1"),
        task(prompt="slot-2", label="s2"),
        task(prompt="slot-3", label="s3"),
    ])
"#;
    let out = WorkflowVm::new()
        .run_script(script, Value::Null, driver.clone())
        .await
        .expect("settled parallel should succeed");
    assert_eq!(out, json!(["ok-1", null, "ok-3"]));
    assert!(driver.events().iter().any(|ev| matches!(
        ev,
        ProgressEvent::FanoutSlotDropped {
            construct,
            kind,
            slot: 1
        } if construct == "parallel" && kind == "agent"
    )));
}

#[tokio::test]
async fn parallel_partial_keeps_structured_error() {
    let driver = Arc::new(FakeDriver::new());
    driver.on("one", FakeReply::Complete("ok".into()));
    driver.on("two", FakeReply::Fail("nope".into()));

    let script = r#"
async def main(_args):
    return await parallel([
        task(prompt="one"),
        task(prompt="two"),
    ], mode="partial")
"#;
    let out = WorkflowVm::new()
        .run_script(script, Value::Null, driver.clone())
        .await
        .expect("partial mode should resolve");
    assert_eq!(out[0], json!("ok"));
    assert_eq!(out[1]["__taskError"]["index"], json!(1));
    assert_eq!(out[1]["__taskError"]["kind"], json!("agent"));
}

#[tokio::test]
async fn parallel_fail_fast_cancels_sibling_tasks() {
    let driver = Arc::new(FakeDriver::new());
    driver.on("fast-fail", FakeReply::Fail("boom".into()));
    driver.on("slow-peer", FakeReply::Never);

    let script = r#"
async def main(_args):
    return await parallel([
        lambda: task(prompt="fast-fail"),
        lambda: task(prompt="slow-peer"),
    ], mode="fail-fast")
"#;
    let err = WorkflowVm::new()
        .run_script(script, Value::Null, driver.clone())
        .await
        .expect_err("fail-fast should error");
    assert!(matches!(err, WorkflowPyError::Script(_)), "got {err:?}");
    assert!(!driver.cancelled_tasks().is_empty());
}

#[tokio::test]
async fn parallel_all_slots_failed_emits_event() {
    let driver = Arc::new(FakeDriver::new());
    driver.on("f1", FakeReply::Fail("e1".into()));
    driver.on("f2", FakeReply::Fail("e2".into()));

    let script = r#"
async def main(_args):
    return await parallel([task(prompt="f1"), task(prompt="f2")])
"#;
    let out = WorkflowVm::new()
        .run_script(script, Value::Null, driver.clone())
        .await
        .expect("settled returns nulls");
    assert_eq!(out, json!([null, null]));
    assert!(
        driver
            .events()
            .contains(&ProgressEvent::FanoutAllSlotsFailed {
                construct: "parallel".to_string(),
                failed: 2,
                total: 2,
            })
    );
}

#[tokio::test]
async fn parallel_accepts_callables_and_asyncio_gather_works() {
    let driver = Arc::new(FakeDriver::new());
    driver.on("px", FakeReply::Complete("x".into()));
    driver.on("py", FakeReply::Complete("y".into()));
    driver.on("pz", FakeReply::Complete("z".into()));

    let script = r#"
import asyncio

async def main(_args):
    p = await parallel([
        lambda: task(prompt="px"),
        lambda: task(prompt="py"),
    ])
    g = list(await asyncio.gather(task(prompt="pz")))
    return {"p": p, "g": g}
"#;
    let out = WorkflowVm::new()
        .run_script(script, Value::Null, driver.clone())
        .await
        .expect("callables and gather should work");
    assert_eq!(out, json!({"p": ["x", "y"], "g": ["z"]}));
}

#[tokio::test]
async fn pipeline_chains_stages_per_item() {
    let driver = Arc::new(FakeDriver::new());
    driver.on("draft a", FakeReply::Complete("draft-a".into()));
    driver.on("draft b", FakeReply::Complete("draft-b".into()));
    driver.on("finalize draft-a", FakeReply::Complete("final-a".into()));
    driver.on("finalize draft-b", FakeReply::Complete("final-b".into()));

    let script = r#"
async def main(_args):
    return await pipeline(
        ["a", "b"],
        [
            lambda item: task(prompt=f"draft {item}"),
            lambda prev: task(prompt=f"finalize {prev}"),
        ],
    )
"#;
    let out = WorkflowVm::new()
        .run_script(script, Value::Null, driver.clone())
        .await
        .expect("pipeline should succeed");
    assert_eq!(out, json!(["final-a", "final-b"]));
}

#[tokio::test]
async fn response_schema_validates_and_repairs_once() {
    let driver = Arc::new(FakeDriver::new());
    driver.on(
        "[schema repair 2]",
        FakeReply::Complete(r#"{"verdict": "PASS", "count": 2}"#.into()),
    );
    driver.on(
        "Return structured verdict",
        FakeReply::Complete("not json".into()),
    );

    let script = r#"
async def main(_args):
    return await task(
        prompt="Return structured verdict",
        response_schema={
            "type": "object",
            "required": ["verdict", "count"],
            "properties": {
                "verdict": {"type": "string"},
                "count": {"type": "integer"},
            },
            "additionalProperties": False,
        },
    )
"#;
    let out = WorkflowVm::new()
        .run_script(script, Value::Null, driver.clone())
        .await
        .expect("schema repair should succeed");
    assert_eq!(out, json!({"verdict": "PASS", "count": 2}));
    assert!(driver.events().iter().any(|ev| matches!(
        ev,
        ProgressEvent::TaskSchemaRepairAttempted { attempt: 1, .. }
    )));
}

#[tokio::test]
async fn sandbox_denies_os_filesystem_and_sleep_and_allows_safe_stdlib() {
    let driver = Arc::new(FakeDriver::new());

    for forbidden in [
        "import os\nresult = os.listdir('/')",
        "import os\nresult = os.environ.get('PATH')",
        "import pathlib\nresult = pathlib.Path('/etc/passwd').read_text()",
        "import time\ntime.sleep(0.01)\nresult = 1",
        "import subprocess\nresult = subprocess.run(['ls'])",
    ] {
        let err = WorkflowVm::new()
            .run_script(forbidden, Value::Null, driver.clone())
            .await
            .expect_err(&format!("expected sandbox failure for: {forbidden}"));
        assert!(
            matches!(err, WorkflowPyError::Script(_)),
            "unexpected error variant for {forbidden}: {err:?}"
        );
    }

    let safe_script = r#"
import json, re, collections, itertools, math

async def main(_args):
    counts = dict(collections.Counter(re.findall(r"[a-z]+", "foo bar foo")))
    pairs = list(itertools.islice(itertools.count(1), 3))
    return {"counts": counts, "pairs": pairs, "sq": int(math.sqrt(16)), "j": json.loads('{"k":1}')}
"#;
    let out = WorkflowVm::new()
        .run_script(safe_script, Value::Null, driver.clone())
        .await
        .expect("safe stdlib should work");
    assert_eq!(
        out,
        json!({"counts": {"foo": 2, "bar": 1}, "pairs": [1, 2, 3], "sq": 4, "j": {"k": 1}})
    );
}

struct HangingDriver;

#[async_trait]
impl WorkflowDriver for HangingDriver {
    async fn spawn_task(&self, _request: TaskRequest) -> Result<SpawnedTask, DriverError> {
        let (_tx, rx) = oneshot::channel::<TaskCompletion>();
        std::mem::forget(_tx);
        Ok(SpawnedTask {
            task_id: "hang-1".to_string(),
            completion: rx,
        })
    }

    fn cancel_all(&self) {}

    fn progress(&self, _event: ProgressEvent) {}
}

#[tokio::test]
async fn cancel_mid_flight_returns_cancelled() {
    let cancel = WorkflowRunCancel::new();
    let cancel_bg = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(25)).await;
        cancel_bg.cancel();
    });

    let err = WorkflowVm::new()
        .run_script_with_cancel(
            "async def main(_):\n    return await task(prompt='wait forever')\n",
            Value::Null,
            Arc::new(HangingDriver),
            cancel,
        )
        .await
        .expect_err("should cancel");
    assert!(matches!(err, WorkflowPyError::Cancelled), "got {err:?}");
}

#[test]
fn validate_workflow_source_and_cwd_normalization() {
    validate_workflow_source("async def main(args):\n    return args\n").expect("valid python");
    assert!(validate_workflow_source("def broken(:\n").is_err());
    assert_eq!(
        normalize_task_cwd("./crates/engine").unwrap(),
        "crates/engine"
    );
    assert!(normalize_task_cwd("../escape").is_err());
    #[cfg(windows)]
    {
        let ws = std::path::Path::new(r"C:\tmp\ws");
        assert_eq!(
            normalize_task_cwd_in(r"C:\tmp\ws\sub\dir", Some(ws)).unwrap(),
            "sub/dir"
        );
        assert_eq!(
            normalize_task_cwd_in("c:/TMP/ws/sub/dir", Some(ws)).unwrap(),
            "sub/dir"
        );
        assert!(normalize_task_cwd_in(r"C:\tmp\other", Some(ws)).is_err());
    }
    #[cfg(not(windows))]
    {
        let ws = std::path::Path::new("/tmp/ws");
        assert_eq!(
            normalize_task_cwd_in("/tmp/ws/sub/dir", Some(ws)).unwrap(),
            "sub/dir"
        );
        assert!(normalize_task_cwd_in("/tmp/other", Some(ws)).is_err());
    }
}

#[tokio::test]
async fn top_level_return_works() {
    let driver = Arc::new(FakeDriver::new());
    driver.on("ping", FakeReply::Complete("pong".into()));
    let out = WorkflowVm::new()
        .run_script(
            "res = await task(prompt='ping')\nreturn {'pong': res}\n",
            Value::Null,
            driver,
        )
        .await
        .expect("top-level return should work");
    assert_eq!(out, json!({"pong": "pong"}));
}

#[tokio::test]
async fn parallel_accepts_direct_task_coroutines_and_type_kwarg() {
    let driver = Arc::new(FakeDriver::new());
    driver.on("route check", FakeReply::Complete("ok-route".into()));
    let out = WorkflowVm::new()
        .run_script(
            "import json\nopts = json.loads('{\"prompt\":\"route check\",\"type\":\"reviewer\"}')\nres = await parallel([task(opts)])\nreturn {'child': res[0]}\n",
            json!({}),
            driver.clone(),
        )
        .await
        .expect("parallel([task(opts)]) should work");
    assert_eq!(out, json!({"child": "ok-route"}));

    let driver2 = Arc::new(FakeDriver::new());
    driver2.on("say hi", FakeReply::Complete("worker-ok".into()));
    let out2 = WorkflowVm::new()
        .run_script(
            "async def main(args):\n    phase('Check')\n    r = await task(prompt='say hi', label=args['label'], type='explore')\n    return {'reply': r}\n",
            json!({"label": "alpha"}),
            driver2,
        )
        .await
        .expect("main with type kwarg should work");
    assert_eq!(out2, json!({"reply": "worker-ok"}));
}

#[test]
fn checked_in_python_workflows_parse_cleanly() {
    for source in [
        include_str!("../../../.codewhale/workflows/issue_audit.workflow.py"),
        include_str!("../../../.codewhale/workflows/operate_best_of_n.workflow.py"),
        include_str!("../../../.codewhale/workflows/operate_evolution_search.workflow.py"),
        include_str!("../../../.codewhale/workflows/operate_parallel_scout.workflow.py"),
        include_str!("../../../.codewhale/workflows/operate_read_audit.workflow.py"),
        include_str!("../../../.codewhale/workflows/operate_staged_fix.workflow.py"),
        include_str!("../../../.codewhale/workflows/stopship.workflow.py"),
    ] {
        validate_workflow_source(source).expect("checked-in workflow should parse");
    }
}

struct MockTools;

#[async_trait::async_trait]
impl codewhale_workflow_py::ToolInvoker for MockTools {
    async fn invoke(
        &self,
        request: codewhale_workflow_py::ToolCallRequest,
    ) -> Result<codewhale_workflow_py::ToolCallResponse, DriverError> {
        match request.tool.as_str() {
            "echo" => Ok(codewhale_workflow_py::ToolCallResponse {
                ok: true,
                result: json!({"content": request.input, "metadata": null, "truncated": null}),
            }),
            "fail_tool" => Ok(codewhale_workflow_py::ToolCallResponse {
                ok: false,
                result: json!({"content": "tool boom"}),
            }),
            "denied_tool" => Err(DriverError::Rejected("denied by policy".into())),
            "tool_search" => {
                let mode = request
                    .input
                    .get("mode")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                match mode {
                    "list" | "search" | "describe" => Ok(codewhale_workflow_py::ToolCallResponse {
                        ok: true,
                        result: json!({
                            "content": {
                                "tools": [{"name": "grep_files"}, {"name": "echo"}],
                                "total": 2,
                                "truncated": false
                            },
                            "truncated": null
                        }),
                    }),
                    "load" => Ok(codewhale_workflow_py::ToolCallResponse {
                        ok: true,
                        result: json!({
                            "content": {"loaded": request.input.get("names").cloned().unwrap_or(json!([]))},
                            "truncated": null
                        }),
                    }),
                    "resolve" => {
                        let op = request
                            .input
                            .get("op")
                            .and_then(Value::as_str)
                            .unwrap_or("");
                        if op == "files" {
                            Ok(codewhale_workflow_py::ToolCallResponse {
                                ok: true,
                                result: json!({"content": {"name": "grep_files"}, "truncated": null}),
                            })
                        } else {
                            Ok(codewhale_workflow_py::ToolCallResponse {
                                ok: false,
                                result: json!({"content": format!("unknown op {op}")}),
                            })
                        }
                    }
                    _ => Err(DriverError::Rejected("unknown mode".into())),
                }
            }
            "grep_files" => Ok(codewhale_workflow_py::ToolCallResponse {
                ok: true,
                result: json!({"content": ["match.rs"], "truncated": null}),
            }),
            other => Err(DriverError::Rejected(format!("unknown tool {other}"))),
        }
    }
}

#[tokio::test]
async fn codemode_tools_call_discovery_namespace_and_logs_work() {
    let driver = Arc::new(FakeDriver::new());
    let out = WorkflowVm::new()
        .run_tools_script(
            r#"
print("hello", "world")
log("structured", {"k": 1})
a = await tools.call("echo", {"x": args["n"]})
b = await tools.call("echo", x=2)
c = await tools.echo(x=3)
listed = [t["name"] for t in await tools.list()]
searched = [t["name"] for t in await tools.search("grep", limit=5)]
described = [t["name"] for t in await tools.describe(["grep_files"])]
loaded = await tools.load(["bash"])
resolved = await tools.grep.files({"pattern": "foo"})
missing_err = ""
try:
    await tools.grep.nope({})
except Exception as e:
    missing_err = str(e)
denied_err = ""
try:
    await tools.call("denied_tool", {})
except PermissionError as e:
    denied_err = str(e)
settled = await gather(
    tools.call("echo", {"ok": True}),
    tools.call("fail_tool", {}),
    return_exceptions=True,
)
return {
    "a": a["content"]["x"],
    "b": b["content"]["x"],
    "c": c["content"]["x"],
    "listed": listed,
    "searched": searched,
    "described": described,
    "loaded": loaded["loaded"],
    "resolved": resolved["content"],
    "missing_err": missing_err,
    "denied_err": denied_err,
    "settled_ok": not isinstance(settled[0], Exception),
    "settled_err": isinstance(settled[1], Exception),
}
"#,
            json!({"n": 1}),
            driver.clone(),
            Arc::new(MockTools),
            WorkflowRunCancel::new(),
        )
        .await
        .expect("codemode script should succeed");
    assert_eq!(out["a"], 1);
    assert_eq!(out["b"], 2);
    assert_eq!(out["c"], 3);
    assert_eq!(out["listed"], json!(["grep_files", "echo"]));
    assert_eq!(out["searched"], json!(["grep_files", "echo"]));
    assert_eq!(out["described"], json!(["grep_files", "echo"]));
    assert_eq!(out["loaded"], json!(["bash"]));
    assert_eq!(out["resolved"], json!(["match.rs"]));
    assert!(
        out["missing_err"]
            .as_str()
            .is_some_and(|s| s.contains("tools.grep.nope"))
    );
    assert!(
        out["denied_err"]
            .as_str()
            .is_some_and(|s| s.contains("denied by policy"))
    );
    assert_eq!(out["settled_ok"], true);
    assert_eq!(out["settled_err"], true);
    let logs: Vec<String> = driver
        .events()
        .into_iter()
        .filter_map(|e| match e {
            ProgressEvent::Log { message } => Some(message),
            _ => None,
        })
        .collect();
    assert_eq!(logs, vec!["hello world", r#"structured {"k": 1}"#]);
}

#[tokio::test]
async fn codemode_denies_os_and_wall_clock_naming_execute_tools() {
    for code in [
        "import datetime\nreturn datetime.datetime.now()",
        "import time\ntime.sleep(1)",
        "import os\nreturn os.environ",
    ] {
        let err = WorkflowVm::new()
            .run_tools_script(
                code,
                Value::Null,
                Arc::new(FakeDriver::new()),
                Arc::new(MockTools),
                WorkflowRunCancel::new(),
            )
            .await
            .expect_err("OS/clock access must be denied");
        let text = err.to_string();
        assert!(text.contains("execute_tools"), "got: {text}");
        assert!(!text.contains("Workflow") && !text.contains("record/replay"));
    }
}

#[tokio::test]
async fn codemode_tracebacks_use_submitted_lines_and_keep_user_frames() {
    for (code, location, detail) in [
        ("const x = 3", "line 1", "SyntaxError"),
        ("if True:", "line 1", "if True:"),
        ("x = 1\nreturn (x +", "line 2", "return (x +"),
        (
            "\r\nvalue = 2\r\nreturn value / 0\r\n",
            "line 3",
            "ZeroDivisionError",
        ),
        (
            "def broken():\n    return missing\nreturn broken()",
            "line 2, in broken",
            "NameError",
        ),
        (
            "raise ValueError('line 33, in __cm_entry')",
            "line 1",
            "ValueError: line 33, in __cm_entry",
        ),
    ] {
        let error = WorkflowVm::new()
            .run_tools_script(
                code,
                Value::Null,
                Arc::new(FakeDriver::new()),
                Arc::new(MockTools),
                WorkflowRunCancel::new(),
            )
            .await
            .expect_err("invalid program")
            .to_string();
        assert!(
            error.contains(&format!("File \"execute_tools.py\", {location}\n")),
            "{error}"
        );
        assert!(error.contains(detail), "{error}");
        assert!(!error.contains("await __cm_entry(args, tools)"), "{error}");
        assert!(!error.contains("if 'result' in locals()"), "{error}");
        assert!(
            !error
                .lines()
                .any(|line| line.starts_with("  File ") && line.contains("__cm_entry")),
            "{error}"
        );
    }
}

#[tokio::test]
async fn codemode_keeps_a_user_function_named_like_the_wrapper() {
    let error = WorkflowVm::new()
        .run_tools_script(
            "def __cm_entry():\n    raise ValueError('boom')\nreturn __cm_entry()",
            Value::Null,
            Arc::new(FakeDriver::new()),
            Arc::new(MockTools),
            WorkflowRunCancel::new(),
        )
        .await
        .expect_err("nested function raised")
        .to_string();
    assert!(error.contains("line 2, in __cm_entry"), "{error}");
    assert_eq!(error.matches("in __cm_entry").count(), 1, "{error}");
    assert!(error.contains("line 3\n"), "{error}");
}

#[tokio::test]
async fn codemode_keeps_literal_whitespace_in_values_and_tool_inputs() {
    for (code, expected) in [
        ("return \"\"\"port\nstarboard\"\"\"", "port\nstarboard"),
        ("return 'port\\\nstarboard'", "portstarboard"),
        (
            "return \"\"\"port\\\nstarboard\nend\"\"\"",
            "portstarboard\nend",
        ),
        ("return '舟\\\r\n船'", "舟船"),
        (
            "name = 'north'\nreturn f'''port\n{name}\n'''",
            "port\nnorth\n",
        ),
        (
            "if True:\n    value = '''start\n  indented\n\n舟\n'''\n    return (await tools.echo(x=value))['content']['x']",
            "start\n  indented\n\n舟\n",
        ),
        ("# '''\nx = 4\nreturn str(x)", "4"),
    ] {
        let value = WorkflowVm::new()
            .run_tools_script(
                code,
                Value::Null,
                Arc::new(FakeDriver::new()),
                Arc::new(MockTools),
                WorkflowRunCancel::new(),
            )
            .await
            .expect("valid literal");
        assert_eq!(value, json!(expected), "{code}");
    }
}
