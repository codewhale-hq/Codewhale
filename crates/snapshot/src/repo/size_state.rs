#[cfg(test)]
use std::sync::atomic::AtomicBool;
#[cfg(any(test, feature = "test-support"))]
use std::sync::atomic::{AtomicUsize, Ordering};

#[cfg(test)]
pub(super) static FAIL_MEASUREMENT: AtomicBool = AtomicBool::new(false);

#[cfg(any(test, feature = "test-support"))]
static WORK_TREE_SCANS: AtomicUsize = AtomicUsize::new(0);

#[cfg(any(test, feature = "test-support"))]
pub(super) fn record_work_tree_scan() {
    WORK_TREE_SCANS.fetch_add(1, Ordering::SeqCst);
}

#[cfg(any(test, feature = "test-support"))]
pub fn work_tree_scans() -> usize {
    WORK_TREE_SCANS.load(Ordering::SeqCst)
}

impl crate::repo::SnapshotRepo {
    pub(super) fn measure_store_size(&self) -> std::io::Result<u64> {
        #[cfg(test)]
        if FAIL_MEASUREMENT.load(Ordering::SeqCst) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "simulated store size measurement failure",
            ));
        }
        super::super::size::store_size_bytes(&self.git_dir)
    }
}
