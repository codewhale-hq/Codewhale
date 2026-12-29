use std::sync::Mutex;
use std::time::{Duration, Instant};

const LATE_DELIVERY: Duration = Duration::from_secs(1);
const INTERRUPTED: i32 = 130;
#[cfg(not(unix))]
const CONSOLE_CLOSED: i32 = 129;

#[derive(Clone, Copy)]
enum InterruptOwner {
    Codewhale,
    Child,
    ChildUntil(Instant),
}

static INTERRUPT_OWNER: Mutex<InterruptOwner> = Mutex::new(InterruptOwner::Codewhale);

fn set_interrupt_owner(owner: InterruptOwner) {
    *INTERRUPT_OWNER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = owner;
}

fn child_owns_interrupt() -> bool {
    match *INTERRUPT_OWNER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
    {
        InterruptOwner::Codewhale => false,
        InterruptOwner::Child => true,
        InterruptOwner::ChildUntil(until) => Instant::now() < until,
    }
}

pub(crate) struct ChildOwnsInterrupt;

impl ChildOwnsInterrupt {
    pub(crate) fn begin() -> Self {
        set_interrupt_owner(InterruptOwner::Child);
        Self
    }
}

impl Drop for ChildOwnsInterrupt {
    fn drop(&mut self) {
        set_interrupt_owner(InterruptOwner::ChildUntil(Instant::now() + LATE_DELIVERY));
    }
}

impl TerminatingSignals {
    pub(crate) async fn wait_unless_child_owns_interrupt(&mut self) -> i32 {
        loop {
            let exit_code = self.wait().await;
            if exit_code != INTERRUPTED || !child_owns_interrupt() {
                return exit_code;
            }
        }
    }
}

/// Terminating-signal streams, registered up front and awaited later.
///
/// Splitting registration from the await is the point: the OS disposition
/// changes when `register` returns, not when the waiting task is first polled.
#[cfg(unix)]
pub(crate) struct TerminatingSignals {
    sigint: Option<tokio::signal::unix::Signal>,
    sigterm: Option<tokio::signal::unix::Signal>,
    sighup: Option<tokio::signal::unix::Signal>,
}

#[cfg(unix)]
impl TerminatingSignals {
    /// Install the handlers. Failing to install any individual stream is
    /// non-fatal: we still want the others to work.
    pub(crate) fn register() -> Self {
        use tokio::signal::unix::{SignalKind, signal};
        Self {
            sigint: signal(SignalKind::interrupt()).ok(),
            sigterm: signal(SignalKind::terminate()).ok(),
            sighup: signal(SignalKind::hangup()).ok(),
        }
    }

    /// Resolve with 128 + signal number for whichever arrives first. The
    /// fallback never-resolving future keeps `select!` well-typed when a
    /// stream failed to register.
    pub(crate) async fn wait(&mut self) -> i32 {
        tokio::select! {
            _ = async { match self.sigint.as_mut() { Some(s) => { s.recv().await; }, None => std::future::pending::<()>().await, } } => 130,
            _ = async { match self.sigterm.as_mut() { Some(s) => { s.recv().await; }, None => std::future::pending::<()>().await, } } => 143,
            _ = async { match self.sighup.as_mut() { Some(s) => { s.recv().await; }, None => std::future::pending::<()>().await, } } => 129,
        }
    }
}

/// Windows console events share the bounded cleanup path. Logoff and shutdown
/// notifications are not handled here.
#[cfg(not(unix))]
pub(crate) struct TerminatingSignals {
    ctrl_c: Option<tokio::signal::windows::CtrlC>,
    ctrl_break: Option<tokio::signal::windows::CtrlBreak>,
    ctrl_close: Option<tokio::signal::windows::CtrlClose>,
}

#[cfg(not(unix))]
impl TerminatingSignals {
    pub(crate) fn register() -> Self {
        Self {
            ctrl_c: tokio::signal::windows::ctrl_c().ok(),
            ctrl_break: tokio::signal::windows::ctrl_break().ok(),
            ctrl_close: tokio::signal::windows::ctrl_close().ok(),
        }
    }

    pub(crate) async fn wait(&mut self) -> i32 {
        tokio::select! {
            _ = async { match self.ctrl_c.as_mut() { Some(s) => { s.recv().await; }, None => std::future::pending::<()>().await, } } => INTERRUPTED,
            _ = async { match self.ctrl_break.as_mut() { Some(s) => { s.recv().await; }, None => std::future::pending::<()>().await, } } => INTERRUPTED,
            _ = async { match self.ctrl_close.as_mut() { Some(s) => { s.recv().await; }, None => std::future::pending::<()>().await, } } => CONSOLE_CLOSED,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_interrupt_belongs_to_the_child_only_around_its_handoff() {
        assert!(!child_owns_interrupt());
        let handoff = ChildOwnsInterrupt::begin();
        assert!(child_owns_interrupt());
        drop(handoff);
        assert!(
            child_owns_interrupt(),
            "a late delivery is still the child's"
        );
        std::thread::sleep(LATE_DELIVERY);
        assert!(!child_owns_interrupt());
    }
}
