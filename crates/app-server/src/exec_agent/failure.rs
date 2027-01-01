use std::fmt;
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::Result;
use codewhale_engine::core::events::TurnOutcomeStatus;
use codewhale_engine::core::termination::RunTerminationReason;
use codewhale_error_taxonomy::ErrorCategory;

use super::{
    ExecOutputFormat, ExecStreamEvent, ExecSummary, emit_exec_stream_event, write_exec_json_receipt,
};

#[derive(Debug)]
struct InputError(anyhow::Error);

impl fmt::Display for InputError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0, f)
    }
}

impl std::error::Error for InputError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        self.0.source()
    }
}

pub fn input_error(error: anyhow::Error) -> anyhow::Error {
    let host_failure = error
        .chain()
        .filter_map(|cause| cause.downcast_ref::<io::Error>())
        .any(|error| !is_correctable(error.kind()));
    if host_failure || exec_failure_category(&error).is_some() {
        return error;
    }
    InputError(error).into()
}

fn is_correctable(kind: io::ErrorKind) -> bool {
    matches!(
        kind,
        io::ErrorKind::NotFound
            | io::ErrorKind::PermissionDenied
            | io::ErrorKind::IsADirectory
            | io::ErrorKind::NotADirectory
            | io::ErrorKind::InvalidInput
            | io::ErrorKind::InvalidData
            | io::ErrorKind::InvalidFilename
    )
}

pub fn exec_failure_category(error: &anyhow::Error) -> Option<ErrorCategory> {
    error
        .chain()
        .any(|cause| cause.is::<InputError>())
        .then_some(ErrorCategory::InvalidInput)
}

pub fn write_exec_failure_receipt(
    receipt_written: &AtomicBool,
    json_output: bool,
    output_format: ExecOutputFormat,
    mode: &str,
    provider: &str,
    error: &str,
    category: Option<ErrorCategory>,
) -> Result<()> {
    if receipt_written.load(Ordering::SeqCst) {
        return Ok(());
    }
    if !json_output && output_format != ExecOutputFormat::StreamJson {
        return Ok(());
    }
    let mut summary = ExecSummary::new(mode, provider.to_string(), String::new(), String::new());
    summary.record_turn_outcome(TurnOutcomeStatus::Failed, Some(error.to_string()));
    if let Some(category) = category {
        summary.error_category = Some(category.to_string());
        if category == ErrorCategory::InvalidInput {
            summary.termination_reason =
                Some(RunTerminationReason::InputError.as_str().to_string());
        }
    }
    if json_output {
        summary.settle(None, 0, false);
        return write_exec_json_receipt(&summary, receipt_written);
    }
    receipt_written.store(true, Ordering::SeqCst);
    emit_exec_stream_event(&ExecStreamEvent::StartError {
        error: error.to_string(),
        error_category: summary.error_category.unwrap_or_default(),
        termination_reason: summary.termination_reason.unwrap_or_default(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Context as _;

    #[test]
    fn only_correctable_failures_become_input_errors() {
        let failure = |kind| {
            input_error(
                Err::<(), _>(io::Error::from(kind))
                    .context("failed to read --prompt-file")
                    .unwrap_err(),
            )
        };
        for kind in [
            io::ErrorKind::NotFound,
            io::ErrorKind::PermissionDenied,
            io::ErrorKind::IsADirectory,
            io::ErrorKind::InvalidData,
        ] {
            let error = failure(kind);
            assert_eq!(
                exec_failure_category(&error),
                Some(ErrorCategory::InvalidInput)
            );
            assert_eq!(error.to_string(), "failed to read --prompt-file");
            assert_eq!(error.chain().count(), 2, "{error:#}");
        }
        for kind in [
            io::ErrorKind::Other,
            io::ErrorKind::StorageFull,
            io::ErrorKind::ResourceBusy,
            io::ErrorKind::TimedOut,
        ] {
            assert_eq!(exec_failure_category(&failure(kind)), None, "{kind:?}");
        }
    }
}
