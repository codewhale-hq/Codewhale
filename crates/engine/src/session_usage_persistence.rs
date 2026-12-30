//! Session-store boundary used by runtime cost accounting.
//!
//! Cost accounting publishes usage, missing-usage and decision receipts through
//! this trait so the session store stays a replaceable backend rather than a
//! compile-time neighbour. The SessionManager-backed adapter lives in
//! `session_usage_store`.

use std::path::Path;

use crate::cost_status::{
    CostScopeToken, RuntimeDecisionReceipt, RuntimeUsageDropRecord, RuntimeUsageRecord,
};

/// Session-store boundary for durable usage, missing-usage and decision
/// receipts.
pub(crate) trait SessionUsagePersistence: Sync {
    /// Persist one admitted runtime usage record for its origin session.
    fn publish_runtime_usage(
        &self,
        sessions_dir: &Path,
        scope: CostScopeToken,
        session_id: &str,
        operation_id: &str,
        record: &RuntimeUsageRecord,
    ) -> std::io::Result<()>;

    /// Persist one missing-usage receipt for its origin session.
    fn publish_missing_usage(
        &self,
        sessions_dir: &Path,
        scope: CostScopeToken,
        session_id: &str,
        operation_id: &str,
        record: &RuntimeUsageDropRecord,
    ) -> bool;

    /// Persist one late decision receipt and run `on_live_origin` while the
    /// origin session is live.
    fn publish_decision_receipt(
        &self,
        sessions_dir: &Path,
        scope: CostScopeToken,
        session_id: &str,
        operation_id: &str,
        receipt: &RuntimeDecisionReceipt,
        on_live_origin: &mut dyn FnMut(),
    ) -> bool;
}
