use super::*;
use ring::rand::SystemRandom;
use ring::signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair, KeyPair};
use serde_json::{Value, json};
use std::sync::OnceLock;

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub(super) struct ProofKey(String);

impl std::fmt::Debug for ProofKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("[redacted]")
    }
}

fn key_pair(der: &[u8]) -> Result<EcdsaKeyPair> {
    EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, der, &SystemRandom::new())
        .map_err(|_| anyhow!("Expected a PKCS#8 ES256 private key"))
}

fn signed(key: &EcdsaKeyPair, header: Value, payload: Value) -> Result<String> {
    let encode = |value: Value| URL_SAFE_NO_PAD.encode(value.to_string());
    let message = format!("{}.{}", encode(header), encode(payload));
    let signature = key
        .sign(&SystemRandom::new(), message.as_bytes())
        .map_err(|_| anyhow!("Could not sign the MCP OAuth proof"))?;
    Ok(format!(
        "{message}.{}",
        URL_SAFE_NO_PAD.encode(signature.as_ref())
    ))
}

pub(super) fn assertion(
    pem: &str,
    client_id: &str,
    issuer: &str,
    kid: Option<&str>,
) -> Result<String> {
    let encoded = pem
        .trim()
        .strip_prefix("-----BEGIN PRIVATE KEY-----")
        .and_then(|s| s.strip_suffix("-----END PRIVATE KEY-----"))
        .context("Expected a PKCS#8 private key")?;
    let der = base64::engine::general_purpose::STANDARD
        .decode(encoded.split_ascii_whitespace().collect::<String>())
        .map_err(|_| anyhow!("Invalid private key encoding"))?;
    let key = key_pair(&der)?;
    let mut header = json!({"alg":"ES256", "typ":"JWT"});
    if let Some(id) = kid {
        anyhow::ensure!(
            !id.is_empty() && id.len() <= 256 && !id.contains(char::is_control),
            "Invalid key ID"
        );
        header["kid"] = json!(id);
    }
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
    signed(
        &key,
        header,
        json!({
            "iss":client_id, "sub":client_id, "aud":issuer, "iat":now, "exp":now+60,
            "jti":uuid::Uuid::new_v4().to_string()
        }),
    )
}

pub(super) struct Proof {
    pub(super) key: ProofKey,
    pair: EcdsaKeyPair,
    token_url: Url,
    token_nonce: std::sync::Mutex<Option<String>>,
    resource_nonce: std::sync::Mutex<Option<String>>,
}

fn nonce(headers: &HeaderMap) -> Result<Option<String>> {
    let mut values = headers.get_all("dpop-nonce").iter();
    let Some(value) = values.next() else {
        return Ok(None);
    };
    let value = value.to_str().context("Invalid DPoP nonce")?;
    anyhow::ensure!(
        values.next().is_none()
            && !value.is_empty()
            && value.len() <= 1024
            && value
                .bytes()
                .all(|b| b.is_ascii_graphic() && !matches!(b, b'"' | b'\\' | b',')),
        "Invalid DPoP nonce"
    );
    Ok(Some(value.to_owned()))
}

impl Proof {
    pub(super) fn bind(
        slot: &OnceLock<Self>,
        endpoint: &str,
        stored: Option<&ProofKey>,
    ) -> Result<ProofKey> {
        let token_url = Url::parse(endpoint)?;
        if let Some(active) = slot.get() {
            anyhow::ensure!(
                Some(&active.key) == stored && active.token_url == token_url,
                "MCP proof binding changed. Sign in again."
            );
            return Ok(active.key.clone());
        }
        let key = match stored {
            Some(key) => key.clone(),
            None => {
                let der = EcdsaKeyPair::generate_pkcs8(
                    &ECDSA_P256_SHA256_FIXED_SIGNING,
                    &SystemRandom::new(),
                )
                .map_err(|_| anyhow!("Could not generate the MCP OAuth proof key"))?;
                ProofKey(URL_SAFE_NO_PAD.encode(der.as_ref()))
            }
        };
        let pair = key_pair(
            &URL_SAFE_NO_PAD
                .decode(&key.0)
                .map_err(|_| anyhow!("Invalid proof key encoding"))?,
        )?;
        slot.set(Self {
            key: key.clone(),
            pair,
            token_url,
            token_nonce: Default::default(),
            resource_nonce: Default::default(),
        })
        .map_err(|_| anyhow!("MCP OAuth proof already initialized"))?;
        Ok(key)
    }

    fn attach(&self, req: &mut reqwest::Request, token: Option<&str>) -> Result<()> {
        anyhow::ensure!(
            !req.headers().contains_key("dpop"),
            "DPoP proof headers are managed by Codewhale"
        );
        let xy = self.pair.public_key().as_ref();
        let header = json!({"typ":"dpop+jwt","alg":"ES256","jwk":{
            "kty":"EC","crv":"P-256","x":URL_SAFE_NO_PAD.encode(&xy[1..33]),"y":URL_SAFE_NO_PAD.encode(&xy[33..])
        }});
        let mut url = req.url().clone();
        url.set_query(None);
        url.set_fragment(None);
        let mut claims = json!({"htm":req.method().as_str(),"htu":url.as_str(),
            "iat":SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs(),"jti":uuid::Uuid::new_v4().to_string()});
        let slot = if let Some(token) = token {
            claims["ath"] = json!(URL_SAFE_NO_PAD.encode(Sha256::digest(token.as_bytes())));
            &self.resource_nonce
        } else {
            &self.token_nonce
        };
        if let Some(value) = slot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
        {
            claims["nonce"] = json!(value);
        }
        let mut value = HeaderValue::from_str(&signed(&self.pair, header, claims)?)?;
        value.set_sensitive(true);
        req.headers_mut().insert("dpop", value);
        Ok(())
    }

    pub(super) fn sign_token(&self, req: &mut reqwest::Request) -> Result<bool> {
        if req.method() != reqwest::Method::POST || req.url() != &self.token_url {
            return Ok(false);
        }
        self.attach(req, None)?;
        Ok(true)
    }

    pub(super) fn token_response(
        &self,
        status: reqwest::StatusCode,
        headers: &HeaderMap,
        body: &[u8],
    ) -> Result<bool> {
        let next = nonce(headers)?;
        let json = serde_json::from_slice::<Value>(body).ok();
        let retry = status == reqwest::StatusCode::BAD_REQUEST
            && json.as_ref().and_then(|v| v["error"].as_str()) == Some("use_dpop_nonce");
        if status.is_success() {
            anyhow::ensure!(
                json.as_ref()
                    .and_then(|v| v["token_type"].as_str())
                    .is_some_and(|v| v.eq_ignore_ascii_case("dpop")),
                "The authorization server did not issue a DPoP-bound token"
            );
        }
        if (retry || status.is_success())
            && let Some(value) = next
        {
            *self
                .token_nonce
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(value);
            return Ok(retry);
        }
        Ok(false)
    }
}

impl McpOAuthRuntime {
    pub(in crate::mcp) fn sign_resource(&self, req: &mut reqwest::Request) -> Result<bool> {
        let Some(proof) = self.inner.http_client.proof.get() else {
            return Ok(false);
        };
        let Some(auth) = req.headers().get(reqwest::header::AUTHORIZATION) else {
            return Ok(false);
        };
        let token = auth
            .to_str()?
            .strip_prefix("DPoP ")
            .context("Expected DPoP authorization")?
            .to_owned();
        anyhow::ensure!(
            req.url().origin() == Url::parse(&self.inner.url)?.origin()
                && !token.is_empty()
                && req
                    .headers()
                    .get_all(reqwest::header::AUTHORIZATION)
                    .iter()
                    .count()
                    == 1,
            "Invalid DPoP request target"
        );
        proof.attach(req, Some(&token))?;
        Ok(true)
    }

    pub(in crate::mcp) fn resource_response(&self, response: &reqwest::Response) -> Result<bool> {
        let Some(proof) = self.inner.http_client.proof.get() else {
            return Ok(false);
        };
        let Some(value) = nonce(response.headers())? else {
            return Ok(false);
        };
        let challenge = response.status() == reqwest::StatusCode::UNAUTHORIZED
            && response
                .headers()
                .get_all(reqwest::header::WWW_AUTHENTICATE)
                .iter()
                .filter_map(|v| v.to_str().ok())
                .any(|h| {
                    dpop_challenge(h).is_some_and(|s| {
                        rmcp::transport::auth::WWWAuthenticateParams::parse(&s, response.url())
                            .error
                            .as_deref()
                            == Some("use_dpop_nonce")
                    })
                });
        if challenge || response.status().is_success() {
            *proof
                .resource_nonce
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(value);
        }
        Ok(challenge)
    }
}

pub(super) fn dpop_challenge(value: &str) -> Option<String> {
    let (scheme, params) = value.split_once(' ')?;
    (scheme.eq_ignore_ascii_case("dpop") && value.len() <= 4096).then(|| format!("Bearer {params}"))
}

pub(super) fn check_binding(
    credentials: &OAuthTokenResponse,
    key: Option<&ProofKey>,
) -> Result<()> {
    let scheme = credentials.token_type().as_ref();
    anyhow::ensure!(
        scheme.eq_ignore_ascii_case(if key.is_some() { "dpop" } else { "bearer" }),
        "MCP token type does not match the sign-in method. Sign in again."
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::{Method, Request, StatusCode};

    #[test]
    fn proof_is_scoped_to_token_posts_and_requires_a_bound_response() -> Result<()> {
        let endpoint = "https://issuer.example.test/token";
        let other = "https://issuer.example.test/other";
        let slot = OnceLock::new();
        let stored = Proof::bind(&slot, endpoint, None)?;
        assert!(Proof::bind(&slot, other, Some(&stored)).is_err());
        assert_eq!(Proof::bind(&slot, endpoint, Some(&stored))?, stored);
        let proof = slot.get().context("bound proof")?;
        for (method, url) in [(Method::GET, endpoint), (Method::POST, other)] {
            let mut request = Request::new(method, Url::parse(url)?);
            assert!(!proof.sign_token(&mut request)?);
            assert!(!request.headers().contains_key("dpop"));
        }
        let mut request = Request::new(Method::POST, Url::parse(endpoint)?);
        assert!(proof.sign_token(&mut request)?);
        assert!(request.headers()["dpop"].is_sensitive());
        assert!(proof.sign_token(&mut request).is_err());

        let mut headers = HeaderMap::new();
        let challenge = br#"{"error":"use_dpop_nonce"}"#;
        assert!(!proof.token_response(StatusCode::BAD_REQUEST, &headers, challenge)?);
        headers.insert("dpop-nonce", HeaderValue::from_static("fixture"));
        assert!(proof.token_response(StatusCode::BAD_REQUEST, &headers, challenge)?);
        assert!(
            proof
                .token_response(StatusCode::OK, &headers, br#"{"token_type":"Bearer"}"#)
                .is_err()
        );
        assert!(!proof.token_response(StatusCode::OK, &headers, br#"{"token_type":"DPoP"}"#)?);
        headers.append("dpop-nonce", HeaderValue::from_static("other"));
        assert!(
            proof
                .token_response(StatusCode::BAD_REQUEST, &headers, challenge)
                .is_err()
        );
        Ok(())
    }
}
