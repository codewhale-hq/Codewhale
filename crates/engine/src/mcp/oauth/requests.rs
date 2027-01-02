use super::*;

pub(super) async fn read_body(mut response: reqwest::Response) -> Result<Vec<u8>> {
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|error| anyhow!(error))? {
        if chunk.len() > MAX_OAUTH_HTTP_RESPONSE_BODY_BYTES - body.len() {
            return Err(anyhow!(
                "OAuth HTTP response body exceeds {MAX_OAUTH_HTTP_RESPONSE_BODY_BYTES} bytes"
            ));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

impl OAuthHttpClient for RecordingOAuthHttpClient {
    fn execute(&self, request: OAuthHttpRequest) -> OAuthHttpClientFuture<'_> {
        Box::pin(async move {
            let OAuthHttpRequest {
                request,
                timeout,
                redirect_policy,
                ..
            } = request;
            let is_token_request = request.method() == reqwest::Method::POST;
            let mut request = reqwest::Request::try_from(request)
                .map_err(|error| Box::new(error) as OAuthHttpClientError)?;
            if let Some(timeout) = timeout {
                *request.timeout_mut() = Some(timeout);
            }

            let mut retried = false;
            loop {
                let mut attempt = request
                    .try_clone()
                    .context("OAuth body cannot be replayed")?;
                let proof = if let Some(proof) = self.proof.get()
                    && proof.sign_token(&mut attempt)?
                {
                    Some(proof)
                } else {
                    None
                };
                let response = self
                    .client
                    .execute(
                        attempt,
                        !is_token_request
                            && matches!(redirect_policy, OAuthHttpRedirectPolicy::Follow),
                    )
                    .await
                    .map_err(|error| -> OAuthHttpClientError { error.into() })?;
                let status = response.status();
                let version = response.version();
                let headers = response.headers().clone();

                let body = read_body(response).await?;
                if let Some(proof) = proof
                    && proof.token_response(status, &headers, &body)?
                {
                    if retried {
                        return Err(anyhow!("Repeated DPoP token challenge").into());
                    }
                    retried = true;
                    continue;
                }
                if is_token_request {
                    *self
                        .last_token_response
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner) =
                        Some(TokenEndpointReceipt::from_response(status, &headers, &body));
                }
                let mut builder = oauth2::http::Response::builder()
                    .status(status)
                    .version(version);
                for (name, value) in &headers {
                    builder = builder.header(name, value);
                }
                return builder
                    .body(body)
                    .map_err(|error| Box::new(error) as OAuthHttpClientError);
            }
        })
    }
}
