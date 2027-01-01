pub(crate) struct StartupCleanup(Option<Box<dyn FnOnce() + Send + Sync>>);

impl StartupCleanup {
    pub(crate) fn new(cleanup: impl FnOnce() + Send + Sync + 'static) -> Self {
        Self(Some(Box::new(cleanup)))
    }

    pub(crate) fn after_draw(&mut self, result: anyhow::Result<()>) -> anyhow::Result<()> {
        result?;
        if let Some(cleanup) = self.0.take() {
            tokio::task::spawn_blocking(cleanup);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::StartupCleanup;
    use tokio::sync::oneshot;

    #[tokio::test(flavor = "current_thread")]
    async fn only_the_first_successful_draw_releases_cleanup_off_the_ui_thread() {
        let ui = std::thread::current().id();
        let (tx, mut rx) = oneshot::channel();
        let mut cleanup =
            StartupCleanup::new(move || tx.send(std::thread::current().id()).unwrap());
        assert!(
            cleanup
                .after_draw(Err(anyhow::anyhow!("draw failed")))
                .is_err()
        );
        assert_eq!(rx.try_recv(), Err(oneshot::error::TryRecvError::Empty));
        cleanup.after_draw(Ok(())).unwrap();
        assert!(cleanup.0.is_none());
        cleanup.after_draw(Ok(())).unwrap();
        assert_ne!(ui, rx.await.unwrap());
    }

    #[test]
    fn exit_before_a_draw_does_not_start_cleanup() {
        let (tx, mut rx) = oneshot::channel();
        let cleanup = StartupCleanup::new(move || tx.send(()).unwrap());
        drop(cleanup);
        assert_eq!(rx.try_recv(), Err(oneshot::error::TryRecvError::Closed));
    }
}
