use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Result, ensure};
use chrono::{DateTime, Utc};
use codewhale_account_cli::connectors::ConnectorToken;
use parking_lot::RwLock;

const TROUBLE_LASTS: Duration = Duration::from_secs(600);
const GRANT_PATH: &str = "/api/plugins/mcp";
const MAX_REVISION_CHARS: usize = 200;

pub struct AccountGrantRequest {
    pub url: String,
    pub token: ConnectorToken,
    pub expires_at: String,
    pub revision: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountGrantReceipt {
    pub revision: String,
    pub expires_at: String,
}

pub(super) struct HeldGrant {
    pub(super) issuance: u64,
    pub(super) url: String,
    pub(super) token: ConnectorToken,
    pub(super) receipt: AccountGrantReceipt,
    expires: DateTime<Utc>,
}

struct Trouble {
    identity: String,
    text: String,
    seen: Instant,
}

#[derive(Default)]
struct Shared {
    grant: RwLock<Option<Arc<HeldGrant>>>,
    trouble: RwLock<Option<Trouble>>,
}

#[derive(Clone, Default)]
pub struct AccountGrants(Arc<Shared>);

impl AccountGrants {
    pub fn put(&self, request: AccountGrantRequest) -> Result<AccountGrantReceipt> {
        let url = reqwest::Url::parse(&request.url).ok();
        ensure!(
            url.as_ref().is_some_and(|url| {
                url.as_str() == request.url
                    && url.path() == GRANT_PATH
                    && url.query().is_none()
                    && url.fragment().is_none()
                    && url.username().is_empty()
                    && url.password().is_none()
                    && (url.scheme() == "https"
                        || (url.scheme() == "http" && super::is_loopback(url)))
            }),
            "url must be an https address (or a loopback one) whose path is {GRANT_PATH}"
        );
        ensure!(
            is_connector_key(&request.token),
            "token is not a connector key"
        );
        ensure!(
            !request.revision.is_empty()
                && request.revision.chars().count() <= MAX_REVISION_CHARS
                && request
                    .revision
                    .chars()
                    .all(|character| !character.is_control() && !character.is_whitespace()),
            "revision must be 1 to {MAX_REVISION_CHARS} visible characters"
        );
        let expires = DateTime::parse_from_rfc3339(&request.expires_at)
            .map(|expires| expires.with_timezone(&Utc))
            .ok()
            .filter(|expires| *expires > Utc::now());
        let Some(expires) = expires else {
            anyhow::bail!("expires_at must be an RFC 3339 time in the future");
        };
        let receipt = AccountGrantReceipt {
            revision: request.revision,
            expires_at: request.expires_at,
        };
        static NEXT_ISSUANCE: AtomicU64 = AtomicU64::new(1);
        *self.0.grant.write() = Some(Arc::new(HeldGrant {
            issuance: NEXT_ISSUANCE.fetch_add(1, Ordering::Relaxed),
            url: request.url,
            token: request.token,
            receipt: receipt.clone(),
            expires,
        }));
        Ok(receipt)
    }

    pub fn remove(&self, revision: &str) -> bool {
        let mut grant = self.0.grant.write();
        let held = grant
            .as_ref()
            .is_some_and(|held| held.receipt.revision == revision && held.expires > Utc::now());
        if held {
            *grant = None;
        }
        held
    }

    pub fn clear(&self) {
        *self.0.grant.write() = None;
        *self.0.trouble.write() = None;
    }

    pub(super) fn live(&self) -> Option<Arc<HeldGrant>> {
        self.0
            .grant
            .read()
            .as_ref()
            .filter(|held| held.expires > Utc::now())
            .cloned()
    }

    pub(super) fn drop_held(&self, rejected: &Arc<HeldGrant>) {
        let mut grant = self.0.grant.write();
        if grant
            .as_ref()
            .is_some_and(|held| Arc::ptr_eq(held, rejected))
        {
            *grant = None;
        }
    }

    pub(super) fn note(&self, identity: &str, problem: Option<&str>) {
        let mut trouble = self.0.trouble.write();
        match problem {
            Some(text) => {
                *trouble = Some(Trouble {
                    identity: identity.to_owned(),
                    text: text.to_owned(),
                    seen: Instant::now(),
                });
            }
            None if trouble
                .as_ref()
                .is_some_and(|known| known.identity == identity) =>
            {
                *trouble = None;
            }
            None => {}
        }
    }

    pub(super) fn trouble(&self, identity: Option<&str>) -> Option<String> {
        self.0
            .trouble
            .read()
            .as_ref()
            .filter(|known| {
                identity.is_none_or(|identity| known.identity == identity)
                    && known.seen.elapsed() < TROUBLE_LASTS
            })
            .map(|known| known.text.clone())
    }
}

fn is_connector_key(token: &str) -> bool {
    let Some((id, secret)) = token
        .strip_prefix("cwc_key_")
        .and_then(|rest| rest.split_once('_'))
    else {
        return false;
    };
    id.len() == 24
        && id.bytes().all(|byte| byte.is_ascii_hexdigit())
        && secret.len() == 43
        && secret
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(change: impl FnOnce(&mut AccountGrantRequest)) -> AccountGrantRequest {
        let mut request = AccountGrantRequest {
            url: "https://api.example/api/plugins/mcp".into(),
            token: ConnectorToken::new(format!(
                "cwc_key_{}_{}",
                "0a".repeat(12),
                "a-_9".repeat(11)
            )),
            expires_at: (Utc::now() + chrono::Duration::hours(1)).to_rfc3339(),
            revision: "key_1".into(),
        };
        request.token.truncate(8 + 24 + 1 + 43);
        change(&mut request);
        request
    }

    #[test]
    fn a_grant_is_held_until_replaced_removed_or_expired() {
        let grants = AccountGrants::default();
        assert!(grants.live().is_none());
        assert_eq!(grants.put(request(|_| {})).unwrap().revision, "key_1");
        grants
            .put(request(|request| request.revision = "key_2".into()))
            .unwrap();
        assert!(!grants.remove("key_1"));
        assert_eq!(grants.live().unwrap().receipt.revision, "key_2");
        assert!(grants.remove("key_2"));
        assert!(!grants.remove("key_2"));
        assert!(grants.live().is_none());
        grants
            .put(request(|request| {
                request.expires_at = (Utc::now() + chrono::Duration::milliseconds(40)).to_rfc3339();
            }))
            .unwrap();
        std::thread::sleep(Duration::from_millis(60));
        assert!(grants.live().is_none());
        assert!(!grants.remove("key_1"));
    }

    #[test]
    fn a_grant_that_does_not_look_right_changes_nothing() {
        let grants = AccountGrants::default();
        grants.put(request(|_| {})).unwrap();
        type Change = Box<dyn FnOnce(&mut AccountGrantRequest)>;
        let changes: Vec<Change> = vec![
            Box::new(|r| r.url = "http://api.example/api/plugins/mcp".into()),
            Box::new(|r| r.url = "https://api.example/api/connectors/mcp".into()),
            Box::new(|r| r.url = "https://api.example/api/plugins/mcp/".into()),
            Box::new(|r| r.url = "https://api.example/api/plugins/mcp?a=1".into()),
            Box::new(|r| r.url = "https://user@api.example/api/plugins/mcp".into()),
            Box::new(|r| r.url = "https://api.example/x/../api/plugins/mcp".into()),
            Box::new(|r| r.url = String::new()),
            Box::new(|r| r.token = ConnectorToken::new("sk-other".into())),
            Box::new(|r| r.token.push('A')),
            Box::new(|r| r.revision = String::new()),
            Box::new(|r| r.revision = "a b".into()),
            Box::new(|r| r.revision = "x".repeat(201)),
            Box::new(|r| r.expires_at = "tomorrow".into()),
            Box::new(|r| r.expires_at = "2020-01-01T00:00:00Z".into()),
        ];
        for (index, change) in changes.into_iter().enumerate() {
            let error = grants.put(request(change)).unwrap_err().to_string();
            assert!(!error.contains("cwc_key_"), "case {index}: {error}");
            assert_eq!(grants.live().unwrap().receipt.revision, "key_1");
        }
        for local in [
            "http://127.0.0.1:9/api/plugins/mcp",
            "http://[::1]:9/api/plugins/mcp",
        ] {
            grants
                .put(request(|request| request.url = local.into()))
                .unwrap();
        }
    }
}
