use std::collections::BTreeSet;

use semver::Version;
use serde_json::{Map, Value};

use super::{Bundle, quoted, shown};
use crate::agent_plugin::{is_kimi_plugin_name, is_standard_plugin_name, slugify_plugin_name};
use crate::manifest::{PluginMeta, validate_icon};

const MAX_VERSION_CHARS: usize = 64;
const MAX_KEYWORDS: usize = 64;

const DESCRIPTIVE_FIELDS: &[&str] = &[
    "$schema",
    "bugs",
    "categories",
    "category",
    "contributors",
    "defaultEnabled",
    "documentationUrl",
    "engines",
    "funding",
    "icon",
    "logo",
    "maintainers",
    "metadata",
    "network",
    "privacyPolicyUrl",
    "private",
    "publisher",
    "relevance",
    "screenshots",
    "strict",
    "supportUrl",
    "tags",
    "termsOfServiceUrl",
    "types",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum NameRule {
    Standard,
    Kimi,
}

impl NameRule {
    fn accepts(self, name: &str) -> bool {
        match self {
            Self::Standard => is_standard_plugin_name(name),
            Self::Kimi => is_kimi_plugin_name(name),
        }
    }
}

pub(super) fn take_metadata(
    bundle: &mut Bundle<'_>,
    fields: &mut Map<String, Value>,
    label: &str,
    rule: NameRule,
) -> Result<PluginMeta, String> {
    let raw_name = match fields.remove("name") {
        Some(Value::String(name)) if !name.trim().is_empty() => name.trim().to_string(),
        _ => return Err(format!("{label} needs a `name`")),
    };
    let mut display_name = fields
        .remove("displayName")
        .and_then(|value| text(&value, 128));
    let name = if rule.accepts(&raw_name) {
        raw_name
    } else {
        let slug = slugify_plugin_name(&raw_name)?;
        bundle.notice(
            format!("name `{raw_name}`"),
            format!("it is installed as `{slug}`, because plugin names here use lowercase letters, digits and hyphens"),
        );
        display_name.get_or_insert_with(|| shown(&raw_name, 128));
        slug
    };
    let version = version(bundle, fields.remove("version"));
    let icon = fields
        .get("icon")
        .and_then(Value::as_str)
        .filter(|icon| validate_icon(icon).is_ok())
        .map(str::to_string);
    let metadata = PluginMeta {
        name,
        description: take_text(fields, "description", 1_024),
        version,
        author: fields.remove("author").and_then(|value| author(&value)),
        display_name,
        icon,
        homepage: take_text(fields, "homepage", 2_048),
        repository: fields
            .remove("repository")
            .and_then(|value| described(&value, &["url"], 2_048)),
        license: fields
            .remove("license")
            .and_then(|value| described(&value, &["type", "name"], 128)),
        keywords: keywords(fields.remove("keywords")),
    };
    for field in DESCRIPTIVE_FIELDS {
        fields.remove(*field);
    }
    Ok(metadata)
}

pub(super) fn report_unknown_fields(bundle: &mut Bundle<'_>, fields: &Map<String, Value>) {
    let unknown = fields
        .iter()
        .filter(|(key, value)| !key.starts_with('_') && !super::is_empty_value(value))
        .map(|(key, _)| key.clone())
        .collect::<Vec<_>>();
    if !unknown.is_empty() {
        bundle.notice(
            "manifest",
            format!(
                "Codewhale does not know these fields, so they have no effect: {}",
                quoted(&unknown)
            ),
        );
    }
}

fn take_text(fields: &mut Map<String, Value>, key: &str, max_chars: usize) -> Option<String> {
    fields.remove(key).and_then(|value| text(&value, max_chars))
}

fn text(value: &Value, max_chars: usize) -> Option<String> {
    let Value::String(value) = value else {
        return None;
    };
    let cleaned = shown(value, usize::MAX)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if cleaned.is_empty() {
        return None;
    }
    if cleaned.chars().count() <= max_chars {
        return Some(cleaned);
    }
    let kept = cleaned.chars().take(max_chars - 1).collect::<String>();
    Some(format!("{}…", kept.trim_end()))
}

fn described(value: &Value, keys: &[&str], max_chars: usize) -> Option<String> {
    match value {
        Value::Object(object) => keys
            .iter()
            .find_map(|key| object.get(*key).and_then(|value| text(value, max_chars))),
        value => text(value, max_chars),
    }
}

fn author(value: &Value) -> Option<String> {
    let Value::Object(author) = value else {
        return text(value, 256);
    };
    let part = |key: &str| author.get(key).and_then(|value| text(value, 256));
    let name = part("name")
        .or_else(|| part("email"))
        .or_else(|| part("url"))?;
    let mut composed = name.clone();
    if let Some(email) = part("email").filter(|email| *email != name) {
        composed.push_str(&format!(" <{email}>"));
    }
    if let Some(url) = part("url").filter(|url| *url != name) {
        composed.push_str(&format!(" ({url})"));
    }
    text(&Value::String(composed), 256)
}

fn keywords(value: Option<Value>) -> Vec<String> {
    let values = match value {
        Some(Value::Array(values)) => values,
        Some(value @ Value::String(_)) => vec![value],
        _ => return Vec::new(),
    };
    let mut seen = BTreeSet::new();
    values
        .iter()
        .filter_map(|value| text(value, 128))
        .filter(|keyword| seen.insert(keyword.to_ascii_lowercase()))
        .take(MAX_KEYWORDS)
        .collect()
}

fn version(bundle: &mut Bundle<'_>, value: Option<Value>) -> String {
    const UNSTATED: &str = "0.0.0";
    let raw = match value {
        Some(Value::String(raw)) => raw.trim().to_string(),
        Some(Value::Number(raw)) => raw.to_string(),
        _ => return UNSTATED.to_string(),
    };
    let raw = raw.chars().take(MAX_VERSION_CHARS).collect::<String>();
    if raw.is_empty() {
        return UNSTATED.to_string();
    }
    if let Some(version) = semantic_version(&raw) {
        return version;
    }
    let build = raw
        .split(|ch: char| !ch.is_ascii_alphanumeric())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(".");
    let version = if build.is_empty() {
        UNSTATED.to_string()
    } else {
        format!("{UNSTATED}+{build}")
    };
    bundle.notice(
        format!("version `{raw}`"),
        format!("it is not a semantic version, so it is shown as {version}"),
    );
    version
}

fn semantic_version(raw: &str) -> Option<String> {
    if Version::parse(raw).is_ok() {
        return Some(raw.to_string());
    }
    let raw = raw.strip_prefix(['v', 'V']).unwrap_or(raw);
    let (core, suffix) = raw.split_at(raw.find(['-', '+']).unwrap_or(raw.len()));
    let mut parts = core
        .split('.')
        .map(|part| part.parse::<u64>().ok())
        .collect::<Option<Vec<_>>>()?;
    let mut suffix = suffix.to_string();
    if parts.len() > 3 {
        if !suffix.is_empty() {
            return None;
        }
        let rest = parts.split_off(3);
        suffix = format!(
            "+{}",
            rest.iter()
                .map(u64::to_string)
                .collect::<Vec<_>>()
                .join(".")
        );
    }
    parts.resize(3, 0);
    Version::parse(&format!("{}.{}.{}{suffix}", parts[0], parts[1], parts[2]))
        .ok()
        .map(|version| version.to_string())
}
