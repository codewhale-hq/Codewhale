use anyhow::{Result, ensure};
use reqwest::{Body, Request, Response, ResponseBuilderExt, header};

const REFUSAL: &str = "A plugin MCP response repeated its credential";

fn advance(prefix: &[usize], token: &[u8], mut matched: usize, byte: u8) -> usize {
    while matched > 0 && token[matched] != byte {
        matched = prefix[matched - 1];
    }
    matched + usize::from(token[matched] == byte)
}

fn checked_body(
    mut response: Response,
    token: Vec<u8>,
) -> impl futures_util::Stream<Item = std::io::Result<Vec<u8>>> {
    async_stream::try_stream! {
        let mut prefix = vec![0; token.len()];
        for index in 1..token.len() {
            prefix[index] = advance(&prefix, &token, prefix[index - 1], token[index]);
        }
        let mut matched = 0;
        while let Some(chunk) = response.chunk().await.map_err(std::io::Error::other)? {
            let mut bytes = token[..matched].to_vec();
            for byte in &chunk[..] {
                matched = advance(&prefix, &token, matched, *byte);
                if matched == token.len() {
                    Err(std::io::Error::other(REFUSAL))?;
                }
            }
            bytes.extend_from_slice(&chunk);
            bytes.truncate(bytes.len() - matched);
            if !bytes.is_empty() {
                yield bytes;
            }
        }
        if matched > 0 {
            yield token[..matched].to_vec();
        }
    }
}

pub(super) fn checked(request: &Request, response: Response) -> Result<Response> {
    let Some(token) = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|value| {
            value
                .as_bytes()
                .strip_prefix(b"Bearer ")
                .or_else(|| value.as_bytes().strip_prefix(b"DPoP "))
        })
        .filter(|value| !value.is_empty())
    else {
        return Ok(response);
    };
    ensure!(
        !response.headers().values().any(|value| value
            .as_bytes()
            .windows(token.len())
            .any(|part| part == token)),
        REFUSAL
    );
    let mut builder = http::Response::builder()
        .url(response.url().clone())
        .status(response.status())
        .version(response.version());
    *builder.headers_mut().expect("valid MCP response") = response.headers().clone();
    Ok(builder
        .body(Body::wrap_stream(checked_body(response, token.to_vec())))?
        .into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::stream;
    use reqwest::Url;

    fn request() -> Request {
        let mut request = Request::new(
            reqwest::Method::GET,
            Url::parse("https://example.invalid/mcp").unwrap(),
        );
        request.headers_mut().insert(
            header::AUTHORIZATION,
            header::HeaderValue::from_static("Bearer abcabca"),
        );
        request
    }

    fn response(chunks: Vec<&'static str>) -> Response {
        let stream = stream::iter(chunks.into_iter().map(Ok::<_, std::io::Error>));
        http::Response::builder()
            .body(Body::wrap_stream(stream))
            .unwrap()
            .into()
    }

    #[tokio::test]
    async fn repeated_credentials_are_withheld_across_chunk_boundaries_and_overlap() {
        let mut reply = checked(&request(), response(vec!["one\nabc", "abc", "a here"])).unwrap();
        assert_eq!(&reply.chunk().await.unwrap().unwrap()[..], b"one\n");
        let error = reply.chunk().await.unwrap_err();
        assert!(!format!("{error:#}").contains("abcabca"));
        let reply = checked(&request(), response(vec!["abca", "bc", "X", "abc"])).unwrap();
        assert_eq!(reply.text().await.unwrap(), "abcabcXabc");
    }

    #[test]
    fn a_session_id_cannot_repeat_the_grant() {
        let mut reply = response(vec!["ok"]);
        reply.headers_mut().insert(
            "mcp-session-id",
            header::HeaderValue::from_static("id-abcabca"),
        );
        assert!(checked(&request(), reply).is_err());
    }
}
