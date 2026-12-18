//! System-skill installer: bundles first-party skills and auto-installs them
//! on first launch.

use std::fs;
use std::path::{Path, PathBuf};

use codewhale_runtime::config::{BundledSkillsConfig, BundledSkillsInstall, SkillsConfig};
use codewhale_skill_install::skill_parse::{self, normalize_skill_name_for_lookup};
use sha2::{Digest, Sha256};

#[cfg(test)]
const BUNDLED_SKILL_VERSION: &str = "27";

const SKILL_CREATOR_BODY: &str = include_str!("../assets/skills/skill-creator/SKILL.md");
const PLUGIN_CREATOR_BODY: &str = include_str!("../assets/skills/plugin-creator/SKILL.md");
const SKILL_INSTALLER_BODY: &str = include_str!("../assets/skills/skill-installer/SKILL.md");
const HELP_BODY: &str = include_str!("../assets/skills/help/SKILL.md");
const REVIEW_BODY: &str = include_str!("../assets/skills/review/SKILL.md");
const FORGET_BODY: &str = include_str!("../assets/skills/forget/SKILL.md");
/// `name sha256` lines for every body a bundled skill carried in canonical
/// history, plus bodies found installed in the field that no ref contains.
const SHIPPED_BODY_HASHES: &str = include_str!("system/shipped_hashes.txt");

fn body_sha256(body: &str) -> String {
    digest_hex(&Sha256::digest(body.as_bytes()))
}

fn digest_hex(digest: &[u8]) -> String {
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn hash_is_listed(table: &str, name: &str, body: &str) -> bool {
    let digest = body_sha256(body);
    table
        .lines()
        .filter_map(|line| line.split_once(' '))
        .any(|(skill, listed)| skill == name && listed == digest)
}

/// Whether `existing` is a body CodeWhale previously shipped for `name` (and
/// therefore safe to replace on upgrade) by listed SHA-256 hash.
fn is_superseded_shipped_body(name: &str, existing: &str) -> bool {
    hash_is_listed(SHIPPED_BODY_HASHES, name, existing)
}

/// Bundled skills whose installed body is neither the current one nor any
/// shipped one: customized by the user or from a generation this build cannot
/// identify. The installer never refreshes these.
#[must_use]
pub fn unrecognized_system_skills(
    skills_dir: &Path,
    policy: &BundledSkillsConfig,
) -> Vec<&'static str> {
    BUNDLED_SKILLS
        .iter()
        .filter(|skill| bundled_enabled(policy, skill.name))
        .filter(|skill| {
            fs::symlink_metadata(
                skills_dir
                    .join(".system")
                    .join(skill.name)
                    .join(".installed-from"),
            )
            .is_err()
        })
        .filter(|skill| {
            codewhale_util::fs_confined::read_to_string(
                skills_dir,
                &skills_dir.join(".system").join(skill.name).join("SKILL.md"),
            )
            .is_ok_and(|existing| {
                existing != skill.body && !is_superseded_shipped_body(skill.name, &existing)
            })
        })
        .map(|skill| skill.name)
        .collect()
}

struct BundledSkill {
    name: &'static str,
    body: &'static str,
    introduced_in: u32,
}

/// Skills auto-installed for every user on fresh install / upgrade.
const BUNDLED_SKILLS: &[BundledSkill] = &[
    BundledSkill {
        name: "skill-creator",
        body: SKILL_CREATOR_BODY,
        introduced_in: 1,
    },
    BundledSkill {
        name: "plugin-creator",
        body: PLUGIN_CREATOR_BODY,
        introduced_in: 3,
    },
    BundledSkill {
        name: "skill-installer",
        body: SKILL_INSTALLER_BODY,
        introduced_in: 3,
    },
    BundledSkill {
        name: "help",
        body: HELP_BODY,
        introduced_in: 7,
    },
    BundledSkill {
        name: "review",
        body: REVIEW_BODY,
        introduced_in: 5,
    },
    BundledSkill {
        name: "forget",
        body: FORGET_BODY,
        introduced_in: 12,
    },
];

/// Product-facing grouping for the bundled catalog.
///
/// User and compatible skills remain outside these two buckets. The grouping
/// is deliberately attached to the shipped catalog instead of inferred from
/// arbitrary community metadata.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum BundledSkillTier {
    CoreAgentic,
    FormatTooling,
}

impl BundledSkillTier {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::CoreAgentic => "core",
            Self::FormatTooling => "tools",
        }
    }
}

/// Return the curated tier for a bundled skill name.
#[must_use]
pub fn bundled_skill_tier(name: &str) -> Option<BundledSkillTier> {
    if !is_bundled_skill_name(name) {
        return None;
    }
    let tier = match name {
        "skill-creator" | "plugin-creator" | "skill-installer" | "help" => {
            BundledSkillTier::FormatTooling
        }
        _ => BundledSkillTier::CoreAgentic,
    };
    Some(tier)
}

/// Canonical names of every skill in the shipped starter pack, in bundle order.
///
/// Exposed so the catalog fixture matrix (#4698) can assert a *bijection*
/// between the checked-in fixture and the real bundle: a skill added or removed
/// without updating the fixture fails the build rather than silently changing
/// what every user gets installed.
#[must_use]
#[cfg(test)]
pub fn bundled_skill_names() -> Vec<&'static str> {
    BUNDLED_SKILLS.iter().map(|skill| skill.name).collect()
}

#[must_use]
#[cfg(test)]
pub fn bundled_skill_generation() -> &'static str {
    BUNDLED_SKILL_VERSION
}

const RETIRED_BUNDLED_SKILL_NAMES: &[&str] = &[
    "agent-experience",
    "batch",
    "best-of-n",
    "contributor-onboarding",
    "cordis-composition-reference",
    "cordis-plugin-development",
    "dataviz",
    "debug",
    "delegate",
    "dependency-update",
    "document",
    "documents",
    "docx",
    "editing-cordis-compositions",
    "feedback",
    "feishu",
    "fleet-manager",
    "flights",
    "frontend-design",
    "github",
    "gmail",
    "google-calendar",
    "handoff",
    "health",
    "image-search",
    "implement",
    "interview",
    "mcp-builder",
    "mcp-discovery",
    "money",
    "pdf",
    "personal-goals",
    "photos",
    "plan",
    "podcast",
    "pptx",
    "presentations",
    "release",
    "research",
    "security-review",
    "shopping",
    "simplify",
    "social-media",
    "spotify",
    "spreadsheets",
    "test",
    "tts",
    "v4-best-practices",
    "verify",
    "webapp-testing",
    "xlsx",
];

pub(super) fn retired_bundled_skill_name(name: &str) -> Option<&'static str> {
    let name = normalize_skill_name_for_lookup(name);
    RETIRED_BUNDLED_SKILL_NAMES
        .iter()
        .copied()
        .find(|retired| *retired == name)
}

fn shipped_by(name: &str, generation: u32) -> bool {
    if let Some(starter) = BUNDLED_SKILLS.iter().find(|skill| skill.name == name) {
        return generation >= starter.introduced_in;
    }
    let introduced = match name {
        "delegate" => 2,
        "feishu" | "v4-best-practices" | "documents" | "mcp-builder" | "pdf" | "presentations"
        | "spreadsheets" => 3,
        "fleet-manager" => 4,
        "batch" | "dataviz" | "debug" | "dependency-update" | "document" | "docx"
        | "frontend-design" | "implement" | "interview" | "plan" | "pptx" | "release"
        | "research" | "security-review" | "simplify" | "test" | "verify" | "webapp-testing"
        | "xlsx" => 5,
        "best-of-n" => 6,
        "contributor-onboarding" => 8,
        "handoff" => 9,
        "mcp-discovery" => 10,
        "feedback" | "social-media" | "health" | "flights" | "github" | "gmail"
        | "google-calendar" | "image-search" | "money" | "personal-goals" | "photos"
        | "podcast" | "shopping" | "spotify" | "tts" => 12,
        "agent-experience"
        | "cordis-composition-reference"
        | "cordis-plugin-development"
        | "editing-cordis-compositions" => 21,
        _ => return false,
    };
    generation >= introduced
}

fn retired_bundled_body_matches(retired: &str, body: &str) -> bool {
    is_superseded_shipped_body(retired, body)
}

pub(super) fn legacy_receipt_paths(root: &Path, name: &str) -> Vec<PathBuf> {
    starter::legacy_receipt_paths(root, name)
}

fn retired_bundled_copy_matches_shipped(owned: &Path, copy: &Path, retired: &str) -> bool {
    if !starter::legacy_generation(owned).is_some_and(|generation| shipped_by(retired, generation))
        || !starter::legacy_tree_is_shipped(owned, retired).unwrap_or(false)
    {
        return false;
    }
    let Ok(body) = codewhale_util::fs_confined::read_to_string(owned, copy) else {
        return false;
    };
    if !retired_bundled_body_matches(retired, &body) {
        return false;
    }
    let Ok((parsed, _)) = skill_parse::parse_verified_content(copy, &body) else {
        return false;
    };
    retired_bundled_skill_name(&parsed.name) == Some(retired)
}

fn retired_listed(names: &Option<Vec<String>>, retired: &str) -> bool {
    names
        .iter()
        .flatten()
        .any(|entry| retired_bundled_skill_name(entry) == Some(retired))
}

#[must_use]
pub fn retired_bundled_copy_disabled(
    policy: &BundledSkillsConfig,
    path: &Path,
    name: &str,
    owned: &Path,
) -> bool {
    retired_bundled_skill_name(name).is_some_and(|retired| {
        let expected = owned.join(retired).join("SKILL.md");
        retired_listed(&policy.disabled, retired)
            && fs::symlink_metadata(owned.join(retired).join(".installed-from")).is_err()
            && super::roots::paths_refer_to_same_dir(path, &expected)
            && retired_bundled_copy_matches_shipped(owned, &expected, retired)
    })
}

/// Whether a skill name matches one of the bundled first-party skills.
///
/// Used by `/skills` to distinguish user-created skills (which should be
/// surfaced prominently) from the always-installed bundle (which can be
/// rendered compactly when many skills are present).
///
/// Prefer [`is_exact_bundled_skill`] when classifying audit rows — name-only
/// matches can collide with user overrides of the same command name.
#[must_use]
pub fn is_bundled_skill_name(name: &str) -> bool {
    BUNDLED_SKILLS.iter().any(|s| s.name == name)
}

/// True when `name` is a bundled skill **and** `skill_md_content` exactly
/// matches the shipped asset body (byte-for-byte).
///
/// Used by the skill audit inventory so a user-edited copy of a bundled name
/// is not misclassified as built-in.
#[must_use]
pub fn is_exact_bundled_skill(name: &str, skill_md_content: &str) -> bool {
    BUNDLED_SKILLS
        .iter()
        .any(|s| s.name == name && s.body == skill_md_content)
}

mod starter;
pub use starter::install_system_skills;

pub fn canonical_bundled_skill_name(name: &str) -> Option<&'static str> {
    static CANONICAL: std::sync::LazyLock<std::collections::HashMap<&'static str, &'static str>> =
        std::sync::LazyLock::new(|| {
            BUNDLED_SKILLS
                .iter()
                .map(|skill| {
                    let canonical =
                        skill_parse::parse_verified_content(Path::new("SKILL.md"), skill.body)
                            .ok()
                            .and_then(|(parsed, _)| {
                                parsed.aliases.into_iter().find_map(|alias| {
                                    BUNDLED_SKILLS
                                        .iter()
                                        .find(|entry| entry.name == alias)
                                        .map(|entry| entry.name)
                                })
                            })
                            .unwrap_or(skill.name);
                    (skill.name, canonical)
                })
                .collect()
        });
    CANONICAL
        .get(normalize_skill_name_for_lookup(name).as_str())
        .copied()
}

fn listed(names: &Option<Vec<String>>, name: &str) -> bool {
    let canonical = canonical_bundled_skill_name(name);
    canonical.is_some()
        && names
            .iter()
            .flatten()
            .any(|entry| canonical_bundled_skill_name(entry) == canonical)
}

pub(super) fn bundled_enabled(policy: &BundledSkillsConfig, name: &str) -> bool {
    !listed(&policy.disabled, name)
        && (policy.selected.as_ref().is_none_or(Vec::is_empty) || listed(&policy.selected, name))
}

pub(super) fn bundled_disabled_reason(
    policy: &BundledSkillsConfig,
    name: &str,
) -> Option<&'static str> {
    if !is_bundled_skill_name(name) || bundled_enabled(policy, name) {
        return None;
    }
    if listed(&policy.disabled, name) {
        Some("disabled in [skills.bundled] disabled")
    } else {
        Some("not in [skills.bundled] selected")
    }
}

pub(super) fn bundled_explicit_only(policy: &BundledSkillsConfig, name: &str) -> bool {
    bundled_enabled(policy, name) && listed(&policy.explicit_only, name)
}

fn read_bundled_copy_body(path: &Path, name: &str, owned: &Path) -> Option<String> {
    let expected = owned.join(".system").join(name).join("SKILL.md");
    if !is_bundled_skill_name(name)
        || !super::roots::paths_refer_to_same_dir(path, &expected)
        || fs::symlink_metadata(owned.join(".system").join(name).join(".installed-from")).is_ok()
    {
        return None;
    }
    let body = codewhale_util::fs_confined::read_to_string(owned, &expected).ok()?;
    (is_exact_bundled_skill(name, &body) || is_superseded_shipped_body(name, &body)).then_some(body)
}

pub fn is_bundled_copy(path: &Path, name: &str, owned: &Path) -> bool {
    read_bundled_copy_body(path, name, owned).is_some()
}

pub fn verified_bundled_skill_dir(path: &Path, name: &str, owned: &Path) -> Option<PathBuf> {
    let owned = fs::canonicalize(owned).ok()?;
    read_bundled_copy_body(path, name, &owned)?;
    Some(owned.join(".system").join(name))
}

#[derive(Debug, serde::Serialize)]
pub struct BundledSkillStatus {
    pub name: &'static str,
    pub path: std::path::PathBuf,
    pub reason: String,
}

#[derive(Debug, serde::Serialize)]
pub struct BundledSkillsStatus {
    pub install: BundledSkillsInstall,
    pub marker_generation: Option<String>,
    pub installed: usize,
    pub selected_missing: Vec<&'static str>,
    pub disabled: Vec<&'static str>,
    pub explicit_only: Vec<&'static str>,
    pub shadowed: Vec<&'static str>,
    pub unknown: Vec<String>,
    pub retired: Vec<String>,
    pub ignored: Vec<String>,
    pub skills: Vec<BundledSkillStatus>,
}

impl BundledSkillsStatus {
    pub fn summary(&self) -> String {
        format!(
            "Bundled skills: install={}, generation={}, installed={}, selected missing={}, disabled={}, explicit-only={}, shadowed={}",
            match self.install {
                BundledSkillsInstall::Auto => "auto",
                BundledSkillsInstall::All => "all",
                BundledSkillsInstall::None => "none",
            },
            self.marker_generation
                .as_deref()
                .unwrap_or("missing or invalid"),
            self.installed,
            self.selected_missing.len(),
            self.disabled.len(),
            self.explicit_only.len(),
            self.shadowed.len()
        )
    }

    pub fn inspection(&self) -> Vec<String> {
        let mut lines = vec![self.summary()];
        if !self.unknown.is_empty() {
            lines.push(format!(
                "Unknown bundled names: {}",
                self.unknown.join(", ")
            ));
        }
        if !self.retired.is_empty() {
            lines.push(format!("No longer bundled: {}", self.retired.join(", ")));
        }
        if !self.ignored.is_empty() {
            lines.push(format!(
                "Ignored explicit_only entries: {}",
                self.ignored.join(", ")
            ));
        }
        lines.extend(
            self.skills
                .iter()
                .map(|row| format!("{}: {} ({})", row.name, row.reason, row.path.display())),
        );
        lines
    }
}

pub fn bundled_skills_status(
    config: &SkillsConfig,
    registry: &super::SkillRegistry,
) -> Option<BundledSkillsStatus> {
    let owned = codewhale_runtime::config::owned_skills_dir()?;
    let policy = &config.bundled;
    let marker_generation = starter::installed_fingerprint(&owned).ok().flatten();
    let mut status = BundledSkillsStatus {
        install: policy.install.unwrap_or_default(),
        marker_generation,
        installed: 0,
        selected_missing: vec![],
        disabled: vec![],
        explicit_only: vec![],
        shadowed: vec![],
        unknown: vec![],
        retired: vec![],
        ignored: vec![],
        skills: vec![],
    };
    for (field, names) in [
        ("selected", &policy.selected),
        ("disabled", &policy.disabled),
        ("explicit_only", &policy.explicit_only),
    ] {
        for name in names.iter().flatten() {
            if let Some(retired) = retired_bundled_skill_name(name) {
                let copy = owned.join(retired).join("SKILL.md");
                let installed = fs::metadata(&copy).is_ok_and(|meta| meta.is_file());
                let has_marker =
                    fs::symlink_metadata(owned.join(retired).join(".installed-from")).is_ok();
                let matches_shipped =
                    installed && retired_bundled_copy_matches_shipped(&owned, &copy, retired);
                let hidden = retired_listed(&policy.disabled, retired)
                    && installed
                    && !has_marker
                    && matches_shipped;
                let state = match (field, installed) {
                    ("disabled", true) if has_marker => format!(
                        "installed copy at {} has .installed-from and stays active",
                        copy.display()
                    ),
                    ("disabled", true) if !matches_shipped => format!(
                        "copy at {} was customized or renamed and stays active",
                        copy.display()
                    ),
                    ("disabled", true) => format!("installed copy at {} is hidden", copy.display()),
                    ("disabled", false) => {
                        "no copy installed; this entry can be removed".to_string()
                    }
                    (_, true) if hidden => "hidden by disabled".to_string(),
                    (_, true) => format!(
                        "this entry has no effect; the copy at {} loads as a user skill",
                        copy.display()
                    ),
                    (_, false) => "no copy installed; this entry can be removed".to_string(),
                };
                status.retired.push(format!("{field}={retired} ({state})"));
            } else if canonical_bundled_skill_name(name).is_none() {
                status
                    .unknown
                    .push(format!("{field}={}", name.escape_debug()));
            } else if field == "explicit_only" && !bundled_enabled(policy, name) {
                status.ignored.push(name.escape_debug().to_string());
            }
        }
    }
    for skill in BUNDLED_SKILLS {
        let path = owned.join(".system").join(skill.name).join("SKILL.md");
        let installed = codewhale_util::fs_confined::read_to_string(&owned, &path).is_ok();
        status.installed += usize::from(installed);
        let selected = registry
            .skills
            .iter()
            .find(|entry| entry.name == skill.name);
        let shadowed =
            selected.filter(|entry| !super::roots::paths_refer_to_same_dir(&entry.path, &path));
        let reason = if !bundled_enabled(policy, skill.name) {
            status.disabled.push(skill.name);
            let reason = if listed(&policy.disabled, skill.name) {
                "disabled by config"
            } else {
                "not selected by config"
            };
            if installed && !is_bundled_copy(&path, skill.name, &owned) {
                format!("manual or managed copy unaffected; bundled name {reason}")
            } else if let Some(selected) = shadowed {
                format!("{reason}; active copy at {}", selected.path.display())
            } else {
                reason.to_string()
            }
        } else if let Some(selected) = shadowed {
            status.shadowed.push(skill.name);
            format!("shadowed by {}", selected.path.display())
        } else if !installed {
            status.selected_missing.push(skill.name);
            "selected but not installed".to_string()
        } else if !is_bundled_copy(&path, skill.name, &owned) {
            "manual or managed copy preserved".to_string()
        } else if bundled_explicit_only(policy, skill.name) {
            status.explicit_only.push(skill.name);
            "explicit-only by config".to_string()
        } else {
            "installed".to_string()
        };
        status.skills.push(BundledSkillStatus {
            name: skill.name,
            path,
            reason,
        });
    }
    Some(status)
}

#[cfg(test)]
mod tests;
