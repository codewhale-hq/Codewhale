use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use monty::{MontyRun, RunProgress};
use monty_types::{
    CallArgs, CompileOptions, DateTimeSource, ExcType, ExtFunctionResult, MontyException,
    MontyObject, MontyUuid, NameLookupResult, ObjectRef, OsPolicy, PrintWriter, ResourceLimits,
    ResourceTracker, SleepMode,
};
use ruff_python_parser::{Mode, lexer::lex};
use serde_json::{Map, Value, json};
use tokio::task::JoinSet;

use crate::driver::{ProgressEvent, ToolCallRequest, ToolInvoker, WorkflowDriver};
use crate::error::{DriverError, WorkflowPyError};
use crate::vm::{
    CancelHandle, DriverPrintWriter, VmLimits, json_to_monty, map_monty_error, monty_ref_to_json,
};

const HOST_FN_LOG: &str = "__cm_log";

const TOOLS_CLASS_UUID: MontyUuid = MontyUuid::from_u128(0x6377_746f_6f6c_7301);
const TOOLS_ROOT_UUID: MontyUuid = MontyUuid::from_u128(0x6377_746f_6f6c_7302);
const NS_CLASS_UUID: MontyUuid = MontyUuid::from_u128(0x6377_746f_6f6c_7303);
const OP_CLASS_UUID: MontyUuid = MontyUuid::from_u128(0x6377_746f_6f6c_7304);
const DYNAMIC_UUID_BASE: u128 = 0x6377_746f_6f6c_8000;

pub(crate) async fn run_python_tools_script(
    source: &str,
    args: Value,
    driver: Arc<dyn WorkflowDriver>,
    invoker: Arc<dyn ToolInvoker>,
    cancel: CancelHandle,
    limits: VmLimits,
) -> Result<Value, WorkflowPyError> {
    let wrapped = wrap_codemode_source(source);
    let script_error = |err| map_monty_error(&cancel, user_traceback(source, err));
    let os_policy = OsPolicy {
        datetime: DateTimeSource::CallHost,
        sleep: SleepMode::CallHost,
        ..OsPolicy::default()
    };
    let runner = MontyRun::new(
        wrapped,
        "execute_tools.py",
        vec!["args".to_string(), "tools".to_string()],
        CompileOptions::default(),
    )
    .map_err(script_error)?
    .with_os_policy(os_policy);

    let resource_limits = ResourceLimits::default()
        .max_memory(limits.memory_limit_bytes)
        .max_recursion_depth(limits.max_recursion_depth)
        .max_turn_duration(Duration::from_secs(30));
    let tracker = ResourceTracker::new(resource_limits);

    let tools_class = MontyObject::class_type("Tools", TOOLS_CLASS_UUID, true, false, []);
    let tools_instance = MontyObject::class_instance(tools_class, TOOLS_ROOT_UUID, []);
    let ns_class = MontyObject::class_type("ToolNamespace", NS_CLASS_UUID, true, false, []);
    let op_class = MontyObject::class_type("ToolOp", OP_CLASS_UUID, true, false, []);

    let mut print_cb = DriverPrintWriter::new(driver.clone());
    let mut progress = runner
        .start(
            vec![json_to_monty(&args), tools_instance],
            tracker,
            PrintWriter::Callback(&mut print_cb),
        )
        .map_err(script_error)?;

    let mut next_dynamic_id: u128 = 1;
    let mut ns_by_uuid: HashMap<MontyUuid, String> = HashMap::new();
    let mut ns_uuid_by_name: HashMap<String, MontyUuid> = HashMap::new();
    let mut op_by_uuid: HashMap<MontyUuid, (String, String)> = HashMap::new();
    let mut op_uuid_by_key: HashMap<(String, String), MontyUuid> = HashMap::new();
    let resolved_cache: Arc<Mutex<HashMap<(String, String), String>>> =
        Arc::new(Mutex::new(HashMap::new()));

    let mut pending: JoinSet<(u32, ExtFunctionResult)> = JoinSet::new();
    let mut ready_results: HashMap<u32, ExtFunctionResult> = HashMap::new();

    loop {
        if cancel.is_cancelled() {
            pending.shutdown().await;
            print_cb.flush_remaining();
            return Err(WorkflowPyError::Cancelled);
        }

        match progress {
            RunProgress::Complete(obj) => {
                pending.shutdown().await;
                print_cb.flush_remaining();
                return monty_ref_to_json(obj.as_ref());
            }
            RunProgress::NameLookup(lookup) => {
                let answer = match lookup.object_id() {
                    None if lookup.name == HOST_FN_LOG => {
                        NameLookupResult::Value(MontyObject::function(HOST_FN_LOG, None))
                    }
                    Some(id) if id == TOOLS_ROOT_UUID => {
                        let ns_uuid =
                            *ns_uuid_by_name
                                .entry(lookup.name.clone())
                                .or_insert_with(|| {
                                    let uuid =
                                        MontyUuid::from_u128(DYNAMIC_UUID_BASE + next_dynamic_id);
                                    next_dynamic_id += 1;
                                    ns_by_uuid.insert(uuid, lookup.name.clone());
                                    uuid
                                });
                        NameLookupResult::Value(MontyObject::class_instance(
                            ns_class.clone(),
                            ns_uuid,
                            [],
                        ))
                    }
                    Some(id) if ns_by_uuid.contains_key(&id) => {
                        let namespace = ns_by_uuid[&id].clone();
                        let key = (namespace.clone(), lookup.name.clone());
                        let op_uuid = *op_uuid_by_key.entry(key.clone()).or_insert_with(|| {
                            let uuid = MontyUuid::from_u128(DYNAMIC_UUID_BASE + next_dynamic_id);
                            next_dynamic_id += 1;
                            op_by_uuid.insert(uuid, key);
                            uuid
                        });
                        NameLookupResult::Value(MontyObject::class_instance(
                            op_class.clone(),
                            op_uuid,
                            [],
                        ))
                    }
                    _ => NameLookupResult::Undefined,
                };
                progress = lookup
                    .resume(answer, PrintWriter::Callback(&mut print_cb))
                    .map_err(script_error)?;
            }
            RunProgress::OsCall(os_call) => {
                let exc = MontyException::new(
                    ExcType::PermissionError,
                    Some(format!(
                        "{} is unavailable in execute_tools programs: scripts run in a deterministic sandbox without OS, filesystem, network, or wall-clock access",
                        os_call.function_call.name()
                    )),
                );
                progress = os_call
                    .resume(
                        ExtFunctionResult::Error(exc),
                        PrintWriter::Callback(&mut print_cb),
                    )
                    .map_err(script_error)?;
            }
            RunProgress::FunctionCall(call) => {
                let call_id = call.call_id;
                let object_id = call.object_id;
                let fn_name = call.function_name.clone();
                match object_id {
                    None if fn_name == HOST_FN_LOG => {
                        let message = call
                            .args
                            .arg(0)
                            .and_then(|v| v.as_str())
                            .map(str::to_string)
                            .unwrap_or_default();
                        driver.progress(ProgressEvent::Log { message });
                        progress = call
                            .resume(MontyObject::none(), PrintWriter::Callback(&mut print_cb))
                            .map_err(script_error)?;
                    }
                    Some(id) if id == TOOLS_ROOT_UUID => {
                        let dispatch = match fn_name.as_str() {
                            "call" => parse_tools_call(&call.args),
                            "list" => parse_tools_list(&call.args),
                            "search" => parse_tools_search(&call.args),
                            "describe" => parse_tools_describe(&call.args),
                            "load" => parse_tools_load(&call.args),
                            direct => parse_direct_tool_call(direct, &call.args),
                        };
                        match dispatch {
                            Ok(action) => {
                                let task_invoker = invoker.clone();
                                let task_driver = driver.clone();
                                let task_cancel = cancel.clone();
                                pending.spawn(async move {
                                    let res = execute_codemode_action(
                                        action,
                                        task_invoker,
                                        task_driver,
                                        task_cancel,
                                    )
                                    .await;
                                    (call_id, res)
                                });
                                progress = call
                                    .resume_pending(PrintWriter::Callback(&mut print_cb))
                                    .map_err(script_error)?;
                            }
                            Err(exc) => {
                                progress = call
                                    .resume(
                                        ExtFunctionResult::Error(exc),
                                        PrintWriter::Callback(&mut print_cb),
                                    )
                                    .map_err(script_error)?;
                            }
                        }
                    }
                    Some(id) if ns_by_uuid.contains_key(&id) => {
                        let namespace = ns_by_uuid[&id].clone();
                        match extract_input_object(&call.args, 0) {
                            Ok(input) => {
                                let task_invoker = invoker.clone();
                                let task_cancel = cancel.clone();
                                let cache = resolved_cache.clone();
                                pending.spawn(async move {
                                    let res = resolve_and_invoke(
                                        namespace,
                                        fn_name,
                                        input,
                                        cache,
                                        task_invoker,
                                        task_cancel,
                                    )
                                    .await;
                                    (call_id, res)
                                });
                                progress = call
                                    .resume_pending(PrintWriter::Callback(&mut print_cb))
                                    .map_err(script_error)?;
                            }
                            Err(exc) => {
                                progress = call
                                    .resume(
                                        ExtFunctionResult::Error(exc),
                                        PrintWriter::Callback(&mut print_cb),
                                    )
                                    .map_err(script_error)?;
                            }
                        }
                    }
                    Some(id) if op_by_uuid.contains_key(&id) && fn_name == "__call__" => {
                        let (namespace, op) = op_by_uuid[&id].clone();
                        match extract_input_object(&call.args, 0) {
                            Ok(input) => {
                                let task_invoker = invoker.clone();
                                let task_cancel = cancel.clone();
                                let cache = resolved_cache.clone();
                                pending.spawn(async move {
                                    let res = resolve_and_invoke(
                                        namespace,
                                        op,
                                        input,
                                        cache,
                                        task_invoker,
                                        task_cancel,
                                    )
                                    .await;
                                    (call_id, res)
                                });
                                progress = call
                                    .resume_pending(PrintWriter::Callback(&mut print_cb))
                                    .map_err(script_error)?;
                            }
                            Err(exc) => {
                                progress = call
                                    .resume(
                                        ExtFunctionResult::Error(exc),
                                        PrintWriter::Callback(&mut print_cb),
                                    )
                                    .map_err(script_error)?;
                            }
                        }
                    }
                    _ => {
                        let exc = MontyException::new(
                            ExcType::NameError,
                            Some(format!("unknown execute_tools host function: {fn_name}")),
                        );
                        progress = call
                            .resume(
                                ExtFunctionResult::Error(exc),
                                PrintWriter::Callback(&mut print_cb),
                            )
                            .map_err(script_error)?;
                    }
                }
            }
            RunProgress::ResolveFutures(resolve) => {
                let wanted = resolve.pending_call_ids().to_vec();
                let mut batch = Vec::new();
                for id in &wanted {
                    if let Some(res) = ready_results.remove(id) {
                        batch.push((*id, res));
                    }
                }

                while batch.is_empty() {
                    if pending.is_empty() {
                        print_cb.flush_remaining();
                        return Err(WorkflowPyError::Script(
                            "execute_tools program deadlocked waiting for unresolved futures"
                                .to_string(),
                        ));
                    }
                    let completed = tokio::select! {
                        biased;
                        _ = cancel.cancelled() => {
                            pending.shutdown().await;
                            print_cb.flush_remaining();
                            return Err(WorkflowPyError::Cancelled);
                        }
                        next = pending.join_next() => next,
                    };
                    match completed {
                        Some(Ok((id, res))) => {
                            if wanted.contains(&id) {
                                batch.push((id, res));
                            } else {
                                ready_results.insert(id, res);
                            }
                        }
                        Some(Err(err)) => {
                            pending.shutdown().await;
                            print_cb.flush_remaining();
                            return Err(WorkflowPyError::Script(format!(
                                "host task failed: {err}"
                            )));
                        }
                        None => break,
                    }
                }

                match resolve.resume(batch, PrintWriter::Callback(&mut print_cb)) {
                    Ok(next) => progress = next,
                    Err(err) => {
                        pending.shutdown().await;
                        print_cb.flush_remaining();
                        return Err(script_error(err));
                    }
                }
            }
        }
    }
}

enum CodemodeAction {
    Invoke {
        tool: String,
        input: Value,
    },
    DiscoverTools {
        helper: &'static str,
        narrow: &'static str,
        input: Value,
    },
    Load {
        input: Value,
    },
}

fn parse_tools_call(args: &CallArgs) -> Result<CodemodeAction, MontyException> {
    let tool = args
        .arg(0)
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            MontyException::new(
                ExcType::ValueError,
                Some("tools.call(): `tool` must be a non-empty string".to_string()),
            )
        })?
        .to_string();
    let input = extract_input_object(args, 1)?;
    Ok(CodemodeAction::Invoke { tool, input })
}

fn parse_direct_tool_call(tool: &str, args: &CallArgs) -> Result<CodemodeAction, MontyException> {
    let input = extract_input_object(args, 0)?;
    Ok(CodemodeAction::Invoke {
        tool: tool.to_string(),
        input,
    })
}

fn parse_tools_list(args: &CallArgs) -> Result<CodemodeAction, MontyException> {
    let mut ns = String::new();
    let mut opts = Map::new();
    if let Some(first) = args.arg(0) {
        if first.type_name() == "dict" {
            if let Ok(Value::Object(map)) = monty_ref_to_json(first) {
                if let Some(v) = map.get("namespace") {
                    ns = value_text(v);
                }
                opts = map;
            }
        } else if first.type_name() != "NoneType" {
            ns = ref_text(first);
        }
    }
    if let Some(second) = args.arg(1)
        && second.type_name() == "dict"
        && let Ok(Value::Object(map)) = monty_ref_to_json(second)
    {
        for (k, v) in map {
            opts.insert(k, v);
        }
    }
    for (k, v) in args.kwargs() {
        if let Some(key) = k.as_str()
            && let Ok(val) = monty_ref_to_json(v)
        {
            if key == "namespace" {
                ns = value_text(&val);
            } else {
                opts.insert(key.to_string(), val);
            }
        }
    }

    let mut input = Map::new();
    input.insert("mode".to_string(), Value::String("list".to_string()));
    input.insert(
        "query".to_string(),
        Value::String(if ns.is_empty() {
            "*".to_string()
        } else {
            ns.clone()
        }),
    );
    if !ns.is_empty() {
        input.insert("namespace".to_string(), Value::String(ns));
    }
    if let Some(limit) = opts.get("limit").filter(|v| !v.is_null()) {
        input.insert("max_results".to_string(), limit.clone());
    }
    Ok(CodemodeAction::DiscoverTools {
        helper: "list",
        narrow: "narrow with tools.list(namespace) or tools.search(query), or raise limit (max 500)",
        input: Value::Object(input),
    })
}

fn parse_tools_search(args: &CallArgs) -> Result<CodemodeAction, MontyException> {
    let query = args.arg(0).map(ref_text).unwrap_or_default();
    let mut opts = Map::new();
    if let Some(second) = args.arg(1)
        && second.type_name() == "dict"
        && let Ok(Value::Object(map)) = monty_ref_to_json(second)
    {
        opts = map;
    }
    for (k, v) in args.kwargs() {
        if let Some(key) = k.as_str()
            && let Ok(val) = monty_ref_to_json(v)
        {
            opts.insert(key.to_string(), val);
        }
    }
    let query = if query.is_empty() {
        opts.get("query").map(value_text).unwrap_or_default()
    } else {
        query
    };

    let mut input = Map::new();
    input.insert("mode".to_string(), Value::String("search".to_string()));
    input.insert("query".to_string(), Value::String(query));
    if let Some(ns) = opts
        .get("namespace")
        .map(value_text)
        .filter(|s| !s.is_empty())
    {
        input.insert("namespace".to_string(), Value::String(ns));
    }
    let limit = opts
        .get("limit")
        .filter(|v| !v.is_null())
        .or_else(|| opts.get("max_results").filter(|v| !v.is_null()));
    if let Some(limit) = limit {
        input.insert("max_results".to_string(), limit.clone());
    }
    if let Some(m) = opts.get("match").map(value_text).filter(|s| !s.is_empty()) {
        input.insert("match".to_string(), Value::String(m));
    }
    if opts.get("include_schema").and_then(Value::as_bool) == Some(true) {
        input.insert("include_schema".to_string(), Value::Bool(true));
    }
    Ok(CodemodeAction::DiscoverTools {
        helper: "search",
        narrow: "lower limit or add namespace",
        input: Value::Object(input),
    })
}

fn parse_tools_describe(args: &CallArgs) -> Result<CodemodeAction, MontyException> {
    let names = extract_name_list(args.arg(0));
    let mut include_schema = false;
    if let Some(second) = args.arg(1)
        && second.type_name() == "dict"
        && let Ok(Value::Object(map)) = monty_ref_to_json(second)
        && map.get("include_schema").and_then(Value::as_bool) == Some(true)
    {
        include_schema = true;
    }
    if let Some(v) = args.kwarg("include_schema")
        && v.as_bool() == Some(true)
    {
        include_schema = true;
    }
    let mut input = Map::new();
    input.insert("mode".to_string(), Value::String("describe".to_string()));
    input.insert("query".to_string(), Value::String(names.join(" ")));
    input.insert(
        "names".to_string(),
        Value::Array(names.into_iter().map(Value::String).collect()),
    );
    if include_schema {
        input.insert("include_schema".to_string(), Value::Bool(true));
    }
    Ok(CodemodeAction::DiscoverTools {
        helper: "describe",
        narrow: "describe fewer names per call",
        input: Value::Object(input),
    })
}

fn parse_tools_load(args: &CallArgs) -> Result<CodemodeAction, MontyException> {
    let names = extract_name_list(args.arg(0));
    let mut input = Map::new();
    input.insert("mode".to_string(), Value::String("load".to_string()));
    input.insert("query".to_string(), Value::String(names.join(" ")));
    input.insert(
        "names".to_string(),
        Value::Array(names.into_iter().map(Value::String).collect()),
    );
    Ok(CodemodeAction::Load {
        input: Value::Object(input),
    })
}

fn extract_name_list(arg: Option<ObjectRef<'_>>) -> Vec<String> {
    let Some(arg) = arg else {
        return Vec::new();
    };
    match arg.type_name() {
        "NoneType" => Vec::new(),
        "list" | "tuple" => arg
            .items()
            .unwrap_or_default()
            .into_iter()
            .map(ref_text)
            .collect(),
        _ => {
            let s = ref_text(arg);
            if s.is_empty() { Vec::new() } else { vec![s] }
        }
    }
}

fn extract_input_object(args: &CallArgs, pos: usize) -> Result<Value, MontyException> {
    let mut map = Map::new();
    if let Some(first) = args.arg(pos)
        && first.type_name() != "NoneType"
    {
        let json_val = monty_ref_to_json(first).map_err(|err| {
            MontyException::new(ExcType::TypeError, Some(format!("tools.call(): {err}")))
        })?;
        match json_val {
            Value::Object(obj) => map = obj,
            _ => {
                return Err(MontyException::new(
                    ExcType::TypeError,
                    Some("tools.call(): `input` must be a dict".to_string()),
                ));
            }
        }
    }
    for (k, v) in args.kwargs() {
        let key = k.as_str().ok_or_else(|| {
            MontyException::new(
                ExcType::TypeError,
                Some("tools.call(): keyword argument names must be strings".to_string()),
            )
        })?;
        let val = monty_ref_to_json(v).map_err(|err| {
            MontyException::new(ExcType::TypeError, Some(format!("tools.call(): {err}")))
        })?;
        map.insert(key.to_string(), val);
    }
    Ok(Value::Object(map))
}

fn ref_text(value: ObjectRef<'_>) -> String {
    match value.type_name() {
        "NoneType" => String::new(),
        "str" => value.as_str().unwrap_or_default().trim().to_string(),
        _ => value.py_repr().trim().to_string(),
    }
}

fn value_text(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(s) => s.trim().to_string(),
        other => other.to_string().trim().to_string(),
    }
}

async fn execute_codemode_action(
    action: CodemodeAction,
    invoker: Arc<dyn ToolInvoker>,
    driver: Arc<dyn WorkflowDriver>,
    cancel: CancelHandle,
) -> ExtFunctionResult {
    match action {
        CodemodeAction::Invoke { tool, input } => {
            match invoke_tool_json(tool, input, &invoker, &cancel).await {
                Ok(val) => ExtFunctionResult::Return(json_to_monty(&val)),
                Err(exc) => ExtFunctionResult::Error(exc),
            }
        }
        CodemodeAction::DiscoverTools {
            helper,
            narrow,
            input,
        } => match discover_json(input, &invoker, &cancel).await {
            Ok((answer, cut)) => {
                let found = answer
                    .get("tools")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let answer_truncated = answer
                    .get("truncated")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                if cut || answer_truncated {
                    let total = answer
                        .get("total")
                        .map(Value::to_string)
                        .unwrap_or_else(|| found.len().to_string());
                    let cut_note = if cut {
                        " (cut to the result size cap; the last entry may be partial)"
                    } else {
                        ""
                    };
                    driver.progress(ProgressEvent::Log {
                        message: format!(
                            "tools.{helper}: showing {} of {total} tools{cut_note}; {narrow}",
                            found.len()
                        ),
                    });
                }
                ExtFunctionResult::Return(json_to_monty(&Value::Array(found)))
            }
            Err(exc) => ExtFunctionResult::Error(exc),
        },
        CodemodeAction::Load { input } => match discover_json(input, &invoker, &cancel).await {
            Ok((answer, _)) => ExtFunctionResult::Return(json_to_monty(&answer)),
            Err(exc) => ExtFunctionResult::Error(exc),
        },
    }
}

async fn resolve_and_invoke(
    namespace: String,
    op: String,
    input: Value,
    cache: Arc<Mutex<HashMap<(String, String), String>>>,
    invoker: Arc<dyn ToolInvoker>,
    cancel: CancelHandle,
) -> ExtFunctionResult {
    let key = (namespace.clone(), op.clone());
    let cached = cache
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .get(&key)
        .cloned();
    let resolved_name = match cached {
        Some(name) => name,
        None => {
            let server = namespace.strip_prefix("mcp_").unwrap_or(&namespace);
            let resolve_input = json!({
                "mode": "resolve",
                "query": server,
                "namespace": namespace,
                "op": op,
            });
            match discover_json(resolve_input, &invoker, &cancel).await {
                Ok((answer, _)) => match answer.get("name").and_then(Value::as_str) {
                    Some(name) if !name.is_empty() => {
                        let name = name.to_string();
                        cache
                            .lock()
                            .unwrap_or_else(|poison| poison.into_inner())
                            .insert(key, name.clone());
                        name
                    }
                    _ => {
                        return ExtFunctionResult::Error(MontyException::new(
                            ExcType::RuntimeError,
                            Some(format!(
                                "tools.{namespace}.{op}: tool resolution did not return a name; tools.call(name, args) takes an exact name without a lookup"
                            )),
                        ));
                    }
                },
                Err(exc) => {
                    let msg = exc.message().unwrap_or("tool resolution failed");
                    return ExtFunctionResult::Error(MontyException::new(
                        ExcType::RuntimeError,
                        Some(format!(
                            "tools.{namespace}.{op}: {msg}; tools.call(name, args) takes an exact name without a lookup"
                        )),
                    ));
                }
            }
        }
    };

    match invoke_tool_json(resolved_name, input, &invoker, &cancel).await {
        Ok(val) => ExtFunctionResult::Return(json_to_monty(&val)),
        Err(exc) => ExtFunctionResult::Error(exc),
    }
}

async fn discover_json(
    input: Value,
    invoker: &Arc<dyn ToolInvoker>,
    cancel: &CancelHandle,
) -> Result<(Value, bool), MontyException> {
    let envelope = invoke_tool_json("tool_search".to_string(), input, invoker, cancel).await?;
    let cut = envelope
        .get("truncated")
        .is_some_and(|v| !v.is_null() && v.as_bool() != Some(false));
    let answer = envelope.get("content").cloned().unwrap_or(Value::Null);
    if !answer.is_object() {
        return Err(MontyException::new(
            ExcType::RuntimeError,
            Some(format!("tool discovery did not answer: {answer}")),
        ));
    }
    Ok((answer, cut))
}

async fn invoke_tool_json(
    tool: String,
    input: Value,
    invoker: &Arc<dyn ToolInvoker>,
    cancel: &CancelHandle,
) -> Result<Value, MontyException> {
    if cancel.is_cancelled() {
        return Err(MontyException::new(
            ExcType::RuntimeError,
            Some("tools.call(): run cancelled".to_string()),
        ));
    }
    let response = tokio::select! {
        biased;
        _ = cancel.cancelled() => {
            return Err(MontyException::new(
                ExcType::RuntimeError,
                Some("tools.call(): run cancelled".to_string()),
            ));
        }
        res = invoker.invoke(ToolCallRequest { tool, input }) => res,
    };
    match response {
        Ok(resp) if resp.ok => Ok(resp.result),
        Ok(resp) => {
            let message = match &resp.result {
                Value::String(text) => text.clone(),
                Value::Object(map) => match map.get("content") {
                    Some(Value::String(text)) => text.clone(),
                    Some(other) if !other.is_null() => other.to_string(),
                    _ => "tools.call(): tool failed without a message".to_string(),
                },
                _ => "tools.call(): tool failed without a message".to_string(),
            };
            Err(MontyException::new(ExcType::RuntimeError, Some(message)))
        }
        Err(DriverError::Rejected(msg)) => Err(MontyException::new(
            ExcType::PermissionError,
            Some(format!("tools.call(): {msg}")),
        )),
        Err(other) => Err(MontyException::new(
            ExcType::RuntimeError,
            Some(format!("tools.call(): {other}")),
        )),
    }
}

fn user_traceback(source: &str, err: MontyException) -> MontyException {
    let offset = CODEMODE_PY_PRELUDE.matches('\n').count() as u32 + 2;
    let lines = source.lines().count() as u32;
    let mut outermost = true;
    let frames = err
        .traceback()
        .iter()
        .filter_map(|frame| {
            if frame.filename != "execute_tools.py" {
                return Some(frame.clone());
            }
            let line = frame.start.line.checked_sub(offset)?;
            if line > lines && lines > 0 && err.exc_type() == ExcType::SyntaxError {
                let mut frame = frame.clone();
                frame.start.line = lines;
                frame.end.line = lines;
                frame.preview_line = source.lines().next_back().map(Arc::from);
                frame.hide_caret = true;
                return Some(frame);
            }
            if !(1..=lines).contains(&line) {
                return None;
            }
            let mut frame = frame.clone();
            frame.start.line = line;
            frame.end.line = frame.end.line.saturating_sub(offset).clamp(line, lines);
            if outermost && frame.frame_name.as_deref() == Some("__cm_entry") {
                frame.hide_frame_name = true;
            }
            outermost = false;
            Some(frame)
        })
        .collect();
    MontyException::with_traceback(err.exc_type(), err.into_message(), frames)
}

fn wrap_codemode_source(source: &str) -> String {
    let mut indented = String::with_capacity(source.len() + source.lines().count() * 4 + 64);
    let mut append = |line: &str| {
        if !line.is_empty() && line != "\n" && line != "\r\n" {
            indented.push_str("    ");
        }
        indented.push_str(line);
    };
    if source.contains('\n')
        && (source.contains("\"\"\"")
            || source.contains("'''")
            || source.contains("\\\n")
            || source.contains("\\\r\n"))
    {
        let mut lexer = lex(source, Mode::Module);
        let mut start = 0;
        loop {
            let token = lexer.next_token();
            if token.is_eof() {
                append(&source[start..]);
                break;
            }
            if token.is_any_newline() {
                let end = lexer.current_range().end().to_usize();
                append(&source[start..end]);
                start = end;
            }
        }
    } else {
        source.split_inclusive('\n').for_each(append);
    }
    if !indented.ends_with('\n') {
        indented.push('\n');
    }
    format!(
        "{CODEMODE_PY_PRELUDE}\nasync def __cm_entry(args, tools):\n{indented}    if 'result' in locals():\n        return locals()['result']\n    return None\nawait __cm_entry(args, tools)\n"
    )
}

const CODEMODE_PY_PRELUDE: &str = r#"import asyncio
import json

def _cm_format_log(value):
    if isinstance(value, str):
        return value
    if value is None:
        return "None"
    if isinstance(value, (bool, int, float)):
        return str(value)
    if isinstance(value, (dict, list, tuple)):
        try:
            return json.dumps(value)
        except Exception:
            return str(value)
    return str(value)

def log(*items):
    __cm_log(" ".join(_cm_format_log(item) for item in items))

async def _cm_settle(coro):
    try:
        return await coro
    except Exception as exc:
        return exc

async def gather(*coros, return_exceptions=False):
    if return_exceptions:
        return await asyncio.gather(*[_cm_settle(c) for c in coros])
    return await asyncio.gather(*coros)
"#;
