use super::*;
use serde_json::{Value, json};

#[derive(Clone, Eq, PartialEq)]
pub struct RunnerAccount {
    profile: String,
    parent: Option<ConnectorOwner>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunnerDefinition<'a> {
    pub device_id: &'a str,
    pub device_label: &'a str,
    pub target_ref: &'a str,
    pub target_label: &'a str,
    pub runtime_version: &'a str,
    pub runtime_commit: &'a str,
    pub capabilities: &'a [&'a str],
}

const DENIED: &str = "Remote control needs the signed-in device that approved this folder. Check sign-in and run /rc again.";

#[derive(Debug, Clone, Eq, PartialEq)]
pub struct RunnerStartRefused {
    pub status: u16,
    pub code: Option<String>,
}

impl RunnerStartRefused {
    fn read(response: &CloudResponse) -> Self {
        let body = serde_json::from_slice::<Value>(&response.body).unwrap_or_default();
        Self {
            status: response.status,
            code: body
                .get("code")
                .or_else(|| body.pointer("/details/code"))
                .and_then(Value::as_str)
                .and_then(safe_error_code),
        }
    }
}

impl std::fmt::Display for RunnerStartRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(DENIED)
    }
}

impl std::error::Error for RunnerStartRefused {}

fn denied() -> anyhow::Error {
    anyhow!(DENIED)
}

fn outward(error: anyhow::Error) -> anyhow::Error {
    if error.is::<RunnerStartRefused>() {
        error
    } else {
        denied()
    }
}

impl RunnerAccount {
    pub fn capture(profile: Option<&str>) -> Result<Self> {
        let profile = normalized_profile(profile);
        let store = AccountSessionStore::new(
            cloud_session_secrets().map_err(|_| denied())?,
            Some(&profile),
            DEFAULT_API_BASE,
        );
        Self::from_store(&store, profile, device_start::enabled()).map_err(|_| denied())
    }

    fn from_store(store: &AccountSessionStore, profile: String, opted_in: bool) -> Result<Self> {
        let snapshot = store.snapshot()?;
        let _ = snapshot.load()?;
        if !opted_in && !snapshot.requires_device_enrollment() {
            return Ok(Self {
                profile,
                parent: None,
            });
        }
        if account_api_base(None)? != DEFAULT_API_BASE {
            return Err(denied());
        }
        let access = snapshot.device_access_for_renewal()?.ok_or_else(denied)?;
        if access.device_id != store.device_id()? {
            return Err(denied());
        }
        let parent = ConnectorOwner {
            profile: profile.clone(),
            account_id: access.account_id,
            session_id: access.session_id,
            device_id: access.device_id,
            enrollment_id: access.enrollment_id.ok_or_else(denied)?,
            receipt: access.enrollment_receipt.ok_or_else(denied)?,
            key_id: access.api_key_id,
        };
        Ok(Self {
            profile,
            parent: Some(parent),
        })
    }

    pub fn profile_matches(&self, profile: Option<&str>) -> bool {
        self.profile == normalized_profile(profile)
    }

    pub fn current(&self) -> bool {
        Self::capture(Some(&self.profile)).is_ok_and(|current| &current == self)
    }

    pub fn enrollment_id(&self) -> Option<&str> {
        self.parent
            .as_ref()
            .map(|parent| parent.enrollment_id.as_str())
    }

    pub fn matches_account(&self, account: &str) -> bool {
        self.parent
            .as_ref()
            .is_none_or(|parent| parent.account_id == account)
    }

    pub fn runner_device_id(&self) -> Option<String> {
        let owner = self.parent.as_ref()?.approval_id();
        let digest =
            codewhale_runtime::hashing::sha256_hex(format!("codewhale-runner-device-v1:{owner}"));
        Some(format!("device_{}", &digest[..32]))
    }

    pub fn start(&self, runner: RunnerDefinition<'_>) -> Result<Value> {
        let client = AccountClient::new(Some(&self.profile), None).map_err(|_| denied())?;
        if client.api_base != DEFAULT_API_BASE {
            return Err(denied());
        }
        self.start_with(&client.client(), runner, || client.fresh_auth(None))
            .map_err(outward)
    }

    fn start_with<T: CloudTransport>(
        &self,
        client: &CloudClient<'_, T>,
        runner: RunnerDefinition<'_>,
        fresh: impl FnOnce() -> Result<Option<AccountAuthLease>>,
    ) -> Result<Value> {
        let parent = self.parent.as_ref().ok_or_else(denied)?;
        if self.runner_device_id().as_deref() != Some(runner.device_id) {
            return Err(denied());
        }
        let current = || {
            let (owner, snapshot) = client
                .connector_slot(&self.profile, DEFAULT_API_BASE)?
                .ok_or_else(denied)?;
            if owner != *parent {
                return Err(denied());
            }
            Ok(snapshot.fingerprint())
        };
        current()?;
        let lease = fresh()?.ok_or_else(denied)?;
        let revision = lease.snapshot.fingerprint();
        if current()? != revision {
            return Err(denied());
        }
        let response = client.transport.execute(CloudRequest {
            method: HttpMethod::Post,
            path: "/api/account/device-link".into(),
            bearer: Some(lease.bundle.access_token),
            body: Some(serde_json::to_vec(&json!({
                "action": "runner-start",
                "enrollmentVersion": 1,
                "expectedAccountId": parent.account_id,
                "enrollmentId": parent.enrollment_id,
                "runner": runner,
            }))?),
        })?;
        if current()? != revision {
            return Err(denied());
        }
        if response.status != 200 {
            return Err(RunnerStartRefused::read(&response).into());
        }
        let value: Value = serde_json::from_slice(&response.body)?;
        if value["deviceEnrollmentId"].as_str() != Some(parent.enrollment_id.as_str()) {
            return Err(denied());
        }
        Ok(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use codewhale_secrets::{
        InMemoryKeyringStore,
        account::{AccountDeviceAccess, AccountSession},
    };
    use std::{cell::RefCell, sync::Arc};

    const ENROLLMENT: &str = "01234567-89ab-cdef-0123-0123456789ab";

    struct Reply {
        requests: RefCell<Vec<CloudRequest>>,
        parent: &'static str,
        logout: Option<AccountSessionStore>,
    }

    impl CloudTransport for Reply {
        fn execute(&self, request: CloudRequest) -> Result<CloudResponse> {
            self.requests.borrow_mut().push(request);
            if let Some(store) = &self.logout {
                store.clear()?;
            }
            Ok(CloudResponse {
                status: 200,
                body: serde_json::to_vec(
                    &json!({"deviceEnrollmentId": self.parent, "deviceCode":"private-code"}),
                )?,
                retry_after: None,
            })
        }
    }

    struct Refusing(u16, &'static str);

    impl CloudTransport for Refusing {
        fn execute(&self, _: CloudRequest) -> Result<CloudResponse> {
            Ok(CloudResponse {
                status: self.0,
                body: self.1.as_bytes().to_vec(),
                retry_after: None,
            })
        }
    }

    fn store() -> Result<AccountSessionStore> {
        let secrets = Secrets::new(Arc::new(InMemoryKeyringStore::new()));
        let store = AccountSessionStore::new(secrets, Some("selected"), DEFAULT_API_BASE);
        let now = Utc::now();
        let device_id = store.device_id()?;
        let key = "0123456789abcdef01234567";
        store.with_transaction(|tx| {
            tx.replace(AuthBundle {
                token_type: "Bearer".into(),
                access_token: "fixture-session-bearer".into(),
                refresh_token: "fixture-refresh".into(),
                user: Some(CloudUser {
                    id: "owner".into(),
                    ..Default::default()
                }),
                session: Some(AccountSession {
                    id: "session".into(),
                    expires_at: (now + chrono::Duration::minutes(15)).to_rfc3339(),
                    refresh_expires_at: (now + chrono::Duration::days(1)).to_rfc3339(),
                    ..Default::default()
                }),
            })?;
            tx.set_device_access(AccountDeviceAccess {
                enrollment_id: Some(ENROLLMENT.into()),
                enrollment_receipt: Some(AccountEnrollmentReceipt {
                    approved_at: now.timestamp() - 60,
                    replaced_key_ids: vec![],
                    replaced_enrollment_ids: vec![],
                    replaced_runner_id: None,
                }),
                account_id: "owner".into(),
                session_id: "session".into(),
                device_id,
                api_key_id: key.into(),
                credential: format!("cwc_key_{key}_{}", "A".repeat(43)),
                expires_at: now.timestamp() + 120,
            })
        })?;
        Ok(store)
    }

    fn definition(device_id: &str) -> RunnerDefinition<'_> {
        RunnerDefinition {
            device_id,
            device_label: "Codewhale terminal",
            target_ref: "target_one",
            target_label: "project",
            runtime_version: "0.10.6",
            runtime_commit: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            capabilities: &["evidence-ledger", "fim", "git", "shell"],
        }
    }

    #[test]
    fn runner_start_only_posts_signed_in_session_and_matching_device_parent() -> Result<()> {
        for (parent, logout) in [(ENROLLMENT, false), ("other", false), (ENROLLMENT, true)] {
            let store = store()?;
            let reply = Reply {
                requests: RefCell::default(),
                parent,
                logout: logout.then(|| store.clone()),
            };
            let client = CloudClient {
                transport: &reply,
                account_store: store.clone(),
            };
            let (owner, _) = client
                .connector_slot("selected", DEFAULT_API_BASE)?
                .unwrap();
            let scope = RunnerAccount {
                profile: "selected".into(),
                parent: Some(owner),
            };
            let device = scope.runner_device_id().unwrap();
            let fresh = || {
                let snapshot = store.snapshot()?;
                let bundle = snapshot.load()?.unwrap().bundle;
                Ok(Some(AccountAuthLease { bundle, snapshot }))
            };
            assert!(
                scope
                    .start_with(&client, definition("other-device"), fresh)
                    .is_err()
            );
            assert!(reply.requests.borrow().is_empty());
            let result = scope.start_with(&client, definition(&device), fresh);
            assert_eq!(result.is_ok(), !logout && parent == ENROLLMENT);
            if let Err(error) = result {
                assert!(!format!("{error:#}").contains("private-code"));
            }
            let requests = reply.requests.borrow();
            assert_eq!(requests.len(), 1);
            assert_eq!(requests[0].method, HttpMethod::Post);
            assert_eq!(requests[0].path, "/api/account/device-link");
            assert!(requests[0].bearer.as_deref() == Some("fixture-session-bearer"));
            let payload: Value = serde_json::from_slice(requests[0].body.as_ref().unwrap())?;
            assert_eq!(
                payload,
                json!({
                    "action":"runner-start", "enrollmentVersion":1, "expectedAccountId":"owner",
                    "enrollmentId":ENROLLMENT, "runner":{
                        "deviceId":device, "deviceLabel":"Codewhale terminal", "targetRef":"target_one",
                        "targetLabel":"project", "runtimeVersion":"0.10.6", "runtimeCommit":"a".repeat(40),
                        "capabilities":["evidence-ledger","fim","git","shell"],
                    }
                })
            );
        }
        Ok(())
    }

    #[test]
    fn runner_start_keeps_the_refusal_code_and_no_other_server_text() -> Result<()> {
        let unsupported = "runner_runtime_identity_unsupported";
        for (status, body, code) in [
            (
                422,
                r#"{"code":"runner_runtime_identity_unsupported","message":"private detail"}"#,
                Some(unsupported),
            ),
            (
                422,
                r#"{"details":{"code":"runner_runtime_identity_unsupported"}}"#,
                Some(unsupported),
            ),
            (403, r#"{"code":"private detail"}"#, None),
            (502, "<html>private detail</html>", None),
        ] {
            let store = store()?;
            let transport = Refusing(status, body);
            let client = CloudClient {
                transport: &transport,
                account_store: store.clone(),
            };
            let (owner, _) = client
                .connector_slot("selected", DEFAULT_API_BASE)?
                .unwrap();
            let scope = RunnerAccount {
                profile: "selected".into(),
                parent: Some(owner),
            };
            let device = scope.runner_device_id().unwrap();
            let error = scope
                .start_with(&client, definition(&device), || {
                    let snapshot = store.snapshot()?;
                    let bundle = snapshot.load()?.unwrap().bundle;
                    Ok(Some(AccountAuthLease { bundle, snapshot }))
                })
                .map_err(outward)
                .unwrap_err();
            assert_eq!(
                error.downcast_ref::<RunnerStartRefused>(),
                Some(&RunnerStartRefused {
                    status,
                    code: code.map(str::to_owned),
                })
            );
            assert!(!format!("{error:#}").contains("private detail"));
        }
        Ok(())
    }

    #[test]
    fn runner_start_denies_pending_or_signed_out_device_without_fallback() -> Result<()> {
        let fresh = AccountSessionStore::new(
            Secrets::new(Arc::new(InMemoryKeyringStore::new())),
            Some("selected"),
            DEFAULT_API_BASE,
        );
        assert!(
            RunnerAccount::from_store(&fresh, "selected".into(), false)?
                .enrollment_id()
                .is_none()
        );
        assert!(RunnerAccount::from_store(&fresh, "selected".into(), true).is_err());
        let previous = store()?;
        previous.clear()?;
        assert!(previous.snapshot()?.requires_device_enrollment());
        assert!(RunnerAccount::from_store(&previous, "selected".into(), false).is_err());
        Ok(())
    }
}
