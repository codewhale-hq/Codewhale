use super::*;
use codewhale_account_cli::device_connector::runner::{RunnerAccount, RunnerDefinition};
use codewhale_runtime::runtime_control::owner_work;
use std::sync::Arc;

pub(super) const STALE: &str = "The remote-control account, device or folder authorization changed. Check sign-in and run /rc again.";
const STORE_ERROR: &str = "Codewhale could not verify the saved folder authorization.";

#[derive(Clone)]
pub(super) struct Binding {
    account: RunnerAccount,
    target: String,
    slot: Option<String>,
    revision: Arc<parking_lot::Mutex<Option<[u8; 32]>>>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct FolderGrant {
    grant_id: String,
    revision: [u8; 32],
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DeviceGrants {
    latest: PersistedEnrollment,
    folders: BTreeMap<String, FolderGrant>,
}

impl DeviceGrants {
    fn read(slot: &str) -> Result<Option<Self>, String> {
        read_slot(slot)?
            .map(|raw| serde_json::from_str(&raw))
            .transpose()
            .map_err(|_| STORE_ERROR.to_owned())
    }

    fn revision(&self, target: &str) -> Option<[u8; 32]> {
        self.folders.get(target).map(|folder| folder.revision)
    }

    fn folder(mut self, target: &str) -> Option<PersistedEnrollment> {
        let grant = self.folders.remove(target)?;
        self.latest.target_ref = target.to_owned();
        self.latest.target_grant_ref = grant.grant_id;
        Some(self.latest)
    }
}

fn active_grant(grants: &Value, target: &str, id: &str) -> bool {
    grants.as_array().is_some_and(|grants| {
        grants.iter().any(|entry| {
            entry["targetRef"].as_str() == Some(target)
                && entry["grantId"].as_str() == Some(id)
                && entry["revokedAt"].as_str() == Some("")
        })
    })
}

fn fingerprint(raw: &str) -> [u8; 32] {
    Sha256::digest(raw.as_bytes()).into()
}

fn read_slot(slot: &str) -> Result<Option<String>, String> {
    remote_control_secrets()
        .get(slot)
        .map_err(|_| STORE_ERROR.to_owned())
}

impl Binding {
    pub(super) fn capture(profile: Option<&str>, target: &str) -> Result<Self, String> {
        let account = RunnerAccount::capture(profile).map_err(|_| STALE.to_owned())?;
        let slot = account.runner_device_id().map(|device| {
            let hash = fingerprint(&format!("codewhale-remote-parent-v2:{device}"));
            format!("cwc-remote-control-enrollment-v2-{}", bytes_to_hex(&hash))
        });
        let revision = slot
            .as_deref()
            .map(DeviceGrants::read)
            .transpose()?
            .flatten()
            .and_then(|grants| grants.revision(target));
        Ok(Self {
            account,
            target: target.to_owned(),
            slot,
            revision: Arc::new(parking_lot::Mutex::new(revision)),
        })
    }

    pub(super) fn profile_matches(&self, profile: Option<&str>) -> bool {
        self.account.profile_matches(profile)
    }

    pub(super) fn scoped(&self) -> bool {
        self.slot.is_some()
    }

    pub(super) fn validate(&self) -> Result<(), String> {
        if !self.account.current() {
            return Err(STALE.into());
        }
        if let Some(slot) = self.slot.as_deref() {
            let expected = *self.revision.lock();
            if DeviceGrants::read(slot)?.and_then(|grants| grants.revision(&self.target))
                != expected
            {
                return Err(STALE.into());
            }
        }
        Ok(())
    }

    fn load(&self, base: &str) -> Result<(Option<PersistedEnrollment>, String), String> {
        self.validate()?;
        if let Some(slot) = self.slot.as_deref() {
            if base != PRODUCTION_CONTROL_PLANE {
                return Err(STALE.into());
            }
            let device = self.account.runner_device_id().ok_or(STALE)?;
            let grants = DeviceGrants::read(slot)?;
            if grants
                .as_ref()
                .and_then(|grants| grants.revision(&self.target))
                != *self.revision.lock()
            {
                return Err(STALE.into());
            }
            let saved = grants.and_then(|grants| grants.folder(&self.target));
            if saved.as_ref().is_some_and(|entry| {
                entry.target_ref != self.target
                    || entry.device_id != device
                    || !self.account.matches_account(&entry.account_ref)
                    || entry.control_plane_base != PRODUCTION_CONTROL_PLANE
            }) {
                return Err(STALE.into());
            }
            return Ok((saved, device));
        }
        let saved = load_persisted_enrollment()?;
        let device = stable_device_id(saved.as_ref().map(|entry| entry.device_id.as_str()))?;
        Ok((saved, device))
    }

    fn version(&self) -> Result<Option<[u8; 32]>, String> {
        self.validate()?;
        Ok(self
            .slot
            .as_deref()
            .map(read_slot)
            .transpose()?
            .flatten()
            .as_deref()
            .map(fingerprint))
    }

    fn store(
        &self,
        saved: &PersistedEnrollment,
        active: &Value,
        expected: Option<[u8; 32]>,
    ) -> Result<(), String> {
        self.validate()?;
        let Some(slot) = self.slot.as_deref() else {
            return save_persisted_enrollment(saved);
        };
        if saved.target_ref != self.target
            || self.account.runner_device_id().as_deref() != Some(saved.device_id.as_str())
            || !self.account.matches_account(&saved.account_ref)
            || saved.control_plane_base != PRODUCTION_CONTROL_PLANE
        {
            return Err(STALE.into());
        }
        if !active_grant(active, &self.target, &saved.target_grant_ref) {
            return Err(STALE.into());
        }
        let mut folders = DeviceGrants::read(slot)?
            .filter(|grants| {
                let latest = &grants.latest;
                latest.account_ref == saved.account_ref
                    && latest.device_id == saved.device_id
                    && latest.control_plane_base == saved.control_plane_base
                    && latest.runner_enrollment_id == saved.runner_enrollment_id
                    && latest.runtime_version == saved.runtime_version
                    && latest.runtime_commit == saved.runtime_commit
            })
            .map(|grants| grants.folders)
            .unwrap_or_default();
        folders.retain(|target, grant| active_grant(active, target, &grant.grant_id));
        let revision = fingerprint(&uuid::Uuid::new_v4().to_string());
        folders.insert(
            self.target.clone(),
            FolderGrant {
                grant_id: saved.target_grant_ref.clone(),
                revision,
            },
        );
        let raw = serde_json::to_string(&DeviceGrants {
            latest: saved.clone(),
            folders,
        })
        .map_err(|_| STORE_ERROR.to_owned())?;
        let committed = remote_control_secrets()
            .with_entry_transaction(slot, |value| {
                if value.as_deref().map(fingerprint) != expected {
                    return Ok(false);
                }
                *value = Some(raw);
                Ok(true)
            })
            .map_err(|_| STORE_ERROR.to_owned())?;
        if !committed {
            return Err(STALE.into());
        }
        *self.revision.lock() = Some(revision);
        self.validate()
    }

    pub(super) fn verify_record(
        &self,
        record: &Value,
        target: &str,
        grant: &str,
    ) -> Result<(), String> {
        let Some(parent_id) = self.account.enrollment_id() else {
            if record
                .get("deviceEnrollmentId")
                .is_some_and(|id| !id.is_null())
            {
                return Err(STALE.into());
            }
            return Ok(());
        };
        if target != self.target
            || record["deviceEnrollmentId"].as_str() != Some(parent_id)
            || record["deviceId"].as_str() != self.account.runner_device_id().as_deref()
            || !record["userId"]
                .as_str()
                .is_some_and(|id| self.account.matches_account(id))
            || record["revokedAt"].as_str() != Some("")
            || record["capabilities"]
                .as_array()
                .is_none_or(|caps| caps.len() != CAPABILITIES.len())
        {
            return Err(STALE.into());
        }
        if !active_grant(&record["targetGrants"], target, grant) {
            return Err("runner_enrollment_revoked".to_owned());
        }
        Ok(())
    }
}

pub(super) async fn renewal(
    binding: Option<&Binding>,
    mut previous: PersistedEnrollment,
) -> Result<PersistedEnrollment, String> {
    let Some(binding) = binding.filter(|scope| scope.scoped()).cloned() else {
        verify(binding).await?;
        return Ok(previous);
    };
    owner_work(move || {
        let (saved, _) = binding
            .load(PRODUCTION_CONTROL_PLANE)
            .map_err(anyhow::Error::msg)?;
        let saved = saved.ok_or_else(|| anyhow::anyhow!(STALE))?;
        previous
            .bootstrap_secret
            .clone_from(&saved.bootstrap_secret);
        anyhow::ensure!(previous == saved, "{STALE}");
        Ok(saved)
    })
    .await
    .map_err(|_| STALE.into())
}

pub(super) async fn verify(binding: Option<&Binding>) -> Result<(), String> {
    let Some(binding) = binding.cloned() else {
        return Ok(());
    };
    owner_work(move || Ok(binding.validate()))
        .await
        .map_err(|_| STALE.to_owned())?
}

async fn begin(
    client: &Client,
    base: &str,
    start: &RemoteStart,
    device_id: &str,
    binding: Option<&Binding>,
) -> Result<Value, String> {
    if let Some(binding) = binding.filter(|binding| binding.scoped()).cloned() {
        if base != PRODUCTION_CONTROL_PLANE {
            return Err(STALE.into());
        }
        let start = start.clone();
        let device_id = device_id.to_owned();
        return owner_work(move || {
            binding.validate().map_err(anyhow::Error::msg)?;
            let value = binding.account.start(RunnerDefinition {
                device_id: &device_id,
                device_label: "Codewhale terminal",
                target_ref: &start.target_ref,
                target_label: &start.workspace_label,
                runtime_version: &start.runtime_version,
                runtime_commit: &start.runtime_commit,
                capabilities: CAPABILITIES,
            })?;
            binding.validate().map_err(anyhow::Error::msg)?;
            Ok(value)
        })
        .await
        .map_err(|_| STALE.to_owned());
    }
    verify(binding).await?;
    public_request(
        client,
        Method::POST,
        control_plane_url(base, &["api", "runner", "device", "start"], &[])?,
        json!({
            "deviceId": device_id,
            "deviceLabel": "Codewhale terminal",
            "targetRef": start.target_ref,
            "targetLabel": start.workspace_label,
            "runtimeVersion": start.runtime_version,
            "runtimeCommit": start.runtime_commit,
            "capabilities": CAPABILITIES,
        }),
    )
    .await
}

async fn save(
    enrollment: &LiveEnrollment,
    active: Value,
    expected: Option<[u8; 32]>,
) -> Result<(), String> {
    let saved = enrollment.persisted.clone();
    let binding = enrollment.binding.clone();
    owner_work(move || {
        Ok(match binding {
            Some(binding) => binding.store(&saved, &active, expected),
            None => save_persisted_enrollment(&saved),
        })
    })
    .await
    .map_err(|_| STORE_ERROR.to_owned())?
}

pub(super) fn same_authority(current: Option<&Binding>, next: Option<&Binding>) -> bool {
    match (current, next) {
        (Some(current), Some(next)) => {
            current.account == next.account
                && current.target == next.target
                && Arc::ptr_eq(&current.revision, &next.revision)
        }
        (None, None) => true,
        _ => false,
    }
}

pub(super) async fn open(
    client: &Client,
    base: &str,
    start: &RemoteStart,
    event_tx: &mpsc::UnboundedSender<RemoteEvent>,
    binding: &Binding,
) -> Result<LiveEnrollment, String> {
    if binding.target != start.target_ref {
        return Err(STALE.into());
    }
    let scope = binding.clone();
    let url = base.to_owned();
    let (saved, device_id) = owner_work(move || Ok(scope.load(&url)))
        .await
        .map_err(|_| STORE_ERROR.to_owned())??;
    if let Some(saved) = saved {
        if saved.matches(start, base) {
            match refresh_enrollment(client, saved, Some(binding)).await {
                Ok(enrollment) => return Ok(enrollment),
                Err(error) if error == "runner_enrollment_revoked" => (),
                Err(error) => return Err(error),
            }
        }
        if !binding.scoped() {
            verify(Some(binding)).await?;
            delete_persisted_enrollment();
        }
    }
    enroll_device(client, base, start, &device_id, event_tx, Some(binding)).await
}

pub(super) async fn enroll_device(
    client: &Client,
    base: &str,
    start: &RemoteStart,
    device_id: &str,
    event_tx: &mpsc::UnboundedSender<RemoteEvent>,
    binding: Option<&Binding>,
) -> Result<LiveEnrollment, String> {
    if binding.is_none_or(|binding| binding.target != start.target_ref) {
        return Err(STALE.into());
    }
    let value = begin(client, base, start, device_id, binding).await?;
    verify(binding).await?;
    let device_code = secret_field(&value, "deviceCode")?;
    let user_code = string_field(&value, "userCode")?;
    let verification_uri = string_field(&value, "verificationUriComplete")?;
    let interval = value
        .get("interval")
        .and_then(Value::as_u64)
        .filter(|value| (1..=30).contains(value))
        .ok_or_else(|| {
            "Codewhale returned an invalid device authorization interval.".to_string()
        })?;
    let expires_in = value
        .get("expiresIn")
        .and_then(Value::as_u64)
        .filter(|value| (60..=1800).contains(value))
        .ok_or_else(|| "Codewhale returned an invalid device authorization expiry.".to_string())?;
    validate_authorization_url(&verification_uri, &user_code)?;
    let _ = event_tx.send(RemoteEvent::Notice(format!(
        "Authorize this terminal at {verification_uri} (code {user_code})."
    )));
    let _ = webbrowser::open(&verification_uri);
    let deadline = Instant::now() + Duration::from_secs(expires_in);
    loop {
        if Instant::now() >= deadline {
            return Err("Remote-control authorization expired; run /rc again.".to_string());
        }
        tokio::time::sleep(Duration::from_secs(interval)).await;
        let scope = binding.cloned().ok_or(STALE)?;
        let expected = owner_work(move || Ok(scope.version()))
            .await
            .map_err(|_| STALE.to_owned())??;
        if Instant::now() >= deadline {
            return Err("Remote-control authorization expired; run /rc again.".into());
        }
        let response = client
            .post(control_plane_url(
                base,
                &["api", "runner", "device", "token"],
                &[],
            )?)
            .json(&json!({ "deviceCode": device_code }))
            .send()
            .await
            .map_err(|_| "Remote-control authorization could not reach Codewhale.".to_string())?;
        if response.status() == StatusCode::ACCEPTED {
            continue;
        }
        if !response.status().is_success() {
            return Err("Remote-control authorization was rejected.".to_string());
        }
        let exchange = read_bounded_json(response).await?;
        let active = exchange["enrollment"]["targetGrants"].clone();
        let enrollment = enrollment_from_exchange(exchange, base, device_id, start, binding)?;
        save(&enrollment, active, expected).await?;
        return Ok(enrollment);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;
    use codewhale_engine::test_support::{EnvVarGuard, lock_test_env};
    use codewhale_secrets::account::{
        AccountAuthBundle, AccountDeviceAccess, AccountEnrollmentReceipt, AccountSession,
        AccountSessionStore, AccountUser, DEFAULT_ACCOUNT_API_BASE, secure_account_session_secrets,
    };

    fn enroll(parent: &str) -> anyhow::Result<AccountSessionStore> {
        let store = AccountSessionStore::new(
            secure_account_session_secrets()?,
            Some("selected"),
            DEFAULT_ACCOUNT_API_BASE,
        );
        let key = "0123456789abcdef01234567";
        let now = Utc::now();
        let device = store.device_id()?;
        store.with_transaction(|tx| {
            tx.replace(AccountAuthBundle {
                token_type: "Bearer".into(),
                access_token: "synthetic-access".into(),
                refresh_token: "synthetic-refresh".into(),
                session: Some(AccountSession {
                    id: "profile-session".into(),
                    expires_at: (now + chrono::Duration::minutes(15)).to_rfc3339(),
                    refresh_expires_at: (now + chrono::Duration::days(1)).to_rfc3339(),
                    ..Default::default()
                }),
                user: Some(AccountUser {
                    id: "owner".into(),
                    ..Default::default()
                }),
            })?;
            tx.set_device_access(AccountDeviceAccess {
                enrollment_id: Some(parent.into()),
                enrollment_receipt: Some(AccountEnrollmentReceipt {
                    approved_at: now.timestamp() - 90,
                    replaced_key_ids: vec![],
                    replaced_enrollment_ids: vec![],
                    replaced_runner_id: None,
                }),
                account_id: "owner".into(),
                session_id: "profile-session".into(),
                device_id: device,
                api_key_id: key.into(),
                credential: format!("cwc_key_{key}_{}", "A".repeat(43)),
                expires_at: now.timestamp() + 60,
            })
        })?;
        Ok(store)
    }

    fn start(target: &str) -> RemoteStart {
        RemoteStart {
            workspace_label: "project".into(),
            target_ref: target.into(),
            session_id: "session:fixture".into(),
            runtime_version: "0.10.6".into(),
            runtime_commit: "a".repeat(40),
            journal_dir: None,
            git_remote: None,
        }
    }

    fn exchange(binding: &Binding) -> Value {
        json!({
            "status":"approved",
            "bootstrapSecret":"b".repeat(43),
            "credential":{"accessToken":codewhale_engine::test_support::future_test_jwt(&"a".repeat(40))},
            "enrollment":{
                "id":"runner-fixture","userId":"owner",
                "deviceId":binding.account.runner_device_id().unwrap(),
                "deviceEnrollmentId":binding.account.enrollment_id().unwrap(),
                "runtimeVersion":"0.10.6","runtimeCommit":"a".repeat(40),"capabilities":CAPABILITIES,
                "revokedAt":"",
                "targetGrants":[{"grantId":"grant-fixture", "targetRef":binding.target, "revokedAt":""}]
            }
        })
    }

    fn parse(binding: &Binding, value: Value) -> Result<LiveEnrollment, String> {
        enrollment_from_exchange(
            value,
            PRODUCTION_CONTROL_PLANE,
            &binding.account.runner_device_id().unwrap(),
            &start(&binding.target),
            Some(binding),
        )
    }

    fn fixture(test: impl FnOnce(Binding, AccountSessionStore)) {
        let _env = lock_test_env();
        let root = tempfile::tempdir().unwrap();
        let _home = EnvVarGuard::set("CODEWHALE_HOME", root.path());
        let _enrollment = EnvVarGuard::remove("CODEWHALE_DEVICE_ENROLLMENT");
        let _machine = EnvVarGuard::remove("CODEWHALE_API_BASE");
        let _account = EnvVarGuard::set("CODEWHALE_CLOUD_API_BASE", DEFAULT_ACCOUNT_API_BASE);
        let store = enroll("df953529-128a-4e2a-8fd8-cea6874b2010").unwrap();
        test(
            Binding::capture(Some("selected"), "folder-a").unwrap(),
            store,
        );
    }

    #[test]
    fn runner_account_checks_signed_in_parent_device_account_and_active_grant() {
        fixture(|binding, _| {
            assert!(binding.scoped());
            assert!(!binding.profile_matches(None));
            assert!(binding.load("http://127.0.0.1:1/").is_err());
            let valid = exchange(&binding);
            let parsed = parse(&binding, valid.clone()).unwrap();
            assert!(
                binding
                    .verify_record(
                        &valid["enrollment"],
                        "folder-a",
                        &parsed.persisted.target_grant_ref
                    )
                    .is_ok()
            );
            assert!(
                binding
                    .verify_record(&valid["enrollment"], "folder-a", "different-grant")
                    .is_err()
            );
            for field in [
                "deviceEnrollmentId",
                "userId",
                "deviceId",
                "revokedAt",
                "runtimeCommit",
            ] {
                let mut changed = valid.clone();
                changed["enrollment"][field] = json!("mismatch");
                assert!(parse(&binding, changed).is_err());
            }
            for field in ["targetRef", "revokedAt"] {
                let mut changed = valid.clone();
                changed["enrollment"]["targetGrants"][0][field] = json!("mismatch");
                assert!(parse(&binding, changed).is_err());
            }
            let mut missing = valid;
            missing["enrollment"]
                .as_object_mut()
                .unwrap()
                .remove("deviceEnrollmentId");
            assert!(parse(&binding, missing).is_err());
        });
    }

    #[test]
    fn runner_account_rotates_bootstrap_per_device_and_preserves_folder_grants_and_legacy_credentials()
     {
        fixture(|binding, _| {
            let legacy = remote_control_secrets();
            legacy
                .set(ENROLLMENT_SECRET_SLOT, "legacy-enrollment")
                .unwrap();
            legacy
                .set(DEVICE_IDENTITY_SECRET_SLOT, "legacy-device")
                .unwrap();
            let competing = Binding::capture(Some("selected"), "folder-a").unwrap();
            let other = Binding::capture(Some("selected"), "folder-b").unwrap();
            let first = parse(&binding, exchange(&binding)).unwrap();
            let mut second_value = exchange(&other);
            second_value["bootstrapSecret"] = json!("d".repeat(43));
            second_value["enrollment"]["targetGrants"][0]["grantId"] = json!("grant-second");
            second_value["enrollment"]["targetGrants"]
                .as_array_mut()
                .unwrap()
                .push(exchange(&binding)["enrollment"]["targetGrants"][0].clone());
            let active = &second_value["enrollment"]["targetGrants"];
            let second = parse(&other, second_value.clone()).unwrap();
            assert_eq!(first.persisted.device_id, second.persisted.device_id);
            assert_eq!(binding.slot, other.slot);
            let empty = binding.version().unwrap();
            binding
                .store(
                    &first.persisted,
                    &exchange(&binding)["enrollment"]["targetGrants"],
                    empty,
                )
                .unwrap();
            assert!(other.load(PRODUCTION_CONTROL_PLANE).unwrap().0.is_none());
            assert!(competing.store(&first.persisted, active, empty).is_err());
            assert!(
                other
                    .store(&first.persisted, active, other.version().unwrap())
                    .is_err()
            );
            assert!(other.store(&second.persisted, active, empty).is_err());
            other
                .store(&second.persisted, active, other.version().unwrap())
                .unwrap();
            assert!(binding.validate().is_ok());
            let resumed = Binding::capture(Some("selected"), "folder-a").unwrap();
            let (stored, device) = resumed.load(PRODUCTION_CONTROL_PLANE).unwrap();
            let stored = stored.unwrap();
            assert_eq!(stored.target_grant_ref, "grant-fixture");
            assert!(stored.bootstrap_secret == second.persisted.bootstrap_secret);
            assert_eq!(device, first.persisted.device_id);
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            let refreshed = rt
                .block_on(renewal(Some(&binding), first.persisted.clone()))
                .unwrap();
            assert!(refreshed.bootstrap_secret == second.persisted.bootstrap_secret);
            assert_eq!(refreshed.target_ref, "folder-a");
            assert_eq!(refreshed.target_grant_ref, "grant-fixture");
            let mut rotated = first.persisted.clone();
            rotated.bootstrap_secret = "c".repeat(43);
            resumed
                .store(&rotated, active, resumed.version().unwrap())
                .unwrap();
            assert!(binding.validate().is_err());
            assert!(other.validate().is_ok());
            enroll("41562c9c-3d8f-4417-bd0f-9fab920a7136").unwrap();
            assert!(other.validate().is_err());
            let replacement = Binding::capture(Some("selected"), "folder-a").unwrap();
            assert_ne!(replacement.slot, resumed.slot);
            let (saved, new_device) = replacement.load(PRODUCTION_CONTROL_PLANE).unwrap();
            assert!(saved.is_none());
            assert_ne!(device, new_device);
            assert!(
                legacy
                    .get(binding.slot.as_deref().unwrap())
                    .unwrap()
                    .is_some()
            );
            assert_eq!(
                legacy.get(ENROLLMENT_SECRET_SLOT).unwrap().as_deref(),
                Some("legacy-enrollment")
            );
            assert_eq!(
                legacy.get(DEVICE_IDENTITY_SECRET_SLOT).unwrap().as_deref(),
                Some("legacy-device")
            );
        });
    }

    #[test]
    fn runner_account_discards_queued_commands_after_logout_and_blocks_legacy_reentry() {
        fixture(|binding, store| {
            let (tx, rx) = mpsc::unbounded_channel();
            let mut controller = RemoteControlController::default();
            controller.runner_binding = Some(binding);
            controller.event_rx = Some(rx);
            controller.status = Status::Connected;
            tx.send(RemoteEvent::Command {
                run_id: "fixture".into(),
                seq: 1,
                command: RemoteCommand::Prompt {
                    turn_id: "turn".into(),
                    prompt: "private".into(),
                },
            })
            .unwrap();
            store.clear().unwrap();
            assert!(
                matches!(controller.try_next_event(),Some(RemoteEvent::Failed(error)) if error == STALE)
            );
            assert!(Binding::capture(Some("selected"), "folder-a").is_err());
            assert!(controller.try_next_event().is_none());
        });
    }
}
