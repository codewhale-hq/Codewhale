use super::*;
use codewhale_account_cli::AccountClient;
use codewhale_config::descriptors::defaults::DEFAULT_CODEWHALE_BASE_URL;
use codewhale_runtime::runtime_control::owner_work;
use codewhale_secrets::account::{
    AccountDeviceAccess, DEFAULT_ACCOUNT_API_BASE, normalize_account_profile,
};

fn eligible(config: &Config, identity: &ProviderIdentity, base: &str) -> bool {
    identity.provider == ProviderKind::Codewhale
        && identity.key.as_str() == "codewhale"
        && !config.session_provider_keys_only
        && base.trim_end_matches('/') == DEFAULT_CODEWHALE_BASE_URL
        && config.base_url_for_route(identity).trim_end_matches('/') == DEFAULT_CODEWHALE_BASE_URL
        && !config.should_skip_secret_store_for_provider(identity)
        && !auth_mode_disables_api_key(config.auth_mode_for_provider(identity).as_deref())
        && !config.provider_config_for(identity).is_some_and(|entry| {
            entry.auth.is_some() || entry.api_key_env.is_some() || entry.oauth.is_some()
        })
}

fn deferred_grant(
    config: &Config,
    identity: &ProviderIdentity,
    base: &str,
) -> Result<Option<AccountDeviceAccess>> {
    if !eligible(config, identity, base) {
        return Ok(None);
    }
    let profile = config.account_profile.as_deref();
    let Some(grant) = AccountClient::model_grant_for_preflight(
        profile,
        config.required_account_model_owner.as_deref(),
    )?
    else {
        return Ok(None);
    };
    if config
        .account_model_access
        .read()
        .as_ref()
        .is_some_and(|installed| {
            normalize_account_profile(installed.profile.as_deref())
                != normalize_account_profile(profile)
                || installed.session_id != grant.session_id
        })
    {
        return Ok(None);
    }
    Ok(Some(grant))
}

fn unavailable() -> anyhow::Error {
    anyhow::anyhow!("Reconnect the signed-in Codewhale device to continue.")
}

impl CapturedRouteCredentials {
    pub(super) fn session_key_admission(
        &self,
    ) -> Option<codewhale_runtime::config::SessionProviderKeyAdmission> {
        match self {
            Self::ApiKey {
                session_key_admission,
                ..
            } => session_key_admission.clone(),
            _ => None,
        }
    }
}

impl CodewhaleClient {
    pub(super) fn refuse_revoked_session_key(&self) -> Result<()> {
        if let Some(admission) = &self.session_key_admission {
            admission.claim(|| ()).map_err(|_| {
                anyhow::anyhow!(
                    "The session provider key was revoked or replaced; the request was not sent"
                )
            })?;
        }
        Ok(())
    }

    pub(super) fn capture_route_credentials(
        config: &Config,
        identity: &ProviderIdentity,
        base_url: &str,
    ) -> Result<CapturedRouteCredentials> {
        if identity.provider == ProviderKind::OpenaiCodex
            && crate::pricing::is_official_chatgpt_api(base_url)
        {
            return Ok(CapturedRouteCredentials::Codex(config.codex_credentials()?));
        }
        if let Some(credentials) = config.xai_oauth_route_credentials() {
            return Ok(CapturedRouteCredentials::Xai(credentials?));
        }
        let mut session_key_admission = None;
        let ((api_key, api_key_source), account_owner) =
            match config.active_route_api_key_for_admission(&mut session_key_admission) {
                Ok(resolved) => resolved,
                Err(error) => {
                    let Some(grant) = deferred_grant(config, identity, base_url)? else {
                        return Err(error);
                    };
                    (
                        (grant.credential, "Codewhale account".into()),
                        Some(grant.account_id),
                    )
                }
            };
        Ok(CapturedRouteCredentials::ApiKey {
            api_key,
            api_key_source,
            account_owner,
            session_key_admission,
        })
    }

    pub async fn bind_account_model_owner(mut config: Config, owner: &str) -> Result<Config> {
        let owner = owner.to_owned();
        owner_work(move || {
            let identity = config
                .builtin_provider_identity(ProviderKind::Codewhale)
                .map_err(anyhow::Error::msg)?;
            let pinned = config.account_model_access.read().clone();
            if let Some(installed) = pinned
                && let Some(key_id) = proof_id(installed.credential.expose_secret())
                && eligible(&config, &identity, &config.base_url_for_route(&identity))
            {
                anyhow::ensure!(
                    normalize_account_profile(installed.profile.as_deref())
                        == normalize_account_profile(config.account_profile.as_deref()),
                    "The account model profile changed."
                );
                let grant = refresh_grant(&config, &owner, key_id)?;
                anyhow::ensure!(
                    grant.session_id == installed.session_id,
                    "The account model session changed."
                );
            }
            config.bind_account_model_owner(&owner)?;
            Ok(config)
        })
        .await
    }

    pub(crate) async fn prepare_catalog_route(
        config: &Config,
        identity: &ProviderIdentity,
    ) -> Result<Config> {
        if Self::public_catalog_for_route(config, identity) {
            return Ok(config.clone());
        }
        if !eligible(config, identity, &config.base_url_for_route(identity)) {
            return config.with_read_only_api_key_for_diagnostic();
        }
        let mut scoped = config.clone();
        let identity = identity.clone();
        owner_work(move || {
            let selected = scoped.active_route_api_key_read_only();
            if let Ok(key) = &selected
                && proof_id(key).is_none()
            {
                let diagnostic = scoped.with_read_only_api_key_for_diagnostic()?;
                if diagnostic.active_route_api_key_read_only()? != *key {
                    return Err(unavailable());
                }
                return Ok(diagnostic);
            }
            let Some(grant) =
                deferred_grant(&scoped, &identity, &scoped.base_url_for_route(&identity))?
            else {
                return Err(unavailable());
            };
            if selected.is_ok_and(|key| proof_id(&key) != Some(grant.api_key_id.as_str())) {
                return Err(unavailable());
            }
            refresh_grant(&scoped, &grant.account_id, &grant.api_key_id)?;
            scoped.required_account_model_owner = Some(grant.account_id);
            Ok(scoped)
        })
        .await
    }
}

#[derive(Clone)]
pub(super) struct DeviceModels {
    profile: Option<String>,
    owner: String,
    key_id: String,
}

fn proof_id(key: &str) -> Option<&str> {
    let (id, proof) = key.strip_prefix("cwc_key_")?.split_once('_')?;
    let bytes = general_purpose::URL_SAFE_NO_PAD.decode(proof).ok()?;
    (id.len() == 24
        && id.bytes().all(|b| b.is_ascii_hexdigit())
        && bytes.len() == 32
        && bytes.starts_with(b"CWD\x01"))
    .then_some(id)
}

fn model_endpoint(request: &reqwest::Request) -> bool {
    let path = request
        .url()
        .as_str()
        .strip_prefix(DEFAULT_CODEWHALE_BASE_URL);
    match *request.method() {
        reqwest::Method::GET | reqwest::Method::HEAD => path == Some("/models"),
        reqwest::Method::POST => {
            matches!(path, Some("/chat/completions" | "/responses" | "/messages"))
        }
        _ => false,
    }
}

impl DeviceModels {
    pub(super) fn bind(
        config: &Config,
        identity: &ProviderIdentity,
        base: &str,
        key: &str,
        owner: Option<&str>,
    ) -> Result<Option<Self>> {
        if identity.provider != ProviderKind::Codewhale || config.session_provider_keys_only {
            return Ok(None);
        }
        let (Some(owner), Some(key_id)) = (owner, proof_id(key)) else {
            return Ok(None);
        };
        if !eligible(config, identity, base) {
            return Err(unavailable());
        }
        Ok(Some(Self {
            profile: config.account_profile.clone(),
            owner: owner.into(),
            key_id: key_id.into(),
        }))
    }

    pub(super) async fn authorize(
        &self,
        request: reqwest::RequestBuilder,
    ) -> Result<reqwest::RequestBuilder> {
        let (client, request) = request.build_split();
        let mut request = request.map_err(|_| unavailable())?;
        if !model_endpoint(&request) || request.headers().contains_key(AUTHORIZATION) {
            return Err(unavailable());
        }
        let bound = self.clone();
        let access = owner_work(move || {
            AccountClient::new(bound.profile.as_deref(), Some(DEFAULT_ACCOUNT_API_BASE))?
                .current_model_grant(Some(&bound.owner), Some(&bound.key_id))
        })
        .await
        .map_err(|_| unavailable())?
        .ok_or_else(unavailable)?;
        let mut header = HeaderValue::from_str(&format!("Bearer {}", access.credential))
            .map_err(|_| unavailable())?;
        header.set_sensitive(true);
        request.headers_mut().insert(AUTHORIZATION, header);
        Ok(reqwest::RequestBuilder::from_parts(client, request))
    }
}

fn refresh_grant(config: &Config, owner: &str, key_id: &str) -> Result<AccountDeviceAccess> {
    AccountClient::new(
        config.account_profile.as_deref(),
        Some(DEFAULT_ACCOUNT_API_BASE),
    )?
    .current_model_grant(Some(owner), Some(key_id))
    .map_err(|_| unavailable())?
    .ok_or_else(unavailable)
}

pub(super) fn renew_captured(
    config: &Config,
    captured: &mut CapturedClientPreflight,
) -> Result<()> {
    if let CapturedRouteCredentials::ApiKey {
        api_key,
        account_owner: Some(owner),
        ..
    } = &mut captured.credentials
        && let Some(bound) = DeviceModels::bind(
            config,
            &captured.identity,
            &captured.base_url,
            api_key,
            Some(owner),
        )?
    {
        *api_key = refresh_grant(config, owner, &bound.key_id)?.credential;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{EnvVarGuard, lock_test_env};
    use chrono::Utc;
    use codewhale_secrets::account::{
        AccountAuthBundle, AccountEnrollmentReceipt, AccountSession, AccountSessionStore,
        AccountUser, secure_account_session_secrets,
    };

    const KEY_ID: &str = "0123456789abcdef01234567";

    fn proof(kind: u8, expires: i64) -> String {
        let mut bytes = [0_u8; 32];
        bytes[..3].copy_from_slice(b"CWD");
        bytes[3] = kind;
        bytes[4..8].copy_from_slice(&(expires as u32).to_be_bytes());
        format!(
            "cwc_key_{KEY_ID}_{}",
            general_purpose::URL_SAFE_NO_PAD.encode(bytes)
        )
    }

    #[test]
    fn model_proof_requires_the_exact_method_origin_path_and_purpose() {
        use reqwest::Method;
        for (method, target, allowed) in [
            (Method::POST, "/chat/completions", true),
            (Method::POST, "/messages", true),
            (Method::POST, "/responses", true),
            (Method::GET, "/models", true),
            (Method::POST, "/models", false),
            (Method::GET, "/models?cursor=1", false),
            (Method::GET, "/models/extra", false),
            (Method::POST, "/api/plugins/mcp", false),
        ] {
            let url = format!("{DEFAULT_CODEWHALE_BASE_URL}{target}")
                .parse()
                .unwrap();
            assert_eq!(model_endpoint(&reqwest::Request::new(method, url)), allowed);
        }
        let url = "https://other.example/v1/models".parse().unwrap();
        assert!(!model_endpoint(&reqwest::Request::new(Method::GET, url)));
        assert_eq!(proof_id(&proof(1, 1)), Some(KEY_ID));
        assert_eq!(proof_id(&proof(2, 1)), None);
        assert_eq!(proof_id("cwc_key_short"), None);
    }

    #[test]
    fn synchronous_capture_defers_expired_proof_without_an_unbound_fallback() -> Result<()> {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let _env = lock_test_env();
        let root = tempfile::tempdir()?;
        let _home = EnvVarGuard::set("CODEWHALE_HOME", root.path());
        let _api = EnvVarGuard::set("CODEWHALE_API_BASE", DEFAULT_CODEWHALE_BASE_URL);
        let _cloud = EnvVarGuard::set("CODEWHALE_CLOUD_API_BASE", DEFAULT_ACCOUNT_API_BASE);
        let _key = EnvVarGuard::set("CODEWHALE_API_KEY", "other-key");
        let mut config = Config::default();
        config.provider = Some("codewhale".into());
        config.account_profile = Some("enrollment-fixture".into());
        config.required_account_model_owner = Some("account".into());
        let store = AccountSessionStore::new(
            secure_account_session_secrets()?,
            config.account_profile.as_deref(),
            DEFAULT_ACCOUNT_API_BASE,
        );
        let now = Utc::now();
        let device_id = store.device_id()?;
        store.with_transaction(|tx| {
            tx.replace(AccountAuthBundle {
                token_type: "Bearer".into(),
                access_token: "fixture".into(),
                refresh_token: "refresh".into(),
                user: Some(AccountUser {
                    id: "account".into(),
                    ..Default::default()
                }),
                session: Some(AccountSession {
                    id: "session".into(),
                    expires_at: (now + chrono::Duration::minutes(15)).to_rfc3339(),
                    refresh_expires_at: (now + chrono::Duration::days(1)).to_rfc3339(),
                    ..Default::default()
                }),
            })?;
            tx.set_device_access(AccountDeviceAccess {
                enrollment_id: Some("af7c15c2-c651-4c13-b5b4-a66b8b6cedf6".into()),
                enrollment_receipt: Some(AccountEnrollmentReceipt {
                    approved_at: now.timestamp() - 600,
                    replaced_key_ids: vec![],
                    replaced_enrollment_ids: vec![],
                    replaced_runner_id: None,
                }),
                device_id,
                api_key_id: KEY_ID.into(),
                account_id: "account".into(),
                session_id: "session".into(),
                expires_at: now.timestamp() - 10,
                credential: proof(1, now.timestamp() - 10),
            })
        })?;
        assert!(config.active_route_api_key_read_only().is_err());
        let client = CodewhaleClient::for_catalog_refresh(&config)?;
        assert_eq!(client.device_models.as_ref().unwrap().key_id, KEY_ID);
        let echo = proof(1, now.timestamp() + 240);
        for disclosure in [
            ErrorBodyDisclosure::Full,
            ErrorBodyDisclosure::Guarded {
                request_secrets: vec![],
            },
        ] {
            assert!(
                !client
                    .disclosed_http_error_body(&disclosure, 403, &echo)
                    .contains(&echo)
            );
        }
        let identity = config
            .active_provider_identity()
            .map_err(anyhow::Error::msg)?;
        assert!(deferred_grant(&config, &identity, "https://other.example/v1")?.is_none());
        config.session_provider_keys_only = true;
        assert!(CodewhaleClient::for_catalog_refresh(&config).is_err());
        config.session_provider_keys_only = false;
        config.required_account_model_owner = Some("different".into());
        assert!(CodewhaleClient::for_catalog_refresh(&config).is_err());
        config.required_account_model_owner = Some("account".into());
        store.clear()?;
        assert!(CodewhaleClient::for_catalog_refresh(&config).is_err());
        Ok(())
    }
}
