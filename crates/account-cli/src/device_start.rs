use super::*;
use codewhale_secrets::account::AccountSessionError;
use std::time::Instant;

pub(super) fn activation_pending(error: &anyhow::Error) -> bool {
    matches!(
        error.downcast_ref::<AccountSessionError>(),
        Some(AccountSessionError::EnrollmentPending)
    )
}

fn denied_before_activation(error: &anyhow::Error) -> bool {
    error
        .downcast_ref::<CloudHttpError>()
        .is_some_and(|response| {
            !response.reconciliation_required
                && matches!(
                    (response.status, response.code()),
                    (
                        403,
                        Some(
                            "device_enrollment_consent_required"
                                | "device_access_denied"
                                | "device_scope_denied"
                        )
                    ) | (
                        409,
                        Some("api_key_limit_reached" | "device_enrollment_stale")
                    )
                )
        })
}

pub(super) fn enabled() -> bool {
    std::env::var_os("CODEWHALE_DEVICE_ENROLLMENT").as_deref() == Some(std::ffi::OsStr::new("1"))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct DeviceStart {
    pub(super) enrollment_version: Option<u32>,
    device_id: Option<String>,
    pub(super) device_code: String,
    pub(super) user_code: String,
    pub(super) verification_uri: String,
    pub(super) verification_uri_complete: String,
    pub(super) expires_in: u64,
    pub(super) interval: u64,
}

impl<T: CloudTransport> CloudClient<'_, T> {
    pub(super) fn interactive_login_required(&self, enroll: bool) -> Result<bool> {
        use codewhale_secrets::account::AccountSessionState;

        self.resume_enrollment()?;
        let snapshot = self.account_store.snapshot()?;
        let state = snapshot.runtime_info_at(chrono::Utc::now())?.state;
        if state == AccountSessionState::Expired && snapshot.requires_device_enrollment() {
            return Ok(self.fresh_auth_from_snapshot(snapshot, None)?.is_none());
        }
        if !matches!(
            state,
            AccountSessionState::Authenticated | AccountSessionState::OfflineCached
        ) {
            return Ok(true);
        }
        Ok((enroll || snapshot.requires_device_enrollment())
            && !snapshot
                .device_access()?
                .is_some_and(|access| access.enrollment_id.is_some()))
    }

    pub(super) fn login_or_resume<W: Write>(
        &self,
        login: &CloudLoginArgs,
        api_base: &str,
        profile: &str,
        out: &mut W,
        opener: &mut dyn FnMut(String) -> bool,
        sleeper: &mut dyn FnMut(Duration),
    ) -> Result<(AuthBundle, bool)> {
        if let Some(bundle) = self.resume_enrollment()? {
            return Ok((bundle, true));
        }
        let snapshot = self.account_store.begin_login()?;
        let device = self.start_device()?;
        validate_user_code(&device.user_code)?;
        validate_verification_url(&device.verification_uri, api_base, &device.user_code, false)?;
        let verification_uri_complete = validate_verification_url(
            &device.verification_uri_complete,
            api_base,
            &device.user_code,
            true,
        )?;
        writeln!(out, "Codewhale account sign-in")?;
        writeln!(out, "Code: {}", device.user_code)?;
        writeln!(out, "Open: {verification_uri_complete}")?;
        writeln!(out, "Profile: {}", printable(profile))?;
        writeln!(
            out,
            "Approve only a sign-in you started. Check that the browser shows the same code."
        )?;
        out.flush()?;
        if !login.no_open && !opener(verification_uri_complete) {
            writeln!(
                out,
                "Browser could not be opened; use the URL and code above."
            )?;
        }
        let bundle = self.poll_device(
            &device,
            &snapshot,
            Duration::from_secs(login.timeout_seconds),
            sleeper,
        )?;
        Ok((bundle, device.enrollment_version == Some(1)))
    }

    pub(super) fn start_device(&self) -> Result<DeviceStart> {
        let enroll = enabled() || self.account_store.snapshot()?.requires_device_enrollment();
        self.request_device(enroll)
    }

    pub(super) fn request_device(&self, enroll: bool) -> Result<DeviceStart> {
        let device_id = enroll.then(|| self.account_store.device_id()).transpose()?;
        let body = match &device_id {
            Some(id) => json_body(&serde_json::json!({"enrollmentVersion": 1, "deviceId": id}))?,
            None => b"{}".to_vec(),
        };
        let response = self.transport.execute(CloudRequest {
            method: HttpMethod::Post,
            path: "/api/cli/device/start".to_string(),
            bearer: None,
            body: Some(body),
        })?;
        let device: DeviceStart = expect_json(response, &[200])?;
        let suffix = if enroll { "&enrollment=1" } else { "" };
        let query = format!("user_code={}{}", device.user_code, suffix);
        if device.enrollment_version != enroll.then_some(1)
            || device.device_id != device_id
            || Url::parse(&device.verification_uri_complete)?.query() != Some(query.as_str())
        {
            bail!("The Codewhale service did not confirm this device sign-in request");
        }
        Ok(device)
    }

    pub(super) fn poll_device(
        &self,
        device: &DeviceStart,
        snapshot: &AccountSessionSnapshot,
        timeout: Duration,
        sleep: &mut dyn FnMut(Duration),
    ) -> Result<AuthBundle> {
        validate_device_code(&device.device_code)?;
        let server_lifetime =
            Duration::from_secs(device.expires_in.clamp(1, MAX_LOGIN_TIMEOUT_SECONDS));
        // The Codewhale account service answers HTTP 202 while the code is
        // still pending, so the first response is already meaningful: poll
        // immediately and sleep afterwards. It has no slow_down.
        let deadline = Instant::now() + timeout.min(server_lifetime);
        let mut bundle = codewhale_config::device_code::DeviceCodePoll::new(
            timeout.min(server_lifetime),
            "Codewhale account login timed out; run `codewhale login` to try again",
        )
        .interval_seconds(Some(device.interval))
        .max_interval_seconds(10)
        .run(sleep, || self.poll_device_once(device))?;
        let commit = (|| -> Result<bool> {
            if device.enrollment_version == Some(1) && bundle.user.is_none() {
                let me = self.transport.execute(CloudRequest {
                    method: HttpMethod::Get,
                    path: "/api/me".into(),
                    bearer: Some(bundle.access_token.clone()),
                    body: None,
                })?;
                bundle.user = Some(expect_json::<MeResponse>(me, &[200])?.user);
            }
            self.commit_login(device, snapshot, &bundle, || Instant::now() >= deadline)
        })();
        if !matches!(commit, Ok(true)) {
            if device.enrollment_version == Some(1)
                && !commit.as_ref().is_err_and(activation_pending)
                && Self::distinct_session(snapshot, &bundle)
            {
                let _ = self.revoke_session_bundle(&bundle);
            }
            commit?;
            if Instant::now() >= deadline {
                bail!("Codewhale account login timed out; run `codewhale login` to try again");
            }
            bail!("The signed-in account changed. Refresh and try again.");
        }
        if device.enrollment_version != Some(1) {
            let _ = self.revoke_previous_session(snapshot, &bundle);
        }
        Ok(bundle)
    }

    pub(super) fn distinct_session(previous: &AccountSessionSnapshot, bundle: &AuthBundle) -> bool {
        match previous.load() {
            Ok(Some(old)) => {
                old.bundle.refresh_token != bundle.refresh_token
                    && old
                        .bundle
                        .session
                        .as_ref()
                        .zip(bundle.session.as_ref())
                        .is_some_and(|(a, b)| a.id != b.id)
            }
            Ok(None) => true,
            Err(_) => false,
        }
    }

    pub(super) fn commit_login(
        &self,
        device: &DeviceStart,
        expected: &AccountSessionSnapshot,
        bundle: &AuthBundle,
        cancelled: impl Fn() -> bool,
    ) -> Result<bool> {
        validate_auth_bundle(bundle)?;
        if cancelled() {
            return Ok(false);
        }
        if device.enrollment_version != Some(1)
            && (enabled() || expected.requires_device_enrollment())
        {
            bail!("Approve this device before signing in again.");
        }
        if device.enrollment_version != Some(1) {
            return self.account_store.with_transaction(|transaction| {
                if !transaction.matches(expected) || cancelled() {
                    return Ok(false);
                }
                transaction.replace(bundle.clone())?;
                Ok(true)
            });
        }
        session::validate_enrollment_bundle(bundle)?;
        let device_id = self.account_store.device_id()?;
        if device.device_id.as_ref() != Some(&device_id) {
            bail!("The device identity changed. Sign in again.");
        }
        let runner = self.account_store.legacy_runner_proof(bundle, &device_id)?;
        let staged = self
            .account_store
            .with_transaction(|transaction| -> Result<_> {
                if !transaction.matches(expected) || cancelled() {
                    return Ok(None);
                }
                Ok(Some(transaction.stage_enrollment_with_runner(
                    &device_id,
                    bundle.clone(),
                    runner.as_ref(),
                )?))
            })?;
        let Some(staged) = staged else {
            return Ok(false);
        };
        self.finish_enrollment(&staged, bundle, &device_id)?;
        Ok(true)
    }

    fn finish_enrollment(
        &self,
        staged: &AccountSessionSnapshot,
        bundle: &AuthBundle,
        device_id: &str,
    ) -> Result<()> {
        let (pending, previous) = staged
            .pending_enrollment()?
            .ok_or(AccountSessionError::InvalidCredentials)?;
        let runner = pending
            .runner_proof(&self.account_store)
            .context(AccountSessionError::EnrollmentPending)?;
        let denied = self
            .account_store
            .with_transaction(|transaction| -> Result<_> {
                if !transaction.matches(staged) {
                    bail!("The signed-in account changed. Refresh and try again.");
                }
                match self.model_access_with_runner(bundle, device_id, None, runner.as_ref()) {
                    Ok(access) => {
                        if let Some(old) = previous.load()?
                            && old.bundle.session.as_ref().map(|s| &s.id) != bundle.session.as_ref().map(|s| &s.id) {
                            if old.bundle.refresh_token == bundle.refresh_token {
                                bail!("Account sessions must have distinct refresh credentials.");
                            }
                            let response = self.transport.execute(CloudRequest {
                                method: HttpMethod::Post,
                                path: "/api/auth/logout".into(),
                                bearer: None,
                                body: Some(json_body(&RefreshRequest { refresh_token: &old.bundle.refresh_token })?),
                            })?;
                            let receipt = expect_json::<serde_json::Value>(response, &[200])?;
                            if receipt["ok"] != true {
                                bail!("The previous session could not be disconnected. Run `codewhale login` again to finish.");
                            }
                        }
                        transaction.complete_enrollment(access)?;
                        Ok(None)
                    }
                    Err(error)
                        if denied_before_activation(&error)
                            && transaction.restore_rejected_enrollment()? =>
                    {
                        Ok(Some(error))
                    }
                    Err(error) => Err(error),
                }
            })
            .context(AccountSessionError::EnrollmentPending)?;
        match denied {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }

    pub(super) fn resume_enrollment(&self) -> Result<Option<AuthBundle>> {
        let staged = self.account_store.snapshot()?;
        let Some((pending, _)) = staged.pending_enrollment()? else {
            return Ok(None);
        };
        let device_id = self.account_store.device_id()?;
        if pending.device_id != device_id {
            bail!("The device identity changed. Sign out before signing in again.");
        }
        let bundle = pending.bundle;
        let expires = bundle
            .session
            .as_ref()
            .and_then(|s| chrono::DateTime::parse_from_rfc3339(&s.expires_at).ok())
            .ok_or(AccountSessionError::InvalidCredentials)?;
        let (bundle, staged) = self.account_store.with_transaction(|transaction| -> Result<_> {
            if !transaction.matches(&staged) {
                bail!("The signed-in account changed. Refresh and try again.");
            }
            let next = if expires.timestamp() <= chrono::Utc::now().timestamp() + 30 {
                self.refresh_bundle(bundle)?.ok_or_else(|| anyhow!("Device approval expired. Run `codewhale account logout` before signing in again."))?
            } else {
                bundle
            };
            session::validate_enrollment_bundle(&next)?;
            let updated = transaction.stage_enrollment(&device_id, next.clone())?;
            Ok((next, updated))
        })?;
        self.finish_enrollment(&staged, &bundle, &device_id)?;
        Ok(Some(bundle))
    }
}
