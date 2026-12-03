use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use toml_edit::{DocumentMut, Item, Table, value};

use crate::fleet::profile::{
    FleetProfileScope, MAX_PROFILE_DOCUMENT_BYTES, parse_agent_profile_text,
    personal_agent_profile_dir, read_agent_profile_document, retire_personal_profile,
    save_agent_profile_document,
};

#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct WhaleSettings {
    pub color: Option<String>,
    pub external_agent_id: Option<String>,
    pub permission_posture: Option<String>,
    pub child_posture: Option<String>,
    pub account_agent_id: Option<String>,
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
        for id in [
            &self.external_agent_id,
            &self.account_agent_id,
            &self.home_thread_id,
        ]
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
    #[serde(flatten)]
    pub settings: WhaleSettings,
}

#[derive(Debug, thiserror::Error)]
#[error("Saved whale does not exist")]
pub struct Missing;

#[derive(Debug, thiserror::Error)]
#[error("The saved profile changed. Reopen it and retry.")]
pub struct Stale;

fn path_for(id: &str) -> Result<PathBuf> {
    ensure!(
        id.len() <= 64
            && id
                .bytes()
                .next()
                .is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
            && id
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
            && id != "default",
        "Invalid specialist whale ID"
    );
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
    })
}

pub fn list() -> Result<Vec<SavedWhale>> {
    let dir = personal_agent_profile_dir()?;
    let entries = match std::fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(err.into()),
    };
    let mut rows = Vec::new();
    for entry in entries {
        let path = entry?.path();
        if path.extension().is_none_or(|ext| ext != "toml") {
            continue;
        }
        let Some(raw) = read(&path)? else {
            continue;
        };
        match projection(&path, &raw) {
            Ok(row) => rows.push(row),
            Err(e) if e.is::<Missing>() => {}
            Err(e) => return Err(e),
        }
    }
    rows.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(rows)
}

pub fn get(id: &str) -> Result<SavedWhale> {
    let path = path_for(id)?;
    projection(&path, &read(&path)?.ok_or(Missing)?)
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
            "color" | "external_agent_id" | "permission_posture" | "child_posture"
            | "account_agent_id" | "home_thread_id" => (Some("whale"), field.as_str()),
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
    let raw = doc.to_string();
    let result = projection(&path, &raw)?;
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
    fn specialist_edits_share_the_native_profile_and_require_the_observed_revision() {
        let _guard = crate::test_support::lock_test_env();
        let home = tempfile::tempdir().unwrap();
        let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", home.path());
        let fields = json!({"name":"Review","purpose":"Inspect changes","soul":"Read the diff.","model":"my-model","model_provider_id":"local","permission_posture":"auto_review","child_posture":"ask"});
        let row = save("reviewer", fields.as_object().unwrap().clone(), None).unwrap();
        assert_eq!(list().unwrap().len(), 1);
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
        assert!(list().unwrap().is_empty());
        assert!(get("reviewer").unwrap_err().is::<Missing>());
    }
}
