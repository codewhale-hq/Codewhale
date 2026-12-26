use std::io::Read;

use anyhow::Result;

use super::OAUTH_RESPONSE_BODY_LIMIT;

#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub(super) struct TemporaryOAuthFailure(pub(super) String);

pub(super) fn oauth_status_failure(status: u16, message: String) -> anyhow::Error {
    if status == 429 || status >= 500 {
        TemporaryOAuthFailure(message).into()
    } else {
        anyhow::Error::msg(message)
    }
}

#[derive(Debug, thiserror::Error)]
#[error(
    "Signed out locally, but remote revocation was not confirmed. Disconnect Codewhale in ChatGPT Settings to end the renewable session."
)]
pub struct RemoteRevocationUnconfirmed;

pub fn oauth_failure_is_temporary(error: &anyhow::Error) -> bool {
    error
        .chain()
        .any(|cause| cause.is::<TemporaryOAuthFailure>() || cause.is::<reqwest::Error>())
}

pub(super) fn parse_oauth_json<T: serde::de::DeserializeOwned>(
    response: reqwest::blocking::Response,
    operation: &str,
) -> Result<(reqwest::StatusCode, T)> {
    let status = response.status();
    let mut reader = response.take(OAUTH_RESPONSE_BODY_LIMIT + 1);
    let mut body = Vec::new();
    reader
        .read_to_end(&mut body)
        .map_err(|error| TemporaryOAuthFailure(format!("reading {operation} response: {error}")))?;
    let truncated = body.len() as u64 > OAUTH_RESPONSE_BODY_LIMIT;
    if truncated {
        body.truncate(OAUTH_RESPONSE_BODY_LIMIT as usize);
    }
    let parsed = serde_json::from_slice(&body).map_err(|_| {
        let limit = if truncated {
            " (body exceeded the 64 KiB diagnostic limit)"
        } else {
            ""
        };
        oauth_status_failure(
            status.as_u16(),
            format!("{operation} returned HTTP {status}; expected JSON{limit}"),
        )
    })?;
    Ok((status, parsed))
}
