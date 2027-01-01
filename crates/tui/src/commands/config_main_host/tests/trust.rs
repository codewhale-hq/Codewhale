use super::*;

#[tokio::test]
async fn trust_only_persists_with_save() {
    let tmp = tempfile::tempdir().unwrap();
    let _guard = EnvGuard::new(tmp.path());
    let config_path = tmp.path().join("config.toml");
    let _config = EnvVarGuard::set("CODEWHALE_CONFIG_PATH", &config_path);
    let workspace = tmp.path().join("workspace");
    let commands = workspace.join(".claude/commands");
    let skills = workspace.join(".claude/skills/review-example");
    fs::create_dir_all(&commands).unwrap();
    fs::create_dir_all(&skills).unwrap();
    fs::write(commands.join("review-example.md"), "Review the example").unwrap();
    fs::write(
        skills.join("SKILL.md"),
        "---\nname: review-example\ndescription: Review the example\n---\nRead the example.",
    )
    .unwrap();
    let mut app = create_test_app();
    app.workspace = workspace.clone();
    app.trust_mode = false;
    for trusted in [false, true, false] {
        if trusted || app.trust_mode {
            let result = trust_command(
                &mut app,
                Some(if trusted { "on --save" } else { "off --save" }),
            );
            assert_eq!(
                result.action,
                Some(AppAction::SetWorkspaceTrust {
                    trusted,
                    save: true
                })
            );
            set_workspace_trust(&mut app, trusted, true).await.unwrap();
        }
        let saved = fs::read(&config_path).ok();
        for session_trusted in [true, false] {
            let result = trust_command(&mut app, Some(if session_trusted { "on" } else { "off" }));
            assert_eq!(
                result.action,
                Some(AppAction::SetWorkspaceTrust {
                    trusted: session_trusted,
                    save: false
                })
            );
            set_workspace_trust(&mut app, session_trusted, false)
                .await
                .unwrap();
            assert_eq!(app.trust_mode, session_trusted);
            let status = trust_command(&mut app, None).message.unwrap();
            let expected = crate::commands::trust_note::trust_status_lines(
                if trusted {
                    crate::commands::trust_note::FolderTrust::On
                } else {
                    crate::commands::trust_note::FolderTrust::Off
                },
                codewhale_engine::file_scope::FileScopeState::resolve(
                    codewhale_engine::file_scope::FileScope::from_trust_mode(session_trusted),
                    None,
                ),
                app.ui_locale,
            );
            assert!(status.starts_with(&expected.join("\n")), "{status}");
            assert_eq!(
                fs::read(&config_path).ok(),
                saved,
                "session toggle must not write config"
            );
            assert_eq!(
                codewhale_runtime::config::is_workspace_trusted(&workspace),
                trusted
            );
        }
        app.trust_mode = trusted;
        assert!(trust_command(&mut app, Some("on --typo")).is_error);
        assert_eq!(
            codewhale_runtime::config::is_workspace_trusted(&workspace),
            trusted
        );
        crate::commands::user_registry::with_registry_for_workspace(Some(&workspace), |registry| {
            assert_eq!(registry.get("review-example").is_some(), trusted);
        });
        assert_eq!(
            codewhale_skills::discover_in_workspace(&workspace)
                .get("review-example")
                .is_some(),
            trusted
        );
    }
    // A failed write must not grant trust in memory.
    fs::create_dir_all(tmp.path().join("bad-config")).unwrap();
    let _bad_config = EnvVarGuard::set("CODEWHALE_CONFIG_PATH", tmp.path().join("bad-config"));
    assert!(set_workspace_trust(&mut app, true, true).await.is_err());
    assert!(!app.trust_mode);
    app.trust_mode = true;
    assert!(set_workspace_trust(&mut app, false, true).await.is_err());
    assert!(!app.trust_mode);
}

#[test]
fn test_trust_status_default_lists_state() {
    let tmp = tempfile::tempdir().unwrap();
    let _guard = EnvGuard::new(tmp.path());
    let mut app = create_test_app();
    app.workspace = tmp.path().join("workspace");
    fs::create_dir_all(&app.workspace).unwrap();
    for (folder, folder_line) in [
        (false, MessageId::TrustFolderOff),
        (true, MessageId::TrustFolderOn),
    ] {
        codewhale_runtime::config::set_workspace_trust(&app.workspace, folder).unwrap();
        for (session, files_line) in [
            (false, MessageId::TrustFilesOff),
            (true, MessageId::TrustFilesOn),
        ] {
            app.trust_mode = session;
            let result = trust_command(&mut app, None);
            let msg = result.message.expect("status message");
            let mut lines = msg.lines();
            assert_eq!(lines.next(), Some(app.tr(folder_line).as_ref()), "{msg}");
            assert_eq!(lines.next(), Some(app.tr(files_line).as_ref()), "{msg}");
        }
    }
}

#[test]
fn test_trust_add_requires_path() {
    let mut app = create_test_app();
    let result = trust_command(&mut app, Some("add"));
    let msg = result.message.expect("error message");
    assert!(msg.starts_with("Error:"), "got {msg:?}");
}
