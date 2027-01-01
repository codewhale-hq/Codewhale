use std::io;

#[cfg(test)]
pub(super) const KILL_ENV: &str = "CODEWHALE_TEST_KILL_AT";

#[cfg(test)]
pub(super) fn reached(step: &'static str) -> io::Result<()> {
    if std::env::var(KILL_ENV).is_ok_and(|wanted| wanted == step) {
        #[cfg(unix)]
        // SAFETY: the signal is sent to this process only.
        unsafe {
            libc::kill(libc::getpid(), libc::SIGKILL);
        }
        #[cfg(not(unix))]
        std::process::abort();
    }
    Ok(())
}

#[cfg(not(test))]
pub(super) const fn reached(_step: &'static str) -> io::Result<()> {
    Ok(())
}
