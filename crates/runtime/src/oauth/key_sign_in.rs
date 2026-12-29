use super::*;

/// OrcaRouter's public authentication origin. Inference lives on a different
/// host (`https://api.orcarouter.ai/v1`); neither origin is derived from the
/// other.
pub const ORCAROUTER_AUTH_BASE: &str = "https://www.orcarouter.ai";
/// OrcaRouter's public inference/catalog origin.
pub const ORCAROUTER_API_BASE: &str = "https://api.orcarouter.ai/v1";
/// OrcaRouter's authorize contract carries no client id: this public label is
/// a constant, not a secret. PKCE — not a client secret — binds the auth code
/// to this process.
pub const ORCAROUTER_CLIENT_ID: &str = "codewhale";
/// Shown on the OrcaRouter consent screen.
pub const ORCAROUTER_APP_NAME: &str = "Codewhale";
/// Consent endpoint path. Not an API route: the browser is pointed at it.
pub const ORCAROUTER_AUTHORIZE_PATH: &str = "auth";
/// Code-for-key exchange path under the **auth** origin. The relay's
/// `/v1/auth/keys` is a different route and a 404; the auth API lives at
/// `/api/v1/auth/keys`.
pub const ORCAROUTER_EXCHANGE_PATH: &str = "/api/v1/auth/keys";
/// The scope this client asks for, and the only scope it accepts back.
pub const ORCAROUTER_SCOPE: &str = "api";
pub const ORCAROUTER_REF: &str = "ref_df843907ad10d887b867";
pub const ORCAROUTER_APP_ID: Option<&str> = None;

pub const ORCAROUTER_OAUTH_PARAMS: OAuthProviderParams<'static> = OAuthProviderParams {
    display_name: "OrcaRouter",
    default_issuer: ORCAROUTER_AUTH_BASE,
    default_client_id: ORCAROUTER_CLIENT_ID,
    default_scopes: ORCAROUTER_SCOPE,
    env: OAuthEnvOverrides {
        // Loopback HTTP fixtures only. See [`resolve_orcarouter_auth_base`].
        issuer_vars: &["ORCA_AUTH_BASE_URL", "ORCAROUTER_AUTH_BASE_URL"],
        client_id_vars: &["ORCAROUTER_OAUTH_CLIENT_ID"],
        scope_vars: &["ORCAROUTER_OAUTH_SCOPE"],
        no_browser_var: "CODEWHALE_ORCAROUTER_OAUTH_NO_BROWSER",
        no_account_prompt_var: None,
    },
    device_code_path: None,
    // Empty so the generic builder emits no `client_id`/`redirect_uri`;
    // OrcaRouter's authorize contract is built by
    // [`build_orcarouter_authorize_url`] instead.
    authorize_path: Some(""),
    // Unused: the exchange is form-encoded by
    // [`exchange_orcarouter_code`]. Kept empty so a future generic caller
    // cannot silently hit the wrong path.
    token_path: "",
    discover_endpoints: false,
    device_poll_floor_secs: 30,
    authorize_extras: &[],
    account_choice_extras: &[],
    revoke_path: None,
    callback_path: "/callback",
    // OrcaRouter validates `callback_url` per request and accepts any
    // loopback port, so ask the OS for a free one rather than guessing.
    loopback_ports: &[0],
    relogin_hint: "codewhale auth orcarouter",
    session_login_hint: "/auth orcarouter",
    callback_conflict_hint: "Close the process holding the OrcaRouter callback port and retry `codewhale auth orcarouter`.",
};

/// Resolve the OrcaRouter **authentication** origin.
///
/// An override moves the origin only to plain HTTP on a loopback host, for
/// local fixtures; any other value, HTTPS included, is ignored and the public
/// default is used. The inference origin is never derived from this value.
#[must_use]
pub fn resolve_orcarouter_auth_base() -> String {
    ORCAROUTER_OAUTH_PARAMS
        .env
        .issuer_vars
        .iter()
        .filter_map(|var| std::env::var(var).ok())
        .map(|value| value.trim().to_string())
        .find(|value| {
            reqwest::Url::parse(value).is_ok_and(|url| {
                url.scheme() == "http"
                    && codewhale_config::device_code::validate_browser_verification_uri(
                        url.as_str(),
                        "OrcaRouter auth base",
                    )
                    .is_ok()
            })
        })
        .unwrap_or_else(|| ORCAROUTER_AUTH_BASE.to_string())
}

/// Resolve the OrcaRouter **inference/catalog** origin.
///
/// Precedence: an explicit API override, then the shared self-hosted
/// fallback, then the public default. The auth origin is never derived from
/// this value.
#[must_use]
pub fn resolve_orcarouter_api_base() -> String {
    let first_set = |vars: &[&str]| {
        vars.iter()
            .filter_map(|var| std::env::var(var).ok())
            .find(|value| !value.trim().is_empty())
    };
    first_set(&["ORCA_API_BASE_URL", "ORCA_BASE_URL", "ORCAROUTER_BASE_URL"])
        .unwrap_or_else(|| ORCAROUTER_API_BASE.to_string())
}

/// The credential the rest of Codewhale consumes for OrcaRouter.
///
/// Both authentication adapters produce **this same value**: the hand-typed
/// API-key adapter wraps the pasted `sk-orca-…` string, and the PKCE adapter
/// wraps the key the exchange returned. Downstream code — the secret-store
/// write, the route binding, model discovery, and every AI entry point — must
/// read only this type and never branch on how the key was obtained.
///
/// No `Debug`: the key must not reach a log, an error, or a snapshot.
#[derive(Clone)]
pub struct OrcaCredential {
    key: String,
    /// The scope OrcaRouter actually granted, read back from the response.
    /// Never the scope this client requested.
    granted_scope: String,
    source: OrcaCredentialSource,
}

/// How an [`OrcaCredential`] was obtained. Presentation only: it selects copy,
/// never behaviour. Nothing downstream of the credential seam may read it to
/// decide whether the key is usable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrcaCredentialSource {
    /// Pasted by the user through the API-key path.
    ApiKey,
    /// Issued by the OrcaRouter PKCE exchange.
    Pkce,
}

impl OrcaCredentialSource {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ApiKey => "api_key",
            Self::Pkce => "pkce",
        }
    }
}

impl OrcaCredential {
    /// The API-key adapter: a key the user already holds.
    ///
    /// Prefix checking is deliberately only a shape check — an `sk-orca-`
    /// prefix is not proof the credential is valid, and no billing request is
    /// sent from a settings form to find out.
    pub fn from_api_key(raw: &str) -> Result<Self> {
        let key = codewhale_secrets::normalize_api_key(raw);
        anyhow::ensure!(!key.is_empty(), "OrcaRouter API key must not be empty");
        anyhow::ensure!(
            key.starts_with("sk-orca-"),
            "OrcaRouter API keys start with `sk-orca-`; paste the full key from the OrcaRouter console"
        );
        Ok(Self {
            key,
            // A pasted key carries no response scope; the API-key path asks
            // for `api` and accepts it.
            granted_scope: ORCAROUTER_SCOPE.to_string(),
            source: OrcaCredentialSource::ApiKey,
        })
    }

    pub(crate) fn from_exchange(
        key: String,
        granted_scope: String,
        source: OrcaCredentialSource,
    ) -> Self {
        Self {
            key,
            granted_scope,
            source,
        }
    }

    /// The key material. Callers must not log, echo, or embed this value.
    #[must_use]
    pub fn expose(&self) -> &str {
        &self.key
    }

    #[must_use]
    pub fn granted_scope(&self) -> &str {
        &self.granted_scope
    }

    #[must_use]
    pub const fn source(&self) -> OrcaCredentialSource {
        self.source
    }

    /// Whether the granted scope satisfies this client's purpose. A
    /// downgraded grant must be surfaced, not assumed away.
    #[must_use]
    pub fn scope_satisfies_purpose(&self) -> bool {
        self.granted_scope == ORCAROUTER_SCOPE
    }
}

/// Where an injected OrcaRouter login reads its inputs from. Tests override
/// this so the whole adapter — bind, authorize URL, callback, exchange — runs
/// against a local fake auth server with no network egress.
pub struct OrcaLoginInputs {
    pub auth_base: String,
    pub api_base: String,
    pub app_name: String,
    pub open_browser: bool,
}

impl OrcaLoginInputs {
    /// Production inputs: env-resolved origins, the real app name, and the
    /// browser open flag (off when the no-browser var is set).
    #[must_use]
    pub fn from_env() -> Self {
        Self {
            auth_base: resolve_orcarouter_auth_base(),
            api_base: resolve_orcarouter_api_base(),
            app_name: ORCAROUTER_APP_NAME.to_string(),
            open_browser: std::env::var_os(ORCAROUTER_OAUTH_PARAMS.env.no_browser_var).is_none(),
        }
    }
}

/// The OrcaRouter authorize URL.
///
/// Deliberately NOT [`build_authorize_url`]: OrcaRouter's contract is
/// `GET {auth}/auth?callback_url=…&code_challenge=…&code_challenge_method=S256&state=…&app_name=…&scope=api[&app_id=…]&ref=…`.
/// There is no `client_id`, no `response_type`, and the redirect parameter is
/// named `callback_url` — three facts the generic builder gets wrong.
pub fn build_orcarouter_authorize_url(
    inputs: &OrcaLoginInputs,
    callback_url: &str,
    state: &str,
    pkce: &PkceChallenge,
) -> Result<String> {
    let mut url = oauth_endpoint_url(&format!(
        "{}/{}",
        inputs.auth_base.trim_end_matches('/'),
        ORCAROUTER_AUTHORIZE_PATH
    ))
    .with_context(|| "OrcaRouter auth base is not a valid secure URL — check ORCA_AUTH_BASE_URL")?;
    url.query_pairs_mut()
        .append_pair("callback_url", callback_url)
        .append_pair("code_challenge", &pkce.challenge)
        .append_pair("code_challenge_method", "S256")
        .append_pair("state", state)
        .append_pair("app_name", &inputs.app_name)
        .append_pair("scope", ORCAROUTER_SCOPE);
    if let Some(app_id) = ORCAROUTER_APP_ID {
        url.query_pairs_mut().append_pair("app_id", app_id);
    }
    url.query_pairs_mut().append_pair("ref", ORCAROUTER_REF);
    Ok(url.to_string())
}

/// The OrcaRouter code-for-key exchange endpoint, always on the **auth**
/// origin.
pub fn orcarouter_exchange_url(auth_base: &str) -> String {
    format!(
        "{}{}",
        auth_base.trim_end_matches('/'),
        ORCAROUTER_EXCHANGE_PATH
    )
}

/// The response body shape of a successful exchange:
/// `{ "key": "sk-orca-…", "user_id": "…", "scope": "api" }`.
#[derive(Deserialize)]
struct OrcaExchangeResponse {
    #[serde(default, alias = "access_token")]
    key: Option<String>,
    #[serde(default)]
    user_id: Option<String>,
    #[serde(default)]
    scope: Option<String>,
    #[serde(default)]
    error: Option<String>,
}

/// Exchange an OrcaRouter auth code for a durable API key.
///
/// A PKCE-issued key is **not** a refresh token; there is no refresh grant and
/// no long-lived secret is stored. The response's granted `scope` is read back
/// and returned, never the scope this client asked for.
pub fn exchange_orcarouter_code(
    client: &dyn OAuthFormClient,
    auth_base: &str,
    code: &str,
    verifier: &str,
) -> Result<OrcaCredential> {
    let url = orcarouter_exchange_url(auth_base);
    let (status, body) = client.post_form(
        &url,
        &[
            ("code", code),
            ("code_verifier", verifier),
            ("code_challenge_method", "S256"),
        ],
    )?;
    let parsed: OrcaExchangeResponse = serde_json::from_str(&body).map_err(|_| {
        // Never echo the body: it carries the freshly minted key.
        anyhow::anyhow!(
            "OrcaRouter code exchange returned HTTP {status} that was not exchange JSON"
        )
    })?;
    if !(200..300).contains(&status) {
        // The server may reflect credentials or control text in `error` too.
        // Only fixed protocol codes may cross the display/log boundary.
        let err = match parsed.error.as_deref() {
            Some("invalid_grant") => "invalid_grant",
            Some("invalid_request") => "invalid_request",
            Some("access_denied") => "access_denied",
            Some("server_error") => "server_error",
            Some("temporarily_unavailable") => "temporarily_unavailable",
            _ => "exchange_failed",
        };
        // 400 = method mismatch / downgrade defence; 403 = code unknown,
        // expired, or already used, or verifier mismatch. Both are terminal
        // for this attempt; neither is retried.
        bail!(
            "OrcaRouter sign-in could not exchange the authorization code (HTTP {status}, {err}). Run `codewhale auth orcarouter` again."
        );
    }
    let key = parsed
        .key
        .filter(|key| !key.trim().is_empty())
        .context("OrcaRouter sign-in returned no API key")?;
    let key = codewhale_secrets::normalize_api_key(&key);
    anyhow::ensure!(
        key.starts_with("sk-orca-"),
        "OrcaRouter sign-in returned a key this client cannot use"
    );
    let granted_scope = parsed
        .scope
        .filter(|scope| !scope.trim().is_empty())
        .unwrap_or_else(|| ORCAROUTER_SCOPE.to_string());
    let _ = parsed.user_id;
    Ok(OrcaCredential::from_exchange(
        key,
        granted_scope,
        OrcaCredentialSource::Pkce,
    ))
}

/// Bind the OrcaRouter loopback callback: always `127.0.0.1`, ephemeral port.
///
/// OrcaRouter validates `http://127.0.0.1:<port>` (and `localhost`/`[::1]`)
/// per request, and a registered loopback callback matches any port, so a
/// fresh port per attempt is correct rather than a conflict.
pub fn bind_orcarouter_callback() -> Result<Vec<TcpListener>> {
    let params = &ORCAROUTER_OAUTH_PARAMS;
    let mut listeners = Vec::new();
    let listener = TcpListener::bind(("127.0.0.1", 0)).with_context(|| {
        format!(
            "{} callback could not bind 127.0.0.1; {}",
            params.display_name, params.callback_conflict_hint
        )
    })?;
    listener
        .set_nonblocking(true)
        .with_context(|| format!("{} callback listener is not pollable", params.display_name))?;
    listeners.push(listener);
    Ok(listeners)
}

/// One interactive OrcaRouter PKCE login.
///
/// Protocol-identical to the ChatGPT flow — the crypto, the loopback listener,
/// the callback handling, the timeout and the terminal gate are the same code
/// paths — but it produces an [`OrcaCredential`] instead of refreshable token
/// material, because what OrcaRouter hands back is a durable API key.
pub fn orcarouter_pkce_login(
    inputs: &OrcaLoginInputs,
    challenge: &mut dyn std::io::Write,
) -> Result<OrcaCredential> {
    let params = &ORCAROUTER_OAUTH_PARAMS;
    let listeners = bind_orcarouter_callback()?;
    let request = start_orcarouter_auth_request(&listeners, inputs)?;
    writeln!(
        challenge,
        "{} sign-in (OAuth 2.0 + PKCE)",
        params.display_name
    )?;
    writeln!(challenge, "  Open:  {}", request.authorize_url)?;
    if inputs.open_browser && crate::browser::open_url(&request.authorize_url).is_err() {
        writeln!(
            challenge,
            "  Browser could not be opened; copy the URL above into a browser."
        )?;
    }
    let code = wait_for_callback(&listeners, params, &request.state)?;
    let client = ReqwestOAuthFormClient;
    let credential =
        exchange_orcarouter_code(&client, &inputs.auth_base, &code.0, &request.pkce.verifier)?;
    if !credential.scope_satisfies_purpose() {
        writeln!(
            challenge,
            "  Note: OrcaRouter granted scope \"{}\" while this client asked for \"{}\"; continuing with the narrower grant.",
            credential.granted_scope(),
            ORCAROUTER_SCOPE
        )?;
    }
    Ok(credential)
}

/// Persist an [`OrcaCredential`] through the host's ordinary, transactional
/// provider-credential path.
///
/// This is the single activation seam for **both** OrcaRouter adapters: the
/// pasted API key and the PKCE exchange both arrive here and are stored
/// identically, under the existing `orcarouter` secret-store slot with
/// `auth_mode = "api_key"` metadata. Nothing downstream can tell which adapter
/// produced the key, and nothing here treats it as refreshable OAuth material.
///
/// Live-config mirroring is the caller's job, exactly as it is for the other
/// owned logins: a shell command reloads config, while the in-session path
/// mutates the running `Config`.
pub fn activate_orcarouter_credential(
    credential: &OrcaCredential,
    route_config: &Config,
) -> Result<crate::config::SavedCredential> {
    let identity = route_config
        .builtin_provider_identity(codewhale_config::ProviderKind::Orcarouter)
        .map_err(anyhow::Error::msg)?;
    // Audit only the adapter, never the key: `api_key` or `pkce`. Both
    // adapters reach this seam and nothing downstream distinguishes them.
    tracing::info!(
        target: "codewhale::oauth",
        source = credential.source().as_str(),
        "OrcaRouter credential activated"
    );
    crate::config::save_api_key_for_identity(&identity, route_config, credential.expose())
}

/// Build the loopback callback URL + authorize URL for one OrcaRouter attempt.
///
/// `redirect_uri` uses the literal `127.0.0.1` the listener bound, so the
/// value the user's browser is sent cannot disagree with the socket that is
/// waiting for it.
pub fn start_orcarouter_auth_request(
    listeners: &[TcpListener],
    inputs: &OrcaLoginInputs,
) -> Result<BrowserAuthRequest> {
    let port = listeners
        .first()
        .context("OrcaRouter OAuth callback has no bound listener")?
        .local_addr()
        .context("OrcaRouter OAuth callback listener has no local address")?
        .port();
    let redirect_uri = format!(
        "http://127.0.0.1:{port}{}",
        ORCAROUTER_OAUTH_PARAMS.callback_path
    );
    let pkce = generate_pkce();
    let state = generate_state();
    let authorize_url = build_orcarouter_authorize_url(inputs, &redirect_uri, &state, &pkce)?;
    Ok(BrowserAuthRequest {
        state,
        nonce: String::new(),
        pkce,
        redirect_uri,
        authorize_url,
    })
}

pub enum OrcaCallback {
    Code(String),
    Declined,
    Refused,
    Stopped,
}

pub fn wait_for_orcarouter_callback(
    listeners: &[TcpListener],
    expected_state: &str,
    deadline: Instant,
    cancelled: &dyn Fn() -> bool,
) -> Result<OrcaCallback> {
    Ok(
        match wait_for_callback_outcome(
            listeners,
            &ORCAROUTER_OAUTH_PARAMS,
            expected_state,
            None,
            deadline,
            cancelled,
        )? {
            None => OrcaCallback::Stopped,
            Some(CallbackOutcome::Success { code, .. }) => OrcaCallback::Code(code),
            Some(CallbackOutcome::Error { error, .. }) if error == "access_denied" => {
                OrcaCallback::Declined
            }
            Some(CallbackOutcome::Error { .. }) => OrcaCallback::Refused,
        },
    )
}

const KEY_SIGN_IN_POLL: Duration = Duration::from_millis(50);
const KEY_SIGN_IN_READ_LIMIT: Duration = Duration::from_secs(2);
const KEY_SIGN_IN_REQUEST_LIMIT: usize = 32 * 1024;
const KEY_SIGN_IN_PASTE_LIMIT: usize = 4096;
const KEY_SIGN_IN_PAGE_DONE: &str = "<!doctype html><html><body><p>You can close this tab and go back to Codewhale.</p></body></html>";

static NEXT_KEY_SIGN_IN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyExchangeFormat {
    Form,
    Json,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyExchangeErrorShape {
    Text,
    Object,
}

pub struct KeySignInSpec {
    pub provider: codewhale_config::ProviderKind,
    pub auth_base: fn() -> String,
    pub authorize_path: &'static str,
    pub authorize_extras: &'static [(&'static str, &'static str)],
    pub exchange_path: &'static str,
    pub exchange_format: KeyExchangeFormat,
    pub error_shape: KeyExchangeErrorShape,
    pub key_fields: &'static [&'static str],
    pub scope: Option<&'static str>,
    pub callback_path: Option<&'static str>,
    pub code_page: bool,
    pub wait: Duration,
    pub key_prefix: Option<&'static str>,
    pub no_browser_var: Option<&'static str>,
}

static KEY_SIGN_INS: &[KeySignInSpec] = &[
    KeySignInSpec {
        provider: codewhale_config::ProviderKind::Orcarouter,
        auth_base: resolve_orcarouter_auth_base,
        authorize_path: ORCAROUTER_AUTHORIZE_PATH,
        authorize_extras: &[
            ("app_name", ORCAROUTER_APP_NAME),
            ("scope", ORCAROUTER_SCOPE),
            ("ref", ORCAROUTER_REF),
        ],
        exchange_path: ORCAROUTER_EXCHANGE_PATH,
        exchange_format: KeyExchangeFormat::Form,
        error_shape: KeyExchangeErrorShape::Text,
        key_fields: &["key", "access_token"],
        scope: Some(ORCAROUTER_SCOPE),
        callback_path: Some(ORCAROUTER_OAUTH_PARAMS.callback_path),
        code_page: false,
        wait: CALLBACK_TIMEOUT,
        key_prefix: Some("sk-orca-"),
        no_browser_var: ORCAROUTER_NO_BROWSER_VAR,
    },
    KeySignInSpec {
        provider: codewhale_config::ProviderKind::Openrouter,
        auth_base: openrouter_auth_base,
        authorize_path: "/auth",
        authorize_extras: &[],
        exchange_path: "/api/v1/auth/keys",
        exchange_format: KeyExchangeFormat::Json,
        error_shape: KeyExchangeErrorShape::Object,
        key_fields: &["key"],
        scope: None,
        callback_path: None,
        code_page: true,
        wait: Duration::from_secs(600),
        key_prefix: None,
        no_browser_var: None,
    },
];

fn openrouter_auth_base() -> String {
    "https://openrouter.ai".to_string()
}

const ORCAROUTER_NO_BROWSER_VAR: Option<&str> = Some(ORCAROUTER_OAUTH_PARAMS.env.no_browser_var);

#[must_use]
pub fn key_sign_in_specs() -> &'static [KeySignInSpec] {
    KEY_SIGN_INS
}

#[must_use]
pub fn key_sign_in_spec(
    provider: codewhale_config::ProviderKind,
) -> Option<&'static KeySignInSpec> {
    KEY_SIGN_INS.iter().find(|spec| spec.provider == provider)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeySignInFailure {
    Declined,
    Refused,
    TimedOut,
    CodeRejected,
    NoKey,
    CannotWait,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeySignInPasteRefusal {
    Empty,
    NotThisSignIn,
    WholeAddressNeeded,
}

pub struct SignedInKey {
    key: String,
    narrower_scope: bool,
}

impl SignedInKey {
    #[must_use]
    pub fn narrower_scope(&self) -> bool {
        self.narrower_scope
    }

    #[must_use]
    pub fn into_key(self) -> String {
        self.key
    }
}

impl std::fmt::Debug for SignedInKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SignedInKey")
            .field("key", &"<redacted>")
            .field("narrower_scope", &self.narrower_scope)
            .finish()
    }
}

#[derive(Debug)]
pub enum KeySignInStep {
    GettingKey,
    Finished(std::result::Result<SignedInKey, KeySignInFailure>),
}

#[derive(Debug)]
pub struct KeySignInUpdate {
    pub attempt: u64,
    pub step: KeySignInStep,
}

enum CallbackReturn {
    Ignored,
    Code(String),
    Declined,
    Refused,
}

#[derive(Clone)]
struct CallbackAddress {
    port: u16,
    path: String,
    path_is_secret: bool,
    state: String,
}

impl CallbackAddress {
    fn new(port: u16, fixed_path: Option<&str>) -> Self {
        Self {
            port,
            path: fixed_path.map_or_else(
                || format!("/callback/{}", random_url_token(16)),
                str::to_string,
            ),
            path_is_secret: fixed_path.is_none(),
            state: generate_state(),
        }
    }

    fn url(&self) -> String {
        format!("http://127.0.0.1:{}{}", self.port, self.path)
    }

    fn read_request(&self, request_line: &str) -> CallbackReturn {
        parse_http_request_target(request_line)
            .ok()
            .filter(|target| target.starts_with('/'))
            .and_then(|target| {
                reqwest::Url::parse(&format!("http://127.0.0.1:{}{target}", self.port)).ok()
            })
            .map_or(CallbackReturn::Ignored, |url| self.read_url(&url))
    }

    fn read_url(&self, url: &reqwest::Url) -> CallbackReturn {
        use codewhale_core::secret_eq::constant_time_eq;

        let is_here = url.scheme() == "http"
            && url.host_str() == Some("127.0.0.1")
            && url.port() == Some(self.port)
            && url.username().is_empty()
            && url.password().is_none()
            && constant_time_eq(url.path().as_bytes(), self.path.as_bytes());
        if !is_here {
            return CallbackReturn::Ignored;
        }
        let (mut code, mut state, mut error) = (None, None, None);
        for (name, value) in url.query_pairs() {
            let slot = match name.as_ref() {
                "code" => &mut code,
                "state" => &mut state,
                "error" => &mut error,
                _ => continue,
            };
            if slot.replace(value.into_owned()).is_some() {
                return CallbackReturn::Ignored;
            }
        }
        let declined = error
            .as_deref()
            .is_none_or(|error: &str| error == "access_denied");
        let Some(state) = state else {
            return if !self.path_is_secret {
                CallbackReturn::Ignored
            } else if declined && code.is_none() {
                CallbackReturn::Declined
            } else {
                CallbackReturn::Refused
            };
        };
        if !constant_time_eq(state.as_bytes(), self.state.as_bytes()) {
            return CallbackReturn::Ignored;
        }
        match (code, error) {
            (Some(code), None) if !code.trim().is_empty() => CallbackReturn::Code(code),
            (_, Some(_)) if declined => CallbackReturn::Declined,
            _ => CallbackReturn::Refused,
        }
    }

    fn code_from_paste(
        &self,
        text: &str,
        takes_code: bool,
    ) -> std::result::Result<String, KeySignInPasteRefusal> {
        let text: String = text
            .chars()
            .filter(|c| !c.is_whitespace() && !c.is_control())
            .collect();
        if text.is_empty() {
            return Err(KeySignInPasteRefusal::Empty);
        }
        if text.len() > KEY_SIGN_IN_PASTE_LIMIT {
            return Err(KeySignInPasteRefusal::NotThisSignIn);
        }
        let is_address = text.contains("://")
            || text.contains('?')
            || text.starts_with("127.0.0.1")
            || text.starts_with("localhost");
        if !is_address {
            return if takes_code {
                Ok(text)
            } else {
                Err(KeySignInPasteRefusal::WholeAddressNeeded)
            };
        }
        let address = if text.contains("://") {
            text
        } else {
            format!("http://{text}")
        };
        match reqwest::Url::parse(&address).map(|url| self.read_url(&url)) {
            Ok(CallbackReturn::Code(code)) => Ok(code),
            _ => Err(KeySignInPasteRefusal::NotThisSignIn),
        }
    }
}

pub struct KeySignInAttempt {
    id: u64,
    spec: &'static KeySignInSpec,
    callback: CallbackAddress,
    browser_link: Option<String>,
    code_link: Option<String>,
    codes: std::sync::mpsc::Sender<String>,
    updates: std::sync::mpsc::Receiver<KeySignInUpdate>,
    answered: bool,
}

impl KeySignInAttempt {
    pub fn start(spec: &'static KeySignInSpec) -> std::result::Result<Self, KeySignInFailure> {
        let listener = TcpListener::bind(("127.0.0.1", 0)).ok();
        Self::start_with(spec, (spec.auth_base)(), spec.wait, listener)
    }

    fn start_with(
        spec: &'static KeySignInSpec,
        auth_base: String,
        wait: Duration,
        listener: Option<TcpListener>,
    ) -> std::result::Result<Self, KeySignInFailure> {
        let bound = listener.and_then(|listener| {
            listener.set_nonblocking(true).ok()?;
            let port = listener.local_addr().ok()?.port();
            Some((listener, port))
        });
        if bound.is_none() && !spec.code_page {
            return Err(KeySignInFailure::CannotWait);
        }
        let callback = CallbackAddress::new(
            bound.as_ref().map_or(0, |(_, port)| *port),
            spec.callback_path,
        );
        let pkce = generate_pkce();
        let link = |callback: Option<&CallbackAddress>| {
            key_sign_in_link(spec, &auth_base, callback, &pkce)
                .map_err(|_| KeySignInFailure::CannotWait)
        };
        let browser_link = bound.as_ref().map(|_| link(Some(&callback))).transpose()?;
        let code_link = spec.code_page.then(|| link(None)).transpose()?;

        let id = NEXT_KEY_SIGN_IN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let (codes, pasted) = std::sync::mpsc::channel();
        let (report, updates) = std::sync::mpsc::channel();
        let worker = KeySignInWorker {
            attempt: id,
            spec,
            auth_base,
            listener: bound.map(|(listener, _)| listener),
            callback: callback.clone(),
            pkce,
            deadline: Instant::now() + wait,
            codes: pasted,
            report,
        };
        std::thread::Builder::new()
            .name("key-sign-in".to_string())
            .spawn(move || worker.run())
            .map_err(|_| KeySignInFailure::CannotWait)?;
        Ok(Self {
            id,
            spec,
            callback,
            browser_link,
            code_link,
            codes,
            updates,
            answered: false,
        })
    }

    #[must_use]
    pub fn id(&self) -> u64 {
        self.id
    }

    #[must_use]
    pub fn takes_code(&self) -> bool {
        self.spec.code_page
    }

    #[must_use]
    pub fn waits_for_browser(&self) -> bool {
        self.browser_link.is_some()
    }

    #[must_use]
    pub fn may_open_browser(&self) -> bool {
        self.spec
            .no_browser_var
            .is_none_or(|var| std::env::var_os(var).is_none())
    }

    #[must_use]
    pub fn link(&self, paste: bool) -> &str {
        let (first, second) = if paste {
            (&self.code_link, &self.browser_link)
        } else {
            (&self.browser_link, &self.code_link)
        };
        first.as_deref().or(second.as_deref()).unwrap_or_default()
    }

    pub fn paste(&mut self, text: &str) -> std::result::Result<(), KeySignInPasteRefusal> {
        if self.answered {
            return Ok(());
        }
        let code = self.callback.code_from_paste(text, self.spec.code_page)?;
        self.answered = true;
        if self.codes.send(code).is_err() {
            tracing::debug!(target: "codewhale::oauth", "key sign-in already ended");
        }
        Ok(())
    }

    #[must_use]
    pub fn next_step(&self) -> Option<KeySignInStep> {
        match self.updates.try_recv() {
            Ok(update) if update.attempt == self.id => Some(update.step),
            Ok(_) | Err(std::sync::mpsc::TryRecvError::Empty) => None,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                Some(KeySignInStep::Finished(Err(KeySignInFailure::NoKey)))
            }
        }
    }
}

struct KeySignInWorker {
    attempt: u64,
    spec: &'static KeySignInSpec,
    auth_base: String,
    listener: Option<TcpListener>,
    callback: CallbackAddress,
    pkce: PkceChallenge,
    deadline: Instant,
    codes: std::sync::mpsc::Receiver<String>,
    report: std::sync::mpsc::Sender<KeySignInUpdate>,
}

impl KeySignInWorker {
    fn run(self) {
        let result = match self.wait_for_code() {
            None => return,
            Some(Err(failure)) => Err(failure),
            Some(Ok(code)) => {
                if !self.tell(KeySignInStep::GettingKey) {
                    return;
                }
                exchange_key_sign_in_code(self.spec, &self.auth_base, &code, &self.pkce.verifier)
            }
        };
        if !self.tell(KeySignInStep::Finished(result)) {
            tracing::debug!(target: "codewhale::oauth", "key sign-in ended after it was left");
        }
    }

    fn tell(&self, step: KeySignInStep) -> bool {
        self.report
            .send(KeySignInUpdate {
                attempt: self.attempt,
                step,
            })
            .is_ok()
    }

    fn wait_for_code(&self) -> Option<std::result::Result<String, KeySignInFailure>> {
        use std::sync::mpsc::RecvTimeoutError;

        loop {
            if Instant::now() >= self.deadline {
                return Some(Err(KeySignInFailure::TimedOut));
            }
            match self.codes.recv_timeout(KEY_SIGN_IN_POLL) {
                Ok(code) => return Some(Ok(code)),
                Err(RecvTimeoutError::Disconnected) => return None,
                Err(RecvTimeoutError::Timeout) => {}
            }
            let Some(Ok((stream, _))) = self.listener.as_ref().map(TcpListener::accept) else {
                continue;
            };
            match answer_key_sign_in_callback(stream, &self.callback) {
                CallbackReturn::Ignored => {}
                CallbackReturn::Code(code) => return Some(Ok(code)),
                CallbackReturn::Declined => return Some(Err(KeySignInFailure::Declined)),
                CallbackReturn::Refused => return Some(Err(KeySignInFailure::Refused)),
            }
        }
    }
}

fn key_sign_in_url(auth_base: &str, path: &str) -> Result<reqwest::Url> {
    oauth_endpoint_url(&format!(
        "{}/{}",
        auth_base.trim_end_matches('/'),
        path.trim_start_matches('/')
    ))
}

fn key_sign_in_link(
    spec: &KeySignInSpec,
    auth_base: &str,
    callback: Option<&CallbackAddress>,
    pkce: &PkceChallenge,
) -> Result<String> {
    let mut url = key_sign_in_url(auth_base, spec.authorize_path)?;
    {
        let mut query = url.query_pairs_mut();
        if let Some(callback) = callback {
            query.append_pair("callback_url", &callback.url());
        }
        query
            .append_pair("code_challenge", &pkce.challenge)
            .append_pair("code_challenge_method", "S256");
        if let Some(callback) = callback {
            query.append_pair("state", &callback.state);
        }
        query.extend_pairs(spec.authorize_extras);
    }
    Ok(url.to_string())
}

fn answer_key_sign_in_callback(
    mut stream: TcpStream,
    callback: &CallbackAddress,
) -> CallbackReturn {
    let returned = read_key_sign_in_request(&mut stream)
        .map_or(CallbackReturn::Ignored, |line| callback.read_request(&line));
    let (status, page) = match &returned {
        CallbackReturn::Ignored => ("404 Not Found", CALLBACK_HTML_ERR),
        CallbackReturn::Refused => ("400 Bad Request", CALLBACK_HTML_ERR),
        CallbackReturn::Code(_) | CallbackReturn::Declined => ("200 OK", KEY_SIGN_IN_PAGE_DONE),
    };
    let sent = stream
        .set_write_timeout(Some(KEY_SIGN_IN_READ_LIMIT))
        .and_then(|()| {
            write!(
                stream,
                "HTTP/1.1 {status}\r\ncontent-type: text/html; charset=utf-8\r\ncontent-length: {}\r\ncache-control: no-store\r\nreferrer-policy: no-referrer\r\nconnection: close\r\n\r\n{page}",
                page.len()
            )
        });
    if sent.is_err() {
        tracing::debug!(target: "codewhale::oauth", "the browser left before the last page");
    }
    returned
}

fn read_key_sign_in_request(stream: &mut TcpStream) -> Option<String> {
    let deadline = Instant::now() + KEY_SIGN_IN_READ_LIMIT;
    stream.set_nonblocking(false).ok()?;
    let mut request = Vec::new();
    let mut chunk = [0u8; 4096];
    while request.len() < KEY_SIGN_IN_REQUEST_LIMIT {
        let remaining = deadline
            .checked_duration_since(Instant::now())
            .filter(|remaining| !remaining.is_zero())?;
        stream.set_read_timeout(Some(remaining)).ok()?;
        let read = stream.read(&mut chunk).ok()?;
        if read == 0 {
            return None;
        }
        request.extend_from_slice(&chunk[..read]);
        if request.windows(4).any(|window| window == b"\r\n\r\n") {
            return String::from_utf8_lossy(&request)
                .lines()
                .next()
                .map(str::to_string);
        }
    }
    None
}

fn exchange_key_sign_in_code(
    spec: &KeySignInSpec,
    auth_base: &str,
    code: &str,
    verifier: &str,
) -> std::result::Result<SignedInKey, KeySignInFailure> {
    let url =
        key_sign_in_url(auth_base, spec.exchange_path).map_err(|_| KeySignInFailure::NoKey)?;
    let fields = [
        ("code", code),
        ("code_verifier", verifier),
        ("code_challenge_method", "S256"),
    ];
    let reply = match spec.exchange_format {
        KeyExchangeFormat::Form => ReqwestOAuthFormClient.post_form(url.as_str(), &fields),
        KeyExchangeFormat::Json => post_key_sign_in_json(url, &fields),
    };
    let (status, body) = reply.map_err(|_| KeySignInFailure::NoKey)?;
    read_key_sign_in_reply(spec, status, &body)
}

fn post_key_sign_in_json(url: reqwest::Url, fields: &[(&str, &str)]) -> Result<(u16, String)> {
    #[cfg(any(test, feature = "test-support"))]
    crate::external_credentials::record_oauth_network();
    let client = oauth_http_client(&url, "key sign-in")?;
    let fields: BTreeMap<&str, &str> = fields.iter().copied().collect();
    let response = client
        .post(url)
        .json(&fields)
        .send()
        .context("key sign-in request failed")?;
    let status = response.status().as_u16();
    let mut body = Vec::new();
    response
        .take(OAUTH_RESPONSE_BODY_LIMIT)
        .read_to_end(&mut body)
        .context("reading the key sign-in reply")?;
    Ok((status, String::from_utf8(body).unwrap_or_default()))
}

fn read_key_sign_in_reply(
    spec: &KeySignInSpec,
    status: u16,
    body: &str,
) -> std::result::Result<SignedInKey, KeySignInFailure> {
    let reply: Value = serde_json::from_str(body).unwrap_or(Value::Null);
    let error = reply.get("error").filter(|error| !error.is_null());
    if !(200..300).contains(&status) || error.is_some() {
        let named = match spec.error_shape {
            KeyExchangeErrorShape::Object => error
                .and_then(|error| error.get("code"))
                .and_then(Value::as_u64),
            KeyExchangeErrorShape::Text => {
                error.and_then(Value::as_str).and_then(|name| match name {
                    "server_error" | "temporarily_unavailable" => Some(503),
                    "invalid_grant" | "invalid_request" | "access_denied" => Some(400),
                    _ => None,
                })
            }
        };
        return Err(match named.unwrap_or_else(|| u64::from(status)) {
            400 | 401 | 403 | 404 | 410 | 422 => KeySignInFailure::CodeRejected,
            _ => KeySignInFailure::NoKey,
        });
    }
    let key = spec
        .key_fields
        .iter()
        .find_map(|field| reply.get(*field).and_then(Value::as_str))
        .map(str::trim)
        .filter(|key| !key.is_empty() && codewhale_secrets::normalize_api_key(key) == *key)
        .ok_or(KeySignInFailure::NoKey)?;
    let granted = reply
        .get("scope")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|scope| !scope.is_empty());
    Ok(SignedInKey {
        key: key.to_string(),
        narrower_scope: matches!((spec.scope, granted), (Some(asked), Some(got)) if asked != got),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::oauth::test_support::MockFormClient;

    // === OrcaRouter: API-key + PKCE adapters over one credential seam =======

    fn orca_inputs(auth_base: &str) -> OrcaLoginInputs {
        OrcaLoginInputs {
            auth_base: auth_base.to_string(),
            api_base: "https://api.orcarouter.ai/v1".to_string(),
            app_name: ORCAROUTER_APP_NAME.to_string(),
            open_browser: false,
        }
    }

    const ORCA_FAKE_KEY: &str = "sk-orca-test-key-not-a-real-credential";

    #[test]
    fn orcarouter_api_key_adapter_shapes_and_rejects() {
        let from_key = OrcaCredential::from_api_key(&format!("  {ORCA_FAKE_KEY}  ")).unwrap();
        assert_eq!(
            from_key.expose(),
            ORCA_FAKE_KEY,
            "outer whitespace is trimmed"
        );
        assert_eq!(from_key.source(), OrcaCredentialSource::ApiKey);
        assert_eq!(from_key.granted_scope(), ORCAROUTER_SCOPE);
        assert!(from_key.scope_satisfies_purpose());

        for bad in ["", "   ", "sk-openai-not-orca", "orca-key"] {
            let err = match OrcaCredential::from_api_key(bad) {
                Ok(_) => panic!("non-OrcaRouter key must be refused: {bad:?}"),
                Err(err) => err.to_string(),
            };
            assert!(!err.contains(bad) || bad.trim().is_empty(), "{err}");
        }
    }

    /// Both adapters must produce the same credential type, and nothing about
    /// the adapter may be observable downstream beyond the presentation label.
    #[test]
    fn orcarouter_adapters_produce_the_same_credential_result() {
        let api_key = OrcaCredential::from_api_key(ORCA_FAKE_KEY).unwrap();
        let exchanged = exchange_orcarouter_code(
            &MockFormClient::new(vec![(
                200,
                serde_json::json!({"key": ORCA_FAKE_KEY, "user_id": "u-1", "scope": "api"})
                    .to_string(),
            )]),
            ORCAROUTER_AUTH_BASE,
            "auth-code",
            "verifier-value",
        )
        .unwrap();
        assert_eq!(api_key.expose(), exchanged.expose());
        assert_eq!(api_key.granted_scope(), exchanged.granted_scope());
        assert!(api_key.scope_satisfies_purpose() && exchanged.scope_satisfies_purpose());
        assert_ne!(
            api_key.source(),
            exchanged.source(),
            "the source is presentation only and never changes the key"
        );
        assert_eq!(exchanged.source(), OrcaCredentialSource::Pkce);
        assert_eq!(api_key.source().as_str(), "api_key");
        assert_eq!(exchanged.source().as_str(), "pkce");
    }

    #[test]
    fn orcarouter_authorize_url_is_the_documented_contract() {
        let inputs = orca_inputs("https://www.orcarouter.ai");
        let pkce = PkceChallenge {
            verifier: "verifier".into(),
            challenge: "challenge-abc".into(),
        };
        let url = build_orcarouter_authorize_url(
            &inputs,
            "http://127.0.0.1:41234/callback",
            "state-1",
            &pkce,
        )
        .unwrap();
        assert!(
            url.starts_with("https://www.orcarouter.ai/auth?"),
            "authorize path is fixed at /auth: {url}"
        );
        let parsed = reqwest::Url::parse(&url).unwrap();
        let form: std::collections::BTreeMap<_, _> = parsed.query_pairs().collect();
        assert_eq!(form["callback_url"], "http://127.0.0.1:41234/callback");
        assert_eq!(form["code_challenge"], "challenge-abc");
        assert_eq!(form["code_challenge_method"], "S256");
        assert_eq!(form["state"], "state-1");
        assert_eq!(form["app_name"], ORCAROUTER_APP_NAME);
        assert_eq!(form["scope"], ORCAROUTER_SCOPE);
        assert_eq!(form["ref"], ORCAROUTER_REF);
        assert_eq!(form.get("app_id").map(|value| &**value), ORCAROUTER_APP_ID);
        assert!(!form.contains_key("client_id"), "no client id in the URL");
        assert!(
            !form.contains_key("client_secret"),
            "PKCE never carries a client secret"
        );
        assert!(!form.contains_key("response_type"));
        assert!(
            !url.contains(&pkce.verifier),
            "the verifier must never reach the browser"
        );
    }

    #[test]
    fn orcarouter_exchange_uses_the_auth_origin_path_and_body() {
        let client = MockFormClient::new(vec![(
            200,
            serde_json::json!({"key": ORCA_FAKE_KEY, "user_id": "u", "scope": "api"}).to_string(),
        )]);
        exchange_orcarouter_code(&client, ORCAROUTER_AUTH_BASE, "code-1", "verifier-1").unwrap();
        let posts = client.posts.lock().unwrap();
        assert_eq!(posts.len(), 1);
        assert_eq!(
            posts[0].0, "https://www.orcarouter.ai/api/v1/auth/keys",
            "the exchange is on the auth origin at /api/v1/auth/keys"
        );
        assert!(
            !posts[0].0.contains("api.orcarouter.ai"),
            "the exchange must never target the inference origin"
        );
        let form: std::collections::BTreeMap<_, _> = posts[0].1.iter().cloned().collect();
        assert_eq!(form["code"], "code-1");
        assert_eq!(form["code_verifier"], "verifier-1");
        assert_eq!(form["code_challenge_method"], "S256");
        assert!(
            !form.contains_key("client_secret"),
            "no client secret is ever sent"
        );
    }

    #[test]
    fn orcarouter_exchange_error_does_not_echo_the_response_body() {
        let client = MockFormClient::new(vec![(
            403,
            serde_json::json!({
                "error": "invalid_grant",
                "error_description": "secret-must-not-leak"
            })
            .to_string(),
        )]);
        let err = match exchange_orcarouter_code(&client, ORCAROUTER_AUTH_BASE, "used", "verifier")
        {
            Ok(_) => panic!("a rejected code must fail"),
            Err(err) => err.to_string(),
        };
        assert!(err.contains("invalid_grant"), "{err}");
        assert!(err.contains("codewhale auth orcarouter"), "{err}");
        assert!(!err.contains("secret-must-not-leak"), "{err}");
        assert!(!err.contains(ORCA_FAKE_KEY), "{err}");
    }

    #[test]
    fn orcarouter_exchange_error_field_never_discloses_untrusted_text() {
        let code = "authorization-code-sentinel";
        let verifier = "verifier-sentinel";
        for server_error in [
            ORCA_FAKE_KEY.to_string(),
            format!("invalid_grant\r\n{code} {verifier}\u{1b}[2J"),
        ] {
            let client = MockFormClient::new(vec![(
                403,
                serde_json::json!({"error": server_error, "key": ORCA_FAKE_KEY}).to_string(),
            )]);
            let error = exchange_orcarouter_code(&client, ORCAROUTER_AUTH_BASE, code, verifier)
                .err()
                .expect("a rejected exchange must fail")
                .to_string();
            assert!(!error.contains(ORCA_FAKE_KEY));
            assert!(!error.contains(code));
            assert!(!error.contains(verifier));
            assert!(!error.chars().any(char::is_control));
            assert!(error.contains("HTTP 403"));
            assert!(error.contains("exchange_failed"));
            assert_eq!(client.posts.lock().unwrap().len(), 1);
        }
    }

    /// 400 is the method-mismatch / downgrade defence; it is terminal for the
    /// attempt, never retried, and never prints the code or verifier.
    #[test]
    fn orcarouter_exchange_400_is_terminal_and_leaks_nothing() {
        let client = MockFormClient::new(vec![(
            400,
            serde_json::json!({"error": "invalid_request", "error_description": "downgrade"})
                .to_string(),
        )]);
        let err = match exchange_orcarouter_code(&client, ORCAROUTER_AUTH_BASE, "c", "v") {
            Ok(_) => panic!("400 must fail"),
            Err(err) => err.to_string(),
        };
        assert!(err.contains("invalid_request"), "{err}");
        assert!(!err.contains("downgrade"), "{err}");
        assert_eq!(client.posts.lock().unwrap().len(), 1, "no retry");
    }

    /// A granted scope other than the requested one is surfaced, not assumed.
    #[test]
    fn orcarouter_exchange_records_the_granted_scope_not_the_requested_one() {
        let narrowed = exchange_orcarouter_code(
            &MockFormClient::new(vec![(
                200,
                serde_json::json!({"key": ORCA_FAKE_KEY, "scope": "read"}).to_string(),
            )]),
            ORCAROUTER_AUTH_BASE,
            "c",
            "v",
        )
        .unwrap();
        assert_eq!(narrowed.granted_scope(), "read");
        assert!(
            !narrowed.scope_satisfies_purpose(),
            "a downgraded grant must not be treated as satisfying the purpose"
        );

        let silent = exchange_orcarouter_code(
            &MockFormClient::new(vec![(
                200,
                serde_json::json!({"key": ORCA_FAKE_KEY}).to_string(),
            )]),
            ORCAROUTER_AUTH_BASE,
            "c",
            "v",
        )
        .unwrap();
        assert_eq!(silent.granted_scope(), ORCAROUTER_SCOPE);
    }

    #[test]
    fn orcarouter_exchange_rejects_non_orca_and_empty_keys() {
        for body in [
            serde_json::json!({"key": "sk-not-orca", "scope": "api"}),
            serde_json::json!({"key": "   ", "scope": "api"}),
            serde_json::json!({"user_id": "u", "scope": "api"}),
        ] {
            assert!(
                exchange_orcarouter_code(
                    &MockFormClient::new(vec![(200, body.to_string())]),
                    ORCAROUTER_AUTH_BASE,
                    "c",
                    "v",
                )
                .is_err(),
                "a key this client cannot use must be refused"
            );
        }
    }

    /// Flow A state handling: the callback state is compared before the code is
    /// accepted, a denial is terminal, and a reused code is not retried.
    #[test]
    fn orcarouter_callback_state_mismatch_and_denial_are_terminal() {
        let params = &ORCAROUTER_OAUTH_PARAMS;

        let success = parse_callback_query(params, "code=code-1&state=state-1").unwrap();
        assert_eq!(
            accept_callback_with_client("state-1", success).unwrap().0,
            "code-1"
        );

        let mismatched = parse_callback_query(params, "code=code-1&state=other").unwrap();
        let err = accept_callback_with_client("state-1", mismatched)
            .expect_err("state mismatch must be refused")
            .to_string();
        assert!(err.contains("state did not match"), "{err}");

        let denied = parse_callback_query(
            params,
            "error=access_denied&error_description=nope&state=state-1",
        )
        .unwrap();
        let err = accept_callback_with_client("state-1", denied)
            .expect_err("a denial must be terminal")
            .to_string();
        assert!(err.contains("access_denied"), "{err}");
        assert!(
            !err.contains("nope"),
            "the description is not echoed: {err}"
        );

        let duplicated = parse_callback_query(params, "code=a&code=b&state=s");
        assert!(duplicated.is_err(), "a duplicate code is refused");
    }

    #[test]
    fn orcarouter_pkce_pair_is_s256_and_ephemeral() {
        let pkce = generate_pkce();
        assert!(pkce.verifier.len() >= 43);
        assert_eq!(
            pkce.challenge,
            URL_SAFE_NO_PAD.encode(Sha256::digest(pkce.verifier.as_bytes()))
        );
        assert!(!pkce.challenge.contains('='), "challenge is unpadded");
        assert_ne!(generate_state(), generate_state());
    }

    /// Both origins are explicit and independently overridable; a remote plain
    /// HTTP auth origin is refused because PKCE must not run in the clear.
    #[test]
    fn orcarouter_origins_are_separate_and_enforce_https() {
        assert_eq!(ORCAROUTER_AUTH_BASE, "https://www.orcarouter.ai");
        assert_eq!(ORCAROUTER_API_BASE, "https://api.orcarouter.ai/v1");
        assert!(
            !ORCAROUTER_API_BASE.contains("www.orcarouter.ai"),
            "the inference origin is not derived from the auth origin"
        );
        assert_eq!(
            orcarouter_exchange_url("https://www.orcarouter.ai/"),
            "https://www.orcarouter.ai/api/v1/auth/keys"
        );
        let exchange = orcarouter_exchange_url(ORCAROUTER_AUTH_BASE);
        assert_eq!(exchange, "https://www.orcarouter.ai/api/v1/auth/keys");
        assert!(
            !exchange.starts_with("https://api.orcarouter.ai"),
            "the exchange runs on the auth origin, not the inference origin"
        );
        let inputs = orca_inputs("http://evil.example");
        let pkce = PkceChallenge {
            verifier: "v".into(),
            challenge: "c".into(),
        };
        assert!(
            build_orcarouter_authorize_url(&inputs, "http://127.0.0.1:1/callback", "s", &pkce)
                .is_err(),
            "a remote plain-HTTP auth origin must be refused"
        );
    }

    /// OrcaRouter has no owned OAuth generation: PKCE hands back a durable API
    /// key, not refreshable token material. It therefore never appears in
    /// `OAuthProvider` and is driven by its own [`orcarouter_pkce_login`] path.
    #[test]
    fn orcarouter_is_not_an_owned_generation_provider() {
        for provider in [OAuthProvider::Xai, OAuthProvider::Chatgpt] {
            assert!(provider.is_valid_generation(&provider.new_generation()));
        }
        assert_eq!(ORCAROUTER_EXCHANGE_PATH, "/api/v1/auth/keys");
        assert!(
            !ORCAROUTER_EXCHANGE_PATH.starts_with("/v1/auth/keys"),
            "the exchange path is not the relay model route"
        );
    }

    /// The loopback listener binds an ephemeral port on 127.0.0.1 and the
    /// authorize URL's callback matches that exact port.
    #[test]
    fn orcarouter_loopback_request_matches_the_bound_port() {
        let listeners = bind_orcarouter_callback().unwrap();
        let inputs = orca_inputs(ORCAROUTER_AUTH_BASE);
        let request = start_orcarouter_auth_request(&listeners, &inputs).unwrap();
        assert!(request.redirect_uri.starts_with("http://127.0.0.1:"));
        assert!(request.redirect_uri.ends_with("/callback"));
        let port = listeners[0].local_addr().unwrap().port();
        assert!(request.redirect_uri.contains(&port.to_string()));
        assert!(request.authorize_url.contains(&request.state));
        assert!(request.authorize_url.contains(&request.pkce.challenge));
        assert!(!request.authorize_url.contains(&request.pkce.verifier));
        assert!(
            !format!("{request:?}").contains(&request.pkce.verifier),
            "Debug output must not print the verifier"
        );
    }

    #[test]
    fn orcarouter_credential_debug_never_prints_the_key() {
        let credential = OrcaCredential::from_api_key(ORCA_FAKE_KEY).unwrap();
        // OrcaCredential is deliberately Debug-free; prove the key does not
        // leak through the presentation label or the scope accessors.
        assert!(!credential.source().as_str().contains(ORCA_FAKE_KEY));
        assert!(!credential.granted_scope().contains(ORCA_FAKE_KEY));
        assert_eq!(credential.source().as_str(), "api_key");
    }

    /// One local fake auth server that plays both the browser and the
    /// exchange endpoint over real sockets. It answers `GET {auth}/auth` with a
    /// 302 to the `callback_url` the client sent — carrying the client's own
    /// `state`, which is the only way the callback is accepted — and answers
    /// `POST {auth}/api/v1/auth/keys` with the minted key. The PKCE verifier
    /// never reaches this server: only the S256 challenge does.
    struct FakeOrcaAuthServer {
        port: u16,
        requests: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    }

    impl FakeOrcaAuthServer {
        fn start() -> Self {
            let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
            listener.set_nonblocking(true).unwrap();
            let port = listener.local_addr().unwrap().port();
            let requests = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
            let seen = requests.clone();
            std::thread::spawn(move || {
                let deadline = std::time::Instant::now() + Duration::from_secs(25);
                while std::time::Instant::now() < deadline {
                    match listener.accept() {
                        Ok((mut stream, _)) => {
                            let head = read_fixture_request(&mut stream);
                            seen.lock().unwrap().push(head.clone());
                            let request_line = head.lines().next().unwrap_or_default();
                            let mut parts = request_line.split_whitespace();
                            let method = parts.next().unwrap_or("");
                            let target = parts.next().unwrap_or("");
                            let url = reqwest::Url::parse("http://127.0.0.1")
                                .and_then(|base| base.join(target))
                                .ok();
                            let query = |name: &str| -> Option<String> {
                                url.as_ref().and_then(|url| {
                                    url.query_pairs()
                                        .find(|(key, _)| key == name)
                                        .map(|(_, value)| value.into_owned())
                                })
                            };
                            let reply = if method == "GET" {
                                match (query("callback_url"), query("state")) {
                                    (Some(callback), Some(state)) => format!(
                                        "HTTP/1.1 302 Found\r\nLocation: {callback}?code=local-flows-code&state={state}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                                    ),
                                    _ => "HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                                        .to_string(),
                                }
                            } else if method == "POST"
                                && url
                                    .as_ref()
                                    .is_some_and(|url| url.path() == ORCAROUTER_EXCHANGE_PATH)
                            {
                                let body = serde_json::json!({
                                    "key": ORCA_FAKE_KEY,
                                    "user_id": "u",
                                    "scope": "api"
                                })
                                .to_string();
                                format!(
                                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                                    body.len()
                                )
                            } else {
                                "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                                    .to_string()
                            };
                            let _ = stream.write_all(reply.as_bytes());
                        }
                        Err(ref error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            std::thread::sleep(Duration::from_millis(10));
                        }
                        Err(_) => break,
                    }
                }
            });
            Self { port, requests }
        }

        fn port(&self) -> u16 {
            self.port
        }

        fn urls(&self) -> String {
            self.requests
                .lock()
                .unwrap()
                .iter()
                .filter_map(|head| head.lines().next().map(str::to_string))
                .collect::<Vec<_>>()
                .join("\n")
        }
    }

    /// Read one whole request for the fake auth server: the head, then the
    /// `Content-Length` bytes of body. The fixture's listener is non-blocking
    /// and Windows and BSD sockets hand that mode to the accepted stream, so a
    /// single `read` can return `WouldBlock` before the client has written a
    /// byte. Answering that empty read puts a response on the wire ahead of
    /// the request, which the client reports as "received unexpected message
    /// from connection"; closing with the body still unread resets the
    /// connection under the reply.
    fn read_fixture_request(stream: &mut TcpStream) -> String {
        let _ = stream.set_nonblocking(false);
        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
        let mut raw = Vec::new();
        let mut chunk = [0u8; 4096];
        while raw.len() < 64 * 1024 {
            if let Some(head_end) = raw.windows(4).position(|window| window == b"\r\n\r\n") {
                let head = String::from_utf8_lossy(&raw[..head_end]);
                let body_len = header_value(&head, "content-length")
                    .and_then(|value| value.parse::<usize>().ok())
                    .unwrap_or(0);
                if raw.len() >= head_end + 4 + body_len {
                    break;
                }
            }
            match stream.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(read) => raw.extend_from_slice(&chunk[..read]),
            }
        }
        String::from_utf8_lossy(&raw).to_string()
    }

    /// The full connect adapter over a local fake auth server: the adapter
    /// binds its own loopback callback, the fake server redirects the code to
    /// exactly that callback with the adapter's own state, and the exchange
    /// POST returns the key. Nothing here fakes the flow for the adapter — it
    /// runs `orcarouter_pkce_login` end to end over real sockets.
    /// Captures the `Open: <url>` line the login prints, so the test can play
    /// the browser leg. The PKCE verifier is never part of that line.
    struct AuthorizeUrlCapture {
        seen: String,
        sent: std::sync::mpsc::Sender<String>,
        done: bool,
    }

    impl std::io::Write for AuthorizeUrlCapture {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.seen.push_str(&String::from_utf8_lossy(buf));
            if !self.done
                && let Some(start) = self.seen.find("http")
            {
                let url: String = self.seen[start..]
                    .chars()
                    .take_while(|c| !c.is_whitespace())
                    .collect();
                if url.contains("/auth?") {
                    self.done = true;
                    let _ = self.sent.send(url);
                }
            }
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// One raw HTTP/1.1 GET over a fresh socket. The fake server speaks plain
    /// loopback HTTP, so the browser leg needs no client library.
    fn raw_get(url: &str) -> String {
        let parsed = reqwest::Url::parse(url).expect("callback url");
        let host = parsed.host_str().expect("host").to_string();
        let port = parsed.port_or_known_default().expect("port");
        let target = match parsed.query() {
            Some(query) => format!("{}?{query}", parsed.path()),
            None => parsed.path().to_string(),
        };
        let mut stream = TcpStream::connect((host.as_str(), port)).expect("connect");
        write!(
            stream,
            "GET {target} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n"
        )
        .expect("write request");
        let mut response = String::new();
        stream.read_to_string(&mut response).expect("read response");
        response
    }

    fn header_value(response: &str, name: &str) -> Option<String> {
        response.lines().find_map(|line| {
            let (key, value) = line.split_once(':')?;
            key.trim()
                .eq_ignore_ascii_case(name)
                .then(|| value.trim().to_string())
        })
    }

    /// The fake auth server must answer the request, not the accept: a client
    /// that connects, pauses, and then sends its head and body in separate
    /// segments still gets the exchange reply, and the server saw the body.
    #[test]
    fn fake_orca_auth_server_waits_for_a_late_fragmented_request() {
        let auth = FakeOrcaAuthServer::start();
        let mut stream = TcpStream::connect(("127.0.0.1", auth.port())).expect("connect");
        // Longer than the fixture's accept poll, so it accepts an empty socket.
        std::thread::sleep(Duration::from_millis(100));
        let body = r#"{"code":"late-fragment"}"#;
        write!(
            stream,
            "POST {ORCAROUTER_EXCHANGE_PATH} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        )
        .expect("write head");
        std::thread::sleep(Duration::from_millis(100));
        stream.write_all(body.as_bytes()).expect("write body");
        let mut response = String::new();
        stream.read_to_string(&mut response).expect("read response");
        assert!(response.starts_with("HTTP/1.1 200 OK"), "{response}");
        let recorded = auth.requests.lock().unwrap().join("\n");
        assert!(recorded.contains("late-fragment"), "{recorded}");
    }

    #[test]
    fn orcarouter_connect_adapter_runs_authorize_callback_exchange_end_to_end() {
        let auth = FakeOrcaAuthServer::start();
        let auth_base = format!("http://127.0.0.1:{}", auth.port());
        let inputs = OrcaLoginInputs {
            auth_base: auth_base.clone(),
            api_base: ORCAROUTER_API_BASE.to_string(),
            app_name: ORCAROUTER_APP_NAME.to_string(),
            open_browser: false,
        };
        let (url_tx, url_rx) = std::sync::mpsc::channel();
        let login = std::thread::spawn(move || {
            let mut capture = AuthorizeUrlCapture {
                seen: String::new(),
                sent: url_tx,
                done: false,
            };
            orcarouter_pkce_login(&inputs, &mut capture)
        });

        let authorize_url = url_rx
            .recv_timeout(Duration::from_secs(20))
            .expect("the adapter prints the authorize URL before it waits for the callback");
        assert!(
            authorize_url.starts_with(&format!("{auth_base}/auth?")),
            "{authorize_url}"
        );

        // Browser leg 1: the authorize endpoint redirects to the adapter's own
        // loopback callback, carrying the code and the adapter's own state.
        let redirect = raw_get(&authorize_url);
        let callback = header_value(&redirect, "location")
            .expect("the authorize endpoint returns a loopback redirect");
        assert!(callback.starts_with("http://127.0.0.1:"), "{callback}");

        // Browser leg 2: the loopback callback receives it; the login thread
        // then POSTs the code and the S256 verifier to the exchange endpoint.
        let _ = raw_get(&callback);

        let credential = login.join().expect("login worker").expect("login");
        assert_eq!(credential.expose(), ORCA_FAKE_KEY);
        assert_eq!(credential.source(), OrcaCredentialSource::Pkce);
        assert!(credential.scope_satisfies_purpose());

        // The auth server saw the authorize GET and the exchange POST, both on
        // the auth origin, and never the verifier or the minted key.
        let seen = auth.urls();
        let expected_post = format!("POST {ORCAROUTER_EXCHANGE_PATH}");
        assert!(seen.contains("GET /auth?"), "{seen}");
        assert!(seen.contains(&expected_post), "{seen}");
        assert!(!seen.contains("code_verifier"), "{seen}");
        assert!(!seen.contains(ORCA_FAKE_KEY), "{seen}");
    }

    struct FakeKeyServer {
        base: String,
        requests: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    }

    impl FakeKeyServer {
        fn start(status: u16, body: &str) -> Self {
            let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
            let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
            let requests = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
            let seen = requests.clone();
            let body = body.to_string();
            std::thread::spawn(move || {
                for stream in listener.incoming() {
                    let Ok(mut stream) = stream else { return };
                    let request = read_fixture_request(&mut stream);
                    seen.lock().unwrap().push(request);
                    let _ = write!(
                        stream,
                        "HTTP/1.1 {status} Reply\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                        body.len()
                    );
                }
            });
            Self { base, requests }
        }

        fn requests(&self) -> Vec<String> {
            self.requests.lock().unwrap().clone()
        }
    }

    fn orca_spec() -> &'static KeySignInSpec {
        key_sign_in_spec(codewhale_config::ProviderKind::Orcarouter).expect("OrcaRouter signs in")
    }

    fn openrouter_spec() -> &'static KeySignInSpec {
        key_sign_in_spec(codewhale_config::ProviderKind::Openrouter).expect("OpenRouter signs in")
    }

    fn attempt_on(spec: &'static KeySignInSpec, base: &str) -> KeySignInAttempt {
        KeySignInAttempt::start_with(
            spec,
            base.to_string(),
            Duration::from_secs(20),
            TcpListener::bind(("127.0.0.1", 0)).ok(),
        )
        .expect("a local attempt starts")
    }

    fn result_of(attempt: &KeySignInAttempt) -> std::result::Result<SignedInKey, KeySignInFailure> {
        loop {
            let update = attempt
                .updates
                .recv_timeout(Duration::from_secs(20))
                .expect("the attempt ends");
            assert_eq!(update.attempt, attempt.id());
            if let KeySignInStep::Finished(result) = update.step {
                return result;
            }
        }
    }

    fn returned(attempt: &KeySignInAttempt, query: &str) -> String {
        format!("{}?{query}", attempt.callback.url())
    }

    fn approved(attempt: &KeySignInAttempt, code: &str) -> String {
        returned(
            attempt,
            &format!("code={code}&state={}", attempt.callback.state),
        )
    }

    fn orca_reply() -> String {
        serde_json::json!({"key": ORCA_FAKE_KEY, "user_id": "u-1", "scope": "api"}).to_string()
    }

    #[test]
    fn the_shared_orcarouter_link_matches_the_one_the_shell_prints() {
        let callback = CallbackAddress::new(41234, orca_spec().callback_path);
        let pkce = generate_pkce();
        assert_eq!(
            key_sign_in_link(orca_spec(), ORCAROUTER_AUTH_BASE, Some(&callback), &pkce).unwrap(),
            build_orcarouter_authorize_url(
                &orca_inputs(ORCAROUTER_AUTH_BASE),
                &callback.url(),
                &callback.state,
                &pkce,
            )
            .unwrap()
        );
        assert_eq!(
            key_sign_in_url(ORCAROUTER_AUTH_BASE, orca_spec().exchange_path)
                .unwrap()
                .as_str(),
            orcarouter_exchange_url(ORCAROUTER_AUTH_BASE)
        );
        assert_eq!(orca_spec().wait, CALLBACK_TIMEOUT);
    }

    #[test]
    fn every_key_sign_in_is_https_and_uses_s256() {
        for spec in key_sign_in_specs() {
            let callback = CallbackAddress::new(41234, None);
            let pkce = generate_pkce();
            let base = (spec.auth_base)();
            for callback in [Some(&callback), None] {
                let link = key_sign_in_link(spec, &base, callback, &pkce).unwrap();
                assert!(link.starts_with("https://"), "{:?}", spec.provider);
                assert!(link.contains("code_challenge_method=S256"));
                assert!(link.contains(&pkce.challenge));
                assert!(!link.contains(&pkce.verifier));
                assert_eq!(link.contains("callback_url="), callback.is_some());
            }
            assert!(key_sign_in_url("http://remote.example", spec.exchange_path).is_err());
        }
    }

    #[test]
    fn two_attempts_share_nothing() {
        let first = attempt_on(openrouter_spec(), ORCAROUTER_AUTH_BASE);
        let second = attempt_on(openrouter_spec(), ORCAROUTER_AUTH_BASE);
        assert_ne!(first.id(), second.id());
        assert_ne!(first.callback.port, second.callback.port);
        assert_ne!(first.callback.path, second.callback.path);
        assert_ne!(first.callback.state, second.callback.state);
        let challenge = |attempt: &KeySignInAttempt| {
            reqwest::Url::parse(attempt.link(false))
                .unwrap()
                .query_pairs()
                .find(|(name, _)| name == "code_challenge")
                .map(|(_, value)| value.into_owned())
                .unwrap()
        };
        assert_ne!(challenge(&first), challenge(&second));
    }

    #[test]
    fn approving_in_the_browser_returns_the_key_once() {
        let server = FakeKeyServer::start(200, &orca_reply());
        let attempt = attempt_on(orca_spec(), &server.base);
        let page = raw_get(&approved(&attempt, "browser-code"));
        assert!(page.starts_with("HTTP/1.1 200 OK"), "{page}");
        assert!(!page.contains("browser-code"), "{page}");

        let key = result_of(&attempt).expect("a key");
        assert!(!format!("{key:?}").contains(ORCA_FAKE_KEY));
        assert!(!key.narrower_scope());
        assert_eq!(key.into_key(), ORCA_FAKE_KEY);

        let requests = server.requests();
        assert_eq!(requests.len(), 1);
        assert!(
            requests[0].starts_with(&format!("POST {ORCAROUTER_EXCHANGE_PATH} ")),
            "{}",
            requests[0]
        );
        assert!(requests[0].contains("application/x-www-form-urlencoded"));
        assert!(requests[0].contains("code=browser-code&code_verifier="));
        assert!(requests[0].contains("code_challenge_method=S256"));
    }

    #[test]
    fn other_returns_are_ignored_until_the_right_one_arrives() {
        let server = FakeKeyServer::start(200, &orca_reply());
        let attempt = attempt_on(openrouter_spec(), &server.base);
        let state = attempt.callback.state.clone();
        let base = format!("http://127.0.0.1:{}", attempt.callback.port);
        for wrong in [
            format!("{base}/callback?code=bad&state={state}"),
            format!("{base}/favicon.ico"),
            format!("{base}/callback/other?error=access_denied"),
            returned(&attempt, "code=bad&state=wrong"),
            returned(&attempt, &format!("code=bad&code=worse&state={state}")),
        ] {
            assert!(raw_get(&wrong).starts_with("HTTP/1.1 404"), "{wrong}");
        }
        let mut post = TcpStream::connect(("127.0.0.1", attempt.callback.port)).unwrap();
        write!(
            post,
            "POST {}?code=bad&state={state} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
            attempt.callback.path
        )
        .unwrap();
        let mut answer = String::new();
        post.read_to_string(&mut answer).unwrap();
        assert!(answer.starts_with("HTTP/1.1 404"), "{answer}");
        assert!(server.requests().is_empty());

        raw_get(&approved(&attempt, "good"));
        assert!(result_of(&attempt).is_ok());
        assert_eq!(server.requests().len(), 1);
    }

    #[test]
    fn a_return_without_state_can_only_end_the_attempt() {
        for (query, failure) in [
            ("error=access_denied", KeySignInFailure::Declined),
            ("", KeySignInFailure::Declined),
            ("error=server_error", KeySignInFailure::Refused),
            ("code=stateless-code", KeySignInFailure::Refused),
        ] {
            let server = FakeKeyServer::start(200, &orca_reply());
            let attempt = attempt_on(openrouter_spec(), &server.base);
            raw_get(&returned(&attempt, query));
            assert_eq!(result_of(&attempt).err(), Some(failure), "{query}");
            assert!(server.requests().is_empty(), "{query}");
        }
    }

    #[test]
    fn orcarouter_keeps_its_return_address_and_only_its_own_return_counts() {
        let server = FakeKeyServer::start(200, &orca_reply());
        let attempt = attempt_on(orca_spec(), &server.base);
        assert_eq!(attempt.callback.path, "/callback");
        for query in ["error=access_denied", "", "code=stateless-code"] {
            let page = raw_get(&returned(&attempt, query));
            assert!(page.starts_with("HTTP/1.1 404"), "{query}: {page}");
        }
        assert!(server.requests().is_empty());
        raw_get(&approved(&attempt, "good"));
        assert!(result_of(&attempt).is_ok());
    }

    #[test]
    fn declining_with_state_ends_the_attempt_too() {
        let attempt = attempt_on(orca_spec(), "http://127.0.0.1:9");
        let state = attempt.callback.state.clone();
        raw_get(&returned(
            &attempt,
            &format!("error=access_denied&state={state}"),
        ));
        assert_eq!(result_of(&attempt).err(), Some(KeySignInFailure::Declined));
    }

    #[test]
    fn a_pasted_address_must_belong_to_this_attempt() {
        let server = FakeKeyServer::start(200, &orca_reply());
        let mut attempt = attempt_on(orca_spec(), &server.base);
        let good = approved(&attempt, "pasted-code");
        let port = attempt.callback.port.to_string();
        let other_port = if port == "40000" { "40001" } else { "40000" };
        for wrong in [
            good.replace(&port, other_port),
            good.replace("/callback?", "/callback/x?"),
            good.replace("127.0.0.1", "127.0.0.2"),
            good.replace("127.0.0.1", "localhost"),
            good.replace("http://", "https://"),
            returned(&attempt, "code=pasted-code&state=wrong"),
            returned(&attempt, "code=pasted-code"),
            "https://www.orcarouter.ai/auth?code=x".to_string(),
        ] {
            assert_eq!(
                attempt.paste(&wrong),
                Err(KeySignInPasteRefusal::NotThisSignIn),
                "{wrong}"
            );
        }
        assert_eq!(attempt.paste(" \n"), Err(KeySignInPasteRefusal::Empty));
        assert_eq!(
            attempt.paste("pasted-code"),
            Err(KeySignInPasteRefusal::WholeAddressNeeded)
        );
        assert!(server.requests().is_empty());

        let (head, tail) = good.split_at(good.len() / 2);
        assert_eq!(attempt.paste(&format!(" {head}\n{tail} ")), Ok(()));
        assert_eq!(attempt.paste(&good), Ok(()));
        assert_eq!(
            result_of(&attempt).expect("a key").into_key(),
            ORCA_FAKE_KEY
        );
        assert_eq!(server.requests().len(), 1);
    }

    #[test]
    fn an_attempt_ends_on_time_and_stops_when_it_is_left() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).ok();
        let late = KeySignInAttempt::start_with(
            orca_spec(),
            ORCAROUTER_AUTH_BASE.to_string(),
            Duration::ZERO,
            listener,
        )
        .expect("starts");
        assert_eq!(result_of(&late).err(), Some(KeySignInFailure::TimedOut));

        let left = attempt_on(orca_spec(), ORCAROUTER_AUTH_BASE);
        let port = left.callback.port;
        drop(left);
        let deadline = Instant::now() + Duration::from_secs(10);
        while TcpStream::connect(("127.0.0.1", port)).is_ok() {
            assert!(Instant::now() < deadline, "the listener is still open");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn a_provider_without_a_code_page_needs_the_listener() {
        assert_eq!(
            KeySignInAttempt::start_with(
                orca_spec(),
                ORCAROUTER_AUTH_BASE.to_string(),
                Duration::from_secs(1),
                None,
            )
            .err(),
            Some(KeySignInFailure::CannotWait)
        );
    }

    #[test]
    fn any_single_token_is_a_key_and_a_missing_scope_is_normal() {
        let read = |body: Value| read_key_sign_in_reply(orca_spec(), 200, &body.to_string());
        for (scope, narrower) in [
            (serde_json::json!("api"), false),
            (serde_json::json!(""), false),
            (Value::Null, false),
            (serde_json::json!("read"), true),
        ] {
            let key = read(serde_json::json!({"key": " another-shape-1 ", "scope": scope}))
                .expect("any prefix is fine");
            assert_eq!(key.narrower_scope(), narrower);
            assert_eq!(key.into_key(), "another-shape-1");
        }
        for body in [
            serde_json::json!({"key": "  "}),
            serde_json::json!({"key": "two tokens"}),
            serde_json::json!({"key": 7}),
            serde_json::json!({"user_id": "u"}),
            serde_json::json!("text"),
        ] {
            assert_eq!(read(body).err(), Some(KeySignInFailure::NoKey));
        }
    }

    #[test]
    fn a_refused_code_and_a_failed_exchange_are_different() {
        for (status, body, failure) in [
            (
                403,
                r#"{"error":"invalid_grant"}"#,
                KeySignInFailure::CodeRejected,
            ),
            (400, "not json", KeySignInFailure::CodeRejected),
            (
                200,
                r#"{"error":"invalid_grant"}"#,
                KeySignInFailure::CodeRejected,
            ),
            (429, "{}", KeySignInFailure::NoKey),
            (502, "<html>", KeySignInFailure::NoKey),
            (400, r#"{"error":"server_error"}"#, KeySignInFailure::NoKey),
            (200, "not json", KeySignInFailure::NoKey),
        ] {
            assert_eq!(
                read_key_sign_in_reply(orca_spec(), status, body).err(),
                Some(failure),
                "{status} {body}"
            );
        }
        let mut attempt = attempt_on(orca_spec(), "http://127.0.0.1:9");
        let address = approved(&attempt, "code");
        attempt.paste(&address).unwrap();
        assert_eq!(result_of(&attempt).err(), Some(KeySignInFailure::NoKey));
    }

    #[test]
    fn openrouter_opens_its_documented_page_with_or_without_a_callback() {
        let attempt = attempt_on(openrouter_spec(), "https://openrouter.ai");
        assert!(attempt.takes_code() && attempt.waits_for_browser());
        let names = |link: &str| {
            let url = reqwest::Url::parse(link).unwrap();
            assert_eq!(url.host_str(), Some("openrouter.ai"));
            assert_eq!(url.path(), "/auth");
            url.query_pairs()
                .map(|(name, _)| name.into_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            names(attempt.link(false)),
            [
                "callback_url",
                "code_challenge",
                "code_challenge_method",
                "state"
            ]
        );
        assert_eq!(
            names(attempt.link(true)),
            ["code_challenge", "code_challenge_method"]
        );
        assert_eq!(openrouter_spec().wait, Duration::from_secs(600));
        assert_eq!(orca_spec().wait, CALLBACK_TIMEOUT);
    }

    #[test]
    fn openrouter_trades_the_code_as_json() {
        let server = FakeKeyServer::start(200, r#"{"key":"fixture-router-key","user_id":"u-1"}"#);
        let attempt = attempt_on(openrouter_spec(), &server.base);
        raw_get(&approved(&attempt, "browser-code"));
        let key = result_of(&attempt).expect("a key");
        assert!(!key.narrower_scope());
        assert_eq!(key.into_key(), "fixture-router-key");

        let requests = server.requests();
        assert_eq!(requests.len(), 1);
        let (head, body) = requests[0].split_once("\r\n\r\n").expect("a body");
        assert!(head.starts_with("POST /api/v1/auth/keys "), "{head}");
        assert!(head.contains("application/json"), "{head}");
        let body: Value = serde_json::from_str(body).unwrap();
        assert_eq!(body.as_object().unwrap().len(), 3);
        assert_eq!(body["code"], "browser-code");
        assert_eq!(body["code_challenge_method"], "S256");
        assert!(body["code_verifier"].as_str().unwrap().len() >= 43);
    }

    #[test]
    fn openrouter_takes_a_copied_code_even_with_no_listener() {
        let server = FakeKeyServer::start(200, r#"{"key":"fixture-router-key"}"#);
        let mut attempt = KeySignInAttempt::start_with(
            openrouter_spec(),
            server.base.clone(),
            Duration::from_secs(20),
            None,
        )
        .expect("a code needs no listener");
        assert!(!attempt.waits_for_browser());
        assert!(!attempt.link(false).contains("callback_url"));
        assert_eq!(attempt.paste(" copied-code\n"), Ok(()));
        assert!(result_of(&attempt).is_ok());
        assert!(server.requests()[0].contains(r#""code":"copied-code""#));
    }

    #[test]
    fn openrouter_errors_are_read_from_an_object() {
        for (status, body, failure) in [
            (
                403,
                r#"{"error":{"code":403,"message":"Invalid code"}}"#,
                KeySignInFailure::CodeRejected,
            ),
            (
                200,
                r#"{"error":{"code":403,"message":"Invalid code"}}"#,
                KeySignInFailure::CodeRejected,
            ),
            (
                200,
                r#"{"error":{"code":502,"message":"Busy"}}"#,
                KeySignInFailure::NoKey,
            ),
            (
                400,
                r#"{"error":{"message":"No code"}}"#,
                KeySignInFailure::CodeRejected,
            ),
            (500, "{}", KeySignInFailure::NoKey),
        ] {
            assert_eq!(
                read_key_sign_in_reply(openrouter_spec(), status, body).err(),
                Some(failure),
                "{status} {body}"
            );
        }
    }

    #[test]
    fn saying_no_at_openrouter_sends_no_state_and_ends_the_attempt() {
        let server = FakeKeyServer::start(200, r#"{"key":"fixture-router-key"}"#);
        let attempt = attempt_on(openrouter_spec(), &server.base);
        raw_get(&returned(&attempt, "error=access_denied"));
        assert_eq!(result_of(&attempt).err(), Some(KeySignInFailure::Declined));
        assert!(server.requests().is_empty());
    }
}
