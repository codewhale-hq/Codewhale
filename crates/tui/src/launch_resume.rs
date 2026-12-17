use std::path::Path;

use codewhale_engine::session_manager::SessionManager;
use codewhale_runtime::config::Config;

use crate::{Cli, exit_refused, tui};

/// Resolve the opt-in auto-resume setting into a session id plus a receipt.
///
/// Deliberately scoped to the plain interactive launch. `codewhale "do X"`
/// (top-level prompt) and `codewhale exec` are not covered: silently prefixing
/// a one-shot task with a prior conversation would change what is sent to the
/// model, which is not a layout preference the user opted into.
pub(crate) fn resolve_auto_resume(
    workspace: &Path,
    enabled: bool,
) -> (Option<String>, Option<String>) {
    use codewhale_engine::session_resume::{ResumeRequest, decide_auto_resume};

    if !enabled {
        return (None, None);
    }
    let Ok(manager) = SessionManager::default_location() else {
        return (None, None);
    };
    let decision = decide_auto_resume(true, &ResumeRequest::default(), workspace, &manager);
    (
        decision.session_id().map(str::to_string),
        decision.status_message(),
    )
}

pub(crate) async fn refuse_resume_mode_mismatch(
    cli: &Cli,
    config: &Config,
    selector: &str,
    workspace: &Path,
) {
    if cli.conversation_mode.is_none() {
        return;
    }
    let locale = codewhale_localization::resolve_locale("auto");
    let outcome = match tui::conversation_mode::load_saved_for_resume(locale, selector, workspace) {
        Ok(saved) => {
            tui::conversation_mode::launch_conversation_mode(
                config,
                locale,
                cli.conversation_mode.as_deref(),
                Some(&saved),
            )
            .await
        }
        Err(message) => Err(message),
    };
    if let Err(message) = outcome {
        exit_refused("codewhale", &message);
    }
}
