use crate::llm_client::{LlmError, RequestTransmission};
use codewhale_error_taxonomy::{
    ErrorCategory, ErrorEnvelope, ErrorSeverity, classify_error_message,
};
use serde::{Deserialize, Serialize};

/// Structured, secret-free failure cause attached to provider request receipts
/// and persisted turn outcomes so downstream tools do not have to parse English
/// error prose (#7328).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProviderFailureCause {
    pub code: String,
    pub category: ErrorCategory,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transmission: Option<RequestTransmission>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub http_status: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phase: Option<String>,
}

#[derive(Debug, thiserror::Error)]
#[error("{message}")]
struct StreamRejection {
    message: String,
    cause: ProviderFailureCause,
}

fn llm_error_http_status(error: &LlmError) -> Option<u16> {
    match error {
        LlmError::ServerError { status, .. } | LlmError::InvalidRequest { status, .. } => {
            Some(*status)
        }
        _ => None,
    }
}

fn llm_error_timeout_ms(error: &LlmError) -> Option<u64> {
    match error {
        LlmError::Timeout(duration) if !duration.is_zero() => {
            Some(u64::try_from(duration.as_millis()).unwrap_or(u64::MAX))
        }
        LlmError::HeaderTimeout { waited, .. } => {
            Some(u64::try_from(waited.as_millis()).unwrap_or(u64::MAX))
        }
        _ => None,
    }
}

impl ProviderFailureCause {
    #[must_use]
    pub fn from_llm_error(error: &anyhow::Error, phase: Option<&str>) -> Self {
        if let Some(rejection) = error.downcast_ref::<StreamRejection>() {
            return rejection.cause.clone();
        }
        if let Some(llm) = error.downcast_ref::<LlmError>() {
            let (code, category, default_phase) = match llm {
                LlmError::QuotaWindow { .. } => (
                    "llm_quota_window".to_string(),
                    ErrorCategory::RateLimit,
                    None,
                ),
                LlmError::RateLimited { .. } => (
                    "llm_rate_limited".to_string(),
                    ErrorCategory::RateLimit,
                    None,
                ),
                LlmError::QuotaExhausted(_) => (
                    "llm_quota_exhausted".to_string(),
                    ErrorCategory::RateLimit,
                    None,
                ),
                LlmError::ServerError { status, .. } => (
                    format!("llm_server_{status}"),
                    ErrorCategory::Internal,
                    None,
                ),
                LlmError::NetworkError(_) => (
                    "llm_network_error".to_string(),
                    ErrorCategory::Network,
                    None,
                ),
                LlmError::HeaderTimeout { .. } => (
                    "llm_network_error".to_string(),
                    ErrorCategory::Network,
                    Some("header_timeout"),
                ),
                LlmError::ConnectError { .. } => (
                    "llm_connect_before_dispatch".to_string(),
                    ErrorCategory::Network,
                    Some("connect"),
                ),
                LlmError::Timeout(_) => (
                    "llm_timeout".to_string(),
                    ErrorCategory::Timeout,
                    Some("timeout"),
                ),
                LlmError::AuthenticationError(_) => (
                    "llm_auth_error".to_string(),
                    ErrorCategory::Authentication,
                    None,
                ),
                LlmError::AuthorizationError(_) => (
                    "llm_authorization_error".to_string(),
                    ErrorCategory::Authorization,
                    None,
                ),
                LlmError::InvalidRequest { .. } => (
                    "llm_invalid_request".to_string(),
                    ErrorCategory::InvalidInput,
                    None,
                ),
                LlmError::ModelError(_) => (
                    "llm_model_error".to_string(),
                    ErrorCategory::InvalidInput,
                    None,
                ),
                LlmError::ContentPolicyError(_) => (
                    "llm_content_policy".to_string(),
                    ErrorCategory::Authorization,
                    None,
                ),
                LlmError::ParseError(_) => {
                    ("llm_parse_error".to_string(), ErrorCategory::Parse, None)
                }
                LlmError::ContextLengthError(_) => (
                    "llm_context_length".to_string(),
                    ErrorCategory::InvalidInput,
                    None,
                ),
                LlmError::Other(message) => {
                    let envelope = envelope_for_other_llm_error(message.clone());
                    (envelope.code, envelope.category, None)
                }
            };
            return Self {
                code,
                category,
                transmission: Some(llm.transmission()),
                http_status: llm_error_http_status(llm),
                timeout_ms: llm_error_timeout_ms(llm),
                phase: default_phase.or(phase).map(str::to_string),
            };
        }
        let envelope = ErrorEnvelope::classify(error.to_string(), false);
        Self {
            code: envelope.code,
            category: envelope.category,
            transmission: Some(RequestTransmission::OutcomeUnknown),
            http_status: None,
            timeout_ms: None,
            phase: phase.map(str::to_string),
        }
    }

    #[must_use]
    pub fn from_envelope(envelope: &ErrorEnvelope, phase: Option<&str>) -> Self {
        Self {
            code: envelope.code.clone(),
            category: envelope.category,
            transmission: envelope.request_transmission,
            http_status: None,
            timeout_ms: None,
            phase: phase.map(str::to_string),
        }
    }

    pub(crate) fn from_stream_error(error: &serde_json::Value, display: &ErrorEnvelope) -> Self {
        Self::stream_rejection(error, None, &display.message)
            .unwrap_or_else(|| Self::from_envelope(display, Some("stream")))
    }

    pub(crate) fn with_stream_rejection(
        error: anyhow::Error,
        frame: &serde_json::Value,
        nested: Option<&serde_json::Value>,
        message: &str,
    ) -> anyhow::Error {
        let Some(mut cause) = Self::stream_rejection(frame, nested, message) else {
            return error;
        };
        cause.transmission = Some(
            error
                .downcast_ref::<LlmError>()
                .map_or(RequestTransmission::OutcomeUnknown, LlmError::transmission),
        );
        let message = error.to_string();
        error.context(StreamRejection { message, cause })
    }

    fn stream_rejection(
        error: &serde_json::Value,
        nested: Option<&serde_json::Value>,
        message: &str,
    ) -> Option<Self> {
        let frames = std::iter::once(error).chain(nested);
        let mut labels = frames.clone().flat_map(|frame| {
            [
                "/code",
                "/type",
                "/error_code",
                "/error/code",
                "/error/type",
                "/error/error_code",
            ]
            .into_iter()
            .filter_map(move |path| frame.pointer(path)?.as_str())
        });
        let envelope = if labels
            .clone()
            .any(|label| matches!(label, "invalid_api_key" | "authentication_error"))
        {
            ErrorEnvelope::from(LlmError::authentication_error(message))
        } else if labels.clone().any(|label| label == "billing_error") {
            ErrorEnvelope::new(
                ErrorCategory::RateLimit,
                ErrorSeverity::Error,
                false,
                "llm_billing_error",
                message,
            )
        } else if labels.any(|label| {
            matches!(label, "rate_limit_error" | "rate_limit_exceeded")
                || crate::llm_client::is_explicit_quota_code(label)
        }) {
            ErrorEnvelope::from(crate::llm_client::rate_limit::stream_limit(frames, message))
        } else {
            return None;
        };
        Some(Self::from_envelope(&envelope, Some("stream")))
    }
}

/// Classify a boundary error from the typed [`LlmError`] when one is
/// available, keeping the caller's display message.
///
/// Boundaries that only have an `anyhow::Error` historically stringified it
/// and classified the *string* with `recoverable = true`. That downgraded
/// terminal provider rejections such as `Model error: Model not exist.`
/// (typed `LlmError::ModelError` → InvalidInput / `Error` severity /
/// not recoverable) into `Internal` + `Warning` + recoverable noise, so the
/// transcript showed a dismissable "Warn" row for a failure that actually
/// ended the turn. When the typed error survives to the boundary, preserve
/// its category, severity, and recovery contract verbatim; only genuinely
/// untyped errors fall back to string classification.
#[must_use]
pub fn envelope_for_llm_error(error: anyhow::Error, display_message: String) -> ErrorEnvelope {
    let llm = error.downcast_ref::<LlmError>();
    let transmission = llm.map_or(RequestTransmission::OutcomeUnknown, LlmError::transmission);
    let http_status = llm.and_then(llm_error_http_status);
    let timeout_ms = llm.and_then(llm_error_timeout_ms);
    let mut envelope = match error.downcast::<LlmError>() {
        Ok(llm) => {
            let mut envelope = ErrorEnvelope::from(llm);
            envelope.message = display_message;
            envelope
        }
        Err(error) => {
            drop(error);
            ErrorEnvelope::classify(display_message, false)
        }
    };
    envelope.request_transmission = Some(transmission);
    tracing::warn!(
        code = %envelope.code,
        category = %envelope.category,
        ?transmission,
        ?http_status,
        ?timeout_ms,
        "provider request failed"
    );
    envelope
}

impl From<LlmError> for ErrorEnvelope {
    fn from(value: LlmError) -> Self {
        match value {
            LlmError::QuotaWindow { message, .. } => Self::new(
                ErrorCategory::RateLimit,
                ErrorSeverity::Error,
                false,
                "llm_quota_window",
                message,
            ),
            LlmError::RateLimited { message, .. } => Self::new(
                ErrorCategory::RateLimit,
                ErrorSeverity::Warning,
                true,
                "llm_rate_limited",
                message,
            ),
            // Keep the broad wire-compatible category while making the typed
            // code and recovery contract distinct from an ordinary 429.
            LlmError::QuotaExhausted(error) => Self::new(
                ErrorCategory::RateLimit,
                ErrorSeverity::Error,
                false,
                "llm_quota_exhausted",
                error.into_message(),
            ),
            LlmError::ServerError {
                status, message, ..
            } => Self::new(
                ErrorCategory::Internal,
                ErrorSeverity::Error,
                false,
                format!("llm_server_{status}"),
                message,
            ),
            LlmError::NetworkError(message) => Self::new(
                ErrorCategory::Network,
                ErrorSeverity::Error,
                false,
                "llm_network_error",
                message,
            ),
            LlmError::HeaderTimeout { .. } => Self::new(
                ErrorCategory::Network,
                ErrorSeverity::Error,
                false,
                "llm_network_error",
                value.header_timeout_message(),
            ),
            LlmError::ConnectError {
                message, transient, ..
            } => Self::new(
                ErrorCategory::Network,
                ErrorSeverity::Error,
                transient,
                "llm_connect_before_dispatch",
                message,
            ),
            LlmError::Timeout(duration) if duration.is_zero() => Self::new(
                ErrorCategory::Timeout,
                ErrorSeverity::Warning,
                false,
                "llm_timeout",
                "Request timed out (provider request exceeded its transport \
                 budget; exact duration not recorded)"
                    .to_string(),
            ),
            LlmError::Timeout(duration) => Self::new(
                ErrorCategory::Timeout,
                ErrorSeverity::Warning,
                false,
                "llm_timeout",
                format!("Request timed out after {duration:?}"),
            ),
            LlmError::AuthenticationError(auth) => Self::new(
                ErrorCategory::Authentication,
                ErrorSeverity::Critical,
                false,
                "llm_auth_error",
                auth.to_user_message(),
            ),
            LlmError::AuthorizationError(message) => Self::new(
                ErrorCategory::Authorization,
                ErrorSeverity::Error,
                false,
                "llm_authorization_error",
                message,
            ),
            LlmError::InvalidRequest { message, .. } => Self::new(
                ErrorCategory::InvalidInput,
                ErrorSeverity::Error,
                false,
                "llm_invalid_request",
                message,
            ),
            LlmError::ModelError(message) => Self::new(
                ErrorCategory::InvalidInput,
                ErrorSeverity::Error,
                false,
                "llm_model_error",
                message,
            ),
            LlmError::ContentPolicyError(message) => Self::new(
                ErrorCategory::Authorization,
                ErrorSeverity::Error,
                false,
                "llm_content_policy",
                message,
            ),
            LlmError::ParseError(message) => Self::new(
                ErrorCategory::Parse,
                ErrorSeverity::Error,
                false,
                "llm_parse_error",
                message,
            ),
            LlmError::ContextLengthError(message) => Self::new(
                ErrorCategory::InvalidInput,
                ErrorSeverity::Error,
                false,
                "llm_context_length",
                message,
            ),
            LlmError::Other(message) => envelope_for_other_llm_error(message),
        }
    }
}

/// `LlmError::Other` is the catch-all for an HTTP status with no dedicated
/// variant (a 402 without explicit quota evidence, a 405/409/413/422
/// rejection). Its text still says what happened, so a determinate answer from
/// the string classifier wins over the blanket `Internal` label (#6843): an
/// out-of-credits 402 reads as a spent balance, a 4xx as a rejected input.
/// Only text the classifier cannot place stays `Internal`.
fn envelope_for_other_llm_error(message: String) -> ErrorEnvelope {
    let category = classify_error_message(&message);
    if matches!(
        category,
        ErrorCategory::Tool | ErrorCategory::State | ErrorCategory::Internal
    ) {
        return ErrorEnvelope::new(
            ErrorCategory::Internal,
            ErrorSeverity::Error,
            false,
            "llm_other",
            message,
        );
    }
    let recoverable = false;
    let mut envelope = ErrorEnvelope::classify(message, recoverable);
    // The typed `NetworkError` is an Error-severity card; an `Other` that reads
    // as one must not turn amber for a turn that later fails after its retries.
    if matches!(category, ErrorCategory::Network | ErrorCategory::Budget) {
        envelope.severity = ErrorSeverity::Error;
    }
    envelope
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_error_envelope_carries_request_transmission() {
        let envelope = envelope_for_llm_error(
            LlmError::Timeout(std::time::Duration::from_secs(1)).into(),
            "Request timed out".into(),
        );

        assert_eq!(
            envelope.request_transmission,
            Some(RequestTransmission::OutcomeUnknown)
        );
    }

    #[test]
    fn request_transmission_is_optional_and_uses_snake_case_on_the_wire() {
        let legacy: ErrorEnvelope = serde_json::from_value(serde_json::json!({
            "category": "network",
            "severity": "error",
            "recoverable": false,
            "code": "llm_network_error",
            "message": "connection reset"
        }))
        .expect("legacy envelope");
        assert_eq!(legacy.request_transmission, None);
        assert!(
            serde_json::to_value(&legacy)
                .expect("serialize legacy envelope")
                .get("request_transmission")
                .is_none()
        );

        let mut current = legacy;
        current.request_transmission = Some(RequestTransmission::OutcomeUnknown);
        assert_eq!(
            serde_json::to_value(current).expect("serialize current envelope")["request_transmission"],
            "outcome_unknown"
        );
    }

    #[test]
    fn provider_failures_reach_info_filtered_logs_without_raw_error_text() {
        use std::io::{Read, Seek, SeekFrom};
        use std::time::Duration;

        let secret = "sk-diagnostic-fixture-secret";
        let display_message = format!("connection reset: {secret}");
        let cases: [(anyhow::Error, &[&str], bool); 6] = [
            (
                anyhow::Error::new(LlmError::Timeout(Duration::from_millis(38_689)))
                    .context(format!("request context: {secret}")),
                &[
                    "code=llm_timeout",
                    "category=timeout",
                    "transmission=OutcomeUnknown",
                    "http_status=None",
                    "timeout_ms=Some(38689)",
                ],
                false,
            ),
            (
                LlmError::Timeout(Duration::ZERO).into(),
                &[
                    "code=llm_timeout",
                    "transmission=OutcomeUnknown",
                    "http_status=None",
                    "timeout_ms=None",
                ],
                false,
            ),
            (
                LlmError::ConnectError {
                    message: secret.into(),
                    transient: true,
                    timed_out: false,
                }
                .into(),
                &[
                    "code=llm_connect_before_dispatch",
                    "category=network",
                    "transmission=NotDispatched",
                    "http_status=None",
                    "timeout_ms=None",
                ],
                true,
            ),
            (
                LlmError::from_http_response(503, secret).into(),
                &[
                    "code=llm_server_503",
                    "category=internal",
                    "transmission=OutcomeUnknown",
                    "http_status=Some(503)",
                    "timeout_ms=None",
                ],
                false,
            ),
            (
                LlmError::InvalidRequest {
                    status: 413,
                    message: secret.into(),
                }
                .into(),
                &[
                    "code=llm_invalid_request",
                    "category=invalid_input",
                    "transmission=Rejected",
                    "http_status=Some(413)",
                    "timeout_ms=None",
                ],
                false,
            ),
            (
                anyhow::anyhow!("connection reset: {secret}"),
                &[
                    "code=network",
                    "category=network",
                    "transmission=OutcomeUnknown",
                    "http_status=None",
                    "timeout_ms=None",
                ],
                false,
            ),
        ];
        let mut output = tempfile::tempfile().unwrap();
        let subscriber = tracing_subscriber::fmt()
            .without_time()
            .with_ansi(false)
            .with_env_filter(tracing_subscriber::EnvFilter::new("info"))
            .with_writer(std::sync::Mutex::new(output.try_clone().unwrap()))
            .finish();
        let expected = tracing::subscriber::with_default(subscriber, || {
            cases.map(|(error, fields, recoverable)| {
                let envelope = envelope_for_llm_error(error, display_message.clone());
                assert_eq!(envelope.message, display_message);
                assert_eq!(envelope.recoverable, recoverable);
                fields
            })
        });
        output.seek(SeekFrom::Start(0)).unwrap();
        let mut logs = String::new();
        output.read_to_string(&mut logs).unwrap();
        assert!(!logs.contains(secret), "{logs}");
        assert!(!logs.contains("connection reset"), "{logs}");
        assert!(!logs.contains("request context"), "{logs}");
        let lines: Vec<_> = logs.lines().collect();
        assert_eq!(lines.len(), expected.len(), "{logs}");
        for (line, fields) in lines.into_iter().zip(expected) {
            for field in ["WARN", "provider request failed"]
                .into_iter()
                .chain(fields.iter().copied())
            {
                assert!(line.contains(field), "missing {field}: {line}");
            }
        }
    }

    #[test]
    fn typed_llm_quota_envelope_is_non_recoverable_and_distinct_from_rate_limit() {
        let envelope = ErrorEnvelope::from(LlmError::from_http_response(
            429,
            r#"{"error":{"code":"insufficient_quota"}}"#,
        ));
        assert_eq!(envelope.category, ErrorCategory::RateLimit);
        assert_eq!(envelope.severity, ErrorSeverity::Error);
        assert!(!envelope.recoverable);
        assert_eq!(envelope.code, "llm_quota_exhausted");
    }

    #[test]
    fn llm_auth_error_envelope_renders_context_without_secret() {
        let api_key = "tp-secret-token-plan-value";
        let envelope = ErrorEnvelope::from(LlmError::from_http_response_with_request_context(
            401,
            &format!("Invalid API Key: {api_key}"),
            Some("Xiaomi MiMo"),
            Some("https://token-plan-sgp.xiaomimimo.com/v1"),
            Some("mimo-v2.5"),
            Some("env"),
            Some(api_key),
        ));
        assert_eq!(envelope.category, ErrorCategory::Authentication);
        assert_eq!(envelope.severity, ErrorSeverity::Critical);
        assert!(!envelope.recoverable);
        for expected in [
            "provider: Xiaomi MiMo",
            "base URL authority: token-plan-sgp.xiaomimimo.com",
            "model: mimo-v2.5",
            "key source: env",
            "key fingerprint: tp-... (len=26)",
            "key type: Xiaomi MiMo Token Plan key",
        ] {
            assert!(envelope.message.contains(expected));
        }
        assert!(!envelope.message.contains(api_key));
        assert!(!envelope.message.contains("secret-token-plan-value"));
    }

    #[test]
    fn typed_llm_error_preserves_terminal_severity_across_boundary() {
        // Even where the typed error survives to the boundary (the turn loop's
        // stream-initiation and mid-stream paths), `envelope_for_llm_error`
        // must keep the typed contract instead of re-classifying the string
        // with `recoverable = true`.
        let typed: anyhow::Error = LlmError::ModelError("Model not exist.".to_string()).into();
        let envelope = envelope_for_llm_error(typed, "Model error: Model not exist.".to_string());
        assert_eq!(envelope.category, ErrorCategory::InvalidInput);
        assert_eq!(envelope.severity, ErrorSeverity::Error);
        assert_eq!(envelope.code, "llm_model_error");
        assert_eq!(envelope.message, "Model error: Model not exist.");

        // Untyped errors keep the legacy string fallback.
        let untyped: anyhow::Error = anyhow::anyhow!("stream read error: connection reset");
        let envelope =
            envelope_for_llm_error(untyped, "stream read error: connection reset".into());
        assert_eq!(envelope.category, ErrorCategory::Network);
        assert!(!envelope.recoverable);
    }

    #[test]
    fn untyped_other_llm_error_keeps_its_determinate_class() {
        // Row 4 of the report: `LlmError::Other` carries a 402 without explicit
        // quota evidence. It is a spent balance, not an internal fault, and
        // resending cannot fix it.
        let envelope = ErrorEnvelope::from(LlmError::Other(
            "HTTP 402: This request requires more credits, or fewer max_tokens.".to_string(),
        ));
        assert_eq!(envelope.category, ErrorCategory::RateLimit);
        assert_eq!(envelope.severity, ErrorSeverity::Error);
        assert!(!envelope.recoverable);

        // A rejected input is terminal like the typed `InvalidRequest`.
        let envelope =
            ErrorEnvelope::from(LlmError::Other("HTTP 413: payload too large".to_string()));
        assert_eq!(envelope.category, ErrorCategory::InvalidInput);
        assert!(!envelope.recoverable);

        // Text the classifier cannot place keeps the legacy label.
        let envelope = ErrorEnvelope::from(LlmError::Other("Unknown retry error".to_string()));
        assert_eq!(envelope.category, ErrorCategory::Internal);
        assert_eq!(envelope.code, "llm_other");
        assert!(!envelope.recoverable);
    }

    #[test]
    fn untyped_other_llm_error_keeps_the_retry_tail_unless_it_cannot_heal() {
        // A malformed chunk or a transient class wrapped as `Other` keeps the
        // legacy retry contract; only a rejected input, a refused credential and a
        // spent balance are terminal.
        for message in ["malformed chunk in stream", "error decoding response body"] {
            let envelope = ErrorEnvelope::from(LlmError::Other(message.to_string()));
            assert!(!envelope.recoverable, "{message}");
        }
        // A transient `Other` is an Error-severity card like the typed
        // `NetworkError`, not an amber one that outlives a failed retry.
        let envelope =
            ErrorEnvelope::from(LlmError::Other("error decoding response body".to_string()));
        assert_eq!(envelope.category, ErrorCategory::Network);
        assert_eq!(envelope.severity, ErrorSeverity::Error);
        let envelope = ErrorEnvelope::from(LlmError::Other("HTTP 403: forbidden".to_string()));
        assert_eq!(envelope.category, ErrorCategory::Authorization);
        assert!(!envelope.recoverable);
    }

    #[test]
    fn zero_timeout_envelope_reports_unknown_duration_not_0ns() {
        let envelope = ErrorEnvelope::from(LlmError::Timeout(std::time::Duration::from_secs(0)));
        assert_eq!(envelope.category, ErrorCategory::Timeout);
        assert_eq!(envelope.code, "llm_timeout");
        assert!(
            !envelope.message.contains("0ns"),
            "zero duration leaked as 0ns: {}",
            envelope.message
        );
        assert!(
            envelope.message.contains("duration not recorded"),
            "{}",
            envelope.message
        );

        let measured = ErrorEnvelope::from(LlmError::Timeout(std::time::Duration::from_secs(90)));
        assert!(
            measured.message.contains("Request timed out after 90s"),
            "{}",
            measured.message
        );
    }

    #[test]
    fn provider_failure_cause_extracts_structured_fields_from_llm_errors() {
        let header_timeout: anyhow::Error = LlmError::HeaderTimeout {
            waited: std::time::Duration::from_secs(45),
            http1: false,
            retried: 0,
        }
        .into();
        let cause = ProviderFailureCause::from_llm_error(&header_timeout, Some("open"));
        assert_eq!(cause.code, "llm_network_error");
        assert_eq!(cause.category, ErrorCategory::Network);
        assert_eq!(
            cause.transmission,
            Some(RequestTransmission::OutcomeUnknown)
        );
        assert_eq!(cause.http_status, None);
        assert_eq!(cause.timeout_ms, Some(45_000));
        assert_eq!(cause.phase.as_deref(), Some("header_timeout"));

        let server_502: anyhow::Error = LlmError::from_http_response(502, "bad gateway").into();
        let cause = ProviderFailureCause::from_llm_error(&server_502, Some("open"));
        assert_eq!(cause.code, "llm_server_502");
        assert_eq!(cause.category, ErrorCategory::Internal);
        assert_eq!(cause.http_status, Some(502));
        assert_eq!(cause.phase.as_deref(), Some("open"));

        let envelope = envelope_for_llm_error(
            LlmError::Timeout(std::time::Duration::from_secs(12)).into(),
            "Request timed out after 12s".to_string(),
        );
        let from_env = ProviderFailureCause::from_envelope(&envelope, Some("idle_timeout"));
        assert_eq!(from_env.code, "llm_timeout");
        assert_eq!(from_env.category, ErrorCategory::Timeout);
        assert_eq!(
            from_env.transmission,
            Some(RequestTransmission::OutcomeUnknown)
        );
        assert_eq!(from_env.phase.as_deref(), Some("idle_timeout"));
    }
}
