use std::collections::HashMap;
use std::env;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use std::time::Duration;

use monty::{MontyRun, RunProgress};
use monty_types::{
    CompileOptions, DateTimeSource, ExcType, ExtFunctionResult, MontyException, MontyObject,
    NameLookupResult, ObjectRef, OsPolicy, PrintWriter, PrintWriterCallback, ResourceLimits,
    ResourceTracker, SleepMode,
};
use serde::Deserialize;
use tokio::sync::{OwnedSemaphorePermit, Semaphore, watch};
use tokio::task::JoinSet;

use crate::driver::{ProgressEvent, TaskCompletion, TaskRequest, ToolInvoker, WorkflowDriver};
use crate::error::{TaskError, TaskErrorKind, WorkflowPyError};
use crate::schema::{
    ReplyDecodeError, SCHEMA_REPAIR_MAX_ATTEMPTS, carried_raw, compile_schema, decode_reply,
    repair_prompt,
};
use crate::{PARALLEL_MAX_ITEMS, normalize_profile};

const DEFAULT_VM_MEMORY_LIMIT_BYTES: usize = 32 * 1024 * 1024;
const MIN_VM_MEMORY_LIMIT_BYTES: usize = 4 * 1024 * 1024;
const MAX_VM_MEMORY_LIMIT_BYTES: usize = 512 * 1024 * 1024;
const DEFAULT_MAX_RECURSION_DEPTH: usize = 200;
const DEFAULT_MAX_CONCURRENT_VMS: usize = 4;
const MAX_CONCURRENT_VMS: usize = 256;
const MAX_VM_SOURCE_BYTES: usize = 1024 * 1024;
const MAX_VM_ARGS_BYTES: usize = 8 * 1024 * 1024;

const VM_MEMORY_LIMIT_MB_ENV: &str = "CODEWHALE_WORKFLOW_PY_MEMORY_LIMIT_MB";
const VM_MAX_CONCURRENT_ENV: &str = "CODEWHALE_WORKFLOW_PY_MAX_CONCURRENT";

const HOST_FN_TASK: &str = "__wf_task";
const HOST_FN_VERIFY_CANDIDATE: &str = "__wf_verify_candidate";
const HOST_FN_CANCEL_TASKS: &str = "__wf_cancel_tasks";
const HOST_FN_LOG: &str = "__wf_log";
const HOST_FN_PHASE: &str = "__wf_phase";
const HOST_FN_SLOT_DROPPED: &str = "__wf_slot_dropped";
const HOST_FN_EVERY_SLOT_FAILED: &str = "__wf_every_slot_failed";

#[derive(Debug, Clone, Copy)]
pub struct VmLimits {
    pub memory_limit_bytes: usize,
    pub max_recursion_depth: usize,
}

impl Default for VmLimits {
    fn default() -> Self {
        Self::from_env()
    }
}

impl VmLimits {
    pub fn from_env() -> Self {
        Self {
            memory_limit_bytes: env_usize_bytes(
                VM_MEMORY_LIMIT_MB_ENV,
                1024 * 1024,
                MIN_VM_MEMORY_LIMIT_BYTES,
                MAX_VM_MEMORY_LIMIT_BYTES,
                DEFAULT_VM_MEMORY_LIMIT_BYTES,
            ),
            max_recursion_depth: DEFAULT_MAX_RECURSION_DEPTH,
        }
    }
}

fn env_usize_bytes(name: &str, unit: usize, min: usize, max: usize, default: usize) -> usize {
    env::var(name)
        .ok()
        .and_then(|raw| raw.parse::<usize>().ok())
        .and_then(|value| value.checked_mul(unit))
        .map(|bytes| bytes.clamp(min, max))
        .unwrap_or(default)
}

fn max_concurrent_vms() -> usize {
    env::var(VM_MAX_CONCURRENT_ENV)
        .ok()
        .and_then(|raw| raw.parse::<usize>().ok())
        .map(|value| value.clamp(1, MAX_CONCURRENT_VMS))
        .unwrap_or(DEFAULT_MAX_CONCURRENT_VMS)
}

fn vm_admission() -> &'static Arc<Semaphore> {
    static ADMISSION: OnceLock<Arc<Semaphore>> = OnceLock::new();
    ADMISSION.get_or_init(|| Arc::new(Semaphore::new(max_concurrent_vms())))
}

struct BoundedJson {
    bytes: Vec<u8>,
}

impl std::io::Write for BoundedJson {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if self.bytes.len().saturating_add(buf.len()) > MAX_VM_ARGS_BYTES {
            return Err(std::io::Error::other(format!(
                "{MAX_VM_ARGS_BYTES}-byte limit exceeded"
            )));
        }
        self.bytes.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn validate_args_size(args: &serde_json::Value) -> Result<(), WorkflowPyError> {
    let mut writer = BoundedJson { bytes: Vec::new() };
    serde_json::to_writer(&mut writer, args)
        .map_err(|err| WorkflowPyError::InvalidArgs(err.to_string()))
}

pub fn validate_workflow_source(source: &str) -> Result<(), WorkflowPyError> {
    if source.len() > MAX_VM_SOURCE_BYTES {
        return Err(WorkflowPyError::VmInit(format!(
            "workflow source exceeds {MAX_VM_SOURCE_BYTES} bytes"
        )));
    }
    let wrapped = wrap_workflow_source(source);
    MontyRun::new(
        wrapped,
        "workflow.py",
        vec!["args".to_string()],
        CompileOptions::default(),
    )
    .map(|_| ())
    .map_err(|err| WorkflowPyError::Script(err.to_string()))
}

#[derive(Debug, Clone, Default)]
pub struct WorkflowVm {
    limits: VmLimits,
}

impl WorkflowVm {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_limits(limits: VmLimits) -> Self {
        Self { limits }
    }

    pub async fn run_script(
        &self,
        source: &str,
        args: serde_json::Value,
        driver: Arc<dyn WorkflowDriver>,
    ) -> Result<serde_json::Value, WorkflowPyError> {
        self.run_script_with_cancel(source, args, driver, WorkflowRunCancel::new())
            .await
    }

    pub async fn run_script_with_cancel(
        &self,
        source: &str,
        args: serde_json::Value,
        driver: Arc<dyn WorkflowDriver>,
        cancel: WorkflowRunCancel,
    ) -> Result<serde_json::Value, WorkflowPyError> {
        if source.len() > MAX_VM_SOURCE_BYTES {
            return Err(WorkflowPyError::VmInit(format!(
                "workflow source exceeds {MAX_VM_SOURCE_BYTES} bytes"
            )));
        }
        validate_args_size(&args)?;
        let cancel = cancel.0;
        let mut guard = RunGuard {
            cancel: cancel.clone(),
            driver: driver.clone(),
            armed: true,
        };

        let _permit: OwnedSemaphorePermit = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err(WorkflowPyError::Cancelled),
            permit = vm_admission().clone().acquire_owned() => {
                permit.map_err(|_| WorkflowPyError::VmInit("VM admission gate closed".to_string()))?
            }
        };

        let outcome = run_python_workflow(source, args, driver.clone(), cancel, self.limits).await;
        driver.cancel_all();
        guard.armed = false;
        outcome
    }

    pub async fn run_tools_script(
        &self,
        source: &str,
        args: serde_json::Value,
        driver: Arc<dyn WorkflowDriver>,
        invoker: Arc<dyn ToolInvoker>,
        cancel: WorkflowRunCancel,
    ) -> Result<serde_json::Value, WorkflowPyError> {
        if source.len() > MAX_VM_SOURCE_BYTES {
            return Err(WorkflowPyError::VmInit(format!(
                "script source exceeds {MAX_VM_SOURCE_BYTES} bytes"
            )));
        }
        validate_args_size(&args)?;
        let cancel = cancel.0;
        let mut guard = RunGuard {
            cancel: cancel.clone(),
            driver: driver.clone(),
            armed: true,
        };

        let _permit: OwnedSemaphorePermit = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err(WorkflowPyError::Cancelled),
            permit = vm_admission().clone().acquire_owned() => {
                permit.map_err(|_| WorkflowPyError::VmInit("VM admission gate closed".to_string()))?
            }
        };

        let outcome = crate::codemode::run_python_tools_script(
            source,
            args,
            driver.clone(),
            invoker,
            cancel,
            self.limits,
        )
        .await;
        driver.cancel_all();
        guard.armed = false;
        outcome
    }
}

#[derive(Clone)]
pub struct WorkflowRunCancel(CancelHandle);

impl WorkflowRunCancel {
    #[must_use]
    pub fn new() -> Self {
        Self(CancelHandle::new())
    }

    pub fn cancel(&self) {
        self.0.cancel();
    }

    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.0.is_cancelled()
    }

    pub async fn cancelled(&self) {
        self.0.cancelled().await;
    }

    #[must_use]
    pub fn flag_arc(&self) -> Arc<AtomicBool> {
        self.0.flag.clone()
    }
}

impl Default for WorkflowRunCancel {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Clone)]
pub(crate) struct CancelHandle {
    flag: Arc<AtomicBool>,
    tx: Arc<watch::Sender<bool>>,
}

impl CancelHandle {
    fn new() -> Self {
        let (tx, _rx) = watch::channel(false);
        Self {
            flag: Arc::new(AtomicBool::new(false)),
            tx: Arc::new(tx),
        }
    }

    fn cancel(&self) {
        self.flag.store(true, Ordering::SeqCst);
        self.tx.send_replace(true);
    }

    pub(crate) fn is_cancelled(&self) -> bool {
        self.flag.load(Ordering::SeqCst)
    }

    pub(crate) async fn cancelled(&self) {
        let mut rx = self.tx.subscribe();
        let _ = rx.wait_for(|cancelled| *cancelled).await;
    }
}

struct RunGuard {
    cancel: CancelHandle,
    driver: Arc<dyn WorkflowDriver>,
    armed: bool,
}

impl Drop for RunGuard {
    fn drop(&mut self) {
        if self.armed {
            self.cancel.cancel();
            self.driver.cancel_all();
        }
    }
}

pub(crate) struct DriverPrintWriter {
    driver: Arc<dyn WorkflowDriver>,
    buffer: String,
}

impl DriverPrintWriter {
    pub(crate) fn new(driver: Arc<dyn WorkflowDriver>) -> Self {
        Self {
            driver,
            buffer: String::new(),
        }
    }

    pub(crate) fn flush_remaining(&mut self) {
        if !self.buffer.is_empty() {
            let line = std::mem::take(&mut self.buffer);
            self.driver.progress(ProgressEvent::Log { message: line });
        }
    }
}

impl PrintWriterCallback for DriverPrintWriter {
    fn stdout_write(&mut self, output: std::borrow::Cow<'_, str>) -> Result<(), MontyException> {
        self.buffer.push_str(&output);
        while let Some(pos) = self.buffer.find('\n') {
            let line: String = self.buffer.drain(..pos).collect();
            self.buffer.drain(..1);
            self.driver.progress(ProgressEvent::Log { message: line });
        }
        Ok(())
    }

    fn stdout_push(&mut self, end: char) -> Result<(), MontyException> {
        if end == '\n' {
            let line = std::mem::take(&mut self.buffer);
            self.driver.progress(ProgressEvent::Log { message: line });
        } else {
            self.buffer.push(end);
        }
        Ok(())
    }
}

async fn run_python_workflow(
    source: &str,
    args: serde_json::Value,
    driver: Arc<dyn WorkflowDriver>,
    cancel: CancelHandle,
    limits: VmLimits,
) -> Result<serde_json::Value, WorkflowPyError> {
    let wrapped = wrap_workflow_source(source);
    let os_policy = OsPolicy {
        datetime: DateTimeSource::CallHost,
        sleep: SleepMode::CallHost,
        ..OsPolicy::default()
    };
    let runner = MontyRun::new(
        wrapped,
        "workflow.py",
        vec!["args".to_string()],
        CompileOptions::default(),
    )
    .map_err(|err| WorkflowPyError::Script(err.to_string()))?
    .with_os_policy(os_policy);

    let resource_limits = ResourceLimits::default()
        .max_memory(limits.memory_limit_bytes)
        .max_recursion_depth(limits.max_recursion_depth)
        .max_turn_duration(Duration::from_secs(30));
    let tracker = ResourceTracker::new(resource_limits);

    let mut print_cb = DriverPrintWriter::new(driver.clone());
    let args_obj = json_to_monty(&args);
    let mut progress = runner
        .start(
            vec![args_obj],
            tracker,
            PrintWriter::Callback(&mut print_cb),
        )
        .map_err(|err| map_monty_error(&cancel, err))?;

    let tickets = TaskTickets::default();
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
                let answer = if lookup.object_id().is_none() && is_host_function(&lookup.name) {
                    NameLookupResult::Value(MontyObject::function(lookup.name.clone(), None))
                } else {
                    NameLookupResult::Undefined
                };
                progress = lookup
                    .resume(answer, PrintWriter::Callback(&mut print_cb))
                    .map_err(|err| map_monty_error(&cancel, err))?;
            }
            RunProgress::OsCall(os_call) => {
                let exc = MontyException::new(
                    ExcType::PermissionError,
                    Some("OS access is disabled in Workflow scripts".to_string()),
                );
                progress = os_call
                    .resume(
                        ExtFunctionResult::Error(exc),
                        PrintWriter::Callback(&mut print_cb),
                    )
                    .map_err(|err| map_monty_error(&cancel, err))?;
            }
            RunProgress::FunctionCall(call) => {
                let fn_name = call.function_name.as_str();
                match fn_name {
                    HOST_FN_LOG => {
                        let message = call
                            .args
                            .arg(0)
                            .and_then(|v| v.as_str())
                            .map(str::to_string)
                            .unwrap_or_default();
                        driver.progress(ProgressEvent::Log { message });
                        progress = call
                            .resume(MontyObject::none(), PrintWriter::Callback(&mut print_cb))
                            .map_err(|err| map_monty_error(&cancel, err))?;
                    }
                    HOST_FN_PHASE => {
                        let title = call
                            .args
                            .arg(0)
                            .and_then(|v| v.as_str())
                            .map(str::to_string)
                            .unwrap_or_default();
                        driver.progress(ProgressEvent::Phase { title });
                        progress = call
                            .resume(MontyObject::none(), PrintWriter::Callback(&mut print_cb))
                            .map_err(|err| map_monty_error(&cancel, err))?;
                    }
                    HOST_FN_SLOT_DROPPED => {
                        let construct = call
                            .args
                            .arg(0)
                            .and_then(|v| v.as_str())
                            .unwrap_or("parallel")
                            .to_string();
                        let kind = call
                            .args
                            .arg(1)
                            .and_then(|v| v.as_str())
                            .unwrap_or("script")
                            .to_string();
                        let slot = call
                            .args
                            .arg(2)
                            .and_then(|v| v.as_int())
                            .and_then(|n| u32::try_from(n).ok())
                            .unwrap_or(0);
                        driver.progress(ProgressEvent::FanoutSlotDropped {
                            construct,
                            kind,
                            slot,
                        });
                        progress = call
                            .resume(MontyObject::none(), PrintWriter::Callback(&mut print_cb))
                            .map_err(|err| map_monty_error(&cancel, err))?;
                    }
                    HOST_FN_EVERY_SLOT_FAILED => {
                        let construct = call
                            .args
                            .arg(0)
                            .and_then(|v| v.as_str())
                            .unwrap_or("parallel")
                            .to_string();
                        let failed = call
                            .args
                            .arg(1)
                            .and_then(|v| v.as_int())
                            .and_then(|n| u32::try_from(n).ok())
                            .unwrap_or(0);
                        let total = call
                            .args
                            .arg(2)
                            .and_then(|v| v.as_int())
                            .and_then(|n| u32::try_from(n).ok())
                            .unwrap_or(0);
                        driver.progress(ProgressEvent::FanoutAllSlotsFailed {
                            construct,
                            failed,
                            total,
                        });
                        progress = call
                            .resume(MontyObject::none(), PrintWriter::Callback(&mut print_cb))
                            .map_err(|err| map_monty_error(&cancel, err))?;
                    }
                    HOST_FN_CANCEL_TASKS => {
                        let group: Vec<u32> = call
                            .args
                            .arg(0)
                            .and_then(|v| v.items())
                            .unwrap_or_default()
                            .into_iter()
                            .filter_map(|item| item.as_int().and_then(|n| u32::try_from(n).ok()))
                            .collect();
                        for task_id in tickets.cancel(&group) {
                            driver.cancel_task(&task_id);
                        }
                        progress = call
                            .resume(MontyObject::none(), PrintWriter::Callback(&mut print_cb))
                            .map_err(|err| map_monty_error(&cancel, err))?;
                    }
                    HOST_FN_TASK => {
                        let call_id = call.call_id;
                        let opts_json = call
                            .args
                            .arg(0)
                            .and_then(|v| v.as_str())
                            .unwrap_or("{}")
                            .to_string();
                        let ticket = call
                            .args
                            .arg(1)
                            .and_then(|v| v.as_int())
                            .and_then(|n| u32::try_from(n).ok())
                            .unwrap_or(0);
                        tickets.open(ticket);
                        let task_driver = driver.clone();
                        let task_cancel = cancel.clone();
                        let task_tickets = tickets.clone();
                        pending.spawn(async move {
                            let envelope = task_host(
                                opts_json,
                                ticket,
                                task_tickets,
                                task_driver,
                                task_cancel,
                            )
                            .await;
                            (
                                call_id,
                                ExtFunctionResult::Return(MontyObject::string(envelope)),
                            )
                        });
                        progress = call
                            .resume_pending(PrintWriter::Callback(&mut print_cb))
                            .map_err(|err| map_monty_error(&cancel, err))?;
                    }
                    HOST_FN_VERIFY_CANDIDATE => {
                        let call_id = call.call_id;
                        let req_json = call
                            .args
                            .arg(0)
                            .and_then(|v| v.as_str())
                            .unwrap_or("{}")
                            .to_string();
                        let task_driver = driver.clone();
                        let task_cancel = cancel.clone();
                        pending.spawn(async move {
                            let envelope =
                                verify_candidate_host(req_json, task_driver, task_cancel).await;
                            (
                                call_id,
                                ExtFunctionResult::Return(MontyObject::string(envelope)),
                            )
                        });
                        progress = call
                            .resume_pending(PrintWriter::Callback(&mut print_cb))
                            .map_err(|err| map_monty_error(&cancel, err))?;
                    }
                    other => {
                        let exc = MontyException::new(
                            ExcType::NameError,
                            Some(format!("unknown workflow host function: {other}")),
                        );
                        progress = call
                            .resume(
                                ExtFunctionResult::Error(exc),
                                PrintWriter::Callback(&mut print_cb),
                            )
                            .map_err(|err| map_monty_error(&cancel, err))?;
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
                            "workflow deadlocked waiting for unresolved futures".to_string(),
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
                                "workflow host task panicked: {err}"
                            )));
                        }
                        None => break,
                    }
                    while let Some(next) = pending.try_join_next() {
                        if let Ok((id, res)) = next {
                            if wanted.contains(&id) {
                                batch.push((id, res));
                            } else {
                                ready_results.insert(id, res);
                            }
                        }
                    }
                }

                progress = resolve
                    .resume(batch, PrintWriter::Callback(&mut print_cb))
                    .map_err(|err| map_monty_error(&cancel, err))?;
            }
        }
    }
}

fn is_host_function(name: &str) -> bool {
    matches!(
        name,
        HOST_FN_TASK
            | HOST_FN_VERIFY_CANDIDATE
            | HOST_FN_CANCEL_TASKS
            | HOST_FN_LOG
            | HOST_FN_PHASE
            | HOST_FN_SLOT_DROPPED
            | HOST_FN_EVERY_SLOT_FAILED
    )
}

pub(crate) fn map_monty_error(cancel: &CancelHandle, err: MontyException) -> WorkflowPyError {
    if cancel.is_cancelled() {
        WorkflowPyError::Cancelled
    } else {
        WorkflowPyError::Script(err.to_string())
    }
}

pub(crate) fn json_to_monty(value: &serde_json::Value) -> MontyObject {
    match value {
        serde_json::Value::Null => MontyObject::none(),
        serde_json::Value::Bool(b) => MontyObject::bool(*b),
        serde_json::Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                MontyObject::int(i)
            } else if let Some(u) = n.as_u64() {
                MontyObject::bigint(u.into())
            } else if let Some(f) = n.as_f64() {
                MontyObject::float(f)
            } else {
                MontyObject::none()
            }
        }
        serde_json::Value::String(s) => MontyObject::string(s.clone()),
        serde_json::Value::Array(items) => MontyObject::list(items.iter().map(json_to_monty)),
        serde_json::Value::Object(map) => MontyObject::dict(
            map.iter()
                .map(|(k, v)| (MontyObject::string(k.clone()), json_to_monty(v))),
        ),
    }
}

pub(crate) fn monty_ref_to_json(
    value: ObjectRef<'_>,
) -> Result<serde_json::Value, WorkflowPyError> {
    match value.type_name() {
        "NoneType" => Ok(serde_json::Value::Null),
        "bool" => Ok(serde_json::Value::Bool(value.as_bool().unwrap_or(false))),
        "int" => {
            if let Some(i) = value.as_int() {
                Ok(serde_json::Value::Number(i.into()))
            } else if let Some(f) = value.as_float() {
                serde_json::Number::from_f64(f)
                    .map(serde_json::Value::Number)
                    .ok_or_else(|| {
                        WorkflowPyError::ResultEncoding("integer out of JSON range".to_string())
                    })
            } else {
                Err(WorkflowPyError::ResultEncoding(
                    "integer out of JSON range".to_string(),
                ))
            }
        }
        "float" => {
            let f = value.as_float().unwrap_or(f64::NAN);
            serde_json::Number::from_f64(f)
                .map(serde_json::Value::Number)
                .ok_or_else(|| WorkflowPyError::ResultEncoding(format!("non-finite float: {f}")))
        }
        "str" => Ok(serde_json::Value::String(
            value.as_str().unwrap_or_default().to_string(),
        )),
        "list" | "tuple" => {
            let items = value.items().unwrap_or_default();
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                out.push(monty_ref_to_json(item)?);
            }
            Ok(serde_json::Value::Array(out))
        }
        "dict" => {
            let pairs = value.pairs().unwrap_or_default();
            let mut map = serde_json::Map::with_capacity(pairs.len());
            for (k, v) in pairs {
                let key = if let Some(s) = k.as_str() {
                    s.to_string()
                } else {
                    k.py_repr()
                };
                map.insert(key, monty_ref_to_json(v)?);
            }
            Ok(serde_json::Value::Object(map))
        }
        other => Err(WorkflowPyError::ResultEncoding(format!(
            "unsupported Python return type `{other}`"
        ))),
    }
}

fn wrap_workflow_source(source: &str) -> String {
    let prelude = PY_PRELUDE.replace("__MAX_ITEMS__", &PARALLEL_MAX_ITEMS.to_string());
    let mut indented = String::with_capacity(source.len() + source.lines().count() * 4 + 64);
    for line in source.split_inclusive('\n') {
        if line == "\n" || line == "\r\n" {
            indented.push_str(line);
        } else {
            indented.push_str("    ");
            indented.push_str(line);
        }
    }
    if !indented.ends_with('\n') {
        indented.push('\n');
    }
    format!(
        "{prelude}\nasync def __wf_entry(args):\n{indented}    if 'main' in locals() and _wf_is_callable(locals()['main']):\n        return await _wf_maybe_await(locals()['main'](args))\n    if 'run' in locals() and _wf_is_callable(locals()['run']):\n        return await _wf_maybe_await(locals()['run'](args))\n    if 'result' in locals():\n        return locals()['result']\n    return None\nawait __wf_entry(args)\n"
    )
}

const PY_PRELUDE: &str = r#"import asyncio as _wf_asyncio
import json as _wf_json

_WF_MAX_ITEMS = __MAX_ITEMS__
_WF_HOST_KINDS = ("admission", "budget", "cancelled", "agent", "schema", "driver")
_WF_SLOT_MODES = ("settled", "fail-fast", "partial")
_wf_ticket_seq = 0
_wf_fail_fast_groups = []

_wf_error_kinds = {}

def _wf_is_callable(value):
    return type(value).__name__ in ("function", "builtin_function_or_method", "method", "type")

def _wf_is_awaitable(value):
    return type(value).__name__ in ("coroutine", "ExternalFuture", "GatherFuture", "Task")

async def _wf_maybe_await(value):
    if _wf_is_awaitable(value):
        return await value
    return value

def _wf_raise_task_error(message, kind="script"):
    err = RuntimeError(message)
    _wf_error_kinds[id(err)] = kind
    raise err

def _wf_error_kind(err):
    k = _wf_error_kinds.get(id(err))
    if k in _WF_HOST_KINDS:
        return k
    return "script"

def _wf_is_fatal(err):
    k = _wf_error_kind(err)
    return k == "cancelled" or k == "schema"

def _wf_slot_mode(fn_name, mode):
    if mode is None:
        return "settled"
    if mode not in _WF_SLOT_MODES:
        raise ValueError(f"{fn_name}(): unknown mode {mode!r}; expected one of {', '.join(_WF_SLOT_MODES)}")
    return mode

async def task(opts=None, **kwargs):
    global _wf_ticket_seq
    if opts is None:
        payload = dict(kwargs)
    elif isinstance(opts, dict):
        payload = dict(opts)
        payload.update(kwargs)
    else:
        raise TypeError("task(): expected a dict or keyword arguments")
    _wf_ticket_seq += 1
    ticket = _wf_ticket_seq
    for group in _wf_fail_fast_groups:
        group.append(ticket)
    raw = await __wf_task(_wf_json.dumps(payload), ticket)
    envelope = _wf_json.loads(raw)
    if "error" in envelope:
        kind = envelope.get("error_kind")
        if kind not in _WF_HOST_KINDS:
            kind = "script"
        _wf_raise_task_error(envelope["error"], kind)
    return envelope.get("value")

async def verify_candidate(request=None, **kwargs):
    if request is None:
        payload = dict(kwargs)
    elif isinstance(request, dict):
        payload = dict(request)
        payload.update(kwargs)
    else:
        raise TypeError("verify_candidate(): expected a dict or keyword arguments")
    raw = await __wf_verify_candidate(_wf_json.dumps(payload))
    envelope = _wf_json.loads(raw)
    if "error" in envelope:
        _wf_raise_task_error(
            envelope["error"],
            envelope.get("error_kind", "driver"),
        )
    return envelope.get("result")

async def parallel(items, mode="settled"):
    if not isinstance(items, (list, tuple)):
        raise TypeError("parallel(): expected a list of tasks or callables")
    if len(items) > _WF_MAX_ITEMS:
        raise ValueError(f"parallel(): max {_WF_MAX_ITEMS} items per call")
    mode = _wf_slot_mode("parallel", mode)
    fail_fast = mode == "fail-fast"
    partial = mode == "partial"
    errors = []
    group = [] if fail_fast else None
    if group is not None:
        _wf_fail_fast_groups.append(group)

    async def _run_slot(index, item):
        try:
            target = item() if _wf_is_callable(item) else item
            return await _wf_maybe_await(target)
        except Exception as err:
            kind = _wf_error_kind(err)
            msg = str(err)
            if kind == "cancelled":
                if group is not None:
                    __wf_cancel_tasks(group)
                raise
            if partial:
                errors.append({"index": index, "kind": kind, "message": msg})
                __wf_log(f"parallel(): partial mode kept a failed slot as __taskError (kind={kind}, slot {index}): {msg}")
                return {"__taskError": {"index": index, "kind": kind, "message": msg}}
            if _wf_is_fatal(err) or fail_fast:
                if fail_fast:
                    __wf_log(f"parallel(): fail-fast slot error (kind={kind}, slot {index}): {msg}")
                if group is not None:
                    __wf_cancel_tasks(group)
                raise
            errors.append({"index": index, "kind": kind, "message": msg})
            __wf_log(f"parallel(): dropped a failed slot as None (kind={kind}, slot {index}): {msg}")
            __wf_slot_dropped("parallel", kind, index)
            return None

    try:
        coros = [_run_slot(i, item) for i, item in enumerate(items)]
        results = list(await _wf_asyncio.gather(*coros))
    finally:
        if group is not None and group in _wf_fail_fast_groups:
            _wf_fail_fast_groups.remove(group)
    if len(results) > 0 and len(errors) == len(results):
        __wf_log(f"parallel(): every slot failed ({len(errors)} of {len(results)}); no work survived this fan-out")
        __wf_every_slot_failed("parallel", len(errors), len(results))
    return results

async def pipeline(items, stages, mode="settled"):
    if not isinstance(items, (list, tuple)):
        raise TypeError("pipeline(): expected a list of items")
    if len(items) > _WF_MAX_ITEMS:
        raise ValueError(f"pipeline(): max {_WF_MAX_ITEMS} items per call")
    mode = _wf_slot_mode("pipeline", mode)
    fail_fast = mode == "fail-fast"
    partial = mode == "partial"
    errors = []

    async def _run_item(index, item):
        value = item
        for stage in stages:
            try:
                value = await _wf_maybe_await(stage(value))
            except Exception as err:
                kind = _wf_error_kind(err)
                msg = str(err)
                if kind == "cancelled":
                    raise
                if partial:
                    errors.append({"index": index, "kind": kind, "message": msg})
                    __wf_log(f"pipeline(): partial mode kept item {index} as __taskError (kind={kind}): {msg}")
                    return {"__taskError": {"index": index, "kind": kind, "message": msg}}
                if _wf_is_fatal(err) or fail_fast:
                    if fail_fast:
                        __wf_log(f"pipeline(): fail-fast stage error on item {index} (kind={kind}): {msg}")
                    raise
                errors.append({"index": index, "kind": kind, "message": msg})
                __wf_log(f"pipeline(): dropped item {index} as None (kind={kind}): {msg}")
                __wf_slot_dropped("pipeline", kind, index)
                return None
        return value

    results = list(await _wf_asyncio.gather(*[_run_item(i, item) for i, item in enumerate(items)]))
    if len(results) > 0 and len(errors) == len(results):
        __wf_log(f"pipeline(): every item failed ({len(errors)} of {len(results)}); no work survived this pipeline")
        __wf_every_slot_failed("pipeline", len(errors), len(results))
    return results

def phase(title):
    __wf_phase(str(title))

def log(*values):
    parts = []
    for v in values:
        if isinstance(v, str):
            parts.append(v)
        else:
            try:
                parts.append(_wf_json.dumps(v))
            except Exception:
                parts.append(str(v))
    __wf_log(" ".join(parts))
"#;

async fn verify_candidate_host(
    call_json: String,
    driver: Arc<dyn WorkflowDriver>,
    cancel: CancelHandle,
) -> String {
    let outcome = verify_candidate_host_inner(call_json, driver, cancel).await;
    let envelope = match outcome {
        Ok(result) => serde_json::json!({ "result": result }),
        Err(TaskError { kind, message }) => serde_json::json!({
            "error": message,
            "error_kind": kind.as_str(),
        }),
    };
    envelope.to_string()
}

async fn verify_candidate_host_inner(
    call_json: String,
    driver: Arc<dyn WorkflowDriver>,
    cancel: CancelHandle,
) -> Result<serde_json::Value, TaskError> {
    if cancel.is_cancelled() {
        return Err(TaskError::new(
            TaskErrorKind::Cancelled,
            "verify_candidate(): run cancelled",
        ));
    }
    let request: serde_json::Value = serde_json::from_str(&call_json).map_err(|err| {
        TaskError::new(
            TaskErrorKind::Admission,
            format!("verify_candidate(): {err}"),
        )
    })?;
    tokio::select! {
        biased;
        _ = cancel.cancelled() => Err(TaskError::new(TaskErrorKind::Cancelled, "verify_candidate(): run cancelled")),
        res = driver.verify_candidate(request) => res.map_err(|err| TaskError::new(TaskErrorKind::from(&err), err.to_string())),
    }
}

async fn task_host(
    opts_json: String,
    ticket: u32,
    tickets: TaskTickets,
    driver: Arc<dyn WorkflowDriver>,
    cancel: CancelHandle,
) -> String {
    let outcome = task_host_inner(opts_json, ticket, &tickets, driver, cancel).await;
    tickets.close(ticket);
    let envelope = match outcome {
        Ok(value) => serde_json::json!({ "value": value }),
        Err(TaskError { kind, message }) => serde_json::json!({
            "error": message,
            "error_kind": kind.as_str(),
        }),
    };
    envelope.to_string()
}

fn reject_task(driver: &Arc<dyn WorkflowDriver>, opts_json: &str, message: String) -> String {
    let parsed = serde_json::from_str::<serde_json::Value>(opts_json).ok();
    let label = parsed
        .as_ref()
        .and_then(|v| v.get("label"))
        .and_then(serde_json::Value::as_str)
        .map(str::to_string);
    let phase = parsed
        .as_ref()
        .and_then(|v| v.get("phase"))
        .and_then(serde_json::Value::as_str)
        .map(str::to_string);
    driver.progress(ProgressEvent::TaskRejected {
        label,
        phase,
        message: message.clone(),
    });
    message
}

fn fail_schema(
    driver: &Arc<dyn WorkflowDriver>,
    task_id: String,
    attempt: u32,
    error: &ReplyDecodeError,
    raw: String,
    raw_truncated: bool,
) -> String {
    let message = error.message().to_string();
    driver.progress(ProgressEvent::TaskSchemaValidationFailed {
        task_id,
        kind: error.kind().to_string(),
        attempt,
        message: message.clone(),
        raw,
        raw_truncated,
    });
    message
}

fn repair_request(
    original: &TaskRequest,
    next_attempt: u32,
    error: &ReplyDecodeError,
    failed_raw: &str,
) -> TaskRequest {
    let mut request = original.clone();
    let schema = original
        .response_schema
        .as_ref()
        .expect("repair only runs when response_schema is set");
    request.description = format!(
        "[schema repair {next_attempt}] {}",
        repair_prompt(&original.description, schema, failed_raw, error)
    );
    request
}

fn cancelled_task() -> TaskError {
    TaskError::new(TaskErrorKind::Cancelled, "task(): run cancelled")
}

#[derive(Clone, Default)]
struct TaskTickets(Arc<Mutex<HashMap<u32, TicketState>>>);

#[derive(Default)]
struct TicketState {
    task_id: Option<String>,
    cancelled: bool,
}

impl TaskTickets {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<u32, TicketState>> {
        self.0.lock().unwrap_or_else(|poison| poison.into_inner())
    }

    fn open(&self, ticket: u32) {
        self.lock().insert(ticket, TicketState::default());
    }

    fn close(&self, ticket: u32) {
        self.lock().remove(&ticket);
    }

    fn started(&self, ticket: u32, task_id: &str) -> bool {
        let mut tickets = self.lock();
        let Some(state) = tickets.get_mut(&ticket) else {
            return false;
        };
        state.task_id = Some(task_id.to_string());
        state.cancelled
    }

    fn is_cancelled(&self, ticket: u32) -> bool {
        self.lock()
            .get(&ticket)
            .is_some_and(|state| state.cancelled)
    }

    fn cancel(&self, group: &[u32]) -> Vec<String> {
        let mut tickets = self.lock();
        group
            .iter()
            .filter_map(|ticket| {
                let state = tickets.get_mut(ticket)?;
                if state.cancelled {
                    return None;
                }
                state.cancelled = true;
                state.task_id.clone()
            })
            .collect()
    }
}

fn schema_task(message: String) -> TaskError {
    TaskError::new(TaskErrorKind::Schema, message)
}

async fn task_host_inner(
    opts_json: String,
    ticket: u32,
    tickets: &TaskTickets,
    driver: Arc<dyn WorkflowDriver>,
    cancel: CancelHandle,
) -> Result<serde_json::Value, TaskError> {
    let admission = |message: String| TaskError::new(TaskErrorKind::Admission, message);
    let workspace = driver.workspace_root();
    let request = parse_task_options(&opts_json, workspace.as_deref())
        .map_err(|message| admission(reject_task(&driver, &opts_json, message)))?;
    let validator = request
        .response_schema
        .as_ref()
        .map(|schema| compile_schema("task(): response_schema", schema))
        .transpose()
        .map_err(|message| admission(reject_task(&driver, &opts_json, message)))?;

    if cancel.is_cancelled() {
        return Err(cancelled_task());
    }

    let last_attempt = 1 + request.schema_repair_attempts.unwrap_or(1);
    let mut current = request.clone();
    let mut attempt: u32 = 0;
    loop {
        attempt += 1;
        let spawned_task = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err(cancelled_task()),
            res = driver.spawn_task(current.clone()) => res.map_err(|err| TaskError::new(TaskErrorKind::from(&err), err.to_string()))?,
        };
        let task_id = spawned_task.task_id;
        if tickets.started(ticket, &task_id) {
            driver.cancel_task(&task_id);
        }
        let completion = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err(cancelled_task()),
            completion = spawned_task.completion => completion.map_err(|_| {
                TaskError::new(
                    TaskErrorKind::Driver,
                    "task(): driver dropped the completion channel",
                )
            })?,
        };

        let text = match completion {
            TaskCompletion::Completed { text } => text,
            TaskCompletion::Failed { message } => {
                return Err(TaskError::new(
                    TaskErrorKind::Agent,
                    format!("task(): subagent failed: {message}"),
                ));
            }
            TaskCompletion::Cancelled => {
                return Err(TaskError::new(
                    TaskErrorKind::Cancelled,
                    "task(): subagent cancelled",
                ));
            }
            TaskCompletion::BudgetExhausted { message } => {
                return Err(TaskError::new(
                    TaskErrorKind::Budget,
                    format!("task(): budget exhausted: {message}"),
                ));
            }
        };
        let Some(validator) = validator.as_ref() else {
            return Ok(serde_json::Value::String(text));
        };
        let error = match decode_reply("task(): response_schema", &text, validator) {
            Ok(value) => return Ok(value),
            Err(error) => error,
        };
        let (raw, raw_truncated) = carried_raw(&text);
        if attempt >= last_attempt {
            return Err(schema_task(fail_schema(
                &driver,
                task_id,
                attempt,
                &error,
                raw,
                raw_truncated,
            )));
        }
        driver.progress(ProgressEvent::TaskSchemaRepairAttempted {
            task_id: task_id.clone(),
            kind: error.kind().to_string(),
            attempt,
            message: error.message().to_string(),
            raw: raw.clone(),
            raw_truncated,
        });
        if cancel.is_cancelled() || tickets.is_cancelled(ticket) {
            return Err(cancelled_task());
        }
        current = repair_request(&request, attempt + 1, &error, &raw);
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct TaskOptions {
    #[serde(alias = "title")]
    description: Option<String>,
    prompt: Option<String>,
    #[serde(alias = "type", alias = "subagent_type")]
    subagent_type: Option<String>,
    role: Option<String>,
    profile: Option<String>,
    model: Option<String>,
    #[serde(alias = "model_strength")]
    model_strength: Option<String>,
    thinking: Option<String>,
    cwd: Option<String>,
    #[serde(default)]
    worktree: bool,
    #[serde(default, alias = "workspace_policy")]
    workspace_policy: Option<String>,
    #[serde(alias = "write_authority")]
    write_authority: Option<String>,
    #[serde(default, alias = "write_roots")]
    write_roots: Vec<String>,
    #[serde(default, alias = "exact_files")]
    exact_files: Vec<String>,
    #[serde(default, alias = "coordination_contracts")]
    coordination_contracts: Vec<String>,
    #[serde(default)]
    dependencies: Vec<String>,
    #[serde(default)]
    acceptance: Vec<String>,
    #[serde(alias = "allowed_tools")]
    allowed_tools: Option<Vec<String>>,
    #[serde(alias = "max_depth")]
    max_depth: Option<u32>,
    #[serde(alias = "token_budget")]
    token_budget: Option<u64>,
    #[serde(alias = "max_steps")]
    max_steps: Option<u32>,
    #[serde(alias = "wall_time_secs")]
    wall_time_secs: Option<u64>,
    #[serde(alias = "response_schema")]
    response_schema: Option<serde_json::Value>,
    #[serde(default, alias = "schema_repair_attempts")]
    schema_repair_attempts: Option<u32>,
    label: Option<String>,
    phase: Option<String>,
}

fn parse_task_options(
    opts_json: &str,
    workspace: Option<&std::path::Path>,
) -> Result<TaskRequest, String> {
    let mut options: TaskOptions =
        serde_json::from_str(opts_json).map_err(|err| format!("task(): invalid options: {err}"))?;
    if let Some(policy) = options.workspace_policy.take() {
        match policy.trim().to_ascii_lowercase().as_str() {
            "worktree" => options.worktree = true,
            "shared" => {
                if options.worktree {
                    return Err(
                        "task(): workspace_policy 'shared' conflicts with worktree=True"
                            .to_string(),
                    );
                }
            }
            other => {
                return Err(format!(
                    "task(): workspace_policy must be shared or worktree; got {other:?}"
                ));
            }
        }
    }
    let description = options
        .prompt
        .or(options.description)
        .filter(|description| !description.trim().is_empty())
        .ok_or_else(|| "task(): 'prompt' (or 'description') is required".to_string())?;
    let role = options
        .role
        .as_deref()
        .map(normalize_profile)
        .transpose()
        .map_err(|err| format!("task(): role: {err}"))?;
    let profile = options
        .profile
        .as_deref()
        .map(normalize_profile)
        .transpose()
        .map_err(|err| format!("task(): {err}"))?;
    options.write_roots = normalize_task_paths("write_roots", options.write_roots, 32)?;
    options.exact_files = normalize_task_paths("exact_files", options.exact_files, 32)?;
    let cwd = options
        .cwd
        .as_deref()
        .map(|cwd| normalize_task_cwd_in(cwd, workspace))
        .transpose()?;
    options.coordination_contracts =
        normalize_task_string_list("coordination_contracts", options.coordination_contracts, 16)?;
    options.dependencies = normalize_task_string_list("dependencies", options.dependencies, 8)?;
    options.acceptance = normalize_task_string_list("acceptance", options.acceptance, 8)?;
    let write_authority = options
        .write_authority
        .as_deref()
        .map(|value| value.trim().to_ascii_lowercase())
        .map(|value| match value.as_str() {
            "read_only" | "workspace_write" | "worktree_write" => Ok(value),
            _ => Err(format!(
                "task(): write_authority must be read_only, workspace_write, or worktree_write; got {value:?}"
            )),
        })
        .transpose()?;
    if write_authority.as_deref() == Some("worktree_write") && !options.worktree {
        return Err("task(): write_authority worktree_write requires worktree=True".to_string());
    }
    let role_kind = role.as_deref().and_then(task_role_kind);
    let type_kind = options.subagent_type.as_deref().and_then(task_role_kind);
    if let (Some(role_kind), Some(type_kind)) = (role_kind, type_kind)
        && role_kind != type_kind
    {
        return Err("task(): role and subagent_type declare contradictory authorities".to_string());
    }
    let declared_kind = role_kind.or(type_kind);
    if matches!(declared_kind, Some(TaskRoleKind::ReadOnly))
        && write_authority
            .as_deref()
            .is_some_and(|authority| authority != "read_only")
    {
        return Err("task(): read-only roles cannot declare write-capable authority".to_string());
    }
    if let Some(attempts) = options.schema_repair_attempts
        && attempts > SCHEMA_REPAIR_MAX_ATTEMPTS
    {
        return Err(format!(
            "task(): schema_repair_attempts is bounded to {SCHEMA_REPAIR_MAX_ATTEMPTS}"
        ));
    }
    Ok(TaskRequest {
        description,
        subagent_type: options.subagent_type,
        role,
        profile,
        model: options.model,
        model_strength: options.model_strength,
        thinking: options.thinking,
        cwd,
        worktree: options.worktree,
        write_authority,
        write_roots: options.write_roots,
        exact_files: options.exact_files,
        coordination_contracts: options.coordination_contracts,
        dependencies: options.dependencies,
        acceptance: options.acceptance,
        allowed_tools: options.allowed_tools,
        disallowed_tools: Vec::new(),
        max_depth: options.max_depth,
        token_budget: options.token_budget,
        max_steps: options.max_steps,
        wall_time_secs: options.wall_time_secs,
        response_schema: options.response_schema,
        schema_repair_attempts: options.schema_repair_attempts,
        label: options.label,
        phase: options.phase,
    })
}

fn normalize_task_string_list(
    field: &str,
    values: Vec<String>,
    limit: usize,
) -> Result<Vec<String>, String> {
    if values.len() > limit {
        return Err(format!("task(): {field} accepts at most {limit} entries"));
    }
    let mut normalized = Vec::new();
    for value in values {
        let value = value.trim();
        if value.is_empty() || value.chars().count() > 512 {
            return Err(format!(
                "task(): {field} entries must be 1..=512 characters"
            ));
        }
        if !normalized.iter().any(|existing| existing == value) {
            normalized.push(value.to_string());
        }
    }
    Ok(normalized)
}

pub fn normalize_task_cwd(value: &str) -> Result<String, String> {
    normalize_task_paths("cwd", vec![value.to_owned()], 1).map(|mut paths| paths.remove(0))
}

pub fn normalize_task_cwd_in(
    value: &str,
    workspace: Option<&std::path::Path>,
) -> Result<String, String> {
    let raw = value.trim();
    let path = std::path::Path::new(raw);
    let Some(workspace) = workspace.filter(|_| path.is_absolute()) else {
        return normalize_task_cwd(value);
    };
    let outside = || {
        format!(
            "task(): cwd {raw:?} is outside the workspace {}; cwd entries must be bounded repo-relative paths or absolute paths inside the workspace",
            workspace.display()
        )
    };
    let mut remainder = path_keys(path).ok_or_else(outside)?.into_iter();
    for expected in path_keys(workspace).ok_or_else(outside)? {
        match remainder.next() {
            Some(actual) if actual.matches(&expected) => {}
            Some(PathKey::Parent) => {
                return Err("task(): cwd paths cannot contain parent traversal".to_string());
            }
            _ => return Err(outside()),
        }
    }
    let mut segments = Vec::new();
    for key in remainder {
        match key {
            PathKey::Name { original, .. } => segments.push(original),
            PathKey::Parent => {
                return Err("task(): cwd paths cannot contain parent traversal".to_string());
            }
            PathKey::Root => return Err(outside()),
        }
    }
    if segments.is_empty() {
        return Ok(".".to_string());
    }
    normalize_task_cwd(&segments.join("/"))
}

#[derive(Debug)]
enum PathKey {
    Root,
    Parent,
    Name { key: String, original: String },
}

impl PathKey {
    fn matches(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Root, Self::Root) | (Self::Parent, Self::Parent) => true,
            (Self::Name { key: left, .. }, Self::Name { key: right, .. }) => left == right,
            _ => false,
        }
    }
}

fn path_keys(path: &std::path::Path) -> Option<Vec<PathKey>> {
    use std::path::{Component, Prefix};
    let fold = |value: &str| {
        if cfg!(windows) {
            value.to_lowercase()
        } else {
            value.to_string()
        }
    };
    let mut keys = Vec::new();
    for component in path.components() {
        match component {
            Component::Prefix(prefix) => {
                let key = match prefix.kind() {
                    Prefix::Disk(drive) | Prefix::VerbatimDisk(drive) => {
                        format!("{}:", drive.to_ascii_lowercase() as char)
                    }
                    Prefix::UNC(server, share) | Prefix::VerbatimUNC(server, share) => format!(
                        "//{}/{}",
                        server.to_str()?.to_lowercase(),
                        share.to_str()?.to_lowercase()
                    ),
                    _ => prefix.as_os_str().to_str()?.to_lowercase(),
                };
                keys.push(PathKey::Name {
                    original: key.clone(),
                    key,
                });
            }
            Component::RootDir => keys.push(PathKey::Root),
            Component::CurDir => {}
            Component::ParentDir => keys.push(PathKey::Parent),
            Component::Normal(name) => {
                let original = name.to_str()?.to_string();
                keys.push(PathKey::Name {
                    key: fold(&original),
                    original,
                });
            }
        }
    }
    Some(keys)
}

fn normalize_task_paths(
    field: &str,
    values: Vec<String>,
    limit: usize,
) -> Result<Vec<String>, String> {
    if values.len() > limit {
        return Err(format!("task(): {field} accepts at most {limit} entries"));
    }
    let mut normalized = Vec::new();
    for raw in values {
        let raw = raw.trim().replace('\\', "/");
        let windows_drive = raw.as_bytes().get(1) == Some(&b':')
            && raw.as_bytes().first().is_some_and(u8::is_ascii_alphabetic);
        if raw.is_empty()
            || raw.chars().count() > 512
            || raw.starts_with('/')
            || raw.starts_with("//")
            || windows_drive
            || raw.chars().any(|ch| matches!(ch, '\0' | '\r' | '\n'))
        {
            return Err(format!(
                "task(): {field} entries must be bounded repo-relative paths"
            ));
        }
        let mut segments = Vec::new();
        for segment in raw.split('/') {
            match segment {
                "" | "." => {}
                ".." => {
                    return Err(format!(
                        "task(): {field} paths cannot contain parent traversal"
                    ));
                }
                value => segments.push(value),
            }
        }
        let path = if segments.is_empty() {
            ".".to_string()
        } else {
            segments.join("/")
        };
        if !normalized.contains(&path) {
            normalized.push(path);
        }
    }
    Ok(normalized)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TaskRoleKind {
    ReadOnly,
    General,
    Implementer,
}

fn task_role_kind(value: &str) -> Option<TaskRoleKind> {
    match value.trim().to_ascii_lowercase().as_str() {
        "explore" | "explorer" | "scout" | "plan" | "planner" | "review" | "reviewer"
        | "verify" | "verifier" => Some(TaskRoleKind::ReadOnly),
        "general" | "worker" => Some(TaskRoleKind::General),
        "implement" | "implementer" | "builder" => Some(TaskRoleKind::Implementer),
        _ => None,
    }
}
