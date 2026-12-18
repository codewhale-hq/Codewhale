use crate::config_backup::{checked_config_sibling_path, config_sibling_path_unchecked};
use crate::config_document;
use crate::config_store::toml_error_location;
use crate::external_credentials::quote_os_path;
use crate::path_io::{checked_path_exists, read_checked_permissions_file};
use crate::provider_toml::PERMISSIONS_FILE_NAME;
use crate::state_dirs::resolve_config_path;
use anyhow::Context as _;
use anyhow::{Result, bail};
use codewhale_execpolicy::{PermissionAction, Ruleset, ToolAskRule, unreachable_rule_warning};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use std::ffi::OsStr;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

/// Sibling `permissions.toml` schema.
///
/// Each rule is a typed condition that can deny, allow, or ask before a tool
/// invocation. The approval card persists ask rules and narrowly scoped,
/// exact allow grants; deny rules remain manually authored.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PermissionsToml {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<ToolAskRule>,
}

/// On-disk state of the active sibling `permissions.toml`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PermissionsFileState {
    /// No sibling permission file exists.
    Missing,
    /// The sibling permission file exists but contains no TOML content.
    Empty,
    /// The sibling permission file contains a parsed TOML document.
    Present,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PermissionRuleWarning {
    pub rule_index: usize,
    pub tool: String,
    pub message: String,
}

/// A parsed, read-only view of the active sibling `permissions.toml`.
///
/// Removal tokens bind a displayed rule index to the exact file bytes that
/// produced this snapshot. A later editor must present the rule again when
/// another process changed the file instead of deleting whichever rule moved
/// into the old index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PermissionsSnapshot {
    path: PathBuf,
    file_state: PermissionsFileState,
    permissions: PermissionsToml,
    removal_tokens: Vec<String>,
    warnings: Vec<PermissionRuleWarning>,
}

impl PermissionsSnapshot {
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    #[must_use]
    pub fn file_exists(&self) -> bool {
        self.file_state != PermissionsFileState::Missing
    }

    #[must_use]
    pub fn file_state(&self) -> PermissionsFileState {
        self.file_state
    }

    #[must_use]
    pub fn permissions(&self) -> &PermissionsToml {
        &self.permissions
    }

    #[must_use]
    pub fn rules(&self) -> &[ToolAskRule] {
        &self.permissions.rules
    }

    #[must_use]
    pub fn warnings(&self) -> &[PermissionRuleWarning] {
        &self.warnings
    }

    #[must_use]
    pub fn rule_warning(&self, index: usize) -> Option<&str> {
        self.warnings
            .iter()
            .find(|warning| warning.rule_index == index)
            .map(|warning| warning.message.as_str())
    }

    /// Return the opaque confirmation token for a zero-based rule index.
    #[must_use]
    pub fn removal_token(&self, index: usize) -> Option<&str> {
        self.removal_tokens.get(index).map(String::as_str)
    }
}

impl PermissionsToml {
    pub fn rule_warnings(&self) -> impl Iterator<Item = PermissionRuleWarning> + '_ {
        self.rules
            .iter()
            .enumerate()
            .filter_map(|(rule_index, rule)| {
                let message = unreachable_rule_warning(rule)?;
                Some(PermissionRuleWarning {
                    rule_index,
                    tool: rule.tool.clone(),
                    message: codewhale_sanitize::redact::redact_secrets(&message)
                        .chars()
                        .filter(|c| !c.is_control())
                        .collect(),
                })
            })
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    #[must_use]
    pub fn ruleset(&self) -> Ruleset {
        let mut denied = Vec::new();
        let mut trusted = Vec::new();
        let mut ask_rules = Vec::new();

        for rule in &self.rules {
            match rule.action {
                PermissionAction::Deny => {
                    // Command-based deny rules are promoted to denied_prefixes
                    // so they are caught by execpolicy's deny-always-wins check.
                    if let Some(cmd) = &rule.command
                        && !rule.command_exact
                        && rule.workspace.is_none()
                    {
                        denied.push(cmd.clone());
                    }
                    // Always keep in ask_rules for path-based and tool-only matching.
                    ask_rules.push(rule.clone());
                }
                PermissionAction::Allow => {
                    // Command-based allow rules are promoted to trusted_prefixes
                    // for arity-aware matching.  Path-only allow rules are
                    // handled through ask_rules (they skip the approval prompt).
                    if let Some(cmd) = &rule.command
                        && !rule.command_exact
                        && rule.workspace.is_none()
                    {
                        trusted.push(cmd.clone());
                    }
                    // Keep in ask_rules so path-only allow rules also work.
                    ask_rules.push(rule.clone());
                }
                PermissionAction::Ask => {
                    ask_rules.push(rule.clone());
                }
            }
        }

        Ruleset::user(trusted, denied).with_ask_rules(ask_rules)
    }
}

#[must_use]
pub fn permissions_path_for_config_path(config_path: &Path) -> PathBuf {
    config_sibling_path_unchecked(config_path, OsStr::new(PERMISSIONS_FILE_NAME))
}

pub(crate) fn checked_permissions_path_for_config_path(config_path: &Path) -> Result<PathBuf> {
    checked_config_sibling_path(config_path, OsStr::new(PERMISSIONS_FILE_NAME))
}

pub fn resolve_permissions_path(config_path: Option<PathBuf>) -> Result<PathBuf> {
    checked_permissions_path_for_config_path(&resolve_config_path(config_path)?)
}

pub fn collect_unreachable_rule_warnings(
    path: &Path,
    permissions: &PermissionsToml,
) -> Vec<PermissionRuleWarning> {
    permissions
        .rule_warnings()
        .inspect(|warning| {
            tracing::warn!(
                target: "codewhale::config::permissions",
                path = %path.display(),
                rule_index = warning.rule_index + 1,
                warning = %warning.message,
                "unreachable permissions.toml rule"
            );
        })
        .collect()
}

/// Load the active sibling permission rules with confirmation tokens suitable
/// for a later compare-and-remove operation.
pub fn load_permissions_snapshot(config_path: Option<PathBuf>) -> Result<PermissionsSnapshot> {
    let path = resolve_permissions_path(config_path)?;
    let (file_exists, raw, permissions) = read_permissions_state(&path)?;
    let file_state = if !file_exists {
        PermissionsFileState::Missing
    } else if raw.is_empty() {
        PermissionsFileState::Empty
    } else {
        PermissionsFileState::Present
    };
    let removal_tokens = (0..permissions.rules.len())
        .map(|index| permission_removal_token(&path, &raw, index))
        .collect();
    let warnings = collect_unreachable_rule_warnings(&path, &permissions);
    Ok(PermissionsSnapshot {
        path,
        file_state,
        permissions,
        removal_tokens,
        warnings,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StalePermissionSnapshot {
    detail: String,
}

impl std::fmt::Display for StalePermissionSnapshot {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.detail)
    }
}

impl std::error::Error for StalePermissionSnapshot {}

/// Remove one zero-based permission rule if `expected_token` still describes
/// that exact index in the current file.
///
/// The file is re-read only after acquiring the same adjacent lock used by
/// append operations. This makes the token check and atomic replacement one
/// transaction, preventing stale list views from deleting a different rule.
pub fn remove_permission_rule(
    config_path: Option<PathBuf>,
    index: usize,
    expected_token: &str,
) -> Result<ToolAskRule> {
    let path = resolve_permissions_path(config_path)?;
    config_document::with_config_write_lock(&path, |path| {
        let (file_exists, raw, permissions) = read_permissions_state(path)?;
        if !file_exists {
            return Err(anyhow::Error::new(StalePermissionSnapshot {
                detail: format!(
                    "permissions changed after they were listed; reload {} and retry",
                    quote_os_path(path)
                ),
            }));
        }
        let rule = permissions.rules.get(index).cloned().ok_or_else(|| {
            anyhow::Error::new(StalePermissionSnapshot {
                detail: format!(
                    "permission rule {} no longer exists in {}; list rules again",
                    index + 1,
                    quote_os_path(path)
                ),
            })
        })?;
        let current_token = permission_removal_token(path, &raw, index);
        if current_token != expected_token {
            return Err(anyhow::Error::new(StalePermissionSnapshot {
                detail: format!(
                    "permissions changed after they were listed; reload {} and retry",
                    quote_os_path(path)
                ),
            }));
        }

        let mut document = parse_permissions_document(path, &raw)?;
        let rules_item = document.get_mut("rules").with_context(|| {
            format!(
                "permissions at {} no longer contain a rules array",
                quote_os_path(path)
            )
        })?;
        let orphaned_header = remove_permission_rule_item(rules_item, index)?;
        if let Some(header) = orphaned_header {
            let trailing = format!(
                "{header}{}",
                document.trailing().as_str().unwrap_or_default()
            );
            document.set_trailing(trailing);
        }
        let body = document.to_string();
        let persisted = parse_generated_permissions(path, &body)?;
        if persisted.rules.len() + 1 != permissions.rules.len() {
            bail!(
                "refusing inconsistent permission removal at {}",
                quote_os_path(path)
            );
        }
        write_permissions_atomic(path, body.as_bytes())?;
        Ok(rule)
    })
}

pub(crate) fn load_sibling_permissions(config_path: &Path) -> Result<PermissionsToml> {
    let permissions_path = checked_permissions_path_for_config_path(config_path)?;
    let (_, _, permissions) = read_permissions_state(&permissions_path)?;
    let _ = collect_unreachable_rule_warnings(&permissions_path, &permissions);
    Ok(permissions)
}

pub(crate) fn read_permissions_state(path: &Path) -> Result<(bool, String, PermissionsToml)> {
    let file_exists = checked_path_exists(path)?;
    let raw = if file_exists {
        read_checked_permissions_file(path)?
    } else {
        String::new()
    };
    let permissions = if raw.trim().is_empty() {
        PermissionsToml::default()
    } else {
        toml::from_str(&raw).map_err(|err| {
            anyhow::anyhow!(
                "failed to parse permissions at {} ({}); file contents were omitted",
                quote_os_path(path),
                toml_error_location(Some(&raw), &err)
            )
        })?
    };
    Ok((file_exists, raw, permissions))
}

pub(crate) fn parse_permissions_document(path: &Path, raw: &str) -> Result<toml_edit::DocumentMut> {
    if raw.trim().is_empty() {
        Ok(toml_edit::DocumentMut::new())
    } else {
        raw.parse::<toml_edit::DocumentMut>().map_err(|_| {
            anyhow::anyhow!(
                "failed to edit permissions at {}; file contents were omitted",
                quote_os_path(path)
            )
        })
    }
}

pub(crate) fn parse_generated_permissions(path: &Path, body: &str) -> Result<PermissionsToml> {
    toml::from_str(body).map_err(|_| {
        anyhow::anyhow!(
            "generated invalid permissions document for {}; file contents were omitted",
            quote_os_path(path)
        )
    })
}

pub(crate) fn permission_removal_token(path: &Path, raw: &str, index: usize) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"codewhale-permission-removal-v1\0");
    hasher.update(quote_os_path(path).as_bytes());
    hasher.update(b"\0");
    hasher.update(index.to_le_bytes());
    hasher.update(b"\0");
    hasher.update(raw.as_bytes());
    let digest = hasher.finalize();
    let mut token = String::with_capacity(24);
    for byte in &digest[..12] {
        use std::fmt::Write as _;
        let _ = write!(&mut token, "{byte:02x}");
    }
    token
}

pub(crate) fn append_permission_rule(item: &mut toml_edit::Item, rule: &ToolAskRule) -> Result<()> {
    match item {
        toml_edit::Item::ArrayOfTables(rules) => {
            rules.push(permission_rule_table(rule));
            Ok(())
        }
        toml_edit::Item::Value(value) => {
            let Some(rules) = value.as_array_mut() else {
                bail!("`rules` in permissions.toml must be an array");
            };
            rules.push(toml_edit::Value::InlineTable(permission_rule_inline_table(
                rule,
            )));
            Ok(())
        }
        _ => bail!("`rules` in permissions.toml must be an array"),
    }
}

pub(crate) fn remove_permission_rule_item(
    item: &mut toml_edit::Item,
    index: usize,
) -> Result<Option<String>> {
    match item {
        toml_edit::Item::ArrayOfTables(rules) => {
            if index >= rules.len() {
                bail!("permission rule index changed before removal");
            }
            let file_header = if index == 0 {
                rules
                    .get(index)
                    .and_then(|rule| rule.decor().prefix())
                    .and_then(toml_edit::RawString::as_str)
                    .map(str::to_owned)
            } else {
                None
            };
            rules.remove(index);
            if let Some(header) = file_header.as_deref()
                && let Some(next_rule) = rules.get_mut(0)
            {
                let next_prefix = next_rule
                    .decor()
                    .prefix()
                    .and_then(toml_edit::RawString::as_str)
                    .unwrap_or_default()
                    .to_owned();
                next_rule
                    .decor_mut()
                    .set_prefix(format!("{header}{next_prefix}"));
                return Ok(None);
            }
            Ok(file_header)
        }
        toml_edit::Item::Value(value) => {
            let Some(rules) = value.as_array_mut() else {
                bail!("`rules` in permissions.toml must be an array");
            };
            if index >= rules.len() {
                bail!("permission rule index changed before removal");
            }
            rules.remove(index);
            Ok(None)
        }
        _ => bail!("`rules` in permissions.toml must be an array"),
    }
}

pub(crate) fn permission_rule_table(rule: &ToolAskRule) -> toml_edit::Table {
    let mut table = toml_edit::Table::new();
    table["tool"] = toml_edit::value(rule.tool.clone());
    if let Some(command) = rule.command.as_deref() {
        table["command"] = toml_edit::value(command);
    }
    if rule.command_exact {
        table["command_exact"] = toml_edit::value(true);
    }
    if let Some(path) = rule.path.as_deref() {
        table["path"] = toml_edit::value(path);
    }
    if let Some(workspace) = rule.workspace.as_deref() {
        table["workspace"] = toml_edit::value(workspace);
    }
    if rule.action != PermissionAction::Ask {
        table["action"] = toml_edit::value(match rule.action {
            PermissionAction::Allow => "allow",
            PermissionAction::Ask => "ask",
            PermissionAction::Deny => "deny",
        });
    }
    table
}

pub(crate) fn permission_rule_inline_table(rule: &ToolAskRule) -> toml_edit::InlineTable {
    let mut table = toml_edit::InlineTable::new();
    table.insert("tool", toml_edit::Value::from(rule.tool.clone()));
    if let Some(command) = rule.command.as_deref() {
        table.insert("command", toml_edit::Value::from(command));
    }
    if rule.command_exact {
        table.insert("command_exact", toml_edit::Value::from(true));
    }
    if let Some(path) = rule.path.as_deref() {
        table.insert("path", toml_edit::Value::from(path));
    }
    if let Some(workspace) = rule.workspace.as_deref() {
        table.insert("workspace", toml_edit::Value::from(workspace));
    }
    if rule.action != PermissionAction::Ask {
        table.insert(
            "action",
            toml_edit::Value::from(match rule.action {
                PermissionAction::Allow => "allow",
                PermissionAction::Ask => "ask",
                PermissionAction::Deny => "deny",
            }),
        );
    }
    table
}

pub(crate) fn write_permissions_atomic(path: &Path, body: &[u8]) -> Result<()> {
    write_permissions_atomic_with_dir_sync(path, body, crate::persistence::sync_parent_dir)
}

fn write_permissions_atomic_with_dir_sync(
    path: &Path,
    body: &[u8],
    sync_dir: impl FnOnce(&Path) -> Result<()>,
) -> Result<()> {
    let parent = path.parent().with_context(|| {
        format!(
            "permissions path has no parent directory: {}",
            path.display()
        )
    })?;
    fs::create_dir_all(parent).with_context(|| {
        format!(
            "failed to create permissions directory {}",
            parent.display()
        )
    })?;

    let mut temporary = tempfile::NamedTempFile::new_in(parent).with_context(|| {
        format!(
            "failed to create temporary permissions file in {}",
            parent.display()
        )
    })?;
    // A filesystem that assigns modes itself (HarmonyOS hmdfs) refuses the
    // call; `tighten_mode` tolerates only that case and reports every other
    // failure, so a permissions file that really is world-readable still
    // fails here.
    #[cfg(unix)]
    crate::private_directory::tighten_mode_of(temporary.as_file(), temporary.path(), 0o600)
        .with_context(|| {
            format!(
                "failed to secure temporary permissions file for {}",
                path.display()
            )
        })?;
    temporary
        .write_all(body)
        .with_context(|| format!("failed to write permissions at {}", path.display()))?;
    temporary
        .as_file()
        .sync_all()
        .with_context(|| format!("failed to sync permissions at {}", path.display()))?;
    temporary
        .persist(path)
        .map_err(|error| error.error)
        .with_context(|| format!("failed to replace permissions at {}", path.display()))?;
    let sync_target = if parent.as_os_str().is_empty() {
        Path::new(".")
    } else {
        parent
    };
    crate::persistence::sync_parent_dir_best_effort(sync_target, sync_dir);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn write_permissions_atomic_syncs_parent_directory_without_failing_persisted_save() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let path = tmp.path().join("permissions.toml");
        let mut synced = None;
        write_permissions_atomic_with_dir_sync(&path, b"rules = []\n", |dir| {
            synced = Some(dir.to_path_buf());
            Ok(())
        })
        .expect("write should succeed when parent sync succeeds");
        assert_eq!(synced.as_deref(), Some(tmp.path()));

        write_permissions_atomic_with_dir_sync(&path, b"rules = [\"allow\"]\n", |_| {
            anyhow::bail!("injected directory sync failure")
        })
        .expect("best-effort parent directory sync must not fail an already-persisted write");
        assert_eq!(
            std::fs::read_to_string(&path).expect("read permissions"),
            "rules = [\"allow\"]\n"
        );
    }

    #[test]
    fn load_permissions_snapshot_attaches_warnings_only_for_unreachable_rules() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let config_path = tmp.path().join("config.toml");
        let permissions_path = tmp.path().join("permissions.toml");
        fs::write(
            &permissions_path,
            concat!(
                "[[rules]]\n",
                "tool = \"write\"\n",
                "path = \"src/lib.rs\"\n",
                "action = \"deny\"\n\n",
                "[[rules]]\n",
                "tool = \"bash\"\n",
                "path = \"src/lib.rs\"\n",
                "action = \"deny\"\n\n",
                "[[rules]]\n",
                "tool = \"*\"\n",
                "action = \"deny\"\n\n",
                "[[rules]]\n",
                "tool = \"write_file\"\n",
                "path = \"src/lib.rs\"\n",
                "action = \"deny\"\n\n",
                "[[rules]]\n",
                "tool = \"bash\"\n",
                "command = \"cargo test\"\n",
                "action = \"allow\"\n\n",
                "[[rules]]\n",
                "tool = \"*\"\n",
                "action = \"allow\"\n",
            ),
        )
        .expect("write permissions");

        let snapshot = load_permissions_snapshot(Some(config_path)).expect("load snapshot");
        assert_eq!(snapshot.rules().len(), 6);
        assert_eq!(snapshot.rules()[0].tool, "write");
        assert_eq!(snapshot.warnings().len(), 3);
        assert!(
            snapshot
                .rule_warning(0)
                .expect("write rule warning")
                .contains("write_file")
        );
        assert!(
            snapshot
                .rule_warning(1)
                .expect("bash+path rule warning")
                .contains("bash")
        );
        assert!(
            snapshot
                .rule_warning(2)
                .expect("wildcard deny warning")
                .contains("tool = \"*\"")
        );
        assert_eq!(snapshot.rule_warning(3), None);
        assert_eq!(snapshot.rule_warning(4), None);
        assert_eq!(snapshot.rule_warning(5), None);
    }
}
