use super::*;
use crate::test_support::{EnvVarGuard, lock_test_env};
use std::fs;

#[test]
fn chatgpt_login_mode_fresh_account_omits_login_hint_and_reauth_pins_registration() {
    let _lock = lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let root = home.path().canonicalize().unwrap();
    let _home = EnvVarGuard::set("CODEWHALE_HOME", &root);
    let _legacy = EnvVarGuard::set("CODEWHALE_CHATGPT_NEW_ACCOUNT", "1");
    let mut config = Config::default();
    install_test_chatgpt_registration(&mut config).unwrap();
    let mut selected = official_chatgpt_registration(&config).unwrap();
    let mut cached = selected.clone();
    cached.subject = "stale-subject".into();
    cached.email = Some("stale@example.invalid".into());
    codewhale_config::with_xai_oauth_lifecycle_lock(|store| {
        let bytes = serde_json::to_vec(&ChatgptHost {
            host_id: cached.host_id.clone(),
            registration: Some(cached),
        })?;
        store.write(codewhale_config::CHATGPT_HOST_FILE_NAME, &bytes, true)
    })
    .unwrap();
    let prepare = |mode: ChatgptLoginMode, config: &Config| {
        prepare_chatgpt_host(mode.selected_registration(config)?)
    };
    let fresh = prepare(ChatgptLoginMode::FreshAccount, &config).unwrap();
    assert_eq!(fresh.host_id, selected.host_id);
    assert_eq!(fresh.registration, None);
    let url = "https://auth.openai.com/oauth/authorize";
    let fresh_url = apply_chatgpt_host_to_authorize_url(url, &fresh).unwrap();
    assert!(fresh_url.contains("ext_agent_host_id="));
    assert!(!fresh_url.contains("login_hint="));

    let mut reauth = prepare(ChatgptLoginMode::ReauthorizeCurrent, &config).unwrap();
    assert_eq!(reauth.registration.as_ref(), Some(&selected));
    assert!(prepare(ChatgptLoginMode::ReauthorizeCurrent, &Config::default()).is_err());
    selected.email = Some("selected@example.invalid".into());
    reauth.registration = Some(selected);
    let reauth_url = apply_chatgpt_host_to_authorize_url(url, &reauth).unwrap();
    assert!(reauth_url.contains("login_hint=selected%40example.invalid"));
    assert!(!reauth_url.contains("stale"));
}

#[test]
fn fresh_account_preparation_keeps_existing_chatgpt_sign_in_until_activation() {
    let _lock = lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let root = home.path().canonicalize().unwrap();
    let _home = EnvVarGuard::set("CODEWHALE_HOME", &root);
    let config_path = root.join("config.toml");
    fs::write(&config_path, "").unwrap();
    let mut config = Config::default();
    let pending = pending_login_for_test(OAuthProvider::Chatgpt, "old-access", "old-refresh");
    let active = activate_login(pending, Some(&config_path), Some(&mut config)).unwrap();
    let before = official_chatgpt_registration(&config).unwrap();
    let host_path = root
        .join("credentials")
        .join(codewhale_config::CHATGPT_HOST_FILE_NAME);
    let host_bytes = fs::read(&host_path).unwrap();
    let config_bytes = fs::read(&config_path).unwrap();
    let credentials = fs::read(&active.auth_path).unwrap();
    let check_unchanged = |config: &Config| {
        assert!(credentials_valid(OAuthProvider::Chatgpt, config));
        assert_eq!(official_chatgpt_registration(config).unwrap(), before);
        assert!(fs::read(&active.auth_path).unwrap() == credentials);
        assert!(fs::read(&host_path).unwrap() == host_bytes);
        assert!(fs::read(&config_path).unwrap() == config_bytes);
    };
    let selected = ChatgptLoginMode::FreshAccount
        .selected_registration(&config)
        .unwrap();
    let fresh = prepare_chatgpt_host(selected).unwrap();
    assert_eq!(fresh.registration, None);
    let denied = CallbackOutcome::Error {
        state: Some("fixture-state".into()),
        error: "access_denied".into(),
        description: None,
    };
    assert!(accept_callback_with_client("fixture-state", denied).is_err());
    check_unchanged(&config);

    let backup = root.join("config.toml.bak");
    if backup.is_file() {
        fs::rename(&backup, root.join("original-backup")).unwrap();
    }
    fs::create_dir(&backup).unwrap();
    let mut pending = pending_login_for_test(OAuthProvider::Chatgpt, "new-access", "new-refresh");
    pending.token.verified_chatgpt.as_mut().unwrap().subject = "new-subject".into();
    let error = activate_login(pending, Some(&config_path), Some(&mut config)).unwrap_err();
    assert!(error.to_string().contains("not activated"), "{error:#}");
    check_unchanged(&config);
}

#[test]
fn chatgpt_sign_out_refuses_a_newer_saved_sign_in_before_revocation() {
    let _lock = lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let root = home.path().canonicalize().unwrap();
    let _home = EnvVarGuard::set("CODEWHALE_HOME", &root);
    let config_path = root.join("config.toml");
    fs::write(&config_path, "").unwrap();
    let mut live = Config::default();
    let first = pending_login_for_test(OAuthProvider::Chatgpt, "first-access", "first-refresh");
    activate_login(first, Some(&config_path), Some(&mut live)).unwrap();
    let mut stale = live.clone();
    let mut next = pending_login_for_test(OAuthProvider::Chatgpt, "next-access", "next-refresh");
    next.token.verified_chatgpt.as_mut().unwrap().subject = "next-subject".into();
    let active = activate_login(next, Some(&config_path), Some(&mut live)).unwrap();
    let saved_config = fs::read(&config_path).unwrap();
    let host_path = root
        .join("credentials")
        .join(codewhale_config::CHATGPT_HOST_FILE_NAME);
    let saved_host = fs::read(&host_path).unwrap();
    let mock = test_support::MockFormClient::new(vec![(200, String::new())]);
    let revoke = |config: &mut Config| {
        codewhale_config::with_xai_oauth_lifecycle_lock(|store| {
            revoke_owned_login_locked_with(
                OAuthProvider::Chatgpt,
                Some(&config_path),
                Some(config),
                store,
                &mock,
            )
        })
    };
    let error = revoke(&mut stale).unwrap_err();
    assert!(format!("{error:#}").contains("Sign-out canceled"));
    assert!(mock.posts.lock().unwrap().is_empty());
    assert!(fs::read(&config_path).unwrap() == saved_config);
    assert!(fs::read(&host_path).unwrap() == saved_host);
    assert_eq!(
        official_chatgpt_registration(&live).unwrap().subject,
        "next-subject"
    );
    assert!(active.auth_path.exists());
    assert!(revoke(&mut live).unwrap());
    assert_eq!(mock.posts.lock().unwrap().len(), 1);
    assert!(!active.auth_path.exists());
    assert!(!credentials_valid(OAuthProvider::Chatgpt, &live));
}
