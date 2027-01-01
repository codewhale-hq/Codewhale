use super::super::ledger::FleetLedgerState;
use codewhale_protocol::fleet::{FleetReceipt, FleetTaskFailureKind, FleetTaskResult};

pub(super) fn latest_receipt_for_worker<'a>(
    state: &'a FleetLedgerState,
    worker_id: &str,
) -> Option<&'a FleetReceipt> {
    state
        .receipts
        .values()
        .filter(|receipt| receipt.worker_id == worker_id)
        .max_by_key(|receipt| &receipt.completed_at)
}

pub(super) fn receipt_summary(receipt: &FleetReceipt) -> String {
    let result = match receipt.result {
        FleetTaskResult::Pass => "pass",
        FleetTaskResult::Partial => "partial",
        FleetTaskResult::Fail => "fail",
        FleetTaskResult::Skip => "skip",
        FleetTaskResult::Timeout => "timeout",
    };
    let mut summary = format!("result={result}");
    if let Some(kind) = &receipt.failure_kind {
        let kind = match kind {
            FleetTaskFailureKind::Transport => "transport",
            FleetTaskFailureKind::Task => "task",
            FleetTaskFailureKind::Verifier => "verifier",
        };
        summary.push_str(&format!(" failure_kind={kind}"));
    }
    if let Some(notes) = receipt
        .score
        .as_ref()
        .and_then(|score| score.notes.as_deref())
        .filter(|notes| !notes.trim().is_empty())
    {
        // Notes may carry the worker's final-answer excerpt; the inspection
        // summary is a one-line status surface.
        summary.push_str(&format!(
            " notes={}",
            codewhale_util::utils::truncate_with_ellipsis(
                notes,
                RECEIPT_SUMMARY_NOTES_BYTES,
                "..."
            )
        ));
    }
    summary
}

/// Byte bound on receipt notes inside the one-line inspection summary.
const RECEIPT_SUMMARY_NOTES_BYTES: usize = 240;
