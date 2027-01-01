use codewhale_engine::housekeeping::Housekeeping;

pub(crate) struct StartupCleanup {
    cleanup: Option<Box<dyn FnOnce() + Send + Sync>>,
    housekeeping: Housekeeping,
}

impl StartupCleanup {
    pub(crate) fn new(cleanup: impl FnOnce(&Housekeeping) + Send + Sync + 'static) -> Self {
        let housekeeping = Housekeeping::default();
        let signal = housekeeping.clone();
        Self {
            cleanup: Some(Box::new(move || cleanup(&signal))),
            housekeeping,
        }
    }

    pub(crate) fn housekeeping(&self) -> Housekeeping {
        self.housekeeping.clone()
    }

    pub(crate) fn after_draw(&mut self, result: anyhow::Result<()>) -> anyhow::Result<()> {
        result?;
        if let Some(cleanup) = self.cleanup.take() {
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
            StartupCleanup::new(move |_| tx.send(std::thread::current().id()).unwrap());
        assert!(
            cleanup
                .after_draw(Err(anyhow::anyhow!("draw failed")))
                .is_err()
        );
        assert_eq!(rx.try_recv(), Err(oneshot::error::TryRecvError::Empty));
        cleanup.after_draw(Ok(())).unwrap();
        assert!(cleanup.cleanup.is_none());
        cleanup.after_draw(Ok(())).unwrap();
        assert_ne!(ui, rx.await.unwrap());
    }

    #[test]
    fn exit_before_a_draw_does_not_start_cleanup() {
        let (tx, mut rx) = oneshot::channel();
        let cleanup = StartupCleanup::new(move |_| tx.send(()).unwrap());
        drop(cleanup);
        assert_eq!(rx.try_recv(), Err(oneshot::error::TryRecvError::Closed));
    }
}
