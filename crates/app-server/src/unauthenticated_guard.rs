use axum::Router;
use axum::extract::Request;
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use std::net::IpAddr;
use std::sync::Arc;

/// Guard a listener that runs without authentication: only loopback `Host`
/// values, and only browser pages it serves itself or that the user listed
/// with `--cors-origin`. Programs that send no browser headers are unaffected.
pub(crate) fn guard(app: Router, unauthenticated: bool, cors_origins: &[String]) -> Router {
    if !unauthenticated {
        return app;
    }
    let trusted: Arc<[HeaderValue]> = cors_origins
        .iter()
        .filter_map(|origin| HeaderValue::from_str(origin.trim()).ok())
        .collect();
    app.layer(middleware::from_fn(move |request: Request, next: Next| {
        let trusted = Arc::clone(&trusted);
        async move { check(&trusted, request, next).await }
    }))
}

async fn check(trusted: &[HeaderValue], request: Request, next: Next) -> Response {
    let host = request
        .headers()
        .get(header::HOST)
        .and_then(|value| value.to_str().ok());
    if !host.is_none_or(host_is_loopback) {
        return (
            StatusCode::MISDIRECTED_REQUEST,
            "This unauthenticated Runtime only answers requests addressed to 127.0.0.1, ::1 or localhost.",
        )
            .into_response();
    }
    if !page_is_trusted(trusted, host, &request) {
        return (
            StatusCode::FORBIDDEN,
            "This unauthenticated Runtime refuses requests from other web pages. Start it with authentication, or allow the page with --cors-origin.",
        )
            .into_response();
    }
    next.run(request).await
}

fn page_is_trusted(trusted: &[HeaderValue], host: Option<&str>, request: &Request) -> bool {
    let mut origins = request.headers().get_all(header::ORIGIN).iter().peekable();
    if origins.peek().is_some() {
        return origins.all(|origin| {
            trusted.contains(origin)
                || host.is_some_and(|host| {
                    origin
                        .to_str()
                        .ok()
                        .and_then(|origin| origin.strip_prefix("http://"))
                        .is_some_and(|authority| authority.eq_ignore_ascii_case(host))
                })
        });
    }
    came_from_here(request.headers()) || opens_a_page(request)
}

fn came_from_here(headers: &HeaderMap) -> bool {
    headers
        .get_all("sec-fetch-site")
        .iter()
        .all(|site| site == "same-origin" || site == "none")
}

fn opens_a_page(request: &Request) -> bool {
    matches!(*request.method(), Method::GET | Method::HEAD)
        && !request.uri().path().starts_with("/v1/")
        && request
            .headers()
            .get("sec-fetch-mode")
            .is_some_and(|mode| mode == "navigate")
}

pub(crate) fn host_is_loopback(value: &str) -> bool {
    let host = match value.strip_prefix('[') {
        Some(rest) => rest.split_once(']').map_or(rest, |(host, _)| host),
        None => value.rsplit_once(':').map_or(value, |(host, _)| host),
    };
    host.eq_ignore_ascii_case("localhost")
        || host
            .parse::<IpAddr>()
            .is_ok_and(|address| address.is_loopback())
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_loopback_hosts_are_answered() {
        for host in ["127.0.0.1:7878", "LOCALHOST", "[::1]:7878", "127.0.0.2"] {
            assert!(super::host_is_loopback(host), "{host}");
        }
        for host in [
            "evil.example:7878",
            "127.0.0.1.evil.example",
            "10.0.0.1",
            "",
        ] {
            assert!(!super::host_is_loopback(host), "{host}");
        }
    }
}
