use super::*;

pub(crate) const ENGINE_SETTINGS_PATH: &str = "/api/me/engine-settings";
pub(crate) const MAX_DOCUMENT_BYTES: usize = 64 * 1024;
pub(crate) const MAX_ANSWER_BYTES: usize = MAX_DOCUMENT_BYTES + 1024;
const SCHEMA_VERSION: u64 = 1;
const MAX_NAME_CHARS: usize = 64;
const MAX_MODEL_CHARS: usize = 200;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Precondition {
    Revision(u64),
    NothingSaved,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyncRefusal {
    Unavailable,
    NoRevision,
    Unreadable,
    TooLarge,
    DeviceSession,
    NotAllowed,
    SignedOut,
    ChangedElsewhere,
    Failed(u16),
    Unconfirmed,
}

impl std::fmt::Display for SyncRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Unavailable => "Settings sync is not available yet. Nothing was changed.",
            Self::NoRevision => {
                "The account answered without a revision number, so nothing was read or changed."
            }
            Self::Unreadable => {
                "This version of Codewhale cannot read the settings in your account, so nothing was changed. Update Codewhale and try again."
            }
            Self::TooLarge => "These settings are too large to sync. Nothing was changed.",
            Self::DeviceSession => {
                "This computer uses a device sign-in, which cannot sync settings, so nothing was changed. Run `codewhale login` and try again."
            }
            Self::NotAllowed => {
                "This sign-in is not allowed to sync settings, so nothing was changed. Run `codewhale login` and try again."
            }
            Self::SignedOut => {
                "Your account sign-in has ended, so nothing was changed. Run `codewhale login` and try again."
            }
            Self::ChangedElsewhere => {
                "Your account settings changed somewhere else, so nothing was changed. Try again."
            }
            Self::Failed(status) => {
                return write!(
                    f,
                    "The Codewhale service could not sync settings (HTTP {status}). Nothing was changed."
                );
            }
            Self::Unconfirmed => {
                "The Codewhale service did not confirm the save, so your account may or may not have changed. This computer was not changed. Run `codewhale account push --dry-run` to check."
            }
        })
    }
}

impl std::error::Error for SyncRefusal {}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum AccountRecord {
    Saved {
        settings: SyncedSettings,
        revision: u64,
    },
    NothingSaved,
}

impl AccountRecord {
    pub(super) fn into_parts(self) -> (SyncedSettings, Precondition) {
        match self {
            Self::Saved { settings, revision } => (settings, Precondition::Revision(revision)),
            Self::NothingSaved => (SyncedSettings::default(), Precondition::NothingSaved),
        }
    }
}

pub(super) fn read_record(response: &CloudResponse) -> Result<AccountRecord, SyncRefusal> {
    match response.status {
        200 | 201 => {}
        401 => return Err(SyncRefusal::SignedOut),
        403 => return Err(SyncRefusal::NotAllowed),
        404 | 503 => return Err(SyncRefusal::Unavailable),
        409 | 412 | 428 => return Err(SyncRefusal::ChangedElsewhere),
        413 => return Err(SyncRefusal::TooLarge),
        status => return Err(SyncRefusal::Failed(status)),
    }
    if response.body.len() > MAX_ANSWER_BYTES {
        return Err(SyncRefusal::TooLarge);
    }
    let Ok(Value::Object(mut body)) = serde_json::from_slice(&response.body) else {
        return Err(SyncRefusal::Unreadable);
    };
    match (body.remove("settings"), body.remove("revision")) {
        (Some(Value::Null), Some(Value::Null)) => Ok(AccountRecord::NothingSaved),
        (Some(_), None | Some(Value::Null)) => Err(SyncRefusal::NoRevision),
        (Some(Value::Object(mut document)), Some(revision)) => {
            let revision = revision.as_u64().ok_or(SyncRefusal::NoRevision)?;
            if document
                .remove("schemaVersion")
                .and_then(|version| version.as_u64())
                != Some(SCHEMA_VERSION)
            {
                return Err(SyncRefusal::Unreadable);
            }
            let settings: SyncedSettings = serde_json::from_value(Value::Object(document))
                .map_err(|_| SyncRefusal::Unreadable)?;
            if !well_formed(&settings) {
                return Err(SyncRefusal::Unreadable);
            }
            Ok(AccountRecord::Saved { settings, revision })
        }
        _ => Err(SyncRefusal::Unreadable),
    }
}

pub(super) fn confirm_saved(response: &CloudResponse) -> Result<(), SyncRefusal> {
    match (response.status, read_record(response)) {
        (200 | 201, Ok(AccountRecord::Saved { .. })) => Ok(()),
        (400..=499, Err(refusal)) => Err(refusal),
        _ => Err(SyncRefusal::Unconfirmed),
    }
}

pub(super) fn document_body(settings: &SyncedSettings) -> Result<Vec<u8>> {
    if !well_formed(settings) {
        bail!("These settings cannot be shared. Nothing was changed.");
    }
    let mut document = serde_json::to_value(settings)?;
    document["schemaVersion"] = SCHEMA_VERSION.into();
    let body = serde_json::to_vec(&serde_json::json!({ "settings": document }))?;
    if body.len() > MAX_DOCUMENT_BYTES {
        bail!(SyncRefusal::TooLarge);
    }
    Ok(body)
}

fn well_formed(settings: &SyncedSettings) -> bool {
    settings.model_preferences.as_ref().is_none_or(|choices| {
        choices.iter().all(|(provider, choice)| {
            is_plain_model(&SyncedModel {
                provider: provider.clone(),
                model: choice.value().to_owned(),
            })
        })
    }) && settings.theme.as_deref().is_none_or(is_plain_name)
        && settings.language.as_deref().is_none_or(is_plain_name)
        && settings.default_model.as_ref().is_none_or(is_plain_model)
        && settings
            .pinned_models
            .as_ref()
            .is_none_or(|pins| pins.iter().all(is_plain_model))
}

fn is_plain_name(value: &str) -> bool {
    (1..=MAX_NAME_CHARS).contains(&value.len())
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

pub fn is_plain_model(entry: &SyncedModel) -> bool {
    let id = entry.model.as_str();
    let lower = id.to_ascii_lowercase();
    is_plain_name(&entry.provider)
        && (1..=MAX_MODEL_CHARS).contains(&id.len())
        && id.bytes().all(|byte| {
            byte.is_ascii_alphanumeric()
                || matches!(byte, b'-' | b'_' | b'.' | b':' | b'/' | b'@' | b'+')
        })
        && !id.starts_with(['/', '.', '-'])
        && !id.contains("://")
        && !id.contains("..")
        && !["arn:", "sk-", "sk_", "cwc_", "file:"]
            .iter()
            .any(|prefix| lower.starts_with(prefix))
        && !(id.len() > 2 && id.as_bytes()[1] == b':' && id.as_bytes()[2] == b'/')
}
