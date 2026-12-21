use std::path::PathBuf;

use anyhow::Result;
use codewhale_config::persistence::redact_json_secrets;
use codewhale_models::Message;
use codewhale_runtime::artifacts::write_session_relative_immutable;
use codewhale_runtime::runtime_control::owner_work;

pub(super) async fn write_history(
    session_id: String,
    checkpoint_id: String,
    messages: Vec<Message>,
) -> Result<()> {
    #[cfg(test)]
    let gate = HISTORY_WRITE_GATE.take();
    owner_work(move || {
        #[cfg(test)]
        let _finished = gate.map(|gate| {
            let _ = gate.entered.send(());
            let _ = gate.release.blocking_recv();
            gate.finished
        });
        let bytes = serde_json::to_vec(&redact_json_secrets(&serde_json::to_value(&messages)?))?;
        write_session_relative_immutable(
            &session_id,
            &PathBuf::from("artifacts").join(format!("context-transfer-{checkpoint_id}.json")),
            &bytes,
        )?;
        Ok(())
    })
    .await
}

pub(super) async fn write_summary(
    session_id: String,
    checkpoint_id: String,
    text: String,
) -> Result<()> {
    owner_work(move || {
        let redacted = redact_json_secrets(&serde_json::Value::String(text));
        write_session_relative_immutable(
            &session_id,
            &PathBuf::from("artifacts").join(format!("context-transfer-{checkpoint_id}.md")),
            redacted.as_str().unwrap_or_default().as_bytes(),
        )?;
        Ok(())
    })
    .await
}

#[cfg(test)]
use tokio::sync::oneshot;

#[cfg(test)]
struct HistoryWriteGate {
    entered: oneshot::Sender<()>,
    release: oneshot::Receiver<()>,
    finished: oneshot::Sender<()>,
}

#[cfg(test)]
thread_local! {
    static HISTORY_WRITE_GATE: std::cell::RefCell<Option<HistoryWriteGate>> = const {
        std::cell::RefCell::new(None)
    };
}

#[cfg(test)]
pub(crate) fn gate_next_history_write() -> (
    oneshot::Receiver<()>,
    oneshot::Sender<()>,
    oneshot::Receiver<()>,
) {
    let (entered, wait_for_entry) = oneshot::channel();
    let (resume, release) = oneshot::channel();
    let (finished, wait_for_exit) = oneshot::channel();
    HISTORY_WRITE_GATE.set(Some(HistoryWriteGate {
        entered,
        release,
        finished,
    }));
    (wait_for_entry, resume, wait_for_exit)
}
