use anyhow::Result;
use codewhale_models::MessageRequest;

use crate::client::CodewhaleClient;

#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub(crate) struct ClassifierCredentialRefused(&'static str);

#[cfg(test)]
tokio::task_local! {
    pub(crate) static ENABLED: ();
    pub(crate) static AFTER_PREFLIGHT: tokio::sync::mpsc::UnboundedSender<tokio::sync::oneshot::Sender<()>>;
}

pub(super) fn enabled_for_test() -> bool {
    #[cfg(test)]
    return ENABLED.try_with(|()| ()).is_ok();
    #[cfg(not(test))]
    false
}

pub(super) async fn admit(client: &CodewhaleClient, request: &MessageRequest) -> Result<()> {
    client.prepare_outbound_request(request.clone(), false)?;
    #[cfg(test)]
    if let Ok(Some(paused)) = AFTER_PREFLIGHT.try_with(|hook| {
        let (resume, paused) = tokio::sync::oneshot::channel();
        hook.send(resume).ok().map(|()| paused)
    }) {
        paused.await.expect("resume classifier admission");
    }
    if let Some(admission) = &client.session_key_admission {
        admission
            .claim(|| ())
            .map_err(ClassifierCredentialRefused)?;
    }
    Ok(())
}
