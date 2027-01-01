use std::ops::Deref;
use std::sync::Arc;

pub(crate) struct SharedService<T>(Arc<dyn std::borrow::Borrow<T> + Send + Sync>);

impl<T: Send + Sync + 'static> From<Arc<T>> for SharedService<T> {
    fn from(service: Arc<T>) -> Self {
        Self(service)
    }
}

impl<T> Clone for SharedService<T> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl<T> Deref for SharedService<T> {
    type Target = T;

    fn deref(&self) -> &T {
        self.0.borrow()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn clones_share_the_original_service_until_the_last_owner_drops() {
        let counter = Arc::new(AtomicUsize::new(0));
        let weak = Arc::downgrade(&counter);
        let service = SharedService::from(Arc::clone(&counter));
        let worker = service.clone();
        std::thread::spawn(move || worker.fetch_add(1, Ordering::Relaxed))
            .join()
            .unwrap();
        assert_eq!(counter.load(Ordering::Relaxed), 1);
        drop(counter);
        assert!(weak.upgrade().is_some());
        drop(service);
        assert!(weak.upgrade().is_none());
    }
}
