use super::*;

pub(super) struct EventAppendFaultGuard {
    restore: Option<EventAppendTestFaultRestore>,
}

impl EventAppendFaultGuard {
    pub(super) fn arm(thread_id: &str, fault: EventAppendTestFault) -> Self {
        Self::arm_repeated(thread_id, fault, 1)
    }

    pub(super) fn arm_repeated(thread_id: &str, fault: EventAppendTestFault, count: usize) -> Self {
        Self {
            restore: Some(set_test_event_append_fault(thread_id, fault, count)),
        }
    }
}

impl Drop for EventAppendFaultGuard {
    fn drop(&mut self) {
        if let Some(restore) = self.restore.take() {
            restore_test_event_append_fault(restore);
        }
    }
}
