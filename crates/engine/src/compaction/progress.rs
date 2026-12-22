use std::future::Future;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::time::Instant;

tokio::task_local! {
    static CLOCK: Arc<ProgressClock>;
}

type OnProgress = Box<dyn Fn() + Send + Sync>;

struct State {
    last: Instant,
    declared_waits: usize,
}

pub(crate) struct ProgressClock {
    state: Mutex<State>,
    on_progress: Option<OnProgress>,
}

impl ProgressClock {
    pub(crate) fn new(on_progress: Option<OnProgress>) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(State {
                last: Instant::now(),
                declared_waits: 0,
            }),
            on_progress,
        })
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn mark(&self) {
        self.state().last = Instant::now();
        if let Some(on_progress) = &self.on_progress {
            on_progress();
        }
    }

    pub(crate) fn idle(&self) -> Duration {
        self.state().last.elapsed()
    }

    pub(crate) async fn run<F: Future>(
        self: &Arc<Self>,
        limit: Duration,
        future: F,
    ) -> Option<F::Output> {
        self.mark();
        let mut future = std::pin::pin!(CLOCK.scope(Arc::clone(self), future));
        loop {
            let expires = self.state().last + limit;
            tokio::select! {
                biased;
                output = &mut future => return Some(output),
                () = tokio::time::sleep_until(expires) => {
                    if self.state().declared_waits > 0 {
                        self.mark();
                    } else if self.idle() >= limit {
                        return None;
                    }
                }
            }
        }
    }
}

pub(crate) fn mark() {
    let _ = CLOCK.try_with(|clock| clock.mark());
}

pub(crate) fn tracked() -> bool {
    CLOCK.try_with(|_| ()).is_ok()
}

pub(crate) struct DeclaredWait(Option<Arc<ProgressClock>>);

pub(crate) fn declared_wait() -> DeclaredWait {
    let clock = CLOCK.try_with(Arc::clone).ok();
    if let Some(clock) = &clock {
        clock.state().declared_waits += 1;
    }
    DeclaredWait(clock)
}

impl Drop for DeclaredWait {
    fn drop(&mut self) {
        if let Some(clock) = &self.0 {
            clock.state().declared_waits -= 1;
            clock.mark();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIMIT: Duration = Duration::from_secs(60);

    #[tokio::test(start_paused = true)]
    async fn only_time_without_progress_counts_against_the_limit() {
        let steady = ProgressClock::new(None)
            .run(LIMIT, async {
                for _ in 0..10 {
                    tokio::time::sleep(LIMIT - Duration::from_secs(1)).await;
                    mark();
                }
                "done"
            })
            .await;
        assert_eq!(steady, Some("done"));

        let backoff = ProgressClock::new(None)
            .run(
                LIMIT,
                crate::llm_client::rate_limit::wait(LIMIT.saturating_mul(5)),
            )
            .await;
        assert_eq!(backoff, Some(()));

        let started = Instant::now();
        let clock = ProgressClock::new(None);
        let stalled = clock.run(LIMIT, std::future::pending::<()>()).await;
        assert_eq!(stalled, None);
        assert_eq!(started.elapsed(), LIMIT);
        assert_eq!(clock.idle(), LIMIT);
    }

    #[tokio::test(start_paused = true)]
    async fn work_that_finishes_as_the_limit_arrives_is_kept() {
        let finished = ProgressClock::new(None)
            .run(LIMIT, tokio::time::sleep(LIMIT))
            .await;
        assert_eq!(finished, Some(()));
    }
}
