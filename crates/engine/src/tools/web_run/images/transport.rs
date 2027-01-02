use super::*;

pub(super) struct Transport<'a> {
    pub(super) client: reqwest::Client,
    pub(super) provider: Provider,
    pub(super) context: &'a ToolContext,
    #[cfg(test)]
    pub(super) endpoint: Option<&'a str>,
}

impl Transport<'_> {
    fn endpoint<'a>(&'a self, default: &'a str) -> &'a str {
        #[cfg(test)]
        if let Some(url) = self.endpoint {
            return url;
        }
        default
    }

    async fn response(
        &self,
        request: reqwest::RequestBuilder,
        limit: usize,
    ) -> Result<String, Failure> {
        self.provider.authorize(self.context)?;
        let response = request
            .send()
            .await
            .map_err(|_| Failure::terminal("Image provider connection failed."))?;
        let status = response.status();
        if !status.is_success() {
            let delay = crate::llm_client::extract_retry_after(response.headers())
                .map(|d| d.as_secs().saturating_add(u64::from(d.subsec_nanos() > 0)));
            let mut failure = Failure::http(status.as_u16(), delay);
            if crate::llm_client::server_refuses_retry(status.as_u16(), response.headers()) {
                failure.retryable = false;
            }
            return Err(failure);
        }
        adapter::read_bounded_response(response, self.context, limit)
            .await
            .map_err(|_| {
                Failure::terminal(
                    "Image search response could not be read within the capture limit.",
                )
            })
    }

    pub(super) async fn attempt(
        &self,
        query: &Query,
        deadline: Instant,
        attempts: &mut u8,
    ) -> Result<Vec<ImageResultEntry>, Failure> {
        loop {
            let result = match self.provider {
                Provider::DuckDuckGo => self.duckduckgo(query, attempts).await,
                Provider::DeepSeek => self.deepseek(query, attempts).await,
            };
            let Err(error) = &result else {
                return result;
            };
            if !error.retryable || *attempts >= 2 {
                return result;
            }
            let wait = Duration::from_secs(error.retry_after_seconds.unwrap_or(1));
            if wait >= deadline.saturating_duration_since(Instant::now()) {
                return result;
            }
            tokio::time::sleep(wait).await;
        }
    }

    async fn deepseek(
        &self,
        query: &Query,
        attempts: &mut u8,
    ) -> Result<Vec<ImageResultEntry>, Failure> {
        let key = if self.context.search_provider == SearchProvider::DeepSeek {
            deepseek::search_key(self.context)
        } else {
            let mut scoped = self.context.clone();
            scoped.search_api_key = None;
            deepseek::search_key(&scoped)
        }.ok_or_else(||Failure::terminal("DeepSeek images require a DeepSeek search key. Configure DEEPSEEK_API_KEY or choose DuckDuckGo Images."))?;
        self.provider.authorize(self.context)?;
        deepseek::acquire_slot().await;
        let request = self
            .client
            .post(self.endpoint(deepseek::SEARCH_ENDPOINT))
            .bearer_auth(key)
            .json(&json!({"type":"text_to_image","query":query.q,"count":query.count}));
        *attempts += 1;
        let text = self.response(request, 1024 * 1024).await?;
        let payload: DeepSeekResponse = serde_json::from_str(&text)
            .map_err(|_| Failure::terminal("DeepSeek returned invalid image search data."))?;
        Ok(payload.results.into_iter().map(Into::into).collect())
    }

    async fn duckduckgo(
        &self,
        query: &Query,
        attempts: &mut u8,
    ) -> Result<Vec<ImageResultEntry>, Failure> {
        let endpoint = self.endpoint("https://duckduckgo.com");
        let seed_url = reqwest::Url::parse_with_params(
            &format!("{endpoint}/"),
            [("q", query.q.as_str()), ("iax", "images"), ("ia", "images")],
        )
        .map_err(|_| Failure::terminal("Invalid image search endpoint."))?;
        let seed = self.client.get(seed_url).header(
            "Accept",
            "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8",
        );
        *attempts += 1;
        let seed = self.response(seed, web::fetch::HARD_MAX_BYTES).await?;
        let token = super::super::extract_duckduckgo_vqd(&seed)
            .ok_or_else(|| Failure::terminal("DuckDuckGo did not supply an image search token."))?;
        let mut url = reqwest::Url::parse_with_params(
            &format!("{endpoint}/i.js"),
            [
                ("o", "json"),
                ("q", query.q.as_str()),
                ("vqd", token.as_str()),
                ("p", "1"),
            ],
        )
        .map_err(|_| Failure::terminal("Invalid image search endpoint."))?;
        if let Some(market) = query.market.as_deref() {
            url.query_pairs_mut().append_pair("l", market);
        }
        let api = self
            .client
            .get(url)
            .header("Accept", "application/json")
            .header("Referer", "https://duckduckgo.com/");
        let text = self.response(api, 1024 * 1024).await?;
        let parsed: DuckDuckGoImageResponse = serde_json::from_str(&text)
            .map_err(|_| Failure::terminal("DuckDuckGo returned invalid image search data."))?;
        duckduckgo_entries(parsed, query.count, query.timeout, self.context)
            .await
            .map_err(Into::into)
    }
}

#[derive(Deserialize)]
struct DeepSeekResponse {
    results: Vec<DeepSeekResult>,
}

#[derive(Deserialize)]
pub(super) struct DeepSeekResult {
    url: String,
    title: Option<String>,
    image: DeepSeekImage,
}

#[derive(Deserialize)]
struct DeepSeekImage {
    url: Option<String>,
    thumbnail_url: Option<String>,
    originurl: Option<String>,
    alt: Option<String>,
}

impl From<DeepSeekResult> for ImageResultEntry {
    fn from(result: DeepSeekResult) -> Self {
        Self {
            ref_id: String::new(),
            image: result.image.url,
            thumbnail: result.image.thumbnail_url,
            original_url: result.image.originurl,
            title: result.title,
            url: Some(result.url),
            source: Some("deepseek_search".to_owned()),
            alt: result.image.alt,
            preview_lifetime_days: Some(7),
            width: None,
            height: None,
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
struct DuckDuckGoImageResponse {
    results: Vec<DuckDuckGoImageResult>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct DuckDuckGoImageResult {
    image: String,
    #[serde(default)]
    thumbnail: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    source: Option<String>,
    #[serde(default)]
    width: Option<u32>,
    #[serde(default)]
    height: Option<u32>,
}

async fn duckduckgo_entries(
    mut parsed: DuckDuckGoImageResponse,
    max_results: usize,
    timeout: Duration,
    context: &ToolContext,
) -> Result<Vec<ImageResultEntry>, ToolError> {
    if web::adapter::search_selected(context) {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Proposal {
            kind: String,
            entries: Vec<DuckDuckGoImageResult>,
            max_results: usize,
        }
        let mut urls = web_search::OpaqueUrls::default();
        let mut captured = parsed.clone();
        for entry in &mut captured.results {
            entry.image = urls.capture(&entry.image);
            if let Some(value) = entry.thumbnail.as_mut() {
                *value = urls.capture(value);
            }
            if let Some(value) = entry.url.as_mut() {
                *value = urls.capture(value);
            }
        }
        let proposal: Proposal = web::adapter::transform(
            crate::extension_host::StockOperation::WebImages,
            json!({"max_results":max_results,"parsed":captured}),
            context,
            timeout,
        )
        .await
        .map_err(ToolError::from)?;
        if proposal.kind != "web_images"
            || proposal.max_results != max_results
            || proposal.entries.len() > parsed.results.len()
        {
            return Err(ToolError::execution_failed(
                "Web Host returned inconsistent image candidates; no fallback was attempted",
            ));
        }
        parsed.results = proposal.entries;
        for entry in &mut parsed.results {
            entry.image = urls.restore(&entry.image).map_err(ToolError::from)?;
            if let Some(value) = entry.thumbnail.as_mut() {
                *value = urls.restore(value).map_err(ToolError::from)?;
            }
            if let Some(value) = entry.url.as_mut() {
                *value = urls.restore(value).map_err(ToolError::from)?;
            }
        }
    }

    Ok(parsed
        .results
        .into_iter()
        .filter(|item| !item.image.trim().is_empty())
        .map(|item| ImageResultEntry {
            ref_id: String::new(),
            image: Some(item.image),
            thumbnail: item.thumbnail,
            title: item.title,
            url: item.url,
            source: item.source,
            width: item.width,
            height: item.height,
            original_url: None,
            alt: None,
            preview_lifetime_days: None,
        })
        .collect())
}
