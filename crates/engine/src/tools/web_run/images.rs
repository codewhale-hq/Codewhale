use std::collections::HashSet;
use std::time::Duration;

use codewhale_runtime::config::SearchProvider;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::time::Instant;

use super::{ResponseLength, ToolContext, ToolError, optional_u64, required_str};
use crate::tools::web::{self, adapter, citations, deepseek};
use crate::tools::web_search;

#[cfg(test)]
mod tests;
mod transport;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Provider {
    DuckDuckGo,
    DeepSeek,
}

impl Provider {
    fn selected(name: Option<&str>) -> Result<Self, ToolError> {
        match name {
            Some("deepseek_search") => Ok(Self::DeepSeek),
            None | Some("duckduckgo_images") => Ok(Self::DuckDuckGo),
            _ => Err(ToolError::invalid_input(
                "Unknown image provider. Choose one in /search-provider.",
            )),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::DuckDuckGo => "duckduckgo_images",
            Self::DeepSeek => "deepseek_search",
        }
    }

    fn authorize(self, context: &ToolContext) -> Result<(), ToolError> {
        if !web::fetch::network_authorized(context)
            || context.third_party_search.get() == web::consent::ThirdPartySearch::Declined
            || (!context.third_party_search.get().allows_third_party()
                && context
                    .third_party_search
                    .session()
                    .approved_images
                    .is_none())
        {
            return Err(ToolError::permission_denied(
                "Image search requires network access and third-party search permission.",
            ));
        }
        let session = context.third_party_search.session();
        let recipient = match self {
            Self::DeepSeek => SearchProvider::DeepSeek,
            Self::DuckDuckGo => SearchProvider::DuckDuckGo,
        };
        if (session.can_ask || session.held || session.approved_images.is_some())
            && session.approved_images != Some(recipient)
        {
            return Err(ToolError::permission_denied(
                "Approve the current image provider before sending image queries.",
            ));
        }
        let host = match self {
            Self::DuckDuckGo => "duckduckgo.com",
            Self::DeepSeek => "api.deepseek.com",
        };
        web::guard::validate_network_policy(host, context, "web.run")
    }
}

#[derive(Debug, Clone, Serialize)]
struct ImageResultEntry {
    ref_id: String,
    image: Option<String>,
    thumbnail: Option<String>,
    title: Option<String>,
    url: Option<String>,
    source: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    original_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    alt: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    preview_lifetime_days: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    width: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    height: Option<u32>,
}

#[derive(Debug, Clone, Serialize)]
pub(super) struct ImageQueryResult {
    query: String,
    operation: &'static str,
    source: &'static str,
    market: String,
    status: &'static str,
    attempts: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    failure: Option<Failure>,
    count: usize,
    results: Vec<ImageResultEntry>,
}

#[derive(Debug, Clone, Serialize)]
struct Failure {
    reason: String,
    http_status: Option<u16>,
    retryable: bool,
    retry_after_seconds: Option<u64>,
}

impl Failure {
    fn terminal(reason: impl Into<String>) -> Self {
        Self {
            reason: reason.into(),
            http_status: None,
            retryable: false,
            retry_after_seconds: None,
        }
    }
    fn http(status: u16, after: Option<u64>) -> Self {
        let reason = match status {
            401 => "Check the image provider credentials",
            402 => "Insufficient balance at the image provider",
            403 => "Image provider refused this request. Do not repeat it unchanged",
            408 => "Image provider timed out",
            429 => "Image provider rate limit reached",
            500..=599 => "Image provider temporarily unavailable",
            _ => "Image provider request failed",
        };
        Self {
            reason: format!("{reason} (HTTP {status})"),
            http_status: Some(status),
            retryable: matches!(status, 408 | 429 | 500..=599),
            retry_after_seconds: after,
        }
    }
}

impl From<ToolError> for Failure {
    fn from(error: ToolError) -> Self {
        Self::terminal(error.to_string())
    }
}

struct Query {
    q: String,
    count: usize,
    market: Option<String>,
    domains: Vec<String>,
    timeout: Duration,
}

impl Query {
    fn parse(
        input: &Value,
        provider: Provider,
        response: ResponseLength,
    ) -> Result<Self, ToolError> {
        let q = required_str(input, "q")?.trim();
        if q.is_empty() || q.chars().count() > 10_000 {
            return Err(ToolError::invalid_input(
                "Image queries require 1–10,000 characters.",
            ));
        }
        if input.get("recency").is_some() || input.get("image").is_some() {
            return Err(ToolError::invalid_input(
                "Image lookup accepts text only. Use search_query for recent pages.",
            ));
        }
        let market = match input.get("locale") {
            None => None,
            Some(locale) if provider == Provider::DuckDuckGo => {
                Some(locale.as_str().and_then(web_search::ddg_region_param).ok_or_else(|| ToolError::invalid_input(
                    "Unsupported image locale. Use en-US, ja-JP, ko-KR, zh-CN, zh-HK, zh-TW or omit locale for the provider default."
                ))?)
            }
            Some(_) => return Err(ToolError::invalid_input("DeepSeek image search does not support a locale filter.")),
        };
        let count = response.requested_results(input)?;
        let timeout_ms = optional_u64(
            input,
            "timeout_ms",
            web::contract::DEFAULT_SEARCH_TIMEOUT_MS,
        )?;
        if !(1..=web::contract::MAX_SEARCH_TIMEOUT_MS).contains(&timeout_ms) {
            return Err(ToolError::invalid_input(format!(
                "Image timeout must be between 1 and {} ms.",
                web::contract::MAX_SEARCH_TIMEOUT_MS
            )));
        }
        let domains: Vec<String> = input
            .get("domains")
            .cloned()
            .map(serde_json::from_value)
            .transpose()
            .map_err(|_| ToolError::invalid_input("Image domains must be a list of domain names."))?
            .unwrap_or_default();
        if domains
            .iter()
            .any(|d| d.trim().is_empty() || d.contains(['/', '@', '?', '#']))
        {
            return Err(ToolError::invalid_input(
                "Use domain names without URL paths for image queries.",
            ));
        }
        Ok(Self {
            q: q.to_string(),
            count,
            market,
            domains,
            timeout: Duration::from_millis(timeout_ms),
        })
    }
}

fn admitted_url(raw: &str) -> Option<String> {
    let url = reqwest::Url::parse(raw).ok()?;
    (url.host_str().is_some()
        && matches!(url.scheme(), "http" | "https")
        && url.username().is_empty()
        && url.password().is_none())
    .then(|| url.to_string())
}

fn select_entries(
    entries: Vec<ImageResultEntry>,
    query: &Query,
    context: &ToolContext,
) -> Vec<ImageResultEntry> {
    let mut seen = HashSet::new();
    entries
        .into_iter()
        .filter_map(|mut entry| {
            entry.url = entry.url.as_deref().and_then(admitted_url);
            entry.original_url = entry.original_url.as_deref().and_then(admitted_url);
            entry.image = entry.image.as_deref().and_then(admitted_url);
            entry.thumbnail = entry.thumbnail.as_deref().and_then(admitted_url);
            if !query.domains.is_empty()
                && !entry
                    .url
                    .as_deref()
                    .is_some_and(|url| web_search::domain_matches(url, &query.domains))
            {
                return None;
            }
            let source = entry
                .url
                .as_ref()
                .or(entry.original_url.as_ref())
                .or_else(|| {
                    entry
                        .preview_lifetime_days
                        .is_none()
                        .then_some(entry.image.as_ref())
                        .flatten()
                })?;
            let key = entry
                .original_url
                .as_ref()
                .or(entry.image.as_ref())
                .unwrap_or(source);
            if !seen.insert(citations::normalize_http_url(key)?) {
                return None;
            }
            let citation =
                citations::register(&context.state_namespace, source, entry.title.as_deref())?;
            entry.url = entry.url.map(|_| citation.url);
            entry.ref_id = citation.ref_id;
            Some(entry)
        })
        .take(query.count)
        .collect()
}

pub(super) async fn run(
    inputs: &[Value],
    response: ResponseLength,
    context: &ToolContext,
) -> Result<Vec<ImageQueryResult>, ToolError> {
    let saved = if let Some(path) = context.image_search_path.clone() {
        codewhale_runtime::runtime_control::owner_work(move || {
            codewhale_runtime::config::Config::read_image_provider(Some(&path))
        })
        .await
        .map_err(|_| ToolError::invalid_input("Cannot read image search configuration."))?
    } else {
        context.image_search_provider.clone()
    };
    let provider = Provider::selected(saved.as_deref())?;
    let queries: Vec<_> = inputs
        .iter()
        .map(|q| Query::parse(q, provider, response))
        .collect::<Result<_, _>>()?;
    provider.authorize(context)?;
    let client = crate::platform_client_builder()
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(web::scrape::BROWSER_USER_AGENT)
        .build()
        .map_err(|_| ToolError::execution_failed("Could not initialize image search."))?;
    let transport = transport::Transport {
        client,
        context,
        provider,
        #[cfg(test)]
        endpoint: None,
    };
    Ok(run_batch(queries, &transport).await)
}

async fn run_batch(
    queries: Vec<Query>,
    transport: &transport::Transport<'_>,
) -> Vec<ImageQueryResult> {
    let context = transport.context;
    let provider = transport.provider;
    let mut stopped = false;
    let mut batch = Vec::new();
    for query in queries {
        let mut result = ImageQueryResult {
            query: query.q.clone(),
            operation: "image_query",
            source: provider.name(),
            market: query
                .market
                .clone()
                .unwrap_or_else(|| "provider_default".into()),
            status: "unsent",
            attempts: 0,
            failure: None,
            count: 0,
            results: Vec::new(),
        };
        if !stopped {
            let mut deadline = Instant::now() + query.timeout;
            if let Some(turn) = context.turn_deadline {
                deadline = deadline.min(turn);
            }
            let cancel = async {
                match context.cancel_token.as_ref() {
                    Some(token) => token.cancelled().await,
                    None => std::future::pending().await,
                }
            };
            let outcome = tokio::select! {
                biased;
                () = cancel => Err(Failure::terminal("Image search cancelled.")),
                () = tokio::time::sleep_until(deadline) => Err(Failure::terminal("Image search deadline expired.")),
                value = transport.attempt(&query, deadline, &mut result.attempts) => value,
            };
            match outcome {
                Ok(entries) => {
                    result.status = "completed";
                    result.results = select_entries(entries, &query, context);
                    result.count = result.results.len();
                }
                Err(failure) => {
                    if result.attempts > 0 {
                        result.status = "failed";
                    }
                    result.failure = Some(failure);
                    stopped = true;
                }
            }
        }
        batch.push(result);
    }
    batch
}

pub(super) fn compact(batch: &[ImageQueryResult]) -> Vec<Value> {
    batch.iter().map(|row|json!({"query":row.query,"source":row.source,"status":row.status,"count":row.count,"failure":row.failure,"attempts":row.attempts})).collect()
}

pub(super) fn recovery(batch: &[ImageQueryResult]) -> Option<Value> {
    let failed = batch.iter().find(|r| r.failure.is_some())?;
    let outstanding: Vec<_> = batch
        .iter()
        .enumerate()
        .filter(|(_, item)| item.status != "completed")
        .map(|(index, _)| index)
        .collect();
    let retry = failed.failure.as_ref().is_some_and(|f| f.retryable);
    let actions = if retry {
        "Retry failed queries after the indicated delay, change image provider in /search-provider, use web pages instead or skip."
    } else {
        "Change image provider in /search-provider, use web pages instead or skip."
    };
    let recovery = json!({"provider":failed.source,"operation":"image_query","failure":failed.failure,"outstanding_indices":outstanding,
        "action":format!("{actions} Ask first. Only resubmit outstanding image_query entries by zero-based index. Successful page searches do not replace missing images.")});
    Some(recovery)
}
