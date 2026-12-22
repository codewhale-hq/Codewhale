use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use tokio::sync::{Notify, OwnedSemaphorePermit, Semaphore};

use crate::compaction::progress;

#[derive(Debug, Clone)]
pub(super) struct ProviderConcurrencyLimiter {
    semaphore: Arc<Semaphore>,
    active: Arc<AtomicUsize>,
    limit: usize,
    holder_activity: Arc<Notify>,
    #[cfg(test)]
    pub(super) queued: Arc<Notify>,
}

pub(super) struct ProviderRequestPermit {
    _permit: OwnedSemaphorePermit,
    active: Arc<AtomicUsize>,
    holder_activity: Arc<Notify>,
}

impl ProviderConcurrencyLimiter {
    pub(super) fn new(limit: usize) -> Self {
        let limit = limit.max(1);
        Self {
            semaphore: Arc::new(Semaphore::new(limit)),
            active: Arc::new(AtomicUsize::new(0)),
            limit,
            holder_activity: Arc::new(Notify::new()),
            #[cfg(test)]
            queued: Arc::new(Notify::new()),
        }
    }

    pub(super) async fn acquire(&self) -> Option<ProviderRequestPermit> {
        let wait = Arc::clone(&self.semaphore).acquire_owned();
        #[cfg(test)]
        let wait = async {
            let mut wait = std::pin::pin!(tokio::task::unconstrained(wait));
            std::future::poll_fn(|cx| {
                let result = std::future::Future::poll(wait.as_mut(), cx);
                if result.is_pending() {
                    self.queued.notify_one();
                }
                result
            })
            .await
        };
        let mut wait = std::pin::pin!(wait);
        let permit = loop {
            let holder_activity = self.holder_activity.notified();
            tokio::select! {
                biased;
                permit = &mut wait => break permit.ok()?,
                () = holder_activity, if progress::tracked() => progress::mark(),
            }
        };
        progress::mark();
        self.active.fetch_add(1, Ordering::AcqRel);
        Some(ProviderRequestPermit {
            _permit: permit,
            active: Arc::clone(&self.active),
            holder_activity: Arc::clone(&self.holder_activity),
        })
    }

    pub(super) fn active(&self) -> usize {
        self.active.load(Ordering::Acquire)
    }

    pub(super) fn limit(&self) -> usize {
        self.limit
    }
}

impl ProviderRequestPermit {
    pub(super) fn note_activity(&self) {
        self.holder_activity.notify_waiters();
    }
}

impl Drop for ProviderRequestPermit {
    fn drop(&mut self) {
        self.active.fetch_sub(1, Ordering::AcqRel);
        self.holder_activity.notify_waiters();
    }
}
