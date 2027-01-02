use std::io::Read;
use std::time::Duration;

use anyhow::{Context, Result};
use reqwest::Url;

use super::{
    CloudRequest, CloudResponse, CloudTransport, CloudTransportError, HttpMethod,
    MAX_FILE_DOWNLOAD_BYTES,
    settings_sync::{ENGINE_SETTINGS_PATH, MAX_ANSWER_BYTES, Precondition},
    validate_account_file_id, validate_resource_id,
};

const MAX_RESPONSE_BYTES: u64 = 256 * 1024;
const SETTINGS_TIMEOUT: Duration = Duration::from_secs(8);

fn waits_for_a_computer(request: &CloudRequest) -> bool {
    let computer = request.path.strip_prefix("/api/computers/");
    let id = match request.method {
        HttpMethod::Post if request.path == "/api/cloud-sessions" => return true,
        HttpMethod::Post => computer.and_then(|path| {
            path.strip_suffix("/start")
                .or_else(|| path.strip_suffix("/pause"))
        }),
        HttpMethod::Delete => computer,
        _ => None,
    };
    id.is_some_and(|id| validate_resource_id(id, "Computer").is_ok())
}

#[derive(Clone)]
pub(super) struct ReqwestTransport {
    base: Url,
    client: reqwest::blocking::Client,
}

impl ReqwestTransport {
    pub(super) fn new(base: Url) -> Result<Self> {
        let client = codewhale_release::platform_blocking_http_client_builder()
            .connect_timeout(Duration::from_secs(8))
            .timeout(Duration::from_secs(30))
            // Never replay bearer tokens or provider-key request bodies to a
            // redirect target. The control-plane origin is an explicit trust
            // boundary, so redirects are treated as ordinary non-2xx replies.
            .redirect(reqwest::redirect::Policy::none())
            .user_agent(concat!("codewhale/", env!("CARGO_PKG_VERSION")))
            .build()
            .context("failed to initialize the Codewhale account HTTP client")?;
        Ok(Self { base, client })
    }

    pub(super) fn prepare(
        &self,
        request: CloudRequest,
        key: Option<&str>,
    ) -> Result<(reqwest::blocking::Request, u64)> {
        let url = self
            .base
            .join(request.path.trim_start_matches('/'))
            .context("failed to construct the Codewhale account request URL")?;
        let file_download = request.method == HttpMethod::Get
            && url
                .path()
                .strip_prefix("/v1/files/")
                .and_then(|path| path.strip_suffix("/content"))
                .is_some_and(|id| validate_account_file_id(id).is_ok());
        let max_response_bytes = if request.method == HttpMethod::Get
            && matches!(
                request.path.as_str(),
                "/api/account/model-api" | "/v1/models"
            ) {
            4 * 1024 * 1024
        } else if file_download {
            MAX_FILE_DOWNLOAD_BYTES
        } else if matches!(request.method, HttpMethod::Get | HttpMethod::Post)
            && request
                .path
                .strip_prefix("/v1/threads/")
                .and_then(|path| path.strip_suffix("/computer"))
                .is_some_and(|id| validate_resource_id(id, "Conversation").is_ok())
        {
            16 * 1024 * 1024 + 64 * 1024
        } else if request.path == ENGINE_SETTINGS_PATH {
            MAX_ANSWER_BYTES as u64
        } else {
            MAX_RESPONSE_BYTES
        };
        let method = match request.method {
            HttpMethod::Get => reqwest::Method::GET,
            HttpMethod::Post => reqwest::Method::POST,
            HttpMethod::Patch => reqwest::Method::PATCH,
            HttpMethod::Put => reqwest::Method::PUT,
            HttpMethod::Delete => reqwest::Method::DELETE,
        };
        let mut builder = self.client.request(method, url).header(
            reqwest::header::ACCEPT,
            if file_download {
                "application/octet-stream"
            } else {
                "application/json"
            },
        );
        // Hosted launch and computer start, pause and delete wait for the
        // provider. Their HTTP deadline is separate from the guest's bounded
        // trial runtime.
        if waits_for_a_computer(&request) {
            builder = builder.timeout(Duration::from_secs(600));
        } else if request.path == ENGINE_SETTINGS_PATH {
            builder = builder.timeout(SETTINGS_TIMEOUT);
        }
        if let Some(token) = request.bearer {
            builder = builder.bearer_auth(token);
        }
        if let Some(key) = key {
            builder = builder.header("Idempotency-Key", key);
        }
        if let Some(body) = request.body {
            builder = builder
                .header(reqwest::header::CONTENT_TYPE, "application/json")
                .body(body);
        }
        let request = builder
            .build()
            .context("failed to build the Codewhale account request")?;
        Ok((request, max_response_bytes))
    }

    fn send(
        &self,
        request: reqwest::blocking::Request,
        max_response_bytes: u64,
    ) -> Result<CloudResponse> {
        let plugin_policy = *request.method() == reqwest::Method::GET
            && request.url().path().starts_with("/api/organizations/")
            && request.url().path().ends_with("/plugin-policy");
        let response = self.client.execute(request).map_err(|source| {
            CloudTransportError::new("could not reach the Codewhale service", source)
        })?;
        let status = response.status().as_u16();
        if plugin_policy && status != 200 {
            return Ok(CloudResponse {
                status,
                body: Vec::new(),
                retry_after: None,
            });
        }
        let retry_after = response
            .headers()
            .get(reqwest::header::RETRY_AFTER)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.trim().parse::<u64>().ok());
        let mut body = Vec::new();
        response
            .take(max_response_bytes + 1)
            .read_to_end(&mut body)
            .map_err(|source| {
                CloudTransportError::new("failed to read the Codewhale service response", source)
            })?;
        if body.len() as u64 > max_response_bytes {
            return Err(CloudTransportError::new(
                "The Codewhale service returned an unexpectedly large response",
                std::io::Error::other("response exceeded the account API size limit"),
            )
            .into());
        }
        Ok(CloudResponse {
            status,
            body,
            retry_after,
        })
    }
}

impl CloudTransport for ReqwestTransport {
    fn execute(&self, request: CloudRequest) -> Result<CloudResponse> {
        self.execute_with_key(request, None)
    }

    fn execute_with_key(&self, request: CloudRequest, key: Option<&str>) -> Result<CloudResponse> {
        let (request, max_response_bytes) = self.prepare(request, key)?;
        self.send(request, max_response_bytes)
    }

    fn execute_if(
        &self,
        request: CloudRequest,
        precondition: Precondition,
    ) -> Result<CloudResponse> {
        let (mut request, max_response_bytes) = self.prepare(request, None)?;
        let (name, value) = match precondition {
            Precondition::Revision(revision) => {
                (reqwest::header::IF_MATCH, format!("\"{revision}\""))
            }
            Precondition::NothingSaved => (reqwest::header::IF_NONE_MATCH, "*".to_string()),
        };
        request.headers_mut().insert(name, value.parse()?);
        self.send(request, max_response_bytes)
    }
}
