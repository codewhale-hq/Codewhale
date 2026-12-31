use super::*;

pub(in crate::tui::ui) async fn refresh_plugin_runtime(
    app: &mut App,
    config: &mut Config,
    engine_handle: &mut EngineHandle,
) {
    codewhale_engine::extension_host::plugins_changed(std::sync::Arc::clone(&app.plugin_registry));
    let command_errors = crate::commands::user_registry::install_plugin_registry(
        &app.workspace,
        app.plugin_registry.as_ref(),
    );
    app.hooks = app.hooks.rebind(
        codewhale_engine::hooks::config::load_with_project_and_plugins(
            config.hooks_config(),
            &app.workspace,
            Some(app.plugin_registry.as_ref()),
        ),
        app.workspace.clone(),
    );
    app.runtime_services.hook_executor = Some(std::sync::Arc::new(app.hooks.clone()));
    if !command_errors.is_empty() {
        app.set_sticky_status(
            format!(
                "Plugin runtime activation failed: {}",
                command_errors.join("; ")
            ),
            StatusToastLevel::Error,
            None,
        );
    }
    replace_tui_engine(app, config, engine_handle).await;
    if !app.api_messages.is_empty() {
        let _ = engine_handle.send(app.session_sync_op()).await;
    }
}
