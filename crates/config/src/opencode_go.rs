//! OpenCode Go's transport roster.
//!
//! The published model list names each model's protocol and wins. The reviewed
//! roster, checked against <https://opencode.ai/docs/go/#endpoints> on
//! 2026-09-12, covers models no published list describes.
//! Membership proves a wire protocol, not live availability, limits or pricing.

use std::collections::BTreeMap;
use std::sync::{PoisonError, RwLock};

static PUBLISHED: RwLock<BTreeMap<String, &'static str>> = RwLock::new(BTreeMap::new());

/// Replace the models and protocols taken from the published model list.
pub fn publish_opencode_go_roster(rows: impl IntoIterator<Item = (String, &'static str)>) {
    *PUBLISHED.write().unwrap_or_else(PoisonError::into_inner) = rows.into_iter().collect();
}

fn published(model: &str) -> Option<(String, &'static str)> {
    let roster = PUBLISHED.read().unwrap_or_else(PoisonError::into_inner);
    roster
        .get_key_value(model)
        .or_else(|| {
            let mut matches = roster
                .iter()
                .filter(|(id, _)| id.eq_ignore_ascii_case(model));
            matches.next().filter(|_| matches.next().is_none())
        })
        .map(|(id, key)| (id.clone(), *key))
}

pub(crate) fn published_opencode_go_model_id(model: &str) -> Option<String> {
    published(model).map(|(id, _)| id)
}

/// The Go protocol for the AI SDK package a published row names.
#[must_use]
pub fn opencode_go_endpoint_key_for_npm(npm: Option<&str>) -> Option<&'static str> {
    match crate::route::opencode_zen_endpoint_key_for_npm(npm) {
        "google" => Some("generate-content"),
        "unproven" => None,
        key => Some(key),
    }
}

/// Every reviewed Go wire id, in stable picker order.
#[must_use]
pub fn opencode_go_models() -> Vec<&'static str> {
    crate::catalog::reviewed::constants::OPENCODE_GO_MODELS.to_vec()
}

/// Canonicalize only IDs whose Go protocol is known. Unknown models cannot
/// silently fall through to Chat, another provider, or the default model.
#[must_use]
pub fn opencode_go_model_id(model: &str) -> Option<String> {
    let wire_id = crate::route::resolve_model(crate::ProviderKind::OpencodeGo, model, None)
        .ok()?
        .wire_id;
    (published(&wire_id).is_some()
        || crate::catalog::reviewed::constants::OPENCODE_GO_MODELS.contains(&wire_id.as_str()))
    .then_some(wire_id)
}

/// The published or reviewed endpoint for a Go model.
#[must_use]
pub fn opencode_go_endpoint_key(model: &str) -> Option<&'static str> {
    let canonical = opencode_go_model_id(model)?;
    if let Some((_, key)) = published(&canonical) {
        return Some(key);
    }
    crate::catalog::reviewed::reviewed_transport("opencode-go", &canonical)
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
