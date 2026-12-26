use crate::llm_client::{LlmError, RetryOperation};
use codewhale_config::ProviderKind;
use codewhale_telemetry::{
    ErrorCounter, FailureClass, counters::http_status_counter, session_counters,
};

tokio::task_local! {
    static REQUEST_FAILURE: std::cell::Cell<Option<FailureClass>>;
}

pub(crate) async fn observe<F: std::future::Future>(
    future: F,
) -> (F::Output, Option<FailureClass>) {
    REQUEST_FAILURE
        .scope(std::cell::Cell::new(None), async {
            let result = future.await;
            (result, REQUEST_FAILURE.with(std::cell::Cell::get))
        })
        .await
}

fn classify(operation: RetryOperation, outcome: Result<u16, &LlmError>) -> Option<ErrorCounter> {
    if operation != RetryOperation::Inference {
        return None;
    }
    match outcome {
        Ok(status) => http_status_counter(status),
        Err(LlmError::ConnectError { .. } | LlmError::NetworkError(_) | LlmError::Timeout(_)) => {
            Some(ErrorCounter::NetworkError)
        }
        Err(_) => None,
    }
}

pub(super) fn started(operation: RetryOperation, provider: ProviderKind) {
    if operation == RetryOperation::Inference {
        session_counters().record_provider(provider);
        #[cfg(test)]
        observed::push(observed::Observed::Provider(provider.as_str()));
    }
}

pub(super) fn record(operation: RetryOperation, outcome: Result<u16, &LlmError>) {
    if operation == RetryOperation::Inference {
        let _ = REQUEST_FAILURE.try_with(|slot| slot.set(failure_class(outcome)));
    }
    if let Some(counter) = classify(operation, outcome) {
        bump(counter);
    }
}

fn failure_class(outcome: Result<u16, &LlmError>) -> Option<FailureClass> {
    match classify(RetryOperation::Inference, outcome)? {
        ErrorCounter::NetworkError => Some(FailureClass::Network),
        _ if matches!(outcome, Ok(401 | 403)) => Some(FailureClass::Auth),
        _ => Some(FailureClass::Provider),
    }
}

pub(super) fn record_header_timeout(error: &anyhow::Error) {
    if matches!(
        error.downcast_ref::<LlmError>(),
        Some(LlmError::HeaderTimeout { .. })
    ) {
        let _ = REQUEST_FAILURE.try_with(|slot| slot.set(Some(FailureClass::Network)));
        bump(ErrorCounter::NetworkError);
    }
}

fn bump(counter: ErrorCounter) {
    session_counters().bump_error(counter);
    #[cfg(test)]
    observed::push(observed::Observed::Error(counter));
}

#[cfg(test)]
pub(super) mod observed {
    use codewhale_telemetry::ErrorCounter;
    use std::cell::RefCell;

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(in crate::client) enum Observed {
        Provider(&'static str),
        Error(ErrorCounter),
    }

    thread_local! {
        static SEEN: RefCell<Vec<Observed>> = const { RefCell::new(Vec::new()) };
    }

    pub(super) fn push(entry: Observed) {
        SEEN.with(|seen| seen.borrow_mut().push(entry));
    }

    pub(in crate::client) fn take() -> Vec<Observed> {
        SEEN.with(|seen| std::mem::take(&mut *seen.borrow_mut()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use RetryOperation::{Inference, ReadOnly};
    use std::time::Duration;

    #[test]
    fn http_counts_use_physical_status_and_exclude_read_only_calls() {
        for (status, expected) in [
            (200, None),
            (302, None),
            (401, Some(ErrorCounter::ProviderHttp4xx)),
            (429, Some(ErrorCounter::ProviderHttp4xx)),
            (525, Some(ErrorCounter::ProviderHttp5xx)),
        ] {
            assert_eq!(classify(Inference, Ok(status)), expected);
            assert_eq!(classify(ReadOnly, Ok(status)), None);
        }
    }

    #[test]
    fn typed_transport_failures_are_separate_from_provider_responses() {
        for error in [
            LlmError::ConnectError {
                message: "fixture".into(),
                transient: false,
                timed_out: false,
            },
            LlmError::NetworkError("fixture".into()),
            LlmError::Timeout(Duration::ZERO),
        ] {
            assert_eq!(
                classify(Inference, Err(&error)),
                Some(ErrorCounter::NetworkError)
            );
            assert_eq!(classify(ReadOnly, Err(&error)), None);
        }
        let error = LlmError::ServerError {
            status: 503,
            message: "fixture".into(),
        };
        assert_eq!(classify(Inference, Err(&error)), None);
    }

    #[test]
    fn header_waits_are_recorded_separately_from_completed_attempts() {
        let error = LlmError::HeaderTimeout {
            waited: Duration::ZERO,
            http1: true,
            retried: 0,
        };
        assert_eq!(classify(Inference, Err(&error)), None);
        observed::take();
        record_header_timeout(&anyhow::Error::new(error));
        assert_eq!(
            observed::take(),
            vec![observed::Observed::Error(ErrorCounter::NetworkError)]
        );
    }

    #[tokio::test]
    async fn simultaneous_requests_keep_their_own_failure_class() {
        let (first, second) = tokio::join!(
            observe(async {
                record(Inference, Ok(401));
                tokio::task::yield_now().await;
            }),
            observe(async {
                record(Inference, Ok(503));
                tokio::task::yield_now().await;
                record(Inference, Ok(200));
            })
        );
        assert_eq!(first.1, Some(FailureClass::Auth));
        assert_eq!(second.1, None);
    }

    #[test]
    fn a_turn_failure_class_comes_from_the_physical_attempt() {
        for (status, expected) in [
            (200, None),
            (304, None),
            (400, Some(FailureClass::Provider)),
            (401, Some(FailureClass::Auth)),
            (403, Some(FailureClass::Auth)),
            (429, Some(FailureClass::Provider)),
            (503, Some(FailureClass::Provider)),
        ] {
            assert_eq!(failure_class(Ok(status)), expected, "{status}");
        }
        assert_eq!(
            failure_class(Err(&LlmError::Timeout(Duration::ZERO))),
            Some(FailureClass::Network)
        );
        assert_eq!(
            failure_class(Err(&LlmError::Other("fixture".into()))),
            None,
            "an error that never reached the wire is not a provider or network failure"
        );
    }

    #[test]
    fn only_inference_attempts_name_their_provider() {
        observed::take();
        started(ReadOnly, ProviderKind::Custom);
        assert_eq!(observed::take(), Vec::new());
        started(Inference, ProviderKind::Custom);
        assert_eq!(
            observed::take(),
            vec![observed::Observed::Provider("custom")]
        );
        assert!(
            session_counters()
                .providers()
                .iter()
                .any(|name| name == "custom")
        );
    }
}
