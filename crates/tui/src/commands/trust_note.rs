use std::path::Path;

use codewhale_engine::file_scope::{FileScope, FileScopeLimit, FileScopeState};
use codewhale_localization::{Locale, MessageId, tr};

use crate::tui::app::App;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FolderTrust {
    On,
    Off,
    OffWithParentEnv,
}

impl FolderTrust {
    pub(crate) fn of(workspace: &Path) -> Self {
        if codewhale_runtime::config::is_workspace_trusted(workspace) {
            Self::On
        } else if crate::workspace_dotenv::dotenv_is_trusted(workspace) {
            Self::OffWithParentEnv
        } else {
            Self::Off
        }
    }
}

fn with_parent_env(text: String, trust: FolderTrust, locale: Locale) -> String {
    if trust == FolderTrust::OffWithParentEnv {
        format!("{text} {}", tr(locale, MessageId::TrustParentEnvOn))
    } else {
        text
    }
}

fn files_line(scope: FileScopeState, locale: Locale) -> String {
    let id = match (scope.effective(), scope.limited_by()) {
        (FileScope::Machine, _) => MessageId::TrustFilesOn,
        (FileScope::Project, None) => MessageId::TrustFilesOff,
        (FileScope::Project, Some(FileScopeLimit::Plan)) => MessageId::TrustFilesHeldPlan,
        (FileScope::Project, Some(_)) => MessageId::TrustFilesHeldPolicy,
    };
    tr(locale, id).into_owned()
}

fn policy_lowers_permission(app: &App) -> bool {
    let limits = match app.policy_source.policy_limits() {
        Ok(limits) => limits,
        Err(error) => {
            tracing::warn!(
                "Managed policy is unreadable; file access is reported as limited: {error:#}"
            );
            return true;
        }
    };
    let mut config = app.policy_source.policy_only();
    config.sandbox_mode.clone_from(&app.configured_sandbox_mode);
    limits
        .hold(&config, Some(app.approval_mode), false)
        .approval
        != Some(app.approval_mode)
}

pub(crate) fn file_scope_state(app: &App) -> FileScopeState {
    let selected = FileScope::from_trust_mode(app.agent_baseline().1);
    let limit = if selected == FileScope::Project {
        None
    } else if policy_lowers_permission(app) {
        Some(FileScopeLimit::ManagedPolicy)
    } else if !app.mode.uses_agent_baseline() {
        Some(FileScopeLimit::Plan)
    } else {
        None
    };
    FileScopeState::resolve(selected, limit)
}

fn folder_line(trust: FolderTrust, locale: Locale) -> String {
    let id = if trust == FolderTrust::On {
        MessageId::TrustFolderOn
    } else {
        MessageId::TrustFolderOff
    };
    with_parent_env(tr(locale, id).into_owned(), trust, locale)
}

pub(crate) fn trust_status_lines(
    folder: FolderTrust,
    files: FileScopeState,
    locale: Locale,
) -> Vec<String> {
    vec![folder_line(folder, locale), files_line(files, locale)]
}

pub(crate) fn trust_note(app: &App, save: bool) -> String {
    if save {
        trust_status_lines(
            FolderTrust::of(&app.workspace),
            file_scope_state(app),
            app.ui_locale,
        )
        .join("\n")
    } else {
        files_line(file_scope_state(app), app.ui_locale)
    }
}

pub(crate) fn untrusted_notice(app: &App) -> String {
    with_parent_env(
        app.tr(MessageId::OnboardTrustUntrustedNotice).into_owned(),
        FolderTrust::of(&app.workspace),
        app.ui_locale,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{EnvVarGuard, lock_test_env};
    use codewhale_runtime::config::{Config, set_workspace_trust};

    #[test]
    fn trust_note_says_what_changed() {
        let _lock = lock_test_env();
        let home = tempfile::tempdir().expect("home");
        let _home = EnvVarGuard::set("CODEWHALE_HOME", home.path());
        let workspace = tempfile::tempdir().expect("workspace");
        let mut app = App::new(
            crate::tui::test_support::test_tui_options(workspace.path()),
            &Config::default(),
        );
        app.ui_locale = Locale::En;

        app.trust_mode = true;
        let on = trust_note(&app, false);
        assert!(on.contains("outside this folder"), "{on}");
        assert!(on.contains("/trust off"), "{on}");
        app.trust_mode = false;
        let off = trust_note(&app, false);
        assert!(off.contains("stay in this folder"), "{off}");
        for note in [&on, &off] {
            assert!(note.starts_with("File access this session"), "{note}");
            assert!(!note.contains("Saved"), "{note}");
        }

        set_workspace_trust(workspace.path(), true).expect("save trust");
        app.trust_mode = true;
        let saved_on = trust_note(&app, true);
        assert!(saved_on.starts_with("Saved folder trust: on"), "{saved_on}");
        assert!(saved_on.ends_with(&on), "{saved_on}");
        set_workspace_trust(workspace.path(), false).expect("clear trust");
        app.trust_mode = false;
        let saved_off = trust_note(&app, true);
        assert!(
            saved_off.starts_with("Saved folder trust: off"),
            "{saved_off}"
        );
        assert!(saved_off.ends_with(&off), "{saved_off}");
    }

    #[test]
    fn folder_trust_and_file_access_are_separate_lines_in_every_language() {
        for &locale in Locale::shipped() {
            for trust in [
                FolderTrust::On,
                FolderTrust::Off,
                FolderTrust::OffWithParentEnv,
            ] {
                for files in [false, true] {
                    let scope = FileScopeState::resolve(FileScope::from_trust_mode(files), None);
                    let lines = trust_status_lines(trust, scope, locale);
                    let folder = trust == FolderTrust::On;
                    let parent_env = tr(locale, MessageId::TrustParentEnvOn);
                    assert_eq!(lines.len(), 2);
                    assert_eq!(lines[0].contains("/hooks approve"), folder, "{locale:?}");
                    assert_eq!(lines[0].contains("/mcp approve"), folder, "{locale:?}");
                    assert_eq!(lines[0].contains("/trust on --save"), !folder, "{locale:?}");
                    assert_eq!(
                        lines[0].ends_with(parent_env.as_ref()),
                        trust == FolderTrust::OffWithParentEnv,
                        "{locale:?}"
                    );
                    assert_eq!(lines[1].contains("/trust off"), files, "{locale:?}");
                    assert_eq!(lines[1].contains("/trust add"), !files, "{locale:?}");
                    assert!(lines.iter().all(|line| !line.contains('\n')));
                }
            }
        }
    }

    #[test]
    fn a_subfolder_of_a_trusted_folder_says_the_parent_env_keys_are_used() {
        let _lock = lock_test_env();
        let home = tempfile::tempdir().expect("home");
        let _home = EnvVarGuard::set("CODEWHALE_HOME", home.path());
        let root = tempfile::tempdir().expect("root");
        std::fs::create_dir(root.path().join(".git")).expect("repository root");
        std::fs::write(root.path().join(".env"), "DASHSCOPE_API_KEY=fixture\n").expect("dotenv");
        let subfolder = root.path().join("packages/app");
        std::fs::create_dir_all(&subfolder).expect("subfolder");
        assert_eq!(FolderTrust::of(&subfolder), FolderTrust::Off);

        set_workspace_trust(root.path(), true).expect("trust root");
        assert_eq!(FolderTrust::of(root.path()), FolderTrust::On);
        assert_eq!(FolderTrust::of(&subfolder), FolderTrust::OffWithParentEnv);

        let mut app = App::new(
            crate::tui::test_support::test_tui_options(subfolder.clone()),
            &Config::default(),
        );
        app.ui_locale = Locale::En;
        app.trust_mode = false;
        let parent_env = tr(Locale::En, MessageId::TrustParentEnvOn);
        assert!(trust_note(&app, true).contains(parent_env.as_ref()));
        let notice = untrusted_notice(&app);
        assert!(notice.contains("without workspace trust"), "{notice}");
        assert!(notice.ends_with(parent_env.as_ref()), "{notice}");

        std::fs::write(subfolder.join(".env"), "DASHSCOPE_API_KEY=other\n").expect("own dotenv");
        assert_eq!(FolderTrust::of(&subfolder), FolderTrust::Off);
        assert!(!untrusted_notice(&app).contains(parent_env.as_ref()));
    }
}
