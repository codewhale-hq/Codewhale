use super::*;
use codewhale_secrets::account::DEFAULT_ACCOUNT_API_BASE;

fn default_model_service() -> bool {
    [CLOUD_API_BASE_ENV, machine::MACHINE_API_BASE_ENV].into_iter().all(|name| {
        std::env::var_os(name).is_none_or(|value| {
            value.to_str().is_some_and(|value| {
                let base = value.trim().trim_end_matches('/');
                base.is_empty() || base == DEFAULT_ACCOUNT_API_BASE
                    || (name == machine::MACHINE_API_BASE_ENV
                        && base == codewhale_config::descriptors::defaults::DEFAULT_CODEWHALE_BASE_URL)
            })
        })
    })
}

fn matches_binding(
    access: &AccountDeviceAccess,
    owner: Option<&str>,
    key_id: Option<&str>,
) -> bool {
    let now = Utc::now().timestamp();
    access.enrollment_id.is_some()
        && access.expires_at <= now + 300
        && access.enrollment_receipt.as_ref().is_some_and(|receipt| {
            receipt.approved_at > now - 90 * 86400 && receipt.approved_at <= now + 30
        })
        && owner.is_none_or(|id| access.account_id == id)
        && key_id.is_none_or(|id| access.api_key_id == id)
        && device_proof_valid(
            &access.credential,
            &access.api_key_id,
            access.expires_at,
            DeviceCapability::Models,
        )
}

impl AccountClient {
    pub fn model_grant_for_preflight(
        profile: Option<&str>,
        owner: Option<&str>,
    ) -> Result<Option<AccountDeviceAccess>> {
        if !default_model_service() {
            return Ok(None);
        }
        let store =
            AccountSessionStore::new(cloud_session_secrets()?, profile, DEFAULT_ACCOUNT_API_BASE);
        Ok(store
            .snapshot()?
            .device_access_for_renewal()?
            .filter(|access| matches_binding(access, owner, None)))
    }

    pub fn current_model_grant(
        &self,
        owner: Option<&str>,
        key_id: Option<&str>,
    ) -> Result<Option<AccountDeviceAccess>> {
        if self.api_base != DEFAULT_ACCOUNT_API_BASE || !default_model_service() {
            return Ok(None);
        }
        let snapshot = self.snapshot()?;
        let Some(access) = snapshot
            .device_access_for_renewal()?
            .filter(|a| matches_binding(a, owner, key_id))
        else {
            return Ok(None);
        };
        if self.store.device_id()? != access.device_id {
            return Ok(None);
        }
        if access.expires_at > Utc::now().timestamp() + 30 {
            return Ok(Some(access));
        }
        let Some(lease) = self.client().fresh_auth_from_snapshot(snapshot, None)? else {
            return Ok(None);
        };
        self.client().renew_model_grant(&access, &lease)
    }
}

impl<T: CloudTransport> CloudClient<'_, T> {
    fn renew_model_grant(
        &self,
        access: &AccountDeviceAccess,
        lease: &AccountAuthLease,
    ) -> Result<Option<AccountDeviceAccess>> {
        self.account_store.with_transaction(|transaction| {
            if !transaction.matches(&lease.snapshot) {
                return Ok(None);
            }
            let Some(current) = lease.snapshot.device_access()? else {
                return Ok(None);
            };
            if current.account_id != access.account_id
                || current.session_id != access.session_id
                || current.device_id != access.device_id
                || current.api_key_id != access.api_key_id
                || current.enrollment_id != access.enrollment_id
                || current.enrollment_receipt != access.enrollment_receipt
                || !matches_binding(&current, Some(&access.account_id), Some(&access.api_key_id))
            {
                return Ok(None);
            }
            if current.expires_at > Utc::now().timestamp() + 30 {
                return Ok(Some(current));
            }
            let renewed =
                self.scoped_model_access(&lease.bundle, &current.device_id, Some(&current))?;
            transaction.set_device_access(renewed.clone())?;
            Ok(Some(renewed))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use codewhale_secrets::InMemoryKeyringStore;
    use serde_json::{Value, json};
    use std::cell::Cell;

    const KEY_ID: &str = "1023456789abcdef01234567";
    const ENROLLMENT: &str = "af7c15c2-c651-4c13-b5b4-a66b8b6cedf6";

    fn proof(expiry: i64) -> String {
        let alphabet = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
        let bits = ((1_u64 << 32) | expiry as u64) << 2;
        let prefix: String = (0..7)
            .rev()
            .map(|index| alphabet[((bits >> (6 * index)) & 63) as usize] as char)
            .collect();
        format!("cwc_key_{KEY_ID}_Q1dE{prefix}{}", "A".repeat(32))
    }

    struct Transport {
        response: Value,
        calls: Cell<usize>,
    }

    impl CloudTransport for Transport {
        fn execute(&self, request: CloudRequest) -> Result<CloudResponse> {
            self.calls.set(self.calls.get() + 1);
            assert_eq!(request.path, "/api/account/device-link");
            assert_eq!(request.method, HttpMethod::Post);
            assert!(request.bearer.as_deref() == Some("account-bearer"));
            let body: Value = serde_json::from_slice(request.body.as_deref().unwrap())?;
            assert_eq!(body["capability"], "models");
            assert_eq!(body["enrollmentVersion"], 1);
            assert_eq!(body["expectedAccountId"], "account");
            Ok(CloudResponse {
                status: 201,
                body: serde_json::to_vec(&self.response)?,
                retry_after: None,
            })
        }
    }

    struct Refresh {
        calls: Cell<usize>,
        status: u16,
        reply: Value,
    }

    impl CloudTransport for Refresh {
        fn execute(&self, request: CloudRequest) -> Result<CloudResponse> {
            assert_eq!(self.calls.replace(self.calls.get() + 1), 0);
            assert_eq!(request.path, "/api/auth/refresh");
            assert_eq!(request.method, HttpMethod::Post);
            assert!(request.bearer.is_none());
            let body: Value = serde_json::from_slice(request.body.as_deref().unwrap())?;
            assert_eq!(body["refreshToken"], "day-29");
            Ok(CloudResponse {
                status: self.status,
                body: serde_json::to_vec(&self.reply)?,
                retry_after: None,
            })
        }
    }

    #[test]
    fn day_29_activity_requires_server_confirmation_after_the_cached_day_30_deadline() -> Result<()>
    {
        use codewhale_secrets::account::{ACCOUNT_SESSION_SCHEMA_VERSION, account_auth_slot};

        let now = Utc::now();
        let approved = now - chrono::Duration::days(31);
        let day = |n| (approved + chrono::Duration::days(n)).to_rfc3339();
        let old_expiry = (approved + chrono::Duration::days(29)).timestamp() + 300;
        for case in [
            "renewed", "near", "inactive", "switched", "absolute", "revoked",
        ] {
            let secrets = Secrets::new(Arc::new(InMemoryKeyringStore::new()));
            let store = AccountSessionStore::new(
                secrets.clone(),
                Some("fixture"),
                DEFAULT_ACCOUNT_API_BASE,
            );
            let device = store.device_id()?;
            let slot = account_auth_slot("fixture", DEFAULT_ACCOUNT_API_BASE);
            let cached = if case == "near" {
                (now + chrono::Duration::seconds(180)).to_rfc3339()
            } else {
                day(30)
            };
            let bearer = if case == "near" {
                (now + chrono::Duration::minutes(10)).to_rfc3339()
            } else {
                day(29)
            };
            let approved_at = if case == "absolute" {
                now.timestamp() - 90 * 86400
            } else {
                approved.timestamp()
            };
            secrets.set(&slot, &json!({
                "schemaVersion": ACCOUNT_SESSION_SCHEMA_VERSION, "apiBase":DEFAULT_ACCOUNT_API_BASE,
                "bundle":{"tokenType":"Bearer","user":{"id":"account"},"accessToken":"old","refreshToken":"day-29",
                    "session":{"id":"session","expiresAt":bearer,"refreshExpiresAt":cached,
                        "status": if case == "revoked" { "revoked" } else { "" }}},
                "deviceAccess":{"deviceId":device,"accountId":"account","sessionId":"session","apiKeyId":KEY_ID,
                    "expiresAt":old_expiry,"credential":proof(old_expiry),"enrollmentId":ENROLLMENT,
                    "enrollmentReceipt":{"approvedAt":approved_at,"replacedKeyIds":[],"replacedEnrollmentIds":[]}}
            }).to_string())?;
            let expected = store.snapshot()?;
            if case != "near" {
                assert!(expected.device_access().is_err());
            }
            let transport = Refresh {
                calls: Cell::new(0),
                status: if case == "inactive" { 401 } else { 200 },
                reply: json!({"tokenType":"Bearer","accessToken":"new","refreshToken":"day-31",
                    "session":{"id": if case == "switched" { "other" } else { "session" },
                        "expiresAt":(now + chrono::Duration::minutes(15)).to_rfc3339(),"refreshExpiresAt":day(59)}}),
            };
            let client = CloudClient {
                transport: &transport,
                account_store: store.clone(),
            };
            let result = client.fresh_auth_from_snapshot(expected.clone(), None);
            match case {
                "switched" => {
                    assert!(result.is_err());
                    assert_eq!(store.snapshot()?.fingerprint(), expected.fingerprint());
                }
                "inactive" => {
                    assert!(result?.is_none());
                    assert!(store.snapshot()?.load()?.is_none());
                    assert!(store.snapshot()?.requires_device_enrollment());
                }
                "absolute" | "revoked" => {
                    assert!(result?.is_none());
                    assert_eq!(transport.calls.get(), 0);
                    continue;
                }
                _ => {
                    let lease = result?.unwrap();
                    assert_eq!(lease.bundle.refresh_token, "day-31");
                    let access = lease.snapshot.device_access()?.unwrap();
                    assert_eq!(access.enrollment_id.as_deref(), Some(ENROLLMENT));
                    assert_eq!(access.api_key_id, KEY_ID);
                    assert_eq!(access.expires_at, old_expiry);
                    assert_eq!(
                        store.snapshot()?.fingerprint(),
                        lease.snapshot.fingerprint()
                    );
                }
            }
            assert_eq!(transport.calls.get(), 1);
        }
        Ok(())
    }

    #[test]
    fn expired_model_grant_renews_only_under_the_original_enrollment_and_revision() -> Result<()> {
        let secrets = Secrets::new(Arc::new(InMemoryKeyringStore::new()));
        let store = AccountSessionStore::new(secrets, Some("fixture"), DEFAULT_ACCOUNT_API_BASE);
        let device_id = store.device_id()?;
        let now = Utc::now();
        let approved = now - chrono::Duration::minutes(10);
        let deadline = (now + chrono::Duration::days(10)).to_rfc3339();
        let expiry = now + chrono::Duration::minutes(4);
        let bundle = AuthBundle {
            token_type: "Bearer".into(),
            access_token: "account-bearer".into(),
            refresh_token: "fixture-refresh".into(),
            user: Some(CloudUser {
                id: "account".into(),
                ..Default::default()
            }),
            session: Some(AccountSession {
                id: "session".into(),
                expires_at: (now + chrono::Duration::minutes(15)).to_rfc3339(),
                refresh_expires_at: deadline.clone(),
                ..Default::default()
            }),
        };
        let old = AccountDeviceAccess {
            device_id: device_id.clone(),
            account_id: "account".into(),
            session_id: "session".into(),
            api_key_id: KEY_ID.into(),
            expires_at: now.timestamp() - 1,
            credential: proof(now.timestamp() - 1),
            enrollment_id: Some(ENROLLMENT.into()),
            enrollment_receipt: Some(AccountEnrollmentReceipt {
                approved_at: approved.timestamp(),
                replaced_key_ids: vec![],
                replaced_enrollment_ids: vec![],
                replaced_runner_id: None,
            }),
        };
        store.with_transaction(|tx| {
            tx.replace(bundle.clone())?;
            tx.set_device_access(old.clone())
        })?;
        let lease = AccountAuthLease {
            snapshot: store.snapshot()?,
            bundle,
        };
        let transport = Transport {
            calls: Cell::new(0),
            response: json!({
                "secret":proof(expiry.timestamp()), "sessionBound":true,
                "capability":"models","audience":"codewhale.device.v1",
                "apiKey":{"id":KEY_ID,"scopes":["models:infer"], "expiresAt":expiry.to_rfc3339(),
                    "context":{"kind":"device","deviceId":device_id,"sessionId":"session"}},
                "enrollment":{"id":ENROLLMENT,"deviceName":"Codewhale","deviceId":device_id,
                    "approvedAt":approved.to_rfc3339(),"lastUsedAt":now.to_rfc3339(),"expiresAt":deadline},
                "replacedKeyIds":[], "replacedEnrollmentIds":[]
            }),
        };
        let client = CloudClient {
            transport: &transport,
            account_store: store.clone(),
        };
        assert!(!matches_binding(&old, Some("other"), None));
        assert!(!matches_binding(&old, None, Some("other")));
        let mut changed = old.clone();
        changed.enrollment_id = None;
        assert!(client.renew_model_grant(&changed, &lease)?.is_none());
        assert_eq!(transport.calls.get(), 0);
        let renewed = client.renew_model_grant(&old, &lease)?.unwrap();
        assert!(renewed.credential == proof(expiry.timestamp()));
        assert!(store.snapshot()?.device_access()?.unwrap().credential == renewed.credential);
        assert!(client.renew_model_grant(&old, &lease)?.is_none());
        assert_eq!(transport.calls.get(), 1);
        Ok(())
    }
}
