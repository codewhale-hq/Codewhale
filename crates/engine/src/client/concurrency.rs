use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

#[derive(Debug, Clone)]
pub(super) struct ProviderConcurrencyLimiter {
    semaphore: Arc<Semaphore>,
    active: Arc<AtomicUsize>,
    limit: usize,
    #[cfg(test)]
    pub(super) queued: Arc<tokio::sync::Notify>,
}

pub(super) struct ProviderRequestPermit {
    _permit: OwnedSemaphorePermit,
    active: Arc<AtomicUsize>,
}

impl ProviderConcurrencyLimiter {
    pub(super) fn new(limit: usize) -> Self {
        let limit = limit.max(1);
        Self {
            semaphore: Arc::new(Semaphore::new(limit)),
            active: Arc::new(AtomicUsize::new(0)),
            limit,
            #[cfg(test)]
            queued: Arc::new(tokio::sync::Notify::new()),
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
        let permit = wait.await.ok()?;
        self.active.fetch_add(1, Ordering::AcqRel);
        Some(ProviderRequestPermit {
            _permit: permit,
            active: Arc::clone(&self.active),
        })
    }

    pub(super) fn active(&self) -> usize {
        self.active.load(Ordering::Acquire)
    }

    pub(super) fn limit(&self) -> usize {
        self.limit
    }
}

impl Drop for ProviderRequestPermit {
    fn drop(&mut self) {
        self.active.fetch_sub(1, Ordering::AcqRel);
    }
}
