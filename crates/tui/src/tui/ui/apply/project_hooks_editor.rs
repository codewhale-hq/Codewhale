use super::*;

/// Open this workspace's `.codewhale/hooks.toml` in `$EDITOR`.
///
/// The Hooks screen could only ever be read: it listed what was configured
/// and offered no way to configure anything. Rather than grow a second
/// authority over hook definitions inside the TUI, this hands the file to the
/// editor the user already has, seeds it with a commented template the first
/// time, and reloads the hook set on return so the screen reflects the edit
/// immediately.
pub(super) fn edit_project_hooks_from_tui(
    terminal: &mut AppTerminal,
    app: &mut App,
    config: &Config,
) {
    // A home workspace may keep `.codewhale` on another volume behind a junction
    // the user made; the walk starts at the real directory there, so the user's
    // own relocation is not refused, while a link below it still is. Every other
    // workspace keeps itself as the root with `.codewhale` in the walked path.
    let (state_root, path) = codewhale_util::files::workspace_state_path(
        &app.workspace,
        std::path::Path::new("hooks.toml"),
    );
    // The editor takes the spelling the user would type. A resolved root is a
    // verbatim path on Windows, which several terminal editors will not open,
    // and the file is the same one either way.
    let editor_path = app.workspace.join(".codewhale").join("hooks.toml");
    // A link in `.codewhale` or at hooks.toml is never created through, and the
    // editor is not pointed at one: the file must really live in the state
    // directory.
    if let Err(error) = codewhale_util::files::reject_linked_path(&state_root, &path) {
        app.push_status_toast(
            format!("Could not use {}: {error}", path.display()),
            StatusToastLevel::Warning,
            Some(8_000),
        );
        return;
    }
    if !path.exists()
        && let Err(error) = codewhale_util::fs_confined::write(
            &state_root,
            &path,
            codewhale_engine::hooks::PROJECT_HOOKS_TEMPLATE.as_bytes(),
        )
    {
        app.push_status_toast(
            format!("Could not create {}: {error}", path.display()),
            StatusToastLevel::Warning,
            Some(8_000),
        );
        return;
    }

    let outcome = crate::tui::external_editor::spawn_editor_for_path(
        terminal,
        app.use_mouse_capture,
        app.use_bracketed_paste,
        &editor_path,
        // Open the file, not a position in it: this edits hooks.toml whole.
        None,
    );
    app.needs_redraw = true;

    match outcome {
        Ok(crate::tui::external_editor::EditorOutcome::Edited(_)) => {
            app.hooks = app.hooks.rebind(
                codewhale_engine::hooks::config::load_with_project_and_plugins(
                    config.hooks_config(),
                    &app.workspace,
                    Some(app.plugin_registry.as_ref()),
                ),
                app.workspace.clone(),
            );
            app.runtime_services.hook_executor = Some(std::sync::Arc::new(app.hooks.clone()));
            let reloaded = app.hooks.config();
            let mut content = format!(
                "Reloaded hooks from {} — {} configured.",
                editor_path.display(),
                reloaded.hooks.len()
            );
            // Project hooks are executable repository configuration; an
            // untrusted workspace parses them and then ignores them, which is
            // a silent no-op unless it is said out loud.
            if !codewhale_engine::hooks::workspace_allows_project_hooks(&app.workspace) {
                content.push_str(
                    " Project hooks are not approved for these exact contents. Use /hooks review, \
                     then /hooks approve <digest> after reviewing the commands.",
                );
            }
            if !reloaded.problems.is_empty() {
                content.push_str(&format!(
                    " {} entr{} rejected — see the Hooks screen.",
                    reloaded.problems.len(),
                    if reloaded.problems.len() == 1 {
                        "y"
                    } else {
                        "ies"
                    }
                ));
            }
            app.add_message(HistoryCell::System { content });
        }
        Ok(crate::tui::external_editor::EditorOutcome::Unchanged) => {
            app.push_status_toast(
                "Hooks unchanged.".to_string(),
                StatusToastLevel::Info,
                Some(4_000),
            );
        }
        Ok(crate::tui::external_editor::EditorOutcome::Cancelled) | Err(_) => {
            app.push_status_toast(
                format!("Editor did not save {}", path.display()),
                StatusToastLevel::Warning,
                Some(6_000),
            );
        }
    }
}
