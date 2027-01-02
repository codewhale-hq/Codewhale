use super::RuntimeTurnInputSource;
use crate::core::engine::EngineHandle;

pub(super) fn begin(choice: Option<bool>, source: &RuntimeTurnInputSource, engine: &EngineHandle) {
    let turns = &engine.account_connectors;
    let withheld = match choice {
        Some(allowed) => !allowed,
        None => !starts_afresh(source) && turns.withheld(),
    };
    turns.begin(withheld);
}

fn starts_afresh(source: &RuntimeTurnInputSource) -> bool {
    matches!(
        source,
        RuntimeTurnInputSource::ExternalUser
            | RuntimeTurnInputSource::Review(_)
            | RuntimeTurnInputSource::Scheduled { .. }
    )
}

pub(super) fn steer(choice: Option<bool>, engine: &EngineHandle) {
    if choice == Some(false) {
        engine.account_connectors.withhold();
    }
}

pub(super) fn fingerprint(choice: Option<bool>, request: String) -> String {
    if choice != Some(false) {
        return request;
    }
    codewhale_runtime::hashing::sha256_hex(format!(
        "codewhale:turn-without-account-connectors:v1:{request}"
    ))
}
