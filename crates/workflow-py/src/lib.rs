mod codemode;
mod driver;
mod error;
mod schema;
pub mod testing;
mod vm;

pub use driver::{
    ProgressEvent, SpawnedTask, TaskCompletion, TaskRequest, ToolCallRequest, ToolCallResponse,
    ToolInvoker, WorkflowDriver, normalize_profile,
};
pub use error::{DriverError, TaskError, TaskErrorKind, WorkflowPyError};
pub use schema::{
    ReplyDecodeError, SCHEMA_RAW_CARRY_CHARS, SCHEMA_RAW_PREVIEW_CHARS, SCHEMA_REPAIR_MAX_ATTEMPTS,
    compile_schema, decode_reply, repair_prompt,
};
pub use vm::{
    VmLimits, WorkflowRunCancel, WorkflowVm, normalize_task_cwd, normalize_task_cwd_in,
    validate_workflow_source,
};

pub const WORKFLOW_MAX_CONCURRENT: usize = 128;

pub const PARALLEL_MAX_ITEMS: usize = 1000;
