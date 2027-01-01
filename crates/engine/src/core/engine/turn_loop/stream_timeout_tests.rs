use super::*;

#[test]
fn stall_interactive_chunk_timeout_is_well_under_default_budget() {
    let default_budget =
        Duration::from_secs(codewhale_runtime::config::DEFAULT_STREAM_CHUNK_TIMEOUT_SECS);
    let interactive = EngineConfig {
        stream_chunk_timeout: default_budget,
        terminal_chrome_enabled: true,
        ..EngineConfig::default()
    };
    let (_, bound) = stream_chunk_timeout_budget(&interactive);
    assert_eq!(bound, INTERACTIVE_STREAM_CHUNK_TIMEOUT);
    assert!(bound * 3 <= default_budget);
    // Headless hosts and explicit configuration keep their budget.
    let headless = EngineConfig {
        stream_chunk_timeout: default_budget,
        terminal_chrome_enabled: false,
        ..EngineConfig::default()
    };
    assert_eq!(stream_chunk_timeout_budget(&headless).1, default_budget);
    let explicit = EngineConfig {
        stream_chunk_timeout: Duration::from_secs(1800),
        terminal_chrome_enabled: true,
        ..EngineConfig::default()
    };
    assert_eq!(
        stream_chunk_timeout_budget(&explicit).1,
        Duration::from_secs(1800)
    );
    // The awaiting-model heartbeat bound stays under the default budget too.
    assert!(awaiting_model_bound(&interactive) < default_budget);
}

/// #6711: one stream open may spend its header wait on the dual client,
/// then a second header wait on the HTTP/1.1 fallback, then the first-byte
/// wait. The awaiting-model heartbeat must not call that recovery a stall.
#[test]
fn awaiting_model_bound_covers_the_http1_fallback() {
    for (open, idle) in [
        (
            codewhale_config::resolve_stream_open_timeout(None),
            Duration::from_secs(codewhale_runtime::config::DEFAULT_STREAM_CHUNK_TIMEOUT_SECS),
        ),
        (Duration::from_secs(300), Duration::from_secs(60)),
    ] {
        let config = EngineConfig {
            stream_open_timeout: open,
            stream_chunk_timeout: idle,
            ..EngineConfig::default()
        };
        let worst_open = open + open + crate::client::stream_first_byte_timeout(idle);
        assert!(
            awaiting_model_bound(&config) > worst_open,
            "bound {:?} must exceed dual open + HTTP/1.1 fallback + first byte {worst_open:?}",
            awaiting_model_bound(&config)
        );
    }
}

#[test]
fn stream_chunk_timeout_budget_uses_engine_config() {
    let config = EngineConfig {
        stream_chunk_timeout: Duration::from_secs(42),
        ..EngineConfig::default()
    };

    assert_eq!(
        stream_chunk_timeout_budget(&config),
        (42, Duration::from_secs(42))
    );
}
