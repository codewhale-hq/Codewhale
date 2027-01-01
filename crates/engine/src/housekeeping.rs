use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

#[cfg(test)]
use std::sync::atomic::AtomicUsize;

#[derive(Debug, Clone, Default)]
pub struct Housekeeping {
    stop: Arc<AtomicBool>,
    #[cfg(test)]
    checks_left: Option<Arc<AtomicUsize>>,
}

impl Housekeeping {
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Release);
    }

    #[must_use]
    pub fn stopped(&self) -> bool {
        #[cfg(test)]
        if let Some(left) = &self.checks_left
            && left
                .try_update(Ordering::AcqRel, Ordering::Acquire, |left| {
                    left.checked_sub(1)
                })
                .is_err()
        {
            self.stop();
        }
        self.stop.load(Ordering::Acquire)
    }

    #[cfg(test)]
    pub(crate) fn stopping_after(checks: usize) -> Self {
        Self {
            checks_left: Some(Arc::new(AtomicUsize::new(checks))),
            ..Self::default()
        }
    }
}
