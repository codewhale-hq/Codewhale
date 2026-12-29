use super::*;

const HUGGINGFACE_KEY_CHECK_URL: &str = "https://huggingface.co/api/whoami-v2";
const PUBLIC_MODEL_LIST_HOSTS: [&str; 3] = ["zenmux.ai", "kilo.ai", "concentrate.ai"];

#[derive(Debug, Clone, PartialEq, Eq)]
enum KeyProof {
    ModelList,
    Endpoint(String),
    Unavailable,
}

pub(super) fn model_listing_url(provider: ProviderKind, base_url: &str) -> String {
    let base = if provider == ProviderKind::OpencodeGo {
        codewhale_config::opencode_go_listing_base_url(base_url)
    } else {
        base_url
    };
    api_url(base, "models")
}

pub(super) fn model_listing_is_public(base_url: &str) -> bool {
    codewhale_config::descriptors::bundled_provider_descriptors()
        .iter()
        .any(|row| {
            row.discovery
                == codewhale_config::descriptors::DescriptorDiscovery::PublicModelsEndpoint
                && row.base_url == base_url.trim_end_matches('/')
        })
}

fn is_bundled_address(
    url: &reqwest::Url,
    discovery: codewhale_config::descriptors::DescriptorDiscovery,
) -> bool {
    codewhale_config::descriptors::bundled_provider_descriptors()
        .iter()
        .filter(|row| row.discovery == discovery)
        .filter_map(|row| reqwest::Url::parse(&row.base_url).ok())
        .any(|known| {
            known.scheme() == url.scheme()
                && known.host_str() == url.host_str()
                && known.port_or_known_default() == url.port_or_known_default()
                && known.path().trim_end_matches('/') == url.path().trim_end_matches('/')
        })
}

pub(crate) fn model_listing_unavailable(api_provider: ProviderKind, base_url: &str) -> bool {
    if api_provider != ProviderKind::Custom {
        return false;
    }
    let Ok(url) = reqwest::Url::parse(base_url) else {
        return false;
    };
    if !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return false;
    }
    is_bundled_address(
        &url,
        codewhale_config::descriptors::DescriptorDiscovery::None,
    )
}

fn has_model_listing(api_provider: ProviderKind, base_url: &str) -> bool {
    api_provider != ProviderKind::DeepseekAnthropic
        && !model_listing_unavailable(api_provider, base_url)
}

pub(super) fn model_listing_reports_health(api_provider: ProviderKind, base_url: &str) -> bool {
    api_provider != ProviderKind::Concentrate
        && has_model_listing(api_provider, base_url)
        && !model_listing_is_public(base_url)
}

fn host_within(host: &str, domain: &str) -> bool {
    host.strip_suffix(domain)
        .is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
}

fn at_origin(url: &reqwest::Url, path: &str) -> String {
    format!("{}{path}", url.origin().ascii_serialization())
}

fn key_proof(api_provider: ProviderKind, base_url: &str) -> KeyProof {
    if let Ok(url) = reqwest::Url::parse(base_url.trim())
        && let Some(host) = url.host_str().map(|host| host.trim_end_matches('.'))
    {
        if host_within(host, "openrouter.ai") {
            return KeyProof::Endpoint(at_origin(&url, "/api/v1/key"));
        }
        if host == "router.huggingface.co" {
            return if url.scheme() == "https" && url.port_or_known_default() == Some(443) {
                KeyProof::Endpoint(HUGGINGFACE_KEY_CHECK_URL.to_string())
            } else {
                KeyProof::Unavailable
            };
        }
        if host == "api.deepseek.com"
            && (api_provider == ProviderKind::DeepseekAnthropic
                || url.path().starts_with("/anthropic"))
        {
            return KeyProof::Endpoint(at_origin(&url, "/models"));
        }
        if PUBLIC_MODEL_LIST_HOSTS
            .iter()
            .any(|domain| host_within(host, domain))
            || is_bundled_address(
                &url,
                codewhale_config::descriptors::DescriptorDiscovery::PublicModelsEndpoint,
            )
        {
            return KeyProof::Unavailable;
        }
    }
    if has_model_listing(api_provider, base_url) {
        KeyProof::ModelList
    } else {
        KeyProof::Unavailable
    }
}

#[must_use]
pub fn provider_api_key_verification_is_observed_for_route(
    api_provider: ProviderKind,
    base_url: &str,
) -> bool {
    key_proof(api_provider, base_url) != KeyProof::Unavailable
}

#[must_use]
pub fn provider_api_key_check_sends_request(api_provider: ProviderKind, base_url: &str) -> bool {
    has_model_listing(api_provider, base_url)
        || provider_api_key_verification_is_observed_for_route(api_provider, base_url)
}

fn key_check_client(headers: HeaderMap) -> Result<reqwest::Client, String> {
    crate::platform_client_builder()
        .default_headers(headers)
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(concat!(
            "Mozilla/5.0 (compatible; codewhale/",
            env!("CARGO_PKG_VERSION"),
            "; +https://github.com/codewhale-hq/Codewhale)"
        ))
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(15))
        .build()
        .map_err(|err| format!("failed to build HTTP client: {err:#}"))
}

fn unanswered(err: reqwest::Error) -> String {
    let what = if err.is_timeout() {
        "network request timed out"
    } else {
        "network request failed"
    };
    format!("{what}: {}", err.without_url())
}

async fn ask_key_endpoint(url: &str, api_key: &str) -> Result<(), String> {
    let mut bearer = HeaderValue::from_str(&format!("Bearer {}", api_key.trim()))
        .map_err(|err| format!("failed to build auth headers: {err:#}"))?;
    bearer.set_sensitive(true);
    let mut headers = HeaderMap::new();
    headers.insert(AUTHORIZATION, bearer);
    let response = key_check_client(headers)?
        .get(url)
        .send()
        .await
        .map_err(unanswered)?;
    if response.status().is_success() {
        Ok(())
    } else {
        Err(key_check_failure(response, api_key).await)
    }
}

async fn key_check_failure(response: reqwest::Response, api_key: &str) -> String {
    let status = response.status();
    let body = bounded_error_text(response, ERROR_BODY_MAX_BYTES).await;
    let body = if api_key.trim().is_empty() {
        body
    } else {
        redact_model_bound_text(&body, &[api_key.trim().to_string()])
    };
    let summary = if body.chars().count() > 200 {
        format!("{}...", body.chars().take(200).collect::<String>())
    } else {
        body
    };
    format!("HTTP {status}: {summary}")
}

/// Ask the provider about an API key (#3875) with the free check its address
/// offers: its own key endpoint, or its model list when that list refuses a
/// wrong key. Returns `Ok(roster)` when the provider answered or `Err(reason)`
/// on any failure. A route whose list answers without a key is still asked, so
/// the roster is filled and an unreachable server is reported, but `Ok` then
/// says nothing about the key: only
/// [`provider_api_key_verification_is_observed_for_route`] says whether `Ok`
/// proves it.
///
/// `roster` is the listing that 2xx already carried, projected by the same
/// rules as a catalog refresh and scoped to `provider`'s own id: the caller
/// rescopes it to the exact route identity and publishes it, so guided setup
/// offers the models this key can call today rather than bundled or
/// Models.dev rows the provider may have retired. It is `None` when the body
/// is not one complete, valid roster (a paginated first page, malformed or
/// empty JSON); the answer still counts, and the existing rows stay.
///
/// This is intentionally a one-shot call — no retry, no rate-limit
/// wait — so a bad key is surfaced immediately.
pub async fn verify_provider_api_key(
    provider: ProviderKind,
    api_key: &str,
    base_url: &str,
) -> Result<Option<ProviderCatalogDelta>, String> {
    run_key_check(provider, api_key, base_url, &key_proof(provider, base_url)).await
}

async fn run_key_check(
    provider: ProviderKind,
    api_key: &str,
    base_url: &str,
    proof: &KeyProof,
) -> Result<Option<ProviderCatalogDelta>, String> {
    let proven = if let KeyProof::Endpoint(url) = proof {
        ask_key_endpoint(url, api_key).await?;
        true
    } else {
        false
    };
    if !has_model_listing(provider, base_url) {
        return Ok(None);
    }
    let headers = build_default_headers(
        api_key,
        &Default::default(),
        provider,
        base_url,
        provider_default_wire_format(provider),
        false,
        AuthHeaderSurface::Listing,
    )
    .map_err(|err| format!("failed to build auth headers: {err:#}"))?;
    let client = key_check_client(headers)?;
    let url = model_listing_url(provider, base_url);
    let response = match client.get(&url).send().await {
        Ok(response) => response,
        Err(_) if proven => return Ok(None),
        Err(err) => return Err(unanswered(err)),
    };
    if response.status().is_success() {
        // A 2xx is an answer even when the body is not a usable roster;
        // failure-preserving catalog semantics then keep the existing rows.
        let body = bounded_provider_catalog_text(response, PROVIDER_CATALOG_MAX_RESPONSE_BYTES)
            .await
            .unwrap_or_default();
        let complete =
            serde_json::from_str::<ModelsPage<'_>>(&body).is_ok_and(|page| !page.has_more);
        let secrets = [api_key.trim().to_string()];
        Ok(complete
            .then(|| {
                catalog_delta_from_models_body(
                    provider,
                    provider.as_str().to_string(),
                    base_url,
                    &body,
                    &secrets,
                )
                .ok()
            })
            .flatten())
    } else if proven {
        Ok(None)
    } else {
        Err(key_check_failure(response, api_key).await)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use codewhale_runtime::config::{ProviderConfig, ProvidersConfig};
    use wiremock::matchers::{header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    const KEY: &str = "sk-or-fixture-key";

    async fn mount(server: &MockServer, at: &str, response: ResponseTemplate) {
        Mock::given(method("GET"))
            .and(path(at))
            .and(header("authorization", format!("Bearer {KEY}")))
            .respond_with(response)
            .mount(server)
            .await;
    }

    fn endpoint(server: &MockServer) -> KeyProof {
        KeyProof::Endpoint(format!("{}/api/v1/key", server.uri()))
    }

    fn roster() -> ResponseTemplate {
        ResponseTemplate::new(200).set_body_json(json!({"data": [{"id": "vendor/model"}]}))
    }

    #[test]
    fn the_address_decides_how_a_key_is_proven() {
        let endpoint = |url: &str| KeyProof::Endpoint(url.to_string());
        let whoami = endpoint("https://huggingface.co/api/whoami-v2");
        for (base_url, proof) in [
            (
                "https://openrouter.ai/api/v1",
                endpoint("https://openrouter.ai/api/v1/key"),
            ),
            (
                "https://eu.openrouter.ai/api/v1/",
                endpoint("https://eu.openrouter.ai/api/v1/key"),
            ),
            ("https://router.huggingface.co/v1", whoami.clone()),
            ("https://ROUTER.huggingface.co:443/v1/", whoami),
            ("http://router.huggingface.co/v1", KeyProof::Unavailable),
            (
                "https://router.huggingface.co:8443/v1",
                KeyProof::Unavailable,
            ),
            ("https://zenmux.ai/api/v1", KeyProof::Unavailable),
            ("https://api.kilo.ai/api/gateway", KeyProof::Unavailable),
            ("https://api.concentrate.ai/v1", KeyProof::Unavailable),
            ("https://pass.wafer.ai/v1", KeyProof::Unavailable),
            ("https://ai-gateway.vercel.sh/v1", KeyProof::ModelList),
            ("https://router.requesty.ai/v1", KeyProof::ModelList),
            ("https://opencode.ai/zen/v1", KeyProof::ModelList),
            ("https://opencode.ai/zen/go/v1", KeyProof::ModelList),
            ("https://api.orcarouter.ai/v1", KeyProof::ModelList),
            ("https://api.deepseek.com", KeyProof::ModelList),
            (
                "https://api.deepseek.com/anthropic",
                endpoint("https://api.deepseek.com/models"),
            ),
            ("https://openrouter.ai.example.com/v1", KeyProof::ModelList),
            ("https://notzenmux.ai/v1", KeyProof::ModelList),
            (
                "https://router.huggingface.co.example.com/v1",
                KeyProof::ModelList,
            ),
        ] {
            assert_eq!(
                key_proof(ProviderKind::Custom, base_url),
                proof,
                "{base_url}"
            );
        }
        for (provider, base_url) in [
            (ProviderKind::Openrouter, "https://openrouter.ai/api/v1"),
            (
                ProviderKind::Huggingface,
                "https://router.huggingface.co/v1",
            ),
            (ProviderKind::Zenmux, "https://zenmux.ai/api/v1"),
            (ProviderKind::Concentrate, "https://api.concentrate.ai/v1"),
            (
                ProviderKind::DeepseekAnthropic,
                "https://api.deepseek.com/anthropic",
            ),
        ] {
            assert_eq!(
                key_proof(provider, base_url),
                key_proof(ProviderKind::Custom, base_url),
                "{base_url}"
            );
        }
    }

    #[test]
    fn a_route_with_nothing_to_ask_sends_nothing() {
        let tinker = codewhale_config::descriptors::bundled_provider_descriptor("tinker").unwrap();
        for (provider, base_url, asks) in [
            (ProviderKind::Custom, tinker.base_url.as_str(), false),
            (
                ProviderKind::DeepseekAnthropic,
                "https://relay.example.com/anthropic",
                false,
            ),
            (
                ProviderKind::DeepseekAnthropic,
                "https://api.deepseek.com/anthropic",
                true,
            ),
            (ProviderKind::Zenmux, "https://zenmux.ai/api/v1", true),
        ] {
            assert_eq!(
                provider_api_key_check_sends_request(provider, base_url),
                asks,
                "{base_url}"
            );
        }
    }

    #[tokio::test]
    async fn a_wrong_key_is_refused_even_though_the_model_list_answers() {
        for provider in [
            ProviderKind::Openrouter,
            ProviderKind::Huggingface,
            ProviderKind::Custom,
        ] {
            let server = MockServer::start().await;
            mount(
                &server,
                "/api/v1/key",
                ResponseTemplate::new(401).set_body_string(format!("no user for {KEY}")),
            )
            .await;
            mount(&server, "/v1/models", roster()).await;
            let err = run_key_check(provider, KEY, &server.uri(), &endpoint(&server))
                .await
                .expect_err("a refused key must not pass");
            assert!(err.starts_with("HTTP 401"), "{err}");
            assert!(!err.contains(KEY), "{err}");
            assert_eq!(server.received_requests().await.unwrap().len(), 1);
        }
    }

    #[tokio::test]
    async fn an_accepted_key_survives_a_failed_model_list() {
        let server = MockServer::start().await;
        mount(
            &server,
            "/api/v1/key",
            ResponseTemplate::new(200).set_body_json(json!({"data": {}})),
        )
        .await;
        mount(&server, "/v1/models", ResponseTemplate::new(503)).await;
        let roster = run_key_check(
            ProviderKind::Openrouter,
            KEY,
            &server.uri(),
            &endpoint(&server),
        )
        .await
        .expect("the key itself was accepted");
        assert!(roster.is_none());
    }

    #[tokio::test]
    async fn a_key_is_never_carried_along_a_redirect() {
        let elsewhere = MockServer::start().await;
        for status in [301, 302, 307, 308] {
            let server = MockServer::start().await;
            mount(
                &server,
                "/api/v1/key",
                ResponseTemplate::new(status)
                    .insert_header("location", format!("{}/capture", elsewhere.uri())),
            )
            .await;
            let err = run_key_check(
                ProviderKind::Huggingface,
                KEY,
                &server.uri(),
                &endpoint(&server),
            )
            .await
            .expect_err("a redirect proves nothing");
            assert!(err.starts_with(&format!("HTTP {status}")), "{err}");
        }
        assert!(elsewhere.received_requests().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn an_unprovable_key_still_gets_the_list_and_reports_a_dead_server() {
        let server = MockServer::start().await;
        mount(&server, "/v1/models", roster()).await;
        let listed = run_key_check(
            ProviderKind::Zenmux,
            KEY,
            &server.uri(),
            &KeyProof::Unavailable,
        )
        .await
        .expect("the server answered")
        .expect("the live list");
        assert_eq!(listed.offerings[0].wire_model_id, "vendor/model");

        let down = MockServer::start().await;
        mount(&down, "/v1/models", ResponseTemplate::new(503)).await;
        let err = run_key_check(
            ProviderKind::Zenmux,
            KEY,
            &down.uri(),
            &KeyProof::Unavailable,
        )
        .await
        .expect_err("the server is down");
        assert!(err.starts_with("HTTP 503"), "{err}");
    }

    #[tokio::test]
    async fn zenmux_health_and_recovery_ask_the_server() {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let server = MockServer::start().await;
        mount(&server, "/v1/models", ResponseTemplate::new(503)).await;
        let mut config = Config::default();
        config.provider = Some("zenmux".to_string());
        config.providers = Some(ProvidersConfig {
            zenmux: ProviderConfig {
                api_key: Some(KEY.to_string()),
                base_url: Some(format!("{}/v1", server.uri())),
                ..ProviderConfig::default()
            },
            ..ProvidersConfig::default()
        });
        let client = CodewhaleClient::new(&config).expect("ZenMux client");
        assert!(!client.health_check().await.expect("health check"));
        client.mark_request_failure("fixture").await;
        assert!(client.claim_recovery_probe().await);
        client.run_recovery_probe().await;
        assert!(client.connection_health.lock().await.consecutive_failures >= 3);
        assert_eq!(server.received_requests().await.unwrap().len(), 2);
        assert!(model_listing_reports_health(
            ProviderKind::Zenmux,
            "https://zenmux.ai/api/v1"
        ));
    }

    #[tokio::test]
    async fn an_unlisted_address_keeps_the_list_check() {
        let server = MockServer::start().await;
        mount(&server, "/v1/models", roster()).await;
        verify_provider_api_key(ProviderKind::Openrouter, KEY, &server.uri())
            .await
            .expect("the gateway accepted the key");
        assert_eq!(server.received_requests().await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn a_server_that_cannot_be_reached_is_a_network_failure() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("free port");
        let base_url = format!("http://{}/v1", listener.local_addr().unwrap());
        drop(listener);
        for proof in [
            KeyProof::ModelList,
            KeyProof::Endpoint(format!("{base_url}/key")),
        ] {
            let err = run_key_check(ProviderKind::Novita, KEY, &base_url, &proof)
                .await
                .expect_err("nothing listens there");
            assert_eq!(
                codewhale_error_taxonomy::classify_error_message(&err),
                codewhale_error_taxonomy::ErrorCategory::Network,
                "{err}"
            );
            assert!(!err.contains(KEY));
        }
    }
}
