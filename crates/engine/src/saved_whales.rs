use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use toml_edit::{DocumentMut, Item, Table, value};

use crate::fleet::profile::{
    AgentProfile, FleetProfileScope, MAX_PROFILE_DOCUMENT_BYTES, agent_document_entries,
    parse_agent_profile_text, personal_agent_profile_dir, read_agent_profile_document,
    retire_personal_profile, save_agent_profile_document,
};

#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct WhaleSettings {
    #[serde(skip_serializing)]
    pub instance_id: Option<uuid::Uuid>,
    pub color: Option<String>,
    pub external_agent_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub external_agent_transport: Option<String>,
    pub permission_posture: Option<String>,
    pub child_posture: Option<String>,
    #[serde(skip_serializing)]
    account_agent_id: Option<String>,
    pub home_thread_id: Option<String>,
}

impl WhaleSettings {
    pub(crate) fn validate(&self) -> Result<()> {
        let ranks = ["ask", "accept_edits", "auto_review", "full_access"];
        let rank = |s: &str| {
            ranks
                .iter()
                .position(|candidate| *candidate == s)
                .context("Unknown whale permission posture")
        };
        let parent = self.permission_posture.as_deref().map(rank).transpose()?;
        let child = self.child_posture.as_deref().map(rank).transpose()?;
        ensure!(
            parent.zip(child).is_none_or(|(p, c)| c <= p),
            "Child posture exceeds the saved parent posture"
        );
        ensure!(
            self.external_agent_id
                .as_deref()
                .is_none_or(crate::external_agents::valid_agent_id),
            "Invalid external agent ID"
        );
        ensure!(
            self.external_agent_transport
                .as_deref()
                .is_none_or(|transport| transport
                    == crate::runtime_threads::EXECUTOR_TRANSPORT_ACP
                    && self.external_agent_id.is_some()),
            "A saved external transport requires an external agent and must be acp"
        );
        for id in [&self.account_agent_id, &self.home_thread_id]
            .into_iter()
            .flatten()
        {
            ensure!(
                !id.is_empty()
                    && id.len() <= 256
                    && id
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"._:-".contains(&b)),
                "Invalid linked agent or thread ID"
            );
        }
        Ok(())
    }
}

#[derive(Debug, Serialize)]
pub struct SavedWhale {
    pub id: String,
    pub name: String,
    pub purpose: Option<String>,
    pub soul: Option<String>,
    pub model: Option<String>,
    pub model_provider_id: Option<String>,
    pub revision: String,
    pub scope: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fleet_member_selector: Option<String>,
    pub fleet_role: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fleet_unavailable_reason: Option<&'static str>,
    #[serde(flatten)]
    pub settings: WhaleSettings,
}

#[derive(Debug, thiserror::Error)]
#[error("Saved whale does not exist")]
pub struct Missing;

#[derive(Debug, thiserror::Error)]
#[error("The saved profile changed. Reopen it and retry.")]
pub struct Stale;

pub(crate) const ACP_FLEET_UNAVAILABLE: &str = "Fleet cannot enforce this ACP agent’s delegated tool permissions. Open the whale interactively or choose a native Fleet worker.";

pub fn supports_acp_model_pin(value: &str) -> bool {
    value.len() <= crate::external_agents::acp::MAX_VALUE_BYTES
        && !value.eq_ignore_ascii_case("auto")
        && crate::fleet::profile::is_model_hint(value)
}

pub fn valid_id(id: &str) -> bool {
    id.len() <= 64
        && id
            .bytes()
            .next()
            .is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
        && id != "default"
}

fn path_for(id: &str) -> Result<PathBuf> {
    ensure!(valid_id(id), "Invalid specialist whale ID");
    Ok(personal_agent_profile_dir()?.join(format!("{id}.toml")))
}

fn read(path: &Path) -> Result<Option<String>> {
    read_agent_profile_document(FleetProfileScope::Personal, Path::new(""), path)
}

fn projection(path: &Path, raw: &str) -> Result<SavedWhale> {
    #[derive(Deserialize)]
    struct Metadata {
        whale: Option<WhaleSettings>,
    }
    let meta: Metadata = toml::from_str(raw)?;
    let settings = meta.whale.ok_or(Missing)?;
    let profile = parse_agent_profile_text(path, raw)?;
    ensure!(
        path.file_stem().and_then(|s| s.to_str()) == Some(profile.id.as_str()),
        "Whale filename and ID differ"
    );
    let fleet_unavailable_reason = if settings.external_agent_transport.is_some() {
        Some(ACP_FLEET_UNAVAILABLE)
    } else if settings.permission_posture.is_some() || settings.child_posture.is_some() {
        Some("Saved permission posture requires a session child")
    } else if settings.instance_id.is_none() {
        Some("Save the whale again to establish its Fleet identity")
    } else {
        None
    };
    let fleet_member_selector = settings
        .instance_id
        .filter(|_| fleet_unavailable_reason.is_none())
        .map(|instance| format!("whale:{}:{instance}", profile.id));
    let fleet_role = crate::fleet::profile::canonical_public_role_name(&profile.profile.role.name);
    Ok(SavedWhale {
        name: profile.display_name.unwrap_or_else(|| profile.id.clone()),
        id: profile.id,
        purpose: profile.description,
        soul: profile.profile.role.instructions,
        model: profile.profile.model,
        model_provider_id: profile.profile.provider,
        settings,
        scope: "personal",
        revision: codewhale_runtime::hashing::sha256_hex(raw.as_bytes()),
        fleet_member_selector,
        fleet_role,
        fleet_unavailable_reason,
    })
}

#[derive(Default, Serialize)]
pub struct SavedWhaleList {
    pub whales: Vec<SavedWhale>,
    pub unreadable_profiles: usize,
}

pub fn list() -> Result<SavedWhaleList> {
    let dir = personal_agent_profile_dir()?;
    let entries = match agent_document_entries(&dir) {
        Ok(entries) => entries,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Ok(SavedWhaleList::default());
        }
        Err(err) => return Err(err.into()),
    };
    let mut result = SavedWhaleList::default();
    for entry in entries {
        let Ok(path) = entry else {
            result.unreadable_profiles += 1;
            continue;
        };
        if path.extension().is_none_or(|ext| ext != "toml") {
            continue;
        }
        match read(&path).and_then(|raw| raw.map(|text| projection(&path, &text)).transpose()) {
            Ok(Some(row)) => result.whales.push(row),
            Ok(None) => {}
            Err(e) if e.is::<Missing>() => {}
            Err(_) => result.unreadable_profiles += 1,
        }
    }
    result.whales.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(result)
}

pub fn get(id: &str) -> Result<SavedWhale> {
    let path = path_for(id)?;
    projection(&path, &read(&path)?.ok_or(Missing)?)
}

pub fn fleet_selector_identity(selector: &str) -> Option<(&str, uuid::Uuid)> {
    let (id, instance) = selector.strip_prefix("whale:")?.split_once(':')?;
    if !valid_id(id) {
        return None;
    }
    let uuid = uuid::Uuid::parse_str(instance).ok()?;
    (uuid.to_string() == instance).then_some((id, uuid))
}

#[cfg(test)]
pub(crate) fn read_fleet_member(selector: &str) -> Result<AgentProfile> {
    read_fleet_member_checked(selector, None)
}

pub(crate) fn read_fleet_member_checked(
    selector: &str,
    expected_revision: Option<&str>,
) -> Result<AgentProfile> {
    let (id, _) =
        fleet_selector_identity(selector).context("Invalid saved whale Fleet selector")?;
    let path = path_for(id)?;
    let raw = read(&path)?.ok_or(Missing)?;
    let whale = projection(&path, &raw)?;
    if let Some(expected) = expected_revision {
        let expected = expected.trim();
        if whale.revision != expected {
            return Err(Stale.into());
        }
    }
    if let Some(reason) = whale.fleet_unavailable_reason {
        anyhow::bail!(reason);
    }
    ensure!(
        whale.fleet_member_selector.as_deref() == Some(selector),
        "Saved whale Fleet identity or permission posture changed"
    );
    let mut profile = parse_agent_profile_text(&path, &raw)?;
    profile.origin = crate::fleet::roster::ProfileOrigin::Personal;
    Ok(profile)
}

pub fn save(id: &str, fields: Map<String, Value>, revision: Option<&str>) -> Result<SavedWhale> {
    let path = path_for(id)?;
    let current = read(&path)?;
    let mut doc = match (&current, revision) {
        (None, None) => {
            let mut doc = DocumentMut::new();
            doc["id"] = value(id);
            doc["base_role"] = value("general");
            doc["whale"] = Item::Table(Table::new());
            doc["whale"]["instance_id"] = value(uuid::Uuid::new_v4().to_string());
            doc
        }
        (None, Some(_)) => return Err(Missing.into()),
        (Some(_), None) => return Err(Stale.into()),
        (Some(raw), Some(expected)) => {
            if projection(&path, raw)?.revision != expected {
                return Err(Stale.into());
            }
            raw.parse::<DocumentMut>()?
        }
    };
    for (field, input) in fields {
        let (parent, key) = match field.as_str() {
            "name" => (None, "display_name"),
            "purpose" => (None, "description"),
            "soul" => (Some("instructions"), "text"),
            "model" => (None, "model"),
            "model_provider_id" => (None, "provider"),
            "color"
            | "external_agent_id"
            | "external_agent_transport"
            | "permission_posture"
            | "child_posture"
            | "home_thread_id" => (Some("whale"), field.as_str()),
            _ => anyhow::bail!("Unknown whale field: {field}"),
        };
        let table = if let Some(parent) = parent {
            if !doc.contains_key(parent) {
                doc[parent] = Item::Table(Table::new());
            }
            doc[parent]
                .as_table_like_mut()
                .context("Invalid whale metadata table")?
        } else {
            doc.as_table_mut()
        };
        if key == "model" {
            table.remove("model_id");
            table.remove("model_hint");
        }
        if input.is_null() {
            table.remove(key);
        } else {
            let text = input
                .as_str()
                .context("Whale fields must be strings or null")?;
            ensure!(
                text.len() <= MAX_PROFILE_DOCUMENT_BYTES,
                "Whale field is too large"
            );
            table.insert(key, value(text));
        }
    }
    if !doc["whale"]
        .as_table_like()
        .is_some_and(|table| table.contains_key("instance_id"))
    {
        doc["whale"]["instance_id"] = value(uuid::Uuid::new_v4().to_string());
    }
    let raw = doc.to_string();
    let result = projection(&path, &raw)?;
    ensure!(
        result.settings.external_agent_id.is_none() || result.soul.is_none(),
        "External agent sessions use the agent’s own instructions"
    );
    save_agent_profile_document(
        FleetProfileScope::Personal,
        Path::new(""),
        &path,
        current.as_deref(),
        id,
        &raw,
    )?;
    Ok(result)
}

pub fn remove(id: &str, revision: Option<&str>) -> Result<()> {
    let path = path_for(id)?;
    let raw = read(&path)?.ok_or(Missing)?;
    let row = projection(&path, &raw)?;
    if revision.is_some_and(|r| r != row.revision) {
        return Err(Stale.into());
    }
    retire_personal_profile(&path, &raw)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn fleet_selector_uses_the_personal_instance_and_rejects_recreation() {
        let _home = crate::test_support::SealedHome::new();
        let first = save(
            "reader",
            json!({"name":"Reader", "soul":"Check the source", "model":"fast", "model_provider_id":"local"})
                .as_object().unwrap().clone(),
            None,
        ).unwrap();
        let selector = first.fleet_member_selector.as_deref().unwrap();
        assert_eq!(first.fleet_role, "general");
        let changed = save(
            "reader",
            Map::from_iter([("name".into(), json!("Renamed"))]),
            Some(&first.revision),
        )
        .unwrap();
        assert_eq!(changed.fleet_member_selector.as_deref(), Some(selector));
        let member = read_fleet_member(selector).unwrap();
        assert_eq!(member.origin, crate::fleet::roster::ProfileOrigin::Personal);
        assert_eq!(
            member.profile.role.instructions.as_deref(),
            Some("Check the source")
        );
        assert_eq!(member.profile.provider.as_deref(), Some("local"));
        assert_eq!(member.profile.model.as_deref(), Some("fast"));
        let restricted = save(
            "reader",
            Map::from_iter([("child_posture".into(), json!("ask"))]),
            Some(&changed.revision),
        )
        .unwrap();
        assert!(restricted.fleet_member_selector.is_none());
        assert!(read_fleet_member(selector).is_err());
        remove("reader", Some(&restricted.revision)).unwrap();
        let recreated = save("reader", Map::new(), None).unwrap();
        assert_ne!(recreated.fleet_member_selector.as_deref(), Some(selector));
        assert!(read_fleet_member(selector).is_err());
    }

    #[test]
    fn explicit_acp_profiles_keep_exact_models_and_clear_legacy_aliases() {
        let _home = crate::test_support::SealedHome::new();
        for (id, alias) in [("first", "model_hint"), ("second", "model_id")] {
            let native = save(id, Map::new(), None).unwrap();
            let path = path_for(id).unwrap();
            let raw = format!("{alias} = 'native'\n{}", read(&path).unwrap().unwrap());
            std::fs::write(&path, raw).unwrap();
            let old = get(id).unwrap();
            for invalid in [
                json!({"external_agent_transport":"acp"}),
                json!({"external_agent_id":"devin","external_agent_transport":"cli"}),
            ] {
                assert!(
                    save(
                        id,
                        invalid.as_object().unwrap().clone(),
                        Some(&old.revision)
                    )
                    .is_err()
                );
            }
            let fields = json!({"external_agent_id":"devin", "external_agent_transport":"acp", "model":"model-b"});
            let pinned =
                save(id, fields.as_object().unwrap().clone(), Some(&old.revision)).unwrap();
            assert_eq!(
                pinned.settings.external_agent_transport.as_deref(),
                Some("acp")
            );
            assert_eq!(pinned.model.as_deref(), Some("model-b"));
            assert_eq!(pinned.fleet_unavailable_reason, Some(ACP_FLEET_UNAVAILABLE));
            assert!(read_fleet_member(native.fleet_member_selector.as_ref().unwrap()).is_err());
            let cleared = save(
                id,
                Map::from_iter([("model".into(), Value::Null)]),
                Some(&pinned.revision),
            )
            .unwrap();
            assert!(cleared.model.is_none());
            assert_eq!(
                cleared.settings.external_agent_transport.as_deref(),
                Some("acp")
            );
        }
    }

    #[test]
    fn listing_keeps_valid_profiles_and_skips_malformed_neighbors() {
        let _guard = crate::test_support::lock_test_env();
        let home = tempfile::tempdir().unwrap();
        let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", home.path());
        let fields = Map::from_iter([("name".into(), json!("Reader"))]);
        let whale = save("reader", fields, None).unwrap();
        let bad = path_for("invalid").unwrap();
        std::fs::write(&bad, "[broken").unwrap();
        let listed = list().unwrap();
        assert_eq!(listed.whales.len(), 1);
        assert_eq!(listed.whales[0].id, whale.id);
        assert_eq!(listed.unreadable_profiles, 1);
        std::fs::remove_file(&bad).unwrap();
        for fields in [
            json!({"external_agent_id":"../reader"}),
            json!({"account_agent_id":"different-account"}),
            json!({"external_agent_id":"codex","soul":"Use these instructions"}),
        ] {
            assert!(
                save(
                    "reader",
                    fields.as_object().unwrap().clone(),
                    Some(&whale.revision)
                )
                .is_err()
            );
        }
        let path = path_for("reader").unwrap();
        let raw = read(&path).unwrap().unwrap() + "\naccount_agent_id = \"foreign\"\n";
        let local = projection(&path, &raw).unwrap();
        assert!(
            serde_json::to_value(local)
                .unwrap()
                .get("account_agent_id")
                .is_none()
        );
    }

    #[test]
    fn specialist_edits_share_the_native_profile_and_require_the_observed_revision() {
        let _guard = crate::test_support::lock_test_env();
        let home = tempfile::tempdir().unwrap();
        let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", home.path());
        let fields = json!({"name":"Review","purpose":"Inspect changes","soul":"Read the diff.","model":"my-model","model_provider_id":"local","permission_posture":"auto_review","child_posture":"ask"});
        let row = save("reviewer", fields.as_object().unwrap().clone(), None).unwrap();
        assert_eq!(list().unwrap().whales.len(), 1);
        let path = path_for("reviewer").unwrap();
        let raw = read(&path).unwrap().unwrap();
        let profile = parse_agent_profile_text(&path, &raw).unwrap();
        assert_eq!(profile.id, "reviewer");
        assert_eq!(
            profile.profile.role.instructions.as_deref(),
            Some("Read the diff.")
        );
        assert_eq!(profile.profile.provider.as_deref(), Some("local"));
        let change = Map::from_iter([("name".into(), json!("Code reviewer"))]);
        let next = save("reviewer", change.clone(), Some(&row.revision)).unwrap();
        assert_ne!(row.revision, next.revision);
        assert!(
            save("reviewer", change, Some(&row.revision))
                .unwrap_err()
                .is::<Stale>()
        );
        assert!(
            remove("reviewer", Some(&row.revision))
                .unwrap_err()
                .is::<Stale>()
        );
        assert!(
            save(
                "reviewer",
                Map::from_iter([("child_posture".into(), json!("full_access"))]),
                Some(&next.revision)
            )
            .is_err()
        );
        assert_eq!(get("reviewer").unwrap().name, "Code reviewer");
        assert!(get("../reviewer").is_err());
        remove("reviewer", Some(&next.revision)).unwrap();
        assert!(list().unwrap().whales.is_empty());
        assert!(get("reviewer").unwrap_err().is::<Missing>());
    }
}
