use std::collections::BTreeSet;
use std::io::Read;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use codewhale_config::PluginId;
use codewhale_runtime::hashing::sha256_hex;
use ring::signature::{ED25519, UnparsedPublicKey};
use serde::{Deserialize, Serialize};

use super::{MANAGED_POLICY_SCHEMA_VERSION, ManagedPluginPolicy};
use crate::registry::{
    harden_plugin_state_file, open_existing_regular_file, open_state_lock,
    save_state_with_size_check, state_lock_path, validate_existing_plugin_state_parent,
};

pub const SIGNED_POLICY_FILE_NAME: &str = "managed-policy.signed.json";
const PIN_FILE: &str = "managed-policy.pin.json";
const FLOOR_FILE: &str = "managed-policy.floor.json";
const DOMAIN: &[u8] = b"codewhale.managed-plugin-policy/v1\0";
const MAX_ENVELOPE: usize = 256 * 1024;
const MAX_LIFETIME: u64 = 7 * 24 * 60 * 60;
const MAX_SAFE_INTEGER: u64 = (1_u64 << 53) - 1;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Pin {
    schema_version: u32,
    organization_id: String,
    account_id: String,
    key_id: String,
    public_key: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    schema_version: u32,
    alg: String,
    key_id: String,
    payload_b64: String,
    sig_b64: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Payload {
    schema_version: u32,
    key_id: String,
    organization_id: String,
    account_id: String,
    revision: u64,
    issued_at: u64,
    expires_at: u64,
    policy: Rules,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Rules {
    schema_version: u32,
    allowed_plugins: Vec<PluginId>,
    allow_unlisted: bool,
}

#[derive(Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Floor {
    revision: u64,
    payload_sha256: String,
}

pub(super) fn selected(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.eq_ignore_ascii_case(SIGNED_POLICY_FILE_NAME))
}

fn read(path: &Path, limit: usize) -> Result<Vec<u8>, String> {
    let file = open_existing_regular_file(path, false)?.ok_or("Missing signed policy data")?;
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "Cannot read signed policy data")?;
    if bytes.len() > limit {
        return Err("Oversized signed policy data".into());
    }
    Ok(bytes)
}

fn valid_id(id: &str) -> bool {
    id.len() <= 128
        && id.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_.:-".contains(&c))
}

fn plugin_id(id: &PluginId) -> bool {
    let mut fields = id.as_str().split('/');
    let scope = fields.next().unwrap_or_default();
    let hash = fields.next().unwrap_or_default();
    let name = fields.next().unwrap_or_default();
    fields.next().is_none()
        && matches!(scope, "user" | "workspace" | "builtin")
        && hash.len() == 12
        && hash
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
        && (crate::agent_plugin::is_standard_plugin_name(name)
            || crate::agent_plugin::is_kimi_plugin_name(name))
}

fn check_path(path: &Path) -> Result<(), String> {
    if !selected(path) || !path.is_absolute() {
        return Err("Signed policy needs its reserved absolute path".into());
    }
    validate_existing_plugin_state_parent(path)
}

fn enrollment(path: &Path) -> Result<(Pin, Vec<u8>), String> {
    check_path(path)?;
    let pin: Pin = serde_json::from_slice(&read(&path.with_file_name(PIN_FILE), 4096)?)
        .map_err(|_| "Invalid policy enrollment")?;
    let key = STANDARD
        .decode(&pin.public_key)
        .map_err(|_| "Invalid policy key")?;
    if pin.schema_version != 1
        || !valid_id(&pin.key_id)
        || !valid_id(&pin.account_id)
        || !valid_id(&pin.organization_id)
        || key.len() != 32
    {
        return Err("Invalid policy enrollment".into());
    }
    Ok((pin, key))
}

pub fn signed_policy_enrollment(path: &Path) -> Result<(String, String), String> {
    let (pin, _) = enrollment(path)?;
    Ok((pin.organization_id, pin.account_id))
}

fn floor(path: &Path) -> Result<Floor, String> {
    let floor: Floor = serde_json::from_slice(&read(&path.with_file_name(FLOOR_FILE), 1024)?)
        .map_err(|_| "Invalid policy revision record")?;
    if floor.revision == 0 && floor.payload_sha256.is_empty()
        || floor.revision > 0
            && floor.payload_sha256.len() == 64
            && floor.payload_sha256.bytes().all(|c| c.is_ascii_hexdigit())
    {
        Ok(floor)
    } else {
        Err("Invalid policy revision record".into())
    }
}

fn verify(
    path: &Path,
    bytes: &[u8],
    now: u64,
) -> Result<(Envelope, Floor, ManagedPluginPolicy), String> {
    if bytes.len() > MAX_ENVELOPE {
        return Err("Policy envelope exceeds 256 KiB".into());
    }
    let (pin, key) = enrollment(path)?;
    let signed: Envelope =
        serde_json::from_slice(bytes).map_err(|_| "Invalid signed policy envelope")?;
    if signed.schema_version != 1 || signed.alg != "ed25519" || signed.key_id != pin.key_id {
        return Err("Unexpected policy key or format".into());
    }
    let payload = STANDARD
        .decode(&signed.payload_b64)
        .map_err(|_| "Invalid policy payload")?;
    let signature = STANDARD
        .decode(&signed.sig_b64)
        .map_err(|_| "Invalid policy signature")?;
    UnparsedPublicKey::new(&ED25519, key)
        .verify(&[DOMAIN, payload.as_slice()].concat(), &signature)
        .map_err(|_| "Policy signature check failed")?;
    let data: Payload =
        serde_json::from_slice(&payload).map_err(|_| "Invalid signed policy payload")?;
    if data.schema_version != 1
        || data.key_id != pin.key_id
        || data.account_id != pin.account_id
        || data.organization_id != pin.organization_id
        || !(1..=MAX_SAFE_INTEGER).contains(&data.revision)
    {
        return Err("Policy enrollment or revision mismatch".into());
    }
    if data.issued_at == 0
        || data.issued_at > now
        || data.expires_at <= now
        || data.expires_at > MAX_SAFE_INTEGER
        || data.expires_at - data.issued_at > MAX_LIFETIME
    {
        return Err("Policy is outside its validity period".into());
    }
    let rules = data.policy;
    if rules.schema_version != MANAGED_POLICY_SCHEMA_VERSION
        || rules.allow_unlisted
        || rules.allowed_plugins.len() > 1024
        || !rules.allowed_plugins.iter().all(plugin_id)
        || !rules
            .allowed_plugins
            .windows(2)
            .all(|pair| pair[0] < pair[1])
    {
        return Err("Invalid signed plugin allowlist".into());
    }
    let policy = ManagedPluginPolicy {
        schema_version: rules.schema_version,
        allow_unlisted: false,
        allowed_plugins: BTreeSet::from_iter(rules.allowed_plugins),
    };
    let receipt = Floor {
        revision: data.revision,
        payload_sha256: sha256_hex(payload),
    };
    Ok((signed, receipt, policy))
}

fn current_time() -> Result<u64, String> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|time| time.as_secs())
        .map_err(|_| "Policy clock unavailable".to_string())
}

fn write(path: &Path, document: &impl Serialize) -> Result<(), String> {
    save_state_with_size_check(path, document, harden_plugin_state_file, |size| {
        if size > MAX_ENVELOPE as u64 {
            return Err("Policy file exceeds 256 KiB".into());
        }
        Ok(())
    })
}

pub fn install_signed_policy(path: &Path, envelope: &[u8]) -> Result<u64, String> {
    check_path(path)?;
    let mut lock = fd_lock::RwLock::new(open_state_lock(&state_lock_path(path), true)?);
    let _held = lock.write().map_err(|_| "Policy lock unavailable")?;
    let (signed, next, _) = verify(path, envelope, current_time()?)?;
    let last = floor(path)?;
    if next.revision < last.revision || next.revision == last.revision && next != last {
        return Err("Policy revision is stale or conflicts with its receipt".into());
    }
    if next != last {
        write(&path.with_file_name(FLOOR_FILE), &next)?;
    }
    write(path, &signed)?;
    Ok(next.revision)
}

pub fn invalidate_signed_policy(path: &Path) -> Result<(), String> {
    check_path(path)?;
    let mut lock = fd_lock::RwLock::new(open_state_lock(&state_lock_path(path), true)?);
    let _held = lock.write().map_err(|_| "Policy lock unavailable")?;
    write(path, &serde_json::json!({"invalidated":true}))
}

pub(super) fn load(path: &Path) -> Result<ManagedPluginPolicy, String> {
    check_path(path)?;
    let lock = fd_lock::RwLock::new(open_state_lock(&state_lock_path(path), false)?);
    let _held = lock.read().map_err(|_| "Policy lock unavailable")?;
    let (_, receipt, policy) = verify(path, &read(path, MAX_ENVELOPE)?, current_time()?)?;
    if receipt != floor(path)? {
        return Err("Policy does not match the installed revision".into());
    }
    Ok(policy)
}

#[cfg(test)]
mod tests;
