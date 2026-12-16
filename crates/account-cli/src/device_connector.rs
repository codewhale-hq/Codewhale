use std::time::Instant;

use chrono::Utc;
use codewhale_secrets::account::AccountEnrollmentReceipt;
use zeroize::Zeroizing;

use super::*;

pub mod runner;

pub const ACCOUNT_CONNECTOR_URL: &str = "https://api.codewhale.net/api/plugins/mcp";

#[derive(Clone, PartialEq, Eq)]
pub struct ConnectorOwner {
    profile: String,
    account_id: String,
    session_id: String,
    device_id: String,
    enrollment_id: String,
    receipt: AccountEnrollmentReceipt,
    key_id: String,
}

impl ConnectorOwner {
    pub fn approval_id(&self) -> String {
        let binding = serde_json::to_vec(&(
            "codewhale-connector-owner-v1",
            &self.profile,
            &self.account_id,
            &self.session_id,
            &self.device_id,
            &self.enrollment_id,
            &self.key_id,
            &self.receipt,
        ))
        .expect("connector identity contains only strings and integers");
        codewhale_runtime::hashing::sha256_hex(binding)
    }
}

pub struct ConnectorAccess {
    owner: ConnectorOwner,
    token: Zeroizing<String>,
    expires_at: i64,
    deadline: Instant,
}

#[derive(Debug)]
pub struct ConnectorDenied;

impl std::fmt::Display for ConnectorDenied {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("The Codewhale account connector needs approval.")
    }
}

impl std::error::Error for ConnectorDenied {}

fn proof_error(error: anyhow::Error) -> anyhow::Error {
    if error
        .downcast_ref::<CloudHttpError>()
        .is_some_and(|http| matches!(http.status, 401 | 403))
    {
        ConnectorDenied.into()
    } else {
        unavailable()
    }
}

fn unavailable() -> anyhow::Error {
    anyhow!("The Codewhale account connector is unavailable. Check the signed-in device.")
}

impl ConnectorAccess {
    pub fn expires_at(&self) -> i64 {
        self.expires_at
    }

    pub fn bearer(&self, client: &AccountClient, target_url: &str) -> Result<&str> {
        self.for_owner(target_url, client.connector_owner()?.as_ref())
    }

    fn for_owner(&self, target_url: &str, current: Option<&ConnectorOwner>) -> Result<&str> {
        if target_url != ACCOUNT_CONNECTOR_URL
            || current != Some(&self.owner)
            || self.expires_at <= Utc::now().timestamp()
            || Instant::now() >= self.deadline
        {
            return Err(unavailable());
        }
        Ok(self.token.as_str())
    }
}

impl AccountClient {
    pub fn connector_owner(&self) -> Result<Option<ConnectorOwner>> {
        self.client()
            .connector_slot(&self.profile, &self.api_base)
            .map(|slot| slot.map(|(owner, _)| owner))
            .map_err(|_| unavailable())
    }

    pub fn connector_access(
        &self,
        owner: &ConnectorOwner,
        target_url: &str,
    ) -> Result<ConnectorAccess> {
        self.client()
            .acquire_connector(&self.profile, &self.api_base, owner, target_url, || {
                self.fresh_auth(None)
            })
    }
}

impl<T: CloudTransport> CloudClient<'_, T> {
    fn connector_slot(
        &self,
        profile: &str,
        api_base: &str,
    ) -> Result<Option<(ConnectorOwner, AccountSessionSnapshot)>> {
        if api_base != DEFAULT_API_BASE {
            return Ok(None);
        }
        let snapshot = self.account_store.snapshot()?;
        let Some(access) = snapshot.device_access_for_renewal()? else {
            return Ok(None);
        };
        let (Some(enrollment_id), Some(receipt)) =
            (access.enrollment_id, access.enrollment_receipt)
        else {
            return Ok(None);
        };
        let now = Utc::now().timestamp();
        if snapshot
            .load()?
            .is_none_or(|stored| stored.api_base != DEFAULT_API_BASE)
            || access.device_id != self.account_store.device_id()?
            || receipt.approved_at > now + 30
            || receipt.approved_at <= now - 90 * 86400
        {
            return Ok(None);
        }
        let owner = ConnectorOwner {
            profile: profile.into(),
            account_id: access.account_id,
            session_id: access.session_id,
            device_id: access.device_id,
            enrollment_id,
            receipt,
            key_id: access.api_key_id,
        };
        Ok(Some((owner, snapshot)))
    }

    fn acquire_connector(
        &self,
        profile: &str,
        api_base: &str,
        expected: &ConnectorOwner,
        target_url: &str,
        fresh: impl FnOnce() -> Result<Option<AccountAuthLease>>,
    ) -> Result<ConnectorAccess> {
        let current = || {
            let (owner, snapshot) = self
                .connector_slot(profile, api_base)
                .map_err(|_| unavailable())?
                .ok_or_else(unavailable)?;
            if owner != *expected {
                return Err(unavailable());
            }
            Ok(snapshot)
        };
        if target_url != ACCOUNT_CONNECTOR_URL {
            return Err(unavailable());
        }
        current()?;
        let lease = fresh().map_err(proof_error)?.ok_or_else(unavailable)?;
        let revision = lease.snapshot.fingerprint();
        if current()?.fingerprint() != revision {
            return Err(unavailable());
        }
        let previous = lease
            .snapshot
            .device_access()
            .map_err(|_| unavailable())?
            .ok_or_else(unavailable)?;
        let (token, expires_at) = self
            .scoped_connector_proof(&lease.bundle, &previous)
            .map_err(proof_error)?;
        if current()?.fingerprint() != revision {
            return Err(unavailable());
        }
        let remaining = expires_at - Utc::now().timestamp();
        if !(1..=300).contains(&remaining) {
            return Err(unavailable());
        }
        Ok(ConnectorAccess {
            owner: expected.clone(),
            token,
            expires_at,
            deadline: Instant::now() + Duration::from_secs(remaining as u64),
        })
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::sync::Arc;

    use codewhale_secrets::InMemoryKeyringStore;
    use codewhale_secrets::account::{AccountDeviceAccess, AccountSession};
    use serde_json::{Value, json};

    use super::*;

    const KEY: &str = "0123456789abcdef01234567";
    const ENROLLMENT: &str = "a38e17b6-cd6a-4489-b2b8-06cc761026c4";

    struct FakeTransport {
        status: u16,
        reply: Value,
        requests: RefCell<Vec<CloudRequest>>,
        on_issue: Option<Box<dyn Fn()>>,
    }

    impl CloudTransport for FakeTransport {
        fn execute(&self, request: CloudRequest) -> Result<CloudResponse> {
            self.requests.borrow_mut().push(request);
            if let Some(action) = &self.on_issue {
                action();
            }
            Ok(CloudResponse {
                status: self.status,
                body: serde_json::to_vec(&self.reply)?,
                retry_after: None,
            })
        }
    }

    #[test]
    fn connector_denials_are_distinct_from_temporary_proof_failures() {
        for status in [401, 403, 429, 503] {
            let (store, mut transport) = fixture();
            transport.status = status;
            let client = CloudClient {
                transport: &transport,
                account_store: store,
            };
            let (owner, _) = client
                .connector_slot("profile", DEFAULT_API_BASE)
                .unwrap()
                .unwrap();
            let error = acquire(&client, &owner).err().expect("refused proof");
            assert_eq!(error.is::<ConnectorDenied>(), matches!(status, 401 | 403));
            assert!(!format!("{error:#}").contains("cwc_key_"));
        }
    }

    fn proof(kind: u64, expires: i64) -> String {
        let alphabet = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
        let bits = ((kind << 32) | expires as u64) << 2;
        let prefix: String = (0..7)
            .rev()
            .map(|i| alphabet[((bits >> (6 * i)) & 63) as usize] as char)
            .collect();
        format!("cwc_key_{KEY}_Q1dE{prefix}{}", "A".repeat(32))
    }

    fn fixture() -> (AccountSessionStore, FakeTransport) {
        let secrets = Secrets::new(Arc::new(InMemoryKeyringStore::new()));
        let store = AccountSessionStore::new(secrets, Some("profile"), DEFAULT_API_BASE);
        let device_id = store.device_id().unwrap();
        let now = Utc::now();
        let expires = now + chrono::Duration::seconds(240);
        let deadline = (now + chrono::Duration::days(30)).to_rfc3339();
        let bundle = AuthBundle {
            token_type: "Bearer".into(),
            access_token: "synthetic-account".into(),
            refresh_token: "synthetic-refresh".into(),
            session: Some(AccountSession {
                id: "session".into(),
                expires_at: (now + chrono::Duration::minutes(15)).to_rfc3339(),
                refresh_expires_at: deadline.clone(),
                ..Default::default()
            }),
            user: Some(CloudUser {
                id: "owner".into(),
                ..Default::default()
            }),
        };
        let model = AccountDeviceAccess {
            device_id: device_id.clone(),
            account_id: "owner".into(),
            session_id: "session".into(),
            api_key_id: KEY.into(),
            credential: proof(1, now.timestamp() - 10),
            expires_at: now.timestamp() - 10,
            enrollment_id: Some(ENROLLMENT.into()),
            enrollment_receipt: Some(AccountEnrollmentReceipt {
                approved_at: now.timestamp() - 60,
                replaced_key_ids: vec![],
                replaced_enrollment_ids: vec![],
                replaced_runner_id: None,
            }),
        };
        store
            .with_transaction(|tx| {
                tx.replace(bundle)?;
                tx.set_device_access(model)
            })
            .unwrap();
        let reply = json!({
            "secret": proof(2, expires.timestamp()), "audience":"codewhale.device.v1",
            "sessionBound":true, "capability":"connectors",
            "apiKey":{"id":KEY,"expiresAt":expires.to_rfc3339(),"scopes":["agent:run"], "revokedAt":null,
                "context":{"kind":"device","deviceId":device_id,"sessionId":"session"}},
            "enrollment":{"id":ENROLLMENT,"deviceId":device_id,"deviceName":"Codewhale",
                "approvedAt":(now - chrono::Duration::seconds(60)).to_rfc3339(),
                "lastUsedAt":now.to_rfc3339(), "expiresAt":deadline, "revokedAt":null},
            "replacedKeyIds":[], "replacedEnrollmentIds":[]
        });
        (
            store,
            FakeTransport {
                status: 201,
                reply,
                requests: RefCell::default(),
                on_issue: None,
            },
        )
    }

    fn lease(store: &AccountSessionStore) -> Result<Option<AccountAuthLease>> {
        let snapshot = store.snapshot()?;
        let bundle = snapshot.load()?.unwrap().bundle;
        Ok(Some(AccountAuthLease { bundle, snapshot }))
    }

    fn acquire(
        client: &CloudClient<'_, FakeTransport>,
        owner: &ConnectorOwner,
    ) -> Result<ConnectorAccess> {
        client.acquire_connector(
            "profile",
            DEFAULT_API_BASE,
            owner,
            ACCOUNT_CONNECTOR_URL,
            || lease(&client.account_store),
        )
    }

    #[test]
    fn account_connector_approval_binds_profile_session_and_enrollment_without_proof_bytes() {
        let (store, transport) = fixture();
        let client = CloudClient {
            transport: &transport,
            account_store: store,
        };
        let (owner, _) = client
            .connector_slot("profile", DEFAULT_API_BASE)
            .unwrap()
            .unwrap();
        let digest = owner.approval_id();
        assert_eq!(digest.len(), 64);
        assert!(digest.bytes().all(|b| b.is_ascii_hexdigit()));
        assert_eq!(owner.clone().approval_id(), digest);
        for change in 0..7 {
            let mut other = owner.clone();
            match change {
                0 => other.profile = "default".into(),
                1 => other.account_id.push('x'),
                2 => other.session_id.push('x'),
                3 => other.device_id.push('x'),
                4 => other.enrollment_id.push('x'),
                5 => other.key_id.push('x'),
                _ => other.receipt.approved_at -= 1,
            }
            assert_ne!(other.approval_id(), digest);
        }
        assert!(transport.requests.borrow().is_empty());
    }

    #[test]
    fn connector_access_is_ephemeral_and_rechecks_owner_target_and_expiry() {
        let (store, transport) = fixture();
        let client = CloudClient {
            transport: &transport,
            account_store: store.clone(),
        };
        let (owner, snapshot) = client
            .connector_slot("profile", DEFAULT_API_BASE)
            .unwrap()
            .unwrap();
        let mut access = acquire(&client, &owner).unwrap();
        assert_eq!(
            store.snapshot().unwrap().fingerprint(),
            snapshot.fingerprint()
        );
        let requests = transport.requests.borrow();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].method, HttpMethod::Post);
        assert_eq!(requests[0].path, "/api/account/device-link");
        assert!(requests[0].bearer.as_deref() == Some("synthetic-account"));
        assert_eq!(
            serde_json::from_slice::<Value>(requests[0].body.as_ref().unwrap()).unwrap(),
            json!({"action":"access","enrollmentVersion":1,"capability":"connectors",
                "expectedAccountId":"owner","deviceId":owner.device_id,"deviceName":"Codewhale"})
        );
        assert!(
            access
                .for_owner(ACCOUNT_CONNECTOR_URL, Some(&owner))
                .unwrap()
                == transport.reply["secret"]
        );
        assert!(
            access
                .for_owner("https://other.example/api/plugins/mcp", Some(&owner))
                .is_err()
        );
        assert!(access.for_owner(ACCOUNT_CONNECTOR_URL, None).is_err());
        let mut other = owner.clone();
        other.profile = "other".into();
        assert!(
            access
                .for_owner(ACCOUNT_CONNECTOR_URL, Some(&other))
                .is_err()
        );
        access.deadline = Instant::now();
        assert!(
            access
                .for_owner(ACCOUNT_CONNECTOR_URL, Some(&owner))
                .is_err()
        );
    }

    #[test]
    fn custom_origins_wrong_owners_and_legacy_devices_never_request_a_connector() {
        let (store, transport) = fixture();
        let client = CloudClient {
            transport: &transport,
            account_store: store.clone(),
        };
        let (owner, snapshot) = client
            .connector_slot("profile", DEFAULT_API_BASE)
            .unwrap()
            .unwrap();
        for (profile, api, target) in [
            ("other", DEFAULT_API_BASE, ACCOUNT_CONNECTOR_URL),
            ("profile", "https://custom.example", ACCOUNT_CONNECTOR_URL),
            (
                "profile",
                DEFAULT_API_BASE,
                "http://127.0.0.1/api/plugins/mcp",
            ),
            (
                "profile",
                DEFAULT_API_BASE,
                "https://api.codewhale.net/api/plugins/mcp?next=abc",
            ),
        ] {
            assert!(
                client
                    .acquire_connector(profile, api, &owner, target, || panic!(
                        "unexpected refresh"
                    ))
                    .is_err()
            );
        }
        let mut previous = snapshot.device_access().unwrap().unwrap();
        previous.enrollment_id = None;
        previous.enrollment_receipt = None;
        store
            .with_transaction(|tx| tx.set_device_access(previous))
            .unwrap();
        assert!(acquire(&client, &owner).is_err());
        assert!(transport.requests.borrow().is_empty());
    }

    #[test]
    fn connector_access_rejects_mislabeled_or_overlong_proofs_and_changed_receipts() {
        let now = Utc::now();
        for (field, change) in [
            ("/capability", json!("models")),
            ("/audience", json!("other")),
            ("/apiKey/scopes", json!(["models:infer"])),
            ("/apiKey/scopes", json!(["agent:run", "models:infer"])),
            ("/apiKey/context/sessionId", json!("other")),
            ("/apiKey/context/deviceId", json!("other")),
            (
                "/enrollment/id",
                json!("be0e17b6-cd6a-4489-b2b8-06cc761026c4"),
            ),
            ("/replacedKeyIds", json!(["abcdef0123456789abcdef01"])),
            ("/secret", json!("wrong-purpose")),
            (
                "/apiKey/expiresAt",
                json!((now + chrono::Duration::hours(1)).to_rfc3339()),
            ),
        ] {
            let (store, mut transport) = fixture();
            if field == "/secret" {
                let expiry = chrono::DateTime::parse_from_rfc3339(
                    transport.reply["apiKey"]["expiresAt"].as_str().unwrap(),
                )
                .unwrap();
                transport.reply["secret"] = proof(1, expiry.timestamp()).into();
            } else {
                *transport.reply.pointer_mut(field).unwrap() = change;
                if field == "/apiKey/expiresAt" {
                    transport.reply["secret"] = proof(2, now.timestamp() + 3600).into();
                }
            }
            let client = CloudClient {
                transport: &transport,
                account_store: store,
            };
            let (owner, _) = client
                .connector_slot("profile", DEFAULT_API_BASE)
                .unwrap()
                .unwrap();
            let Err(error) = acquire(&client, &owner) else {
                panic!("invalid connector proof accepted at {field}")
            };
            assert!(!format!("{error:#}").contains("cwc_key_"));
            assert_eq!(transport.requests.borrow().len(), 1);
        }
    }

    #[test]
    fn in_flight_account_changes_discard_the_connector_response() {
        for logout in [false, true] {
            let (store, mut transport) = fixture();
            let changed = store.clone();
            transport.on_issue = Some(Box::new(move || {
                if logout {
                    changed.clear().unwrap();
                } else {
                    changed.begin_login().unwrap();
                }
            }));
            let client = CloudClient {
                transport: &transport,
                account_store: store,
            };
            let (owner, _) = client
                .connector_slot("profile", DEFAULT_API_BASE)
                .unwrap()
                .unwrap();
            assert!(acquire(&client, &owner).is_err());
            assert_eq!(transport.requests.borrow().len(), 1);
        }
    }
}
