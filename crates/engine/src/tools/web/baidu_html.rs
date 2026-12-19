use super::*;

const BAIDU_HTML_BUDGET_SHARE: f64 = 0.5;
const BAIDU_HTML_MIN_INTERVAL: Duration = Duration::from_secs(2);
const BAIDU_HTML_OPT_IN_HINT: &str = "If DuckDuckGo or Bing are blocked or miss Chinese results, opt in to keyless Baidu HTML with `[search] provider = \"baidu_html\"`, or configure a keyed search provider.";
static BAIDU_HTML_LAST_REQUEST: OnceLock<std::sync::Mutex<Option<Instant>>> = OnceLock::new();

pub(super) fn baidu_html_fallback_allowed(context: &ToolContext) -> bool {
    context.search_provider == SearchProvider::BaiduHtml
        && context.third_party_search.admits(SearchProvider::BaiduHtml)
}

fn with_opt_in_hint(message: String, hint_baidu_opt_in: bool) -> String {
    if hint_baidu_opt_in {
        format!("{message}. {BAIDU_HTML_OPT_IN_HINT}")
    } else {
        message
    }
}

fn reserve_baidu_html_slot(
    lock: &std::sync::Mutex<Option<Instant>>,
    now: Instant,
    timeout: Duration,
) -> Option<Duration> {
    let mut guard = lock.lock().unwrap_or_else(|error| error.into_inner());
    let slot = guard
        .map(|last| (last + BAIDU_HTML_MIN_INTERVAL).max(now))
        .unwrap_or(now);
    let wait = slot.saturating_duration_since(now);
    if wait >= timeout {
        return None;
    }
    *guard = Some(slot);
    Some(wait)
}

fn push_locale_ignored(degraded: &mut Vec<DegradedReason>, locale: Option<&str>) {
    if locale.is_some() {
        degraded.retain(|reason| {
            !matches!(
                reason,
                DegradedReason::KnobIgnored {
                    knob: QueryKnob::Locale
                }
            )
        });
        degraded.push(DegradedReason::KnobIgnored {
            knob: QueryKnob::Locale,
        });
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn run_direct_baidu_html_search(
    client: &reqwest::Client,
    query: &SearchQuery,
    max_results: usize,
    endpoint: &str,
    budget: Duration,
    context: &ToolContext,
    decider: Option<&NetworkPolicyDecider>,
    mut degraded: Vec<DegradedReason>,
) -> AdapterResult<BackendSearch> {
    check_policy(decider, BAIDU_HTML_HOST)?;
    push_locale_ignored(&mut degraded, query.locale.as_deref());
    let (results, challenge) =
        run_baidu_html_search(client, &query.query, max_results, endpoint, budget, context).await?;
    if !results.is_empty() {
        return Ok(BackendSearch {
            backend: BackendId::BaiduHtml,
            source: "baidu_html".to_string(),
            backend_detail: None,
            results: normalize_entries(results),
            degraded,
            note: None,
        });
    }
    if challenge {
        return Err(ToolError::execution_failed(
            "Baidu HTML search returned a verification challenge; try again later or configure a keyed search provider",
        )
        .into());
    }
    Ok(BackendSearch {
        backend: BackendId::BaiduHtml,
        source: "baidu_html".to_string(),
        backend_detail: None,
        results: Vec::new(),
        degraded,
        note: None,
    })
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn fallback_after_duckduckgo(
    client: &reqwest::Client,
    query: &SearchQuery,
    max_results: usize,
    endpoints: ScrapeEndpoints<'_>,
    started: Instant,
    budget: Duration,
    context: &ToolContext,
    decider: Option<&NetworkPolicyDecider>,
    mut degraded: Vec<DegradedReason>,
    ddg_error: Option<String>,
    blocked: bool,
) -> AdapterResult<BackendSearch> {
    let remaining = || {
        budget
            .saturating_sub(started.elapsed())
            .max(Duration::from_millis(1))
    };
    let is_han_only =
        query_contains_han(&query.query) && !query_contains_kana_or_hangul(&query.query);
    let baidu_opted_in = baidu_html_fallback_allowed(context);
    let wants_baidu = is_han_only && baidu_opted_in;
    let hint_baidu_opt_in =
        is_han_only && !baidu_opted_in && context.third_party_search.get().allows_third_party();
    if wants_baidu {
        if check_policy(decider, BAIDU_HTML_HOST).is_err() {
            degraded.push(DegradedReason::BackendUnavailable {
                backend: BackendId::BaiduHtml,
            });
        } else {
            let baidu_budget = remaining()
                .mul_f64(BAIDU_HTML_BUDGET_SHARE)
                .max(Duration::from_millis(1));
            match run_baidu_html_search(
                client,
                &query.query,
                max_results,
                endpoints.baidu_html,
                baidu_budget,
                context,
            )
            .await
            {
                Ok((results, _challenge)) if !results.is_empty() => {
                    if ddg_error.is_some() {
                        degraded.push(DegradedReason::BackendUnavailable {
                            backend: BackendId::DuckDuckGo,
                        });
                        degraded.push(DegradedReason::BackendFallback {
                            from: BackendId::DuckDuckGo,
                            to: BackendId::BaiduHtml,
                        });
                    } else {
                        degraded.push(DegradedReason::ScrapeFallback {
                            from: BackendId::DuckDuckGo,
                            to: BackendId::BaiduHtml,
                        });
                    }
                    push_locale_ignored(&mut degraded, query.locale.as_deref());
                    let note = match ddg_error.as_deref() {
                        Some(error) => format!("{error}; used Baidu HTML fallback"),
                        None if blocked => {
                            "DuckDuckGo returned a bot challenge; used Baidu HTML fallback"
                                .to_string()
                        }
                        None => {
                            "DuckDuckGo returned no parseable results; used Baidu HTML fallback"
                                .to_string()
                        }
                    };
                    return Ok(BackendSearch {
                        backend: BackendId::BaiduHtml,
                        source: "baidu_html".to_string(),
                        backend_detail: None,
                        results: normalize_entries(results),
                        degraded,
                        note: Some(note),
                    });
                }
                Ok((_, true)) => degraded.push(DegradedReason::ChallengeDetected {
                    backend: BackendId::BaiduHtml,
                }),
                Ok((_, false)) => degraded.push(DegradedReason::NoUsableResults {
                    backend: BackendId::BaiduHtml,
                }),
                Err(error) if !error.content() => return Err(error),
                Err(_) => degraded.push(DegradedReason::BackendUnavailable {
                    backend: BackendId::BaiduHtml,
                }),
            }
        }
    }

    check_policy(decider, BING_HOST)?;
    let bing = run_bing_search(
        client,
        &query.query,
        query.locale.as_deref(),
        max_results,
        endpoints.bing,
        remaining(),
        context,
    )
    .await;

    match (ddg_error, bing) {
        (Some(error), Ok(results)) if !results.is_empty() => {
            degraded.push(DegradedReason::BackendUnavailable {
                backend: BackendId::DuckDuckGo,
            });
            degraded.push(DegradedReason::BackendFallback {
                from: BackendId::DuckDuckGo,
                to: BackendId::Bing,
            });
            prune_fallback_locale_ignored(&mut degraded, query.locale.as_deref());
            Ok(BackendSearch {
                backend: BackendId::Bing,
                source: "bing".to_string(),
                backend_detail: None,
                results: normalize_entries(results),
                degraded,
                note: Some(with_opt_in_hint(
                    format!("{error}; used Bing fallback"),
                    hint_baidu_opt_in,
                )),
            })
        }
        (Some(error), Ok(_)) => Err((ToolError::execution_failed(with_opt_in_hint(
            format!("{error}; Bing fallback returned no results"),
            hint_baidu_opt_in,
        )))
        .into()),
        (Some(_), Err(error)) if !error.content() => Err(error),
        (Some(error), Err(bing_error)) => Err((ToolError::execution_failed(with_opt_in_hint(
            format!(
                "{error}; Bing fallback failed: {}",
                match &bing_error.error {
                    ToolError::ExecutionFailed { message, .. } => message.clone(),
                    other => other.to_string(),
                }
            ),
            hint_baidu_opt_in,
        )))
        .into()),
        (None, Ok(results)) if !results.is_empty() => {
            degraded.push(DegradedReason::ScrapeFallback {
                from: BackendId::DuckDuckGo,
                to: BackendId::Bing,
            });
            prune_fallback_locale_ignored(&mut degraded, query.locale.as_deref());
            let base_note = if blocked {
                "DuckDuckGo returned a bot challenge; used Bing fallback"
            } else {
                "DuckDuckGo returned no parseable results; used Bing fallback"
            };
            Ok(BackendSearch {
                backend: BackendId::Bing,
                source: "bing".to_string(),
                backend_detail: None,
                results: normalize_entries(results),
                degraded,
                note: Some(with_opt_in_hint(base_note.to_string(), hint_baidu_opt_in)),
            })
        }
        (None, Err(error)) if !error.content() => Err(error),
        (None, Ok(_)) if blocked => Err((ToolError::execution_failed(with_opt_in_hint(
            "DuckDuckGo returned a bot challenge and Bing fallback returned no results".to_string(),
            hint_baidu_opt_in,
        )))
        .into()),
        (None, Err(error)) if blocked => Err((ToolError::execution_failed(with_opt_in_hint(
            format!("DuckDuckGo returned a bot challenge and Bing fallback failed: {error}"),
            hint_baidu_opt_in,
        )))
        .into()),
        (None, Ok(_) | Err(_)) => Ok(BackendSearch {
            backend: BackendId::DuckDuckGo,
            source: "duckduckgo".to_string(),
            backend_detail: None,
            results: Vec::new(),
            degraded,
            note: hint_baidu_opt_in.then(|| BAIDU_HTML_OPT_IN_HINT.to_string()),
        }),
    }
}

async fn run_baidu_html_search(
    client: &reqwest::Client,
    query: &str,
    max_results: usize,
    endpoint: &str,
    timeout: Duration,
    context: &ToolContext,
) -> AdapterResult<(Vec<WebSearchEntry>, bool)> {
    let deadline = Instant::now() + timeout;
    if endpoint.starts_with(BAIDU_HTML_ENDPOINT) {
        let lock = BAIDU_HTML_LAST_REQUEST.get_or_init(|| std::sync::Mutex::new(None));
        let Some(wait) = reserve_baidu_html_slot(lock, Instant::now(), timeout) else {
            return Err(ToolError::execution_failed(
                "Baidu HTML search waited out its budget before sending the request",
            )
            .into());
        };
        if !wait.is_zero() {
            tokio::time::sleep(wait).await;
            if Instant::now() >= deadline {
                return Err(ToolError::execution_failed(
                    "Baidu HTML search waited out its budget before sending the request",
                )
                .into());
            }
        }
    }
    let mut url = reqwest::Url::parse(endpoint).map_err(|error| {
        ToolError::invalid_input(format!("Invalid Baidu HTML endpoint: {error}"))
    })?;
    url.query_pairs_mut().append_pair("wd", query);
    let remaining = deadline
        .saturating_duration_since(Instant::now())
        .max(Duration::from_millis(1));
    let resp = client
        .get(url)
        .timeout(remaining)
        .header(
            "Accept",
            "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8",
        )
        .header("Accept-Language", scrape_accept_language(Some("zh-CN")))
        .send()
        .await
        .map_err(|error| {
            ToolError::execution_failed(format!("Baidu HTML search request failed: {error}"))
        })?;
    let status = resp.status();
    let body = if adapter::search_selected(context) {
        adapter::read_response_with_limit(resp, context, super::super::web::fetch::HARD_MAX_BYTES)
            .await?
    } else {
        resp.text().await.map_err(|error| {
            ToolError::execution_failed(format!(
                "Failed to read Baidu HTML search response: {error}"
            ))
        })?
    };
    if !status.is_success() {
        return Err(ToolError::execution_failed(format!(
            "Baidu HTML search failed: HTTP {}",
            status.as_u16()
        ))
        .into());
    }
    let challenge = is_baidu_challenge(&body);
    let entries = scrape_baidu_html_results(&body, max_results)
        .into_iter()
        .map(web_search_entry_from_scraped)
        .collect();
    let entries = normalize_scraped_entries(entries, context, remaining).await?;
    Ok((entries, challenge))
}

#[cfg(test)]
mod tests {
    use super::super::{ScrapeEndpoints, run_scrape_search_with_endpoints};
    use super::{
        BAIDU_HTML_MIN_INTERVAL, BAIDU_HTML_OPT_IN_HINT, baidu_html_fallback_allowed,
        reserve_baidu_html_slot,
    };
    use crate::tools::spec::{ToolContext, ToolError};
    use crate::tools::web::consent::{ChosenSearch, SearchGrant, ThirdPartySearch};
    use crate::tools::web::contract::{BackendId, DegradedReason, SearchQuery};
    use codewhale_net::network_policy::{Decision, NetworkPolicy, NetworkPolicyDecider};
    use codewhale_runtime::config::SearchProvider;
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    use wiremock::matchers::{method, path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    const DDG_CHALLENGE: &str = r#"<html><body><div class="anomaly-modal">Unfortunately, bots use DuckDuckGo too</div></body></html>"#;
    const BAIDU_HIT: &str = r#"
        <div class="result c-container" mu="https://wa-lang.org/docs">
          <h3 class="cosc-title"><a href="http://www.baidu.com/link?url=x">凹语言文档</a></h3>
          <div data-module="abstract">凹语言是一门面向 WebAssembly 的编程语言。</div>
        </div>
    "#;
    const BING_HIT: &str = r#"<ol><li class="b_algo"><h2><a href="https://bing.example/">Bing Result</a></h2><div class="b_caption"><p>Bing snippet.</p></div></li></ol>"#;

    #[tokio::test]
    async fn default_config_skips_baidu_html_for_chinese_query_and_hints() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/html/"))
            .respond_with(ResponseTemplate::new(200).set_body_string(DDG_CHALLENGE))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/baidu"))
            .respond_with(ResponseTemplate::new(200).set_body_string(BAIDU_HIT))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/bing"))
            .respond_with(ResponseTemplate::new(200).set_body_string(BING_HIT))
            .mount(&server)
            .await;

        let tmp = tempfile::tempdir().expect("tempdir");
        let mut context = ToolContext::new(tmp.path().to_path_buf());
        context.search_provider = SearchProvider::DuckDuckGo;
        context.search_base_url = Some(format!("{}/html/", server.uri()));
        let query = SearchQuery::new("凹语言 编程".to_string(), 5, None, Vec::new(), None);
        let raw = run_scrape_search_with_endpoints(
            SearchProvider::DuckDuckGo,
            &query,
            5_000,
            &context,
            ScrapeEndpoints {
                bing: &format!("{}/bing", server.uri()),
                baidu_html: &format!("{}/baidu", server.uri()),
                allow_bing_fallback: Some(true),
            },
        )
        .await
        .expect("Bing fallback should answer when Baidu HTML is not opted in");

        assert_eq!(raw.backend, BackendId::Bing);
        assert!(
            raw.note
                .as_deref()
                .is_some_and(|note| note.contains(BAIDU_HTML_OPT_IN_HINT)),
            "{:?}",
            raw.note
        );
        let requests = server.received_requests().await.expect("recorded requests");
        let paths: Vec<String> = requests
            .iter()
            .map(|request| request.url.path().to_string())
            .collect();
        assert_eq!(paths, vec!["/html/", "/bing"]);
    }

    #[tokio::test]
    async fn default_config_hints_when_ddg_and_bing_both_fail_for_chinese_query() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/html/"))
            .respond_with(ResponseTemplate::new(200).set_body_string(DDG_CHALLENGE))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/baidu"))
            .respond_with(ResponseTemplate::new(200).set_body_string(BAIDU_HIT))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/bing"))
            .respond_with(ResponseTemplate::new(503))
            .mount(&server)
            .await;

        let tmp = tempfile::tempdir().expect("tempdir");
        let mut context = ToolContext::new(tmp.path().to_path_buf());
        context.search_provider = SearchProvider::DuckDuckGo;
        context.search_base_url = Some(format!("{}/html/", server.uri()));
        let query = SearchQuery::new("凹语言 编程".to_string(), 5, None, Vec::new(), None);
        let err = run_scrape_search_with_endpoints(
            SearchProvider::DuckDuckGo,
            &query,
            5_000,
            &context,
            ScrapeEndpoints {
                bing: &format!("{}/bing", server.uri()),
                baidu_html: &format!("{}/baidu", server.uri()),
                allow_bing_fallback: Some(true),
            },
        )
        .await
        .expect_err("both DuckDuckGo and Bing failed");

        assert!(
            err.error.to_string().contains(BAIDU_HTML_OPT_IN_HINT),
            "{}",
            err.error
        );
        let requests = server.received_requests().await.expect("recorded requests");
        let paths: Vec<String> = requests
            .iter()
            .map(|request| request.url.path().to_string())
            .collect();
        assert_eq!(paths, vec!["/html/", "/bing"]);
    }

    #[tokio::test]
    async fn opted_in_direct_provider_calls_baidu_html_and_respects_consent() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/baidu"))
            .and(query_param("wd", "凹语言 编程"))
            .respond_with(ResponseTemplate::new(200).set_body_string(BAIDU_HIT))
            .mount(&server)
            .await;

        let tmp = tempfile::tempdir().expect("tempdir");
        let mut context = ToolContext::new(tmp.path().to_path_buf());
        context.search_provider = SearchProvider::BaiduHtml;
        assert!(baidu_html_fallback_allowed(&context));

        let query = SearchQuery::new("凹语言 编程".to_string(), 5, None, Vec::new(), None);
        let raw = run_scrape_search_with_endpoints(
            SearchProvider::BaiduHtml,
            &query,
            5_000,
            &context,
            ScrapeEndpoints {
                bing: &format!("{}/bing", server.uri()),
                baidu_html: &format!("{}/baidu", server.uri()),
                allow_bing_fallback: Some(true),
            },
        )
        .await
        .expect("explicit BaiduHtml provider should return results");
        assert_eq!(raw.backend, BackendId::BaiduHtml);
        assert_eq!(raw.source, "baidu_html");
        assert_eq!(raw.results.len(), 1);
        assert_eq!(raw.results[0].url, "https://wa-lang.org/docs");

        context.third_party_search.set(ThirdPartySearch::Declined);
        assert!(!baidu_html_fallback_allowed(&context));
        let chain = crate::tools::web::backend::SearchBackendChain::from_context(&context);
        assert_eq!(chain.initial_backend(), None);

        context.third_party_search.grant(SearchGrant {
            value: ThirdPartySearch::Allowed,
            saved: Some(ChosenSearch {
                provider: SearchProvider::DuckDuckGo,
                native_off: true,
            }),
        });
        assert!(!baidu_html_fallback_allowed(&context));
    }

    #[tokio::test]
    async fn opted_in_direct_provider_fails_closed_on_baidu_policy_denial() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/baidu"))
            .respond_with(ResponseTemplate::new(200).set_body_string(BAIDU_HIT))
            .mount(&server)
            .await;

        let policy = NetworkPolicy {
            default: Decision::Prompt.into(),
            allow: vec!["www.bing.com".to_string()],
            deny: Vec::new(),
            proxy: Vec::new(),
            proxy_fake_ip_cidrs: Vec::new(),
            audit: false,
        };
        let tmp = tempfile::tempdir().expect("tempdir");
        let mut context = ToolContext::new(tmp.path().to_path_buf())
            .with_network_policy(NetworkPolicyDecider::new(policy, None));
        context.search_provider = SearchProvider::BaiduHtml;
        let query = SearchQuery::new("凹语言 编程".to_string(), 5, None, Vec::new(), None);
        let err = run_scrape_search_with_endpoints(
            SearchProvider::BaiduHtml,
            &query,
            5_000,
            &context,
            ScrapeEndpoints {
                bing: &format!("{}/bing", server.uri()),
                baidu_html: &format!("{}/baidu", server.uri()),
                allow_bing_fallback: Some(true),
            },
        )
        .await
        .expect_err("direct BaiduHtml must fail closed when www.baidu.com is not allowed");
        assert!(matches!(err.error, ToolError::PermissionDenied { .. }));
    }

    #[tokio::test]
    async fn opted_in_fallback_uses_baidu_html_before_bing() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/html/"))
            .respond_with(ResponseTemplate::new(200).set_body_string(DDG_CHALLENGE))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/baidu"))
            .and(query_param("wd", "凹语言 编程"))
            .respond_with(ResponseTemplate::new(200).set_body_string(BAIDU_HIT))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/bing"))
            .respond_with(ResponseTemplate::new(200).set_body_string(BING_HIT))
            .mount(&server)
            .await;

        let tmp = tempfile::tempdir().expect("tempdir");
        let mut context = ToolContext::new(tmp.path().to_path_buf());
        context.search_provider = SearchProvider::BaiduHtml;
        context.search_base_url = Some(format!("{}/html/", server.uri()));
        let query = SearchQuery::new("凹语言 编程".to_string(), 5, None, Vec::new(), None);
        let raw = run_scrape_search_with_endpoints(
            SearchProvider::DuckDuckGo,
            &query,
            5_000,
            &context,
            ScrapeEndpoints {
                bing: &format!("{}/bing", server.uri()),
                baidu_html: &format!("{}/baidu", server.uri()),
                allow_bing_fallback: Some(true),
            },
        )
        .await
        .expect("opted-in Baidu HTML fallback should answer a Chinese query");

        assert_eq!(raw.backend, BackendId::BaiduHtml);
        assert_eq!(raw.source, "baidu_html");
        assert_eq!(raw.results.len(), 1);
        assert_eq!(raw.results[0].title, "凹语言文档");
        assert_eq!(raw.results[0].url, "https://wa-lang.org/docs");
        assert!(
            raw.degraded.contains(&DegradedReason::ChallengeDetected {
                backend: BackendId::DuckDuckGo,
            }),
            "{:?}",
            raw.degraded
        );
        assert!(
            raw.degraded.contains(&DegradedReason::ScrapeFallback {
                from: BackendId::DuckDuckGo,
                to: BackendId::BaiduHtml,
            }),
            "{:?}",
            raw.degraded
        );
        let requests = server.received_requests().await.expect("recorded requests");
        let paths: Vec<String> = requests
            .iter()
            .map(|request| request.url.path().to_string())
            .collect();
        assert_eq!(paths, vec!["/html/", "/baidu"]);
    }

    #[tokio::test]
    async fn non_chinese_query_skips_baidu_html_fallback_even_when_opted_in() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/html/"))
            .respond_with(ResponseTemplate::new(200).set_body_string(DDG_CHALLENGE))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/baidu"))
            .respond_with(ResponseTemplate::new(200).set_body_string(BAIDU_HIT))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/bing"))
            .respond_with(ResponseTemplate::new(200).set_body_string(BING_HIT))
            .mount(&server)
            .await;

        let tmp = tempfile::tempdir().expect("tempdir");
        let mut context = ToolContext::new(tmp.path().to_path_buf());
        context.search_provider = SearchProvider::BaiduHtml;
        context.search_base_url = Some(format!("{}/html/", server.uri()));
        let query = SearchQuery::new("rust async".to_string(), 5, None, Vec::new(), None);
        let raw = run_scrape_search_with_endpoints(
            SearchProvider::DuckDuckGo,
            &query,
            5_000,
            &context,
            ScrapeEndpoints {
                bing: &format!("{}/bing", server.uri()),
                baidu_html: &format!("{}/baidu", server.uri()),
                allow_bing_fallback: Some(true),
            },
        )
        .await
        .expect("Bing fallback should answer a non-Chinese query");

        assert_eq!(raw.backend, BackendId::Bing);
        assert!(
            raw.note
                .as_deref()
                .is_some_and(|note| !note.contains(BAIDU_HTML_OPT_IN_HINT)),
            "{:?}",
            raw.note
        );
        let requests = server.received_requests().await.expect("recorded requests");
        let paths: Vec<String> = requests
            .iter()
            .map(|request| request.url.path().to_string())
            .collect();
        assert_eq!(paths, vec!["/html/", "/bing"]);
    }

    #[tokio::test]
    async fn baidu_html_challenge_or_failure_falls_back_to_bing() {
        let tmp = tempfile::tempdir().expect("tempdir");
        for (baidu_status, baidu_body, expected_reason) in [
            (
                200,
                r#"<html><body>百度安全验证</body></html>"#.to_string(),
                DegradedReason::ChallengeDetected {
                    backend: BackendId::BaiduHtml,
                },
            ),
            (
                200,
                r#"<html><body>没有结果</body></html>"#.to_string(),
                DegradedReason::NoUsableResults {
                    backend: BackendId::BaiduHtml,
                },
            ),
            (
                503,
                String::new(),
                DegradedReason::BackendUnavailable {
                    backend: BackendId::BaiduHtml,
                },
            ),
        ] {
            let server = MockServer::start().await;
            Mock::given(method("GET"))
                .and(path("/html/"))
                .respond_with(ResponseTemplate::new(200).set_body_string(DDG_CHALLENGE))
                .mount(&server)
                .await;
            Mock::given(method("GET"))
                .and(path("/baidu"))
                .respond_with(ResponseTemplate::new(baidu_status).set_body_string(baidu_body))
                .mount(&server)
                .await;
            Mock::given(method("GET"))
                .and(path("/bing"))
                .respond_with(ResponseTemplate::new(200).set_body_string(BING_HIT))
                .mount(&server)
                .await;

            let mut context = ToolContext::new(tmp.path().to_path_buf());
            context.search_provider = SearchProvider::BaiduHtml;
            context.search_base_url = Some(format!("{}/html/", server.uri()));
            let query = SearchQuery::new("中文 查询".to_string(), 5, None, Vec::new(), None);
            let raw = run_scrape_search_with_endpoints(
                SearchProvider::DuckDuckGo,
                &query,
                5_000,
                &context,
                ScrapeEndpoints {
                    bing: &format!("{}/bing", server.uri()),
                    baidu_html: &format!("{}/baidu", server.uri()),
                    allow_bing_fallback: Some(true),
                },
            )
            .await
            .expect("Bing must still answer after a failed Baidu hop");

            assert_eq!(raw.backend, BackendId::Bing);
            assert_eq!(raw.results.len(), 1);
            assert!(
                raw.degraded.contains(&expected_reason),
                "expected {expected_reason:?} in {:?}",
                raw.degraded
            );
        }
    }

    #[tokio::test]
    async fn unallowlisted_baidu_skips_hop_and_falls_through_to_bing() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/html/"))
            .respond_with(ResponseTemplate::new(200).set_body_string(DDG_CHALLENGE))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/baidu"))
            .respond_with(ResponseTemplate::new(200).set_body_string(BAIDU_HIT))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/bing"))
            .respond_with(ResponseTemplate::new(200).set_body_string(BING_HIT))
            .mount(&server)
            .await;

        let mock_host = reqwest::Url::parse(&server.uri())
            .expect("mock uri")
            .host_str()
            .expect("mock host")
            .to_string();
        let policy = NetworkPolicy {
            default: Decision::Prompt.into(),
            allow: vec![mock_host, "www.bing.com".to_string()],
            deny: Vec::new(),
            proxy: Vec::new(),
            proxy_fake_ip_cidrs: Vec::new(),
            audit: false,
        };
        let tmp = tempfile::tempdir().expect("tempdir");
        let mut context = ToolContext::new(tmp.path().to_path_buf())
            .with_network_policy(NetworkPolicyDecider::new(policy, None));
        context.search_provider = SearchProvider::BaiduHtml;
        context.search_base_url = Some(format!("{}/html/", server.uri()));
        let query = SearchQuery::new("中文 查询".to_string(), 5, None, Vec::new(), None);
        let raw = run_scrape_search_with_endpoints(
            SearchProvider::DuckDuckGo,
            &query,
            5_000,
            &context,
            ScrapeEndpoints {
                bing: &format!("{}/bing", server.uri()),
                baidu_html: &format!("{}/baidu", server.uri()),
                allow_bing_fallback: Some(true),
            },
        )
        .await
        .expect("un-allowlisted www.baidu.com should fall through to Bing");

        assert_eq!(raw.backend, BackendId::Bing);
        assert!(
            raw.degraded.contains(&DegradedReason::BackendUnavailable {
                backend: BackendId::BaiduHtml,
            }),
            "{:?}",
            raw.degraded
        );
        let requests = server.received_requests().await.expect("recorded requests");
        let paths: Vec<String> = requests
            .iter()
            .map(|request| request.url.path().to_string())
            .collect();
        assert_eq!(paths, vec!["/html/", "/bing"]);
    }

    #[test]
    fn rate_limit_timeout_does_not_push_out_next_slot() {
        let lock = Mutex::new(None);
        let t0 = Instant::now();
        assert_eq!(
            reserve_baidu_html_slot(&lock, t0, Duration::from_secs(1)),
            Some(Duration::ZERO)
        );
        assert_eq!(*lock.lock().expect("lock"), Some(t0));
        assert_eq!(
            reserve_baidu_html_slot(&lock, t0, Duration::from_millis(500)),
            None
        );
        assert_eq!(*lock.lock().expect("lock"), Some(t0));
        let t1 = t0 + BAIDU_HTML_MIN_INTERVAL;
        assert_eq!(
            reserve_baidu_html_slot(&lock, t1, Duration::from_millis(500)),
            Some(Duration::ZERO)
        );
        assert_eq!(*lock.lock().expect("lock"), Some(t1));
    }
}
