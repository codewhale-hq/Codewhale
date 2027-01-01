use std::{
    io::Read,
    path::{Path, PathBuf},
};

use anyhow::{Result, ensure};
use codewhale_config::{normalize_project_workspace, private_directory::PrivateDirectory};
use codewhale_localization::{MessageId, tr};

use super::{ConfigRow, ConfigRowFacts, ConfigScope, ConfigView, ModalKind, SettingStore};
use crate::tui::app::{App, StatusToastLevel};

pub(crate) const KEY: &str = "auto_start_goals";
const FILE: &str = "goal-confirmation";
const AUTOMATIC: &[u8] = b"automatic\n";
const ASK: &[u8] = b"ask\n";

fn directory(workspace: &Path) -> Result<PathBuf> {
    let home = codewhale_config::codewhale_home()?;
    let workspace = normalize_project_workspace(workspace)?;
    let resolved = normalize_project_workspace(&home)?;
    let personal = codewhale_paths::user_home().is_some_and(|path| {
        path.join(codewhale_paths::CODEWHALE_APP_DIR) == home
            && normalize_project_workspace(&path).is_ok_and(|path| path == workspace)
            && !workspace.join(".git").exists()
    });
    ensure!(personal || !resolved.starts_with(&workspace));
    ensure!(!home.ancestors().any(|p| p.join(".git").exists()));
    Ok(home.join("preferences"))
}

fn read(directory: &Path) -> Result<Option<bool>> {
    if !directory.try_exists()? {
        return Ok(None);
    }
    let dir = PrivateDirectory::inspect(directory)?;
    let Some(file) = dir.open_owned_file_for_read(FILE)? else {
        return Ok(None);
    };
    let mut contents = Vec::new();
    file.take(AUTOMATIC.len() as u64 + 1)
        .read_to_end(&mut contents)?;
    match contents.as_slice() {
        AUTOMATIC => Ok(Some(true)),
        ASK => Ok(Some(false)),
        _ => anyhow::bail!("invalid goal confirmation preference"),
    }
}

fn save(directory: &Path, enabled: bool) -> Result<()> {
    read(directory)?;
    let dir = PrivateDirectory::admit(directory)?;
    dir.write_owned_file(FILE, if enabled { AUTOMATIC } else { ASK }, true)?;
    ensure!(dir.is_at_selected_path()? && read(directory)? == Some(enabled));
    Ok(())
}

pub(crate) fn enabled_directory(workspace: &Path) -> Option<PathBuf> {
    if !codewhale_config::codewhale_home()
        .ok()?
        .join("preferences")
        .join(FILE)
        .exists()
    {
        return None;
    }
    let directory = directory(workspace).ok()?;
    (read(&directory).ok()? == Some(true)).then_some(directory)
}

pub(crate) fn active(app: &App) -> bool {
    app.automatic_goal_directory.is_some()
        && app.automatic_goal_directory == enabled_directory(&app.workspace)
}

pub(super) fn row(app: &App) -> ConfigRow {
    let saved = directory(&app.workspace).and_then(|path| read(&path));
    let mut facts = ConfigRowFacts {
        store: SettingStore::None,
        explicit_preference: matches!(saved, Ok(Some(_))),
        ..ConfigRowFacts::saved_setting().effective(active(app).to_string())
    };
    let editable = saved.is_ok();
    let value = match saved {
        Ok(enabled) => enabled.unwrap_or(false).to_string(),
        Err(_) => {
            let unavailable = tr(app.ui_locale, MessageId::ConfigUnavailable).into_owned();
            facts = facts.unavailable(&unavailable);
            unavailable
        }
    };
    ConfigRow {
        key: KEY.to_owned(),
        value,
        editable,
        scope: ConfigScope::Saved,
        facts,
    }
}

pub(crate) fn open(app: &mut App) {
    let mut view = ConfigView::new_for_app(app);
    view.focus_key(KEY);
    if view.rows.iter().any(|row| row.key == KEY && row.editable) {
        view.start_edit();
    }
    app.view_stack.push(view);
    app.needs_redraw = true;
}

pub(crate) fn update(app: &mut App, value: &str, persist: bool) -> bool {
    let result = (|| -> Result<bool> {
        ensure!(persist && app.view_stack.top_kind() == Some(ModalKind::Config));
        let enabled = value.parse::<bool>()?;
        if !enabled {
            app.automatic_goal_directory = None;
        }
        let directory = directory(&app.workspace)?;
        save(&directory, enabled)?;
        app.automatic_goal_directory = enabled.then_some(directory);
        Ok(enabled)
    })();
    let (message, level) = match result {
        Ok(true) => (MessageId::ConfigValueOn, StatusToastLevel::Success),
        Ok(false) => (MessageId::ConfigValueOff, StatusToastLevel::Success),
        Err(_) => (MessageId::FleetSaveFailedTitle, StatusToastLevel::Error),
    };
    let toast = format!(
        "{} · {}",
        app.tr(MessageId::ConfigLabelAutoStartGoals),
        app.tr(message)
    );
    app.push_status_toast(toast, level, Some(8_000));
    result.is_ok()
}

impl ConfigView {
    pub(crate) fn open_permission_choices(app: &App) -> Self {
        let mut view = Self::new_for_app(app);
        if let Some(key) = ["approval_mode", "approval_policy"]
            .into_iter()
            .find(|key| view.rows.iter().any(|row| row.key == *key && row.editable))
        {
            view.focus_key(key);
            view.start_edit();
        } else {
            view.focus_key("managed_approval_policy");
        }
        view
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{EnvVarGuard, SealedHome};
    use crate::tui::test_support::{test_app_with_options, test_tui_options};
    use crate::tui::views::{ModalView, ViewAction, ViewEvent};
    use crossterm::event::{KeyCode, KeyEvent};

    #[tokio::test]
    async fn goal_preference_needs_saved_local_choice_and_can_be_revoked() {
        let home = SealedHome::new();
        let workspace = tempfile::tempdir().unwrap();
        let project = workspace.path().join(".codewhale");
        std::fs::create_dir(&project).unwrap();
        let fake = project.join("settings.toml");
        std::fs::write(&fake, "auto_start_goals = true\n").unwrap();
        let _configured = EnvVarGuard::set("CODEWHALE_CONFIG_PATH", project.join("config.toml"));
        let new_app = || test_app_with_options(test_tui_options(workspace.path()));
        let mut app = new_app();
        assert!(!active(&app));
        assert_eq!(row(&app).value, "false");
        assert!(!update(&mut app, "true", true));
        assert!(
            codewhale_runtime::settings::Settings::default()
                .set(KEY, "true")
                .is_err()
        );
        assert!(crate::commands::set_config_value(&mut app, KEY, "true", true).is_error);
        assert!(!active(&app));
        open(&mut app);
        let mut settings = app.view_stack.pop().unwrap();
        let view = settings.as_any_mut().downcast_mut::<ConfigView>().unwrap();
        assert_eq!(view.editing_key(), Some(KEY));
        assert!(matches!(view.cancel_edit(), ViewAction::None));
        assert!(!active(&app));
        assert!(view.toggle_selected_boolean().is_none());
        assert!(matches!(
            view.handle_key(KeyEvent::from(KeyCode::Enter)),
            ViewAction::None
        ));
        assert_eq!(view.editing_key(), Some(KEY));
        for c in "o ahead j2".chars() {
            assert!(matches!(
                view.handle_key(KeyEvent::from(KeyCode::Char(c))),
                ViewAction::None
            ));
        }
        assert_eq!(view.editing_selected_choice(), Some(0));
        view.handle_key(KeyEvent::from(KeyCode::Down));
        let ViewAction::Emit(ViewEvent::ConfigUpdated {
            key,
            value,
            persist,
        }) = view.handle_key(KeyEvent::from(KeyCode::Enter))
        else {
            panic!("saved boolean expected");
        };
        assert_eq!(key, KEY);
        assert!(persist);
        assert_eq!(value, "true");
        app.view_stack.push(ConfigView::new_for_app(&app));
        assert!(!update(&mut app, "true", false));
        assert!(update(&mut app, &value, persist));
        assert!(active(&app));
        assert_eq!(
            std::fs::read_to_string(fake).unwrap(),
            "auto_start_goals = true\n"
        );
        let mut next = new_app();
        assert!(active(&next));
        open(&mut next);
        {
            let _unwritable = EnvVarGuard::set("CODEWHALE_HOME", &project);
            assert!(!update(&mut next, "false", true));
        }
        assert!(!active(&next));
        assert_eq!(row(&next).edit_value(), "false");
        assert!(active(&new_app()));
        assert!(update(&mut next, "false", true));
        assert!(!active(&next));
        assert!(!active(&new_app()));
        assert!(!active(&app));
        let _workspace_home = EnvVarGuard::set("CODEWHALE_HOME", &project);
        assert!(directory(workspace.path()).is_err());
        assert!(
            home.codewhale_home()
                .join("preferences")
                .join(FILE)
                .exists()
        );
    }

    #[test]
    fn goal_preference_rejects_unrecognized_private_records() {
        let home = tempfile::tempdir().unwrap();
        let directory = home.path().join("preferences");
        assert_eq!(read(&directory).unwrap(), None);
        save(&directory, true).unwrap();
        assert_eq!(read(&directory).unwrap(), Some(true));
        std::fs::write(directory.join(FILE), "automatic\nextra").unwrap();
        assert!(read(&directory).is_err());
        assert!(save(&directory, true).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn goal_preference_never_follows_a_workspace_link() {
        let home = tempfile::tempdir().unwrap();
        let directory = home.path().join("preferences");
        let workspace = tempfile::tempdir().unwrap();
        let path = workspace.path().join("pretend-confirmation");
        std::fs::write(&path, AUTOMATIC).unwrap();
        PrivateDirectory::admit(&directory).unwrap();
        std::os::unix::fs::symlink(&path, directory.join(FILE)).unwrap();
        assert!(read(&directory).is_err());
        assert!(save(&directory, false).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), AUTOMATIC);
    }
}
