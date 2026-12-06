use thiserror::Error;

#[derive(Debug, Error)]
pub enum WorkflowPyError {
    #[error("failed to initialize the Workflow Python VM: {0}")]
    VmInit(String),
    #[error("script error: {0}")]
    Script(String),
    #[error("workflow run cancelled")]
    Cancelled,
    #[error("script result is not JSON-encodable: {0}")]
    ResultEncoding(String),
    #[error("invalid workflow arguments: {0}")]
    InvalidArgs(String),
}

#[derive(Debug, Clone, Error)]
pub enum DriverError {
    #[error("spawn rejected: {0}")]
    Rejected(String),
    #[error("driver unavailable: {0}")]
    Unavailable(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskErrorKind {
    Admission,
    Budget,
    Cancelled,
    Agent,
    Schema,
    Driver,
}

impl TaskErrorKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Admission => "admission",
            Self::Budget => "budget",
            Self::Cancelled => "cancelled",
            Self::Agent => "agent",
            Self::Schema => "schema",
            Self::Driver => "driver",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskError {
    pub kind: TaskErrorKind,
    pub message: String,
}

impl TaskError {
    pub fn new(kind: TaskErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }
}

impl From<&DriverError> for TaskErrorKind {
    fn from(err: &DriverError) -> Self {
        match err {
            DriverError::Rejected(_) => Self::Admission,
            DriverError::Unavailable(_) => Self::Driver,
        }
    }
}
