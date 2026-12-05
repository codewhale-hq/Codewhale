//! OpenCode Go's provider-owned transport roster.
//!
//! Reviewed against <https://opencode.ai/docs/go/#endpoints> on 2026-09-12.
//! Previously accepted Chat ids remain compatible absent explicit deprecation.
//! Membership proves a wire protocol, not live availability, limits or pricing.

/// Every documented Go wire id, in stable picker order.
#[must_use]
pub fn opencode_go_models() -> Vec<&'static str> {
    crate::catalog::reviewed::constants::OPENCODE_GO_MODELS.to_vec()
}

/// Canonicalize only IDs whose Go protocol is known. Unknown models cannot
/// silently fall through to Chat, another provider, or the default model.
#[must_use]
pub fn opencode_go_model_id(model: &str) -> Option<&'static str> {
    let resolved =
        crate::route::resolve_model(crate::ProviderKind::OpencodeGo, model, None).ok()?;
    crate::catalog::reviewed::constants::OPENCODE_GO_MODELS
        .iter()
        .copied()
        .find(|id| *id == resolved.wire_id)
}

/// The documented endpoint for a Go model, independent of stale catalog metadata.
#[must_use]
pub fn opencode_go_endpoint_key(model: &str) -> Option<&'static str> {
    let canonical = opencode_go_model_id(model)?;
    crate::catalog::reviewed::reviewed_transport("opencode-go", canonical)
        .map(|row| row.endpoint_key.as_str())
}

pub fn opencode_go_listing_base_url(base: &str) -> &str {
    let official = url::Url::parse(base).is_ok_and(|url| {
        url.scheme() == "https"
            && url.host_str() == Some("opencode.ai")
            && url.port_or_known_default() == Some(443)
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none()
            && matches!(
                url.path().trim_end_matches('/'),
                "/zen/go/v1" | "/inference/go/v1"
            )
    });
    if official {
        "https://opencode.ai/inference/go/v1"
    } else {
        base
    }
}

pub fn opencode_go_dispatch_base_url(connection: &str, advertised: &str) -> Option<String> {
    let listing = url::Url::parse(opencode_go_listing_base_url(connection)).ok()?;
    let endpoint = url::Url::parse(advertised).ok()?;
    let path = listing.path().trim_end_matches('/');
    let prefix = path.strip_suffix("/v1").unwrap_or(path);
    if listing.origin() != endpoint.origin()
        || !matches!(endpoint.scheme(), "http" | "https")
        || !endpoint.username().is_empty()
        || endpoint.password().is_some()
        || endpoint.query().is_some()
        || endpoint.fragment().is_some()
        || advertised.contains(['%', '\\'])
        || !(endpoint.path() == prefix
            || endpoint
                .path()
                .strip_prefix(prefix)
                .is_some_and(|path| path.starts_with('/')))
    {
        return None;
    }
    Some(endpoint.as_str().trim_end_matches('/').to_owned())
}
