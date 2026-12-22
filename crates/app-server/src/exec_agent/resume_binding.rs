use std::sync::Arc;

use anyhow::Result;
use codewhale_engine::route_receipt::ExecRouteBinding;
use codewhale_engine::session_manager::{self, SessionManager};

pub(super) async fn load_exec_route_binding_key(
    manager: Result<Arc<SessionManager>>,
    create: bool,
) -> Option<[u8; 32]> {
    let result = async {
        let sessions_dir = tokio::fs::canonicalize(manager?.sessions_dir()).await?;
        codewhale_runtime::runtime_control::owner_work(move || {
            SessionManager::exec_route_binding_key(&sessions_dir, create)
        })
        .await
    }
    .await;
    match result {
        Ok(key) => Some(key),
        Err(error) => {
            tracing::debug!(%error, "exec route binding key unavailable");
            None
        }
    }
}

pub(super) fn required_exec_resume_binding(
    saved: Option<&session_manager::SavedSession>,
    explicitly_reselected_route: bool,
) -> Option<&ExecRouteBinding> {
    saved
        .filter(|_| !explicitly_reselected_route)
        .and_then(|saved| saved.metadata.exec_route_binding.as_ref())
}

pub(super) const EXEC_RESUME_RESELECT: &str = "The saved provider binding changed or could not be verified. Re-run with an explicit --provider or --model to confirm the current route.";

pub(super) fn check_exec_resume_endpoint(
    required: Option<&ExecRouteBinding>,
    key: Option<&[u8; 32]>,
    base_url: &str,
) -> Result<()> {
    if let Some(required) = required {
        anyhow::ensure!(
            required.authority.is_some()
                && key.is_some_and(|key| {
                    required.endpoint.as_deref()
                        == Some(ExecRouteBinding::endpoint_tag(key, base_url).as_str())
                }),
            "{EXEC_RESUME_RESELECT}"
        );
    }
    Ok(())
}

pub(super) fn check_exec_resume_authority(
    required: Option<&ExecRouteBinding>,
    current: &ExecRouteBinding,
) -> Result<()> {
    anyhow::ensure!(
        required.is_none_or(|required| required.matches(current)),
        "{EXEC_RESUME_RESELECT}"
    );
    Ok(())
}
