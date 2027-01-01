use super::{RuntimeServerShutdown, supervise_frontends};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

fn shutdown_handle() -> RuntimeServerShutdown {
    RuntimeServerShutdown {
        requested: tokio_util::sync::CancellationToken::new(),
        stopped: tokio_util::sync::CancellationToken::new(),
    }
}

/// A stand-in for `serve_runtime_api` that drains when asked, the way the
/// real one does. A fake that ignored the token would hang for reasons that
/// have nothing to do with the supervision being tested.
fn draining_server(
    shutdown: &RuntimeServerShutdown,
) -> impl std::future::Future<Output = std::io::Result<()>> {
    let requested = shutdown.requested.clone();
    async move {
        requested.cancelled().await;
        Ok(())
    }
}

/// The degraded start: HTTP only. Stopping the server must end the whole
/// supervision instead of waiting for an endpoint task that does not exist.
#[tokio::test]
async fn a_server_without_an_endpoint_stops_instead_of_waiting_forever() {
    let shutdown = shutdown_handle();
    let stdio = std::future::pending::<anyhow::Result<()>>();
    let (served, owner) = tokio::time::timeout(
        Duration::from_secs(5),
        supervise_frontends(
            async { Ok(()) },
            stdio,
            None::<(
                tokio::task::JoinHandle<Result<(), crate::daemon_socket::DaemonSocketError>>,
                fn(),
            )>,
            &shutdown,
        ),
    )
    .await
    .expect("a missing endpoint must not hold shutdown open");
    served.expect("the server result is passed through");
    owner.expect("a stop with no endpoint to wait for is a completed stop");
}

/// An endpoint that stops on its own is an error: nothing is serving the
/// Runtime host any more, so pretending the shutdown was clean would hide it.
#[tokio::test]
async fn an_endpoint_that_stops_first_is_reported() {
    let shutdown = shutdown_handle();
    let endpoint = Some((tokio::spawn(async { Ok(()) }), || {}));
    let stdio = std::future::pending::<anyhow::Result<()>>();
    let (_served, owner) = tokio::time::timeout(
        Duration::from_secs(5),
        supervise_frontends(draining_server(&shutdown), stdio, endpoint, &shutdown),
    )
    .await
    .expect("an endpoint that ends must end the supervision");
    let error = owner.expect_err("a stopped endpoint is not a clean shutdown");
    assert!(
        error
            .to_string()
            .contains("stopped before its Runtime host"),
        "{error}"
    );
}

/// The normal start: stopping the server asks the endpoint to stop and then
/// waits for it, so a second client is not left with a dead socket.
#[tokio::test]
async fn stopping_the_server_stops_and_joins_the_endpoint() {
    let shutdown = shutdown_handle();
    let asked = Arc::new(AtomicBool::new(false));
    let (stop_tx, stop_rx) = tokio::sync::oneshot::channel::<()>();
    let endpoint = Some((
        tokio::spawn(async move {
            let _ = stop_rx.await;
            Ok(())
        }),
        {
            let asked = asked.clone();
            move || {
                asked.store(true, Ordering::SeqCst);
                let _ = stop_tx.send(());
            }
        },
    ));
    let stdio = std::future::pending::<anyhow::Result<()>>();
    let (served, owner) = tokio::time::timeout(
        Duration::from_secs(5),
        supervise_frontends(async { Ok(()) }, stdio, endpoint, &shutdown),
    )
    .await
    .expect("the endpoint must be asked to stop and then joined");
    served.expect("the server result is passed through");
    owner.expect("the endpoint stopped when asked");
    assert!(
        asked.load(Ordering::SeqCst),
        "the endpoint was never asked to stop"
    );
}

/// A stdio frontend ending stops both the server and the endpoint.
#[tokio::test]
async fn a_finished_stdio_frontend_stops_the_other_components() {
    let shutdown = shutdown_handle();
    let asked = Arc::new(AtomicBool::new(false));
    let (stop_tx, stop_rx) = tokio::sync::oneshot::channel::<()>();
    let endpoint = Some((
        tokio::spawn(async move {
            let _ = stop_rx.await;
            Ok(())
        }),
        {
            let asked = asked.clone();
            move || {
                asked.store(true, Ordering::SeqCst);
                let _ = stop_tx.send(());
            }
        },
    ));
    let (served, owner) = tokio::time::timeout(
        Duration::from_secs(5),
        supervise_frontends(
            draining_server(&shutdown),
            async { Ok(()) },
            endpoint,
            &shutdown,
        ),
    )
    .await
    .expect("stdio ending must end the supervision");
    served.expect("the drained server has no error");
    owner.expect("the endpoint stopped when asked");
    assert!(
        asked.load(Ordering::SeqCst),
        "the endpoint was never asked to stop"
    );
}
