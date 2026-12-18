use super::*;
use hmac::{Hmac, Mac};

const SLOT: &str = "cwc-remote-control-enrollment-v1";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SavedRunner {
    schema_version: u64,
    control_plane_base: String,
    runner_enrollment_id: String,
    account_ref: String,
    device_id: String,
    target_ref: String,
    target_grant_ref: String,
    runtime_version: String,
    runtime_commit: String,
    bootstrap_secret: String,
}

#[derive(Serialize)]
#[doc = "A one-session migration proof. Only the runner identifier is suitable for receipts."]
pub struct LegacyRunnerProof {
    id: String,
    proof: String,
}

impl LegacyRunnerProof {
    #[doc = "Public enrollment identifier of the runner being replaced."]
    pub fn id(&self) -> &str {
        &self.id
    }

    pub(super) fn intent(&self) -> RunnerIntent {
        RunnerIntent {
            id: self.id.clone(),
            binding: hex(&Sha256::digest(self.proof.as_bytes())),
        }
    }
}

#[derive(Serialize, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct RunnerIntent {
    pub(super) id: String,
    binding: String,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn valid_id(id: &str) -> bool {
    id.strip_prefix("enrollment_")
        .is_some_and(|value| uuid::Uuid::parse_str(value).is_ok_and(|id| id.to_string() == value))
}

fn valid_secret(raw: &str) -> bool {
    raw.len() == 43
        && raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        && raw
            .as_bytes()
            .last()
            .is_some_and(|b| b"AEIMQUYcgkosw048".contains(b))
}

impl AccountSessionStore {
    #[doc = "Prove custody of the unprofiled production runner only in the default production profile."]
    pub fn legacy_runner_proof(
        &self,
        bundle: &AccountAuthBundle,
        device_id: &str,
    ) -> Result<Option<LegacyRunnerProof>, AccountSessionError> {
        if self.api_base != DEFAULT_ACCOUNT_API_BASE
            || self.auth_slot != account_auth_slot("default", DEFAULT_ACCOUNT_API_BASE)
        {
            return Ok(None);
        }
        let Some(raw) = self.secrets.get(SLOT)? else {
            return Ok(None);
        };
        let invalid = || AccountSessionError::InvalidCredentials;
        validate_account_auth_bundle(bundle)?;
        let user = bundle.user.as_ref().ok_or_else(invalid)?;
        let session = bundle.session.as_ref().ok_or_else(invalid)?;
        let saved: SavedRunner = serde_json::from_str(&raw).map_err(|_| invalid())?;
        if saved.control_plane_base != "https://api.codewhale.net/" || saved.account_ref != user.id
        {
            return Ok(None);
        }
        if saved.schema_version != 1
            || !valid_id(&saved.runner_enrollment_id)
            || !valid_secret(&saved.bootstrap_secret)
            || user.id.trim().is_empty()
            || session.id.trim().is_empty()
            || saved.device_id.is_empty()
            || saved.target_ref.is_empty()
            || saved.target_grant_ref.is_empty()
            || saved.runtime_version.is_empty()
            || saved.runtime_commit.is_empty()
            || self.device_id()? != device_id
        {
            return Err(invalid());
        }
        let id = saved.runner_enrollment_id;
        let payload = serde_json::to_vec(&[
            "codewhale.runner-migration.v1",
            &user.id,
            &session.id,
            device_id,
            &id,
        ])
        .map_err(|_| invalid())?;
        let key = Sha256::digest(saved.bootstrap_secret.as_bytes());
        let mut mac = Hmac::<sha2_10::Sha256>::new_from_slice(&key).map_err(|_| invalid())?;
        mac.update(&payload);
        let proof = hex(&mac.finalize().into_bytes());
        Ok(Some(LegacyRunnerProof { id, proof }))
    }
}

impl PendingDeviceEnrollment {
    #[doc = "Re-derive a staged runner proof without adopting a new or rotated legacy runner."]
    pub fn runner_proof(
        &self,
        store: &AccountSessionStore,
    ) -> Result<Option<LegacyRunnerProof>, AccountSessionError> {
        let Some(intent) = &self.runner_intent else {
            return Ok(None);
        };
        let proof = store
            .legacy_runner_proof(&self.bundle, &self.device_id)?
            .ok_or(AccountSessionError::InvalidCredentials)?;
        if &proof.intent() != intent {
            return Err(AccountSessionError::InvalidCredentials);
        }
        Ok(Some(proof))
    }
}
