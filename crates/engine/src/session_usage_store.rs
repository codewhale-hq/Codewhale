//! Session-manager-backed implementation of [`crate::session_usage_persistence::SessionUsagePersistence`].
//!
//! Runtime cost accounting publishes usage and decision receipts through the
//! persistence trait so its own module never names the session store. This
//! adapter owns that one link and keeps the existing write order: open the
//! session store for the origin, persist through the manager, then record the
//! live-origin side effects.

use std::path::Path;

use crate::cost_status::{
    CostScopeToken, RuntimeDecisionReceipt, RuntimeUsageDropRecord, RuntimeUsageRecord,
};
use crate::session_manager::SessionManager;
use crate::session_usage_persistence::SessionUsagePersistence;
use crate::usage_persistence::{
    report_missing_usage_for_interactive_origin_with_manager,
    report_runtime_usage_record_for_origin_with_manager,
};

pub(crate) struct SessionManagerUsageStore;

static SESSION_MANAGER_USAGE_STORE: SessionManagerUsageStore = SessionManagerUsageStore;

pub(crate) fn session_usage_store() -> &'static dyn SessionUsagePersistence {
    &SESSION_MANAGER_USAGE_STORE
}

impl SessionUsagePersistence for SessionManagerUsageStore {
    fn publish_runtime_usage(
        &self,
        sessions_dir: &Path,
        scope: CostScopeToken,
        session_id: &str,
        operation_id: &str,
        record: &RuntimeUsageRecord,
    ) -> std::io::Result<()> {
        let manager = SessionManager::new(sessions_dir.to_path_buf())?;
        report_runtime_usage_record_for_origin_with_manager(
            scope,
            session_id,
            operation_id,
            record,
            &manager,
        )
    }

    fn publish_missing_usage(
        &self,
        sessions_dir: &Path,
        scope: CostScopeToken,
        session_id: &str,
        operation_id: &str,
        record: &RuntimeUsageDropRecord,
    ) -> bool {
        SessionManager::new(sessions_dir.to_path_buf()).is_ok_and(|manager| {
            report_missing_usage_for_interactive_origin_with_manager(
                scope,
                session_id,
                operation_id,
                &record.source_id,
                &record.route,
                record.reason,
                &manager,
            )
        })
    }

    fn publish_decision_receipt(
        &self,
        sessions_dir: &Path,
        scope: CostScopeToken,
        session_id: &str,
        operation_id: &str,
        receipt: &RuntimeDecisionReceipt,
        on_live_origin: &mut dyn FnMut(),
    ) -> bool {
        let _ = scope;
        let Ok(manager) = SessionManager::new(sessions_dir.to_path_buf()) else {
            return false;
        };
        if !manager
            .persist_late_decision_receipt(session_id, operation_id, receipt)
            .unwrap_or(false)
        {
            return false;
        }
        let _ = manager.with_live_session_origin(session_id, || {
            on_live_origin();
            true
        });
        true
    }
}
