use axum::Router;
use axum::extract::Request;
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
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
    let mut hosts = request.headers().get_all(header::HOST).iter();
    let host = hosts.next().and_then(|v| v.to_str().ok());
    if hosts.next().is_some() || !host.is_some_and(host_is_loopback) {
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
    if value.contains('@') {
        return false;
    }
    let Ok(authority) = value.parse::<axum::http::uri::Authority>() else {
        return false;
    };
    let host = authority.host();
    if host.len() != value.len()
        && (!value
            .strip_prefix(host)
            .and_then(|suffix| suffix.strip_prefix(':'))
            .is_some_and(|port| !port.is_empty() && port.bytes().all(|byte| byte.is_ascii_digit()))
            || authority.port_u16().is_none())
    {
        return false;
    }
    if let Some(ipv6) = host.strip_prefix('[').and_then(|v| v.strip_suffix(']')) {
        return ipv6
            .parse::<std::net::Ipv6Addr>()
            .is_ok_and(|ip| ip.is_loopback());
    }
    host.eq_ignore_ascii_case("localhost")
        || host
            .parse::<std::net::Ipv4Addr>()
            .is_ok_and(|ip| ip.is_loopback())
}

#[cfg(test)]
mod tests {
    #[tokio::test]
    async fn only_an_unauthenticated_listener_requires_one_local_host() {
        use axum::http::{Request, StatusCode, header};
        use tower::ServiceExt;
        for unauthenticated in [true, false] {
            let app = super::guard(
                axum::Router::new().route("/", axum::routing::get(|| async { StatusCode::OK })),
                unauthenticated,
                &[],
            );
            for (hosts, expected) in [
                (vec![], StatusCode::MISDIRECTED_REQUEST),
                (vec!["example.com"], StatusCode::MISDIRECTED_REQUEST),
                (
                    vec!["localhost", "localhost"],
                    StatusCode::MISDIRECTED_REQUEST,
                ),
                (vec!["localhost:7878"], StatusCode::OK),
            ] {
                let mut request = Request::builder().uri("/");
                for host in hosts {
                    request = request.header(header::HOST, host);
                }
                let response = app
                    .clone()
                    .oneshot(request.body(axum::body::Body::empty()).unwrap())
                    .await
                    .unwrap();
                let expected = if unauthenticated {
                    expected
                } else {
                    StatusCode::OK
                };
                assert_eq!(response.status(), expected);
            }
        }
    }

    #[test]
    fn only_loopback_hosts_are_answered() {
        for host in ["127.0.0.1:7878", "LOCALHOST", "[::1]:7878", "127.0.0.2"] {
            assert!(super::host_is_loopback(host), "{host}");
        }
        for host in [
            "evil.example:7878",
            "127.0.0.1.evil.example",
            "10.0.0.1",
            "user@localhost:7878",
            "localhost:",
            "localhost:65536",
            "localhost:xyz",
            "localhost:80:80",
            "[::1]extra",
            "::1",
            "",
        ] {
            assert!(!super::host_is_loopback(host), "{host}");
        }
    }
}
