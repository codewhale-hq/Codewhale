use std::sync::{Arc, Mutex as StdMutex, OnceLock};

use codewhale_account_cli::{
    AccountClient, ClaudeOrgError, ClaudeOrgErrorKind, ClaudeOrgToken, claude_org_account,
};
use codewhale_config::credentials::CLAUDE_ORG_LINK_COMMAND;
use reqwest::header::{AUTHORIZATION, HeaderMap, HeaderName, HeaderValue};
use serde_json::{Value, json};
use tokio::sync::Mutex;

use crate::llm_client::LlmError;

pub(super) type ClaudeOrgTokenSource =
    Arc<dyn Fn() -> std::result::Result<ClaudeOrgToken, ClaudeOrgError> + Send + Sync>;

type ClaudeOrgAccount = Option<(String, String)>;

pub(super) type ClaudeOrgAccountSource =
    Arc<dyn Fn() -> std::result::Result<ClaudeOrgAccount, ClaudeOrgError> + Send + Sync>;

const USER_PROFILES_BETA: &str = "user-profiles-billing-2026-10-01";
const ISSUED_TOKENS_KEPT: usize = 4;

type ClaudeOrgResumeIdentity = (String, String, String, String);

fn resume_identity(token: &ClaudeOrgToken) -> Option<ClaudeOrgResumeIdentity> {
    let (issuer, account) = token.account.as_ref()?;
    let profile = token.user_profile_id.as_ref()?;
    Some((
        issuer.clone(),
        account.clone(),
        profile.clone(),
        token.base_url.clone(),
    ))
}

pub(super) struct ClaudeOrgAuth {
    source: ClaudeOrgTokenSource,
    account: ClaudeOrgAccountSource,
    default_beta: Option<String>,
    cached: Mutex<Option<ClaudeOrgToken>>,
    issued: StdMutex<Vec<String>>,
    pinned_resume_identity: OnceLock<ClaudeOrgResumeIdentity>,
}

impl ClaudeOrgAuth {
    pub(super) fn for_profile(profile: Option<String>, default_beta: Option<String>) -> Self {
        let account_profile = profile.clone();
        Self::with_source(
            Arc::new(move || {
                AccountClient::new(profile.as_deref(), None)
                    .map_err(|error| {
                        ClaudeOrgError::with_message(
                            ClaudeOrgErrorKind::NotSignedIn,
                            error.to_string(),
                        )
                    })?
                    .claude_org_token()
            }),
            Arc::new(move || claude_org_account(account_profile.as_deref())),
            default_beta,
        )
    }

    pub(super) fn with_source(
        source: ClaudeOrgTokenSource,
        account: ClaudeOrgAccountSource,
        default_beta: Option<String>,
    ) -> Self {
        Self {
            source,
            account,
            default_beta,
            cached: Mutex::new(None),
            issued: StdMutex::new(Vec::new()),
            pinned_resume_identity: OnceLock::new(),
        }
    }

    #[allow(clippy::result_large_err)]
    pub(super) async fn pin_resume_identity(
        &self,
    ) -> Result<Option<ClaudeOrgResumeIdentity>, LlmError> {
        let identity = resume_identity(&self.token(None).await?);
        if let Some(identity) = identity.as_ref() {
            let pinned = self.pinned_resume_identity.get_or_init(|| identity.clone());
            if pinned != identity {
                return Err(Self::resume_identity_changed());
            }
        }
        Ok(identity)
    }

    fn resume_identity_changed() -> LlmError {
        LlmError::authentication_error(
            "Claude organization billing identity changed after route selection. Re-run with an explicit --provider or --model.",
        )
    }

    #[allow(clippy::result_large_err)]
    fn check_resume_identity(&self, token: &ClaudeOrgToken) -> Result<(), LlmError> {
        if let Some(expected) = self.pinned_resume_identity.get()
            && resume_identity(token).as_ref() != Some(expected)
        {
            return Err(Self::resume_identity_changed());
        }
        Ok(())
    }

    #[allow(clippy::result_large_err)]
    async fn current_account(&self) -> Result<ClaudeOrgAccount, LlmError> {
        let account = Arc::clone(&self.account);
        tokio::task::spawn_blocking(move || account())
            .await
            .map_err(|error| {
                LlmError::Other(format!("Codewhale account check task failed: {error}"))
            })?
            .map_err(token_error)
    }

    #[allow(clippy::result_large_err)]
    async fn token(&self, rejected: Option<&str>) -> Result<ClaudeOrgToken, LlmError> {
        let mut cached = self.cached.lock().await;
        if let Some(token) = cached.take().filter(|token| {
            token.is_fresh_at(chrono::Utc::now())
                && rejected.is_none_or(|rejected| rejected != token.access_token)
        }) && self.current_account().await? == token.account
        {
            self.check_resume_identity(&token)?;
            *cached = Some(token.clone());
            return Ok(token);
        }
        for _ in 0..2 {
            let source = Arc::clone(&self.source);
            let token = tokio::task::spawn_blocking(move || source())
                .await
                .map_err(|error| {
                    LlmError::Other(format!("Claude organization token task failed: {error}"))
                })?
                .map_err(token_error)?;
            if let Ok(mut issued) = self.issued.lock() {
                if !issued.contains(&token.access_token) {
                    issued.push(token.access_token.clone());
                }
                let excess = issued.len().saturating_sub(ISSUED_TOKENS_KEPT);
                issued.drain(..excess);
            }
            if self.current_account().await? == token.account {
                self.check_resume_identity(&token)?;
                *cached = Some(token.clone());
                return Ok(token);
            }
        }
        Err(LlmError::authentication_error(
            "The signed-in Codewhale account changed while connecting to the linked Claude organization. Try again.",
        ))
    }

    #[allow(clippy::result_large_err)]
    pub(super) async fn refetch_after_rejection(&self, rejected: &str) -> Result<bool, LlmError> {
        Ok(self.token(Some(rejected)).await?.access_token != rejected)
    }

    #[allow(clippy::result_large_err)]
    pub(super) async fn authorize(
        &self,
        request: reqwest::RequestBuilder,
        test_transport_base: Option<&str>,
    ) -> Result<(reqwest::RequestBuilder, String), LlmError> {
        let token = self.token(None).await?;
        let inspected = request
            .try_clone()
            .ok_or_else(|| {
                LlmError::Other("Claude organization request cannot be inspected".into())
            })?
            .build()
            .map_err(|error| LlmError::Other(error.without_url().to_string()))?;
        let destination = inspected.url().origin();
        let allowed = [Some(token.base_url.as_str()), test_transport_base]
            .into_iter()
            .flatten()
            .filter_map(|base| reqwest::Url::parse(base).ok())
            .any(|base| base.origin() == destination);
        if !allowed {
            return Err(LlmError::Other(
                "Refusing to send the Claude organization token: the request left the Anthropic endpoint the Codewhale service bound it to".into(),
            ));
        }
        let invalid = |what: &str| {
            LlmError::Other(format!(
                "The Claude organization token carried an invalid {what}"
            ))
        };
        let mut headers = HeaderMap::new();
        let mut bearer = HeaderValue::from_str(&format!("Bearer {}", token.access_token))
            .map_err(|_| invalid("access token"))?;
        bearer.set_sensitive(true);
        headers.insert(AUTHORIZATION, bearer);
        headers.insert(
            HeaderName::from_static("anthropic-version"),
            HeaderValue::from_str(&token.anthropic_version).map_err(|_| invalid("API version"))?,
        );
        let mut request = request;
        if let Some(profile) = token.user_profile_id.as_deref() {
            headers.insert(
                HeaderName::from_static("anthropic-user-profile-id"),
                HeaderValue::from_str(profile).map_err(|_| invalid("user profile id"))?,
            );
            let requested: Vec<&str> = inspected
                .headers()
                .get_all("anthropic-beta")
                .iter()
                .filter_map(|value| value.to_str().ok())
                .collect();
            let sources = if requested.is_empty() {
                self.default_beta.as_deref().into_iter().collect()
            } else {
                requested
            };
            let mut betas: Vec<&str> = Vec::new();
            for beta in sources
                .iter()
                .flat_map(|value| value.split(','))
                .map(str::trim)
                .filter(|beta| !beta.is_empty())
                .chain([USER_PROFILES_BETA])
            {
                if !betas.contains(&beta) {
                    betas.push(beta);
                }
            }
            headers.insert(
                HeaderName::from_static("anthropic-beta"),
                HeaderValue::from_str(&betas.join(",")).map_err(|_| invalid("beta header"))?,
            );
            if inspected.method() == reqwest::Method::POST
                && inspected.url().path().ends_with("/v1/messages")
            {
                let mut body: Value = inspected
                    .body()
                    .and_then(reqwest::Body::as_bytes)
                    .and_then(|bytes| serde_json::from_slice(bytes).ok())
                    .ok_or_else(|| {
                        LlmError::Other("Claude organization Messages body is not JSON".into())
                    })?;
                body.as_object_mut()
                    .ok_or_else(|| {
                        LlmError::Other("Claude organization Messages body is not an object".into())
                    })?
                    .insert(
                        "billing_policy".into(),
                        json!({"type": "billing_policy", "bill_to": "user_profile"}),
                    );
                let body = serde_json::to_vec(&body)
                    .map_err(|error| LlmError::Other(error.to_string()))?;
                request = request.body(body);
            }
        }
        Ok((request.headers(headers), token.access_token))
    }

    pub(super) fn redact(&self, text: &str) -> String {
        let Ok(issued) = self.issued.lock() else {
            return text.to_string();
        };
        issued.iter().fold(text.to_string(), |text, token| {
            text.replace(token.as_str(), codewhale_config::persistence::REDACTED)
        })
    }
}

fn token_error(error: ClaudeOrgError) -> LlmError {
    match error.kind {
        ClaudeOrgErrorKind::NotSignedIn
        | ClaudeOrgErrorKind::NotLinked
        | ClaudeOrgErrorKind::RelinkRequired
        | ClaudeOrgErrorKind::Disabled
        | ClaudeOrgErrorKind::AlreadyLinkedElsewhere => {
            LlmError::authentication_error(error.to_string())
        }
        ClaudeOrgErrorKind::Unavailable => LlmError::ConnectError {
            message: error.to_string(),
            transient: true,
            timed_out: false,
        },
        ClaudeOrgErrorKind::Invalid => LlmError::Other(error.to_string()),
    }
}

pub(super) fn http_error(status: u16, raw: &str) -> Option<LlmError> {
    if status == 403 && raw.contains("user_profile_not_billable") {
        return Some(LlmError::authentication_error(format!(
            "Anthropic could not bill your linked Claude organization: the link ended or the organization cannot be billed. Run `{CLAUDE_ORG_LINK_COMMAND}` and check Linked platforms in the Claude Console."
        )));
    }
    LlmError::from_linked_organization_billing_stop(status, raw)
}

pub(super) fn relink_hint() -> String {
    format!("run `{CLAUDE_ORG_LINK_COMMAND}` to link your Claude organization again")
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use codewhale_models::{ContentBlock, Message, MessageRequest, Role};
    use codewhale_runtime::config::{Config, ProviderConfig, ProvidersConfig};
    use serde_json::json;
    use wiremock::matchers::{header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::*;
    use crate::client::CodewhaleClient;
    use crate::llm_client::LlmClient;

    fn fixture_account() -> ClaudeOrgAccount {
        Some(("fixture-account-service".into(), "fixture-account".into()))
    }

    fn claude_org_config() -> Config {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let mut config = Config::default();
        config.provider = Some("anthropic".to_string());
        config.providers = Some(ProvidersConfig {
            anthropic: ProviderConfig {
                auth_mode: Some("claude-org".to_string()),
                ..ProviderConfig::default()
            },
            ..ProvidersConfig::default()
        });
        config
    }

    fn claude_org_client(server: &MockServer) -> (CodewhaleClient, Arc<AtomicUsize>) {
        claude_org_client_with(server, None, None)
    }

    fn claude_org_client_with(
        server: &MockServer,
        user_profile_id: Option<&str>,
        default_beta: Option<&str>,
    ) -> (CodewhaleClient, Arc<AtomicUsize>) {
        let mut client = CodewhaleClient::new(&claude_org_config()).expect("claude-org client");
        assert!(client.claude_org.is_some());
        let fetches = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&fetches);
        let user_profile_id = user_profile_id.map(str::to_string);
        client.claude_org = Some(Arc::new(ClaudeOrgAuth::with_source(
            Arc::new(move || {
                let n = counter.fetch_add(1, Ordering::SeqCst) + 1;
                Ok(ClaudeOrgToken {
                    account: fixture_account(),
                    access_token: format!("org-token-{n}"),
                    expires_at: chrono::Utc::now() + chrono::Duration::hours(1),
                    base_url: "https://api.anthropic.com".to_string(),
                    anthropic_version: "2026-10-21".to_string(),
                    user_profile_id: user_profile_id.clone(),
                })
            }),
            Arc::new(|| Ok(fixture_account())),
            default_beta.map(str::to_string),
        )));
        client.test_messages_transport_base_url = Some(server.uri());
        (client, fetches)
    }

    fn request(client: &CodewhaleClient) -> MessageRequest {
        MessageRequest {
            model: client.default_model.clone(),
            messages: vec![Message {
                role: Role::User,
                content: vec![ContentBlock::Text {
                    text: "hello".to_string(),
                    cache_control: None,
                }],
            }],
            max_tokens: 32,
            system: None,
            tools: None,
            tool_choice: None,
            metadata: None,
            thinking: None,
            reasoning_effort: None,
            stream: Some(false),
            temperature: None,
            top_p: None,
            safety_check: None,
            title: None,
        }
    }

    fn ok_message() -> ResponseTemplate {
        ResponseTemplate::new(200).set_body_json(json!({
            "id": "msg_1",
            "type": "message",
            "role": "assistant",
            "content": [{"type": "text", "text": "ok"}],
            "model": "claude",
            "stop_reason": "end_turn",
            "stop_sequence": null,
            "usage": {"input_tokens": 3, "output_tokens": 1}
        }))
    }

    #[tokio::test]
    async fn claude_org_sends_connection_bearer_and_version_and_refetches_once_on_401() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1/messages"))
            .and(header("authorization", "Bearer org-token-1"))
            .respond_with(ResponseTemplate::new(401).set_body_json(json!({
                "type": "error",
                "error": {"type": "authentication_error", "message": "expired"}
            })))
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/v1/messages"))
            .and(header("authorization", "Bearer org-token-2"))
            .respond_with(ok_message())
            .expect(1)
            .mount(&server)
            .await;
        let (mut client, fetches) = claude_org_client_with(&server, Some("uprof_fixture"), None);
        client
            .pin_exec_auth_scope()
            .await
            .expect("pin Claude billing profile");

        client
            .create_message(request(&client))
            .await
            .expect("retried message succeeds");

        assert_eq!(fetches.load(Ordering::SeqCst), 2);
        let requests = server.received_requests().await.expect("requests");
        assert_eq!(requests.len(), 2);
        for request in &requests {
            assert!(request.headers.get("x-api-key").is_none());
            let versions: Vec<_> = request
                .headers
                .get_all("anthropic-version")
                .iter()
                .collect();
            assert_eq!(versions.len(), 1);
            assert_eq!(versions[0], "2026-10-21");
        }
    }

    #[tokio::test]
    async fn pinned_claude_org_profile_cannot_change_during_refetch() {
        let fetches = AtomicUsize::new(0);
        let auth = ClaudeOrgAuth::with_source(
            Arc::new(move || {
                let n = fetches.fetch_add(1, Ordering::SeqCst);
                Ok(ClaudeOrgToken {
                    account: fixture_account(),
                    access_token: format!("fixture-token-{n}"),
                    expires_at: chrono::Utc::now() + chrono::Duration::hours(1),
                    base_url: "https://api.anthropic.com".into(),
                    anthropic_version: "2026-10-21".into(),
                    user_profile_id: Some(format!("uprof_fixture_{n}")),
                })
            }),
            Arc::new(|| Ok(fixture_account())),
            None,
        );
        assert!(auth.pin_resume_identity().await.unwrap().is_some());
        let error = auth
            .refetch_after_rejection("fixture-token-0")
            .await
            .unwrap_err();
        assert!(error.to_string().contains("billing identity changed"));
    }

    #[tokio::test]
    async fn claude_org_token_is_refused_for_an_origin_it_was_not_bound_to() {
        let fetches = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&fetches);
        let auth = ClaudeOrgAuth::with_source(
            Arc::new(move || {
                counter.fetch_add(1, Ordering::SeqCst);
                Ok(ClaudeOrgToken {
                    account: fixture_account(),
                    access_token: "org-token-bound".to_string(),
                    expires_at: chrono::Utc::now() + chrono::Duration::hours(1),
                    base_url: "https://api.anthropic.com".to_string(),
                    anthropic_version: "2026-10-21".to_string(),
                    user_profile_id: None,
                })
            }),
            Arc::new(|| Ok(fixture_account())),
            None,
        );
        let http = crate::platform_client_builder()
            .build()
            .expect("http client");
        for destination in [
            "https://api.anthropic.com.evil.example/v1/messages",
            "http://api.anthropic.com/v1/messages",
            "https://api.anthropic.com:8443/v1/messages",
        ] {
            let error = auth
                .authorize(http.post(destination), None)
                .await
                .expect_err("token must not leave its bound origin");
            assert!(
                error.to_string().contains("Refusing to send"),
                "{destination}: {error}"
            );
        }
        let (allowed, _) = auth
            .authorize(http.post("https://api.anthropic.com/v1/messages"), None)
            .await
            .expect("bound origin is allowed");
        let built = allowed.build().expect("request builds");
        assert_eq!(
            built
                .headers()
                .get(AUTHORIZATION)
                .and_then(|value| value.to_str().ok()),
            Some("Bearer org-token-bound")
        );
        assert_eq!(fetches.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn claude_org_spend_cap_is_reported_and_not_retried() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1/messages"))
            .respond_with(ResponseTemplate::new(402).set_body_json(json!({
                "type": "error",
                "error": {
                    "type": "linked_organization_spend_limit_reached",
                    "message": "spend limit reached"
                }
            })))
            .expect(1)
            .mount(&server)
            .await;
        let (client, fetches) = claude_org_client(&server);

        let error = client
            .create_message(request(&client))
            .await
            .expect_err("spend cap stops the request");

        let llm = error.downcast_ref::<LlmError>().expect("typed error");
        assert!(matches!(llm, LlmError::QuotaExhausted(_)), "{llm:?}");
        assert!(llm.to_string().contains("Claude Console"), "{llm}");
        assert_eq!(fetches.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn claude_org_user_profile_sends_profile_beta_and_billing_policy() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1/messages"))
            .respond_with(ok_message())
            .expect(1)
            .mount(&server)
            .await;
        let (client, _) = claude_org_client_with(
            &server,
            Some("uprof_test-1"),
            Some("prompt-caching-2024-07-31"),
        );

        client
            .create_message(request(&client))
            .await
            .expect("message succeeds");

        let requests = server.received_requests().await.expect("requests");
        let request = &requests[0];
        assert_eq!(
            request.headers.get("anthropic-user-profile-id").unwrap(),
            "uprof_test-1"
        );
        let betas: Vec<_> = request.headers.get_all("anthropic-beta").iter().collect();
        assert_eq!(betas.len(), 1);
        assert_eq!(
            betas[0],
            "prompt-caching-2024-07-31,user-profiles-billing-2026-10-01"
        );
        let body: Value = serde_json::from_slice(&request.body).expect("json body");
        assert_eq!(
            body["billing_policy"],
            json!({"type": "billing_policy", "bill_to": "user_profile"})
        );
        assert!(request.headers.get("x-api-key").is_none());
    }

    #[test]
    fn claude_org_session_key_wins_over_the_linked_organization() {
        let config = claude_org_config();
        let identity = config.active_provider_identity().expect("identity");
        let endpoint = config.base_url_for_route(&identity);
        config.session_provider_keys.insert(
            identity,
            endpoint,
            codewhale_runtime::credentials::Credential::ApiKey {
                key: "sk-ant-session".to_string(),
            },
            None,
        );
        let client = CodewhaleClient::new(&config).expect("session-key client");
        assert!(client.claude_org.is_none());
        assert_eq!(client.api_key, "sk-ant-session");
    }

    #[tokio::test]
    async fn a_cached_token_is_dropped_on_sign_out_and_account_switch() {
        let account = |name: &str| Some(("service".to_string(), name.to_string()));
        let active = Arc::new(StdMutex::new(Some(account("a"))));
        let switch_after_fetch = Arc::new(StdMutex::new(None));
        let fetches = Arc::new(AtomicUsize::new(0));
        let auth = ClaudeOrgAuth::with_source(
            Arc::new({
                let active = Arc::clone(&active);
                let switch_after_fetch = Arc::clone(&switch_after_fetch);
                let fetches = Arc::clone(&fetches);
                move || {
                    let n = fetches.fetch_add(1, Ordering::SeqCst) + 1;
                    let account = active
                        .lock()
                        .unwrap()
                        .clone()
                        .ok_or_else(|| ClaudeOrgError::new(ClaudeOrgErrorKind::NotSignedIn))?;
                    if let Some(next) = switch_after_fetch.lock().unwrap().take() {
                        *active.lock().unwrap() = Some(next);
                    }
                    Ok(ClaudeOrgToken {
                        account,
                        access_token: format!("org-token-{n}"),
                        expires_at: chrono::Utc::now() + chrono::Duration::hours(1),
                        base_url: "https://api.anthropic.com".to_string(),
                        anthropic_version: "2026-10-21".to_string(),
                        user_profile_id: None,
                    })
                }
            }),
            Arc::new({
                let active = Arc::clone(&active);
                move || {
                    active
                        .lock()
                        .unwrap()
                        .clone()
                        .ok_or_else(|| ClaudeOrgError::new(ClaudeOrgErrorKind::NotSignedIn))
                }
            }),
            None,
        );
        assert_eq!(auth.token(None).await.unwrap().access_token, "org-token-1");
        assert_eq!(auth.token(None).await.unwrap().access_token, "org-token-1");

        *active.lock().unwrap() = None;
        assert!(matches!(
            auth.token(None).await,
            Err(LlmError::AuthenticationError(_))
        ));
        *active.lock().unwrap() = Some(account("a"));
        assert_eq!(auth.token(None).await.unwrap().access_token, "org-token-2");

        *active.lock().unwrap() = Some(account("b"));
        assert_eq!(auth.token(None).await.unwrap().access_token, "org-token-3");

        *active.lock().unwrap() = Some(account("a"));
        *switch_after_fetch.lock().unwrap() = Some(account("b"));
        let token = auth.token(None).await.unwrap();
        assert_eq!(token.access_token, "org-token-5");
        assert_eq!(token.account, account("b"));
        assert_eq!(fetches.load(Ordering::SeqCst), 5);
    }
}
