use std::io::Read;
use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result};
use serde_json::Value;

use super::{
    AuthFile, OAUTH_RESPONSE_BODY_LIMIT, OAuthFormClient, OAuthProvider, OAuthProviderParams,
    RemoteRevocationUnconfirmed, ReqwestOAuthFormClient, TemporaryOAuthFailure, oauth_endpoint_url,
    oauth_http_client_within, parse_auth_file, revoke_owned_login_locked_with,
};

pub(super) const SIGN_OUT_REQUEST_TIMEOUT: Duration = Duration::from_secs(5);

pub fn sign_out_of_chatgpt(config_path: Option<&Path>) -> Result<Option<bool>> {
    sign_out_of_chatgpt_with(config_path, &ReqwestOAuthFormClient)
}

fn sign_out_of_chatgpt_with(
    config_path: Option<&Path>,
    client: &dyn OAuthFormClient,
) -> Result<Option<bool>> {
    codewhale_config::with_xai_oauth_lifecycle_lock(|store| {
        let current = match revoke_owned_login_locked_with(
            OAuthProvider::Chatgpt,
            config_path,
            None,
            store,
            client,
        ) {
            Ok(was_saved) => was_saved.then_some(true),
            Err(error) if error.is::<RemoteRevocationUnconfirmed>() => {
                tracing::warn!(target: "codewhale::oauth", %error);
                Some(false)
            }
            Err(error) => return Err(error),
        };
        let others = codewhale_config::clear_all_chatgpt_oauth_credentials_locked()?;
        Ok(if others > 0 { Some(false) } else { current })
    })
}

/// Best-effort remote revoke through the seam. Callers clear local
/// credentials regardless of this outcome.
pub(crate) fn revoke_remote_token_via(
    client: &dyn OAuthFormClient,
    params: &OAuthProviderParams,
    issuer: &str,
    client_id: &str,
    token: &str,
) -> Result<()> {
    let revoke_url = client.revocation_endpoint(params, issuer)?;
    let mut fields = vec![("token", token), ("client_id", client_id)];
    if params.display_name == "ChatGPT" {
        fields.push(("token_type_hint", "refresh_token"));
    }
    let (status, _) = client.post_revocation(&revoke_url, &fields)?;
    anyhow::ensure!(
        (200..300).contains(&status),
        "{} OAuth revoke failed with HTTP {status}",
        params.display_name
    );
    Ok(())
}

pub(super) fn post_oauth_form(
    url: &str,
    form: &[(&str, &str)],
    limit: Duration,
) -> Result<(u16, String)> {
    let url = oauth_endpoint_url(url)?;
    #[cfg(any(test, feature = "test-support"))]
    crate::external_credentials::record_oauth_network();
    let client = oauth_http_client_within(&url, "form", limit)?;
    let request = client.post(url).form(form);
    let response = request.send().context("OAuth token request failed")?;
    let status = response.status().as_u16();
    let mut reader = response.take(OAUTH_RESPONSE_BODY_LIMIT + 1);
    let mut body = Vec::new();
    reader
        .read_to_end(&mut body)
        .map_err(|error| TemporaryOAuthFailure(format!("reading OAuth form response: {error}")))?;
    if body.len() as u64 > OAUTH_RESPONSE_BODY_LIMIT {
        body.truncate(OAUTH_RESPONSE_BODY_LIMIT as usize);
    }
    Ok((status, String::from_utf8(body).unwrap_or_default()))
}

pub(super) fn parse_whole_auth_file(raw: &str, path: &Path) -> Result<(AuthFile, bool)> {
    let file = parse_auth_file(raw, path)?;
    let saved = serde_json::from_str::<serde_json::Map<String, Value>>(raw)?;
    let whole = saved.len() == file.len();
    Ok((file, whole))
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use super::sign_out_of_chatgpt_with;

    struct NoRequests;

    impl OAuthFormClient for NoRequests {
        fn post_form(&self, url: &str, _params: &[(&str, &str)]) -> Result<(u16, String)> {
            panic!("unexpected request to {url}")
        }
    }

    #[test]
    fn a_sign_in_that_cannot_be_read_is_removed_but_not_reported_as_revoked() {
        let _lock = crate::test_support::lock_test_env();
        let home = tempfile::tempdir().expect("temp home");
        let root = home.path().canonicalize().expect("canonical home");
        let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", &root);
        let config_path = root.join("config.toml");
        let name = OAuthProvider::Chatgpt.legacy_file_name();
        for (raw, expected) in [
            (Some("not json"), Some(false)),
            (Some(r#"{"broken":{"refresh_token":7}}"#), Some(false)),
            (Some("{}"), Some(true)),
            (None, None),
        ] {
            std::fs::write(&config_path, "").expect("empty config");
            if let Some(raw) = raw {
                codewhale_config::with_xai_oauth_lifecycle_lock(|store| {
                    store.write(name, raw.as_bytes(), true)
                })
                .expect("save the sign-in");
            }
            for answer in [expected, None] {
                assert_eq!(
                    sign_out_of_chatgpt_with(Some(&config_path), &NoRequests).expect("sign out"),
                    answer,
                    "{raw:?}"
                );
                assert_eq!(
                    codewhale_config::with_xai_oauth_lifecycle_lock(|store| {
                        store.read_to_string(name)
                    })
                    .expect("read the sign-in"),
                    None
                );
            }
        }
    }

    struct Answers(u16);

    impl OAuthFormClient for Answers {
        fn post_form(&self, url: &str, _params: &[(&str, &str)]) -> Result<(u16, String)> {
            assert!(url.contains("/oauth/revoke"), "{url}");
            Ok((self.0, String::new()))
        }
    }

    #[test]
    fn signing_out_reports_what_chatgpt_answered() {
        let _lock = crate::test_support::lock_test_env();
        let home = tempfile::tempdir().expect("temp home");
        let root = home.path().canonicalize().expect("canonical home");
        let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", &root);
        let config_path = root.join("config.toml");
        std::fs::write(&config_path, "").expect("empty config");
        for (status, confirmed) in [(200, true), (503, false)] {
            let saved = activate_login(
                pending_login_for_test(OAuthProvider::Chatgpt, "access", "refresh"),
                Some(&config_path),
                None,
            )
            .expect("sign in");
            assert!(saved.auth_path.exists());
            let client = Answers(status);
            for answer in [Some(confirmed), None] {
                assert_eq!(
                    sign_out_of_chatgpt_with(Some(&config_path), &client).expect("sign out"),
                    answer,
                    "{status}"
                );
                assert!(!saved.auth_path.exists());
            }
        }
    }
}
