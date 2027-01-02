use super::*;
use crate::tui::file_scope_confirm::FileScopeConfirmView;
use codewhale_engine::file_scope::FileScope;

pub(super) async fn request_workspace_trust(
    app: &mut App,
    engine_handle: &EngineHandle,
    trusted: bool,
    save: bool,
) {
    let selected = commands::trust_note::file_scope_state(app).selected();
    if trusted && selected == FileScope::Project {
        app.view_stack.push(FileScopeConfirmView::new(
            codewhale_util::utils::display_path(&app.workspace),
            save,
            app.ui_locale,
        ));
        app.needs_redraw = true;
        return;
    }
    apply_workspace_trust(app, engine_handle, trusted, save).await;
}

pub(super) async fn apply_workspace_trust(
    app: &mut App,
    engine_handle: &EngineHandle,
    trusted: bool,
    save: bool,
) {
    let result = crate::commands::set_workspace_trust(app, trusted, save).await;
    sync_mode_update(app, engine_handle).await;
    match result {
        Ok(()) => {
            app.push_status_toast(
                format!(
                    "/trust: {} ({})",
                    tr(
                        app.ui_locale,
                        if trusted {
                            MessageId::ConfigValueOn
                        } else {
                            MessageId::ConfigValueOff
                        }
                    ),
                    tr(
                        app.ui_locale,
                        if save {
                            MessageId::ConfigScopeSaved
                        } else {
                            MessageId::ConfigScopeSession
                        }
                    ),
                ),
                StatusToastLevel::Info,
                None,
            );
            // The toast fades and the footer does not show trust
            // mode: leave a line that says what changed.
            app.add_message(HistoryCell::System {
                content: commands::trust_note::trust_note(app, save),
            });
        }
        Err(error) => app.push_status_toast(
            tr(app.ui_locale, MessageId::AutomationEditorSaveFailed)
                .replace("{error}", &format!("/trust: {error:#}")),
            StatusToastLevel::Error,
            None,
        ),
    }
}
