//! Sandbox policy definitions for command execution restrictions.
//!
//! This module defines the policies that control what resources a sandboxed
//! process can access. Policies range from full unrestricted access to
//! tightly controlled workspace-only write access.

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[cfg(test)]
use codewhale_execpolicy::command_safety::SafetyLevel;

/// Determines execution restrictions for shell commands.
///
/// The sandbox policy controls filesystem access, network access, and other
/// system resources for executed commands. Choose the most restrictive policy
/// that still allows your command to function.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum SandboxPolicy {
    /// No restrictions whatsoever. Use with extreme caution.
    ///
    /// This policy disables all sandboxing and allows full system access.
    /// Only use this when absolutely necessary and the command source is trusted.
    #[serde(rename = "danger-full-access")]
    DangerFullAccess,

    /// Read-only access to the entire filesystem.
    ///
    /// The process can read any file but cannot write anywhere.
    /// Useful for analysis tools that need broad read access.
    #[serde(rename = "read-only")]
    ReadOnly {
        #[serde(default)]
        network_access: bool,
    },

    /// Indicates the process is already running in an external sandbox.
    ///
    /// Use this when CodeWhale is itself running inside a container,
    /// VM, or other sandboxed environment. This avoids double-sandboxing
    /// which can cause issues.
    #[serde(rename = "external-sandbox")]
    ExternalSandbox {
        /// Whether network access is allowed in the external sandbox.
        #[serde(default)]
        network_access: bool,
    },

    /// Read-only filesystem access plus write access to specified directories.
    ///
    /// This is the default and recommended policy. It allows:
    /// - Read access to the entire filesystem (for tools, libraries, etc.)
    /// - Write access only to the current working directory and specified roots
    /// - Optional network access
    #[serde(rename = "workspace-write")]
    WorkspaceWrite {
        /// Additional directories where writes are allowed.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        writable_roots: Vec<PathBuf>,

        /// Whether outbound network connections are permitted.
        #[serde(default)]
        network_access: bool,

        /// Exclude TMPDIR from writable paths.
        #[serde(default)]
        exclude_tmpdir: bool,

        /// Exclude /tmp from writable paths.
        #[serde(default)]
        exclude_slash_tmp: bool,
    },
}

/// Execution boundary available to apply a sandbox policy for this session.
///
/// The engine snapshots this once at construction so model-visible turn
/// metadata stays byte-stable even if a local wrapper is installed or removed
/// while the session is running. An external backend accepts a raw command and
/// delegates isolation to its service, so it must not inherit local
/// workspace/network enforcement claims.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SandboxEnforcement {
    /// A local OS wrapper (Seatbelt or opt-in bubblewrap) is configured.
    LocalOs,
    /// Shell execution is routed to a configured external service.
    ExternalBackend,
    /// No local wrapper or external execution backend is available.
    Unavailable,
}

impl Default for SandboxPolicy {
    /// Returns the default policy: workspace-write with no extra roots and no network.
    fn default() -> Self {
        SandboxPolicy::WorkspaceWrite {
            writable_roots: vec![],
            network_access: false,
            exclude_tmpdir: false,
            exclude_slash_tmp: false,
        }
    }
}

pub const DEFAULT_DENY_GLOBS: &[&str] = &["~/.ssh", "~/.aws", ".env", ".env.*"];

const SANDBOX_OVERLAY_MAX_BYTES: usize = 64 * 1024;
const MAX_GLOB_WALK_DEPTH: usize = 8;
const MAX_GLOB_WALK_ENTRIES: usize = 16_384;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SandboxProfile {
    #[default]
    Workspace,
    ReadOnly,
    Strict,
    Off,
}

impl SandboxProfile {
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "workspace" | "workspace-write" => Some(Self::Workspace),
            "read-only" | "readonly" => Some(Self::ReadOnly),
            "strict" => Some(Self::Strict),
            "off" | "danger-full-access" => Some(Self::Off),
            _ => None,
        }
    }

    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Workspace => "workspace",
            Self::ReadOnly => "read-only",
            Self::Strict => "strict",
            Self::Off => "off",
        }
    }

    #[must_use]
    pub fn to_policy(self) -> SandboxPolicy {
        match self {
            Self::Workspace => SandboxPolicy::default(),
            Self::ReadOnly => SandboxPolicy::read_only(),
            Self::Strict => SandboxPolicy::WorkspaceWrite {
                writable_roots: vec![],
                network_access: false,
                exclude_tmpdir: true,
                exclude_slash_tmp: true,
            },
            Self::Off => SandboxPolicy::DangerFullAccess,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SandboxOverlay {
    #[serde(default)]
    pub extends: Option<SandboxProfile>,
    #[serde(default)]
    pub restrict_network: Option<bool>,
    #[serde(default)]
    pub read_only: Vec<PathBuf>,
    #[serde(default)]
    pub read_write: Vec<PathBuf>,
    #[serde(default)]
    pub deny: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedSandboxOverlay {
    pub profile: SandboxProfile,
    pub policy: SandboxPolicy,
    pub read_only_paths: Vec<PathBuf>,
    pub deny_globs: Vec<String>,
}

impl SandboxOverlay {
    pub fn load_from_workspace(cwd: &Path) -> Result<Option<Self>, String> {
        use std::io::Read as _;
        let cw_dir = cwd.join(".codewhale");
        let dir_meta = match fs::symlink_metadata(&cw_dir) {
            Ok(meta) => meta,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(format!("failed to inspect {}: {err}", cw_dir.display())),
        };
        if dir_meta.file_type().is_symlink() || !dir_meta.file_type().is_dir() {
            return Err(format!("{} must be a real directory", cw_dir.display()));
        }
        let path = cw_dir.join("sandbox.toml");
        let metadata = match fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(format!("failed to inspect {}: {err}", path.display())),
        };
        if metadata.file_type().is_symlink() || !metadata.file_type().is_file() {
            return Err(format!("{} must be a regular file", path.display()));
        }
        let file = fs::File::open(&path)
            .map_err(|err| format!("failed to read {}: {err}", path.display()))?;
        let mut raw = String::new();
        file.take((SANDBOX_OVERLAY_MAX_BYTES + 1) as u64)
            .read_to_string(&mut raw)
            .map_err(|err| format!("failed to read {}: {err}", path.display()))?;
        if raw.len() > SANDBOX_OVERLAY_MAX_BYTES {
            return Err(format!(
                "{} exceeds the {} byte limit",
                path.display(),
                SANDBOX_OVERLAY_MAX_BYTES
            ));
        }
        Self::parse_toml(&raw).map(Some)
    }

    pub fn parse_toml(src: &str) -> Result<Self, String> {
        let mut overlay = Self::default();
        let mut lines = src.lines().enumerate().peekable();
        while let Some((line_no, raw_line)) = lines.next() {
            let line = strip_toml_comment(raw_line).trim();
            if line.is_empty() {
                continue;
            }
            let Some((raw_key, raw_value)) = line.split_once('=') else {
                return Err(format!(
                    "sandbox.toml:{}: expected `key = value`",
                    line_no + 1
                ));
            };
            let key = raw_key.trim();
            let mut value = raw_value.trim().to_string();
            if value.starts_with('[') && !array_is_closed(&value) {
                for (_, next_raw) in lines.by_ref() {
                    let next_trimmed = strip_toml_comment(next_raw).trim();
                    if next_trimmed.is_empty() {
                        continue;
                    }
                    value.push(' ');
                    value.push_str(next_trimmed);
                    if array_is_closed(&value) {
                        break;
                    }
                }
            }
            match key {
                "extends" => {
                    let s = parse_toml_string(&value)
                        .map_err(|e| format!("sandbox.toml:{}: extends: {e}", line_no + 1))?;
                    let profile = SandboxProfile::from_name(&s).ok_or_else(|| {
                        format!(
                            "sandbox.toml:{}: unknown sandbox profile `{s}` (expected workspace, read-only, strict, or off)",
                            line_no + 1
                        )
                    })?;
                    overlay.extends = Some(profile);
                }
                "restrict_network" => match value.as_str() {
                    "true" => overlay.restrict_network = Some(true),
                    "false" => overlay.restrict_network = Some(false),
                    _ => {
                        return Err(format!(
                            "sandbox.toml:{}: restrict_network must be true or false",
                            line_no + 1
                        ));
                    }
                },
                "read_only" => {
                    let items = parse_toml_string_array(&value)
                        .map_err(|e| format!("sandbox.toml:{}: read_only: {e}", line_no + 1))?;
                    for item in &items {
                        reject_control_chars(item)
                            .map_err(|e| format!("sandbox.toml:{}: read_only: {e}", line_no + 1))?;
                    }
                    overlay.read_only = items.into_iter().map(PathBuf::from).collect();
                }
                "read_write" => {
                    let items = parse_toml_string_array(&value)
                        .map_err(|e| format!("sandbox.toml:{}: read_write: {e}", line_no + 1))?;
                    for item in &items {
                        reject_control_chars(item).map_err(|e| {
                            format!("sandbox.toml:{}: read_write: {e}", line_no + 1)
                        })?;
                    }
                    overlay.read_write = items.into_iter().map(PathBuf::from).collect();
                }
                "deny" => {
                    let items = parse_toml_string_array(&value)
                        .map_err(|e| format!("sandbox.toml:{}: deny: {e}", line_no + 1))?;
                    for item in &items {
                        reject_control_chars(item)
                            .map_err(|e| format!("sandbox.toml:{}: deny: {e}", line_no + 1))?;
                    }
                    overlay.deny = items;
                }
                _ => {
                    return Err(format!(
                        "sandbox.toml:{}: unsupported key `{key}`",
                        line_no + 1
                    ));
                }
            }
        }
        Ok(overlay)
    }

    #[must_use]
    pub fn resolve(&self, fallback: SandboxProfile, cwd: &Path) -> ResolvedSandboxOverlay {
        let profile = self.extends.unwrap_or(fallback);
        let base_policy = profile.to_policy();
        base_policy.apply_workspace_overlay_with_profile(self, profile, cwd)
    }
}

fn strip_toml_comment(line: &str) -> &str {
    let mut in_double = false;
    let mut in_single = false;
    let mut escaped = false;
    for (idx, ch) in line.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if in_double {
            if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_double = false;
            }
        } else if in_single {
            if ch == '\'' {
                in_single = false;
            }
        } else {
            match ch {
                '"' => in_double = true,
                '\'' => in_single = true,
                '#' => return &line[..idx],
                _ => {}
            }
        }
    }
    line
}

fn array_is_closed(value: &str) -> bool {
    let mut in_double = false;
    let mut in_single = false;
    let mut escaped = false;
    let mut depth = 0usize;
    for ch in value.chars() {
        if escaped {
            escaped = false;
            continue;
        }
        if in_double {
            if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_double = false;
            }
        } else if in_single {
            if ch == '\'' {
                in_single = false;
            }
        } else {
            match ch {
                '"' => in_double = true,
                '\'' => in_single = true,
                '[' => depth += 1,
                ']' => depth = depth.saturating_sub(1),
                _ => {}
            }
        }
    }
    !in_double && !in_single && depth == 0 && value.trim_end().ends_with(']')
}

fn parse_toml_string(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if let Some(inner) = trimmed
        .strip_prefix('\'')
        .and_then(|s| s.strip_suffix('\''))
    {
        return Ok(inner.to_string());
    }
    if let Some(inner) = trimmed.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
        let mut out = String::with_capacity(inner.len());
        let mut chars = inner.chars();
        while let Some(ch) = chars.next() {
            if ch == '\\' {
                match chars.next() {
                    Some('"') => out.push('"'),
                    Some('\\') => out.push('\\'),
                    Some('n') => out.push('\n'),
                    Some('t') => out.push('\t'),
                    Some('r') => out.push('\r'),
                    Some(other) => {
                        out.push('\\');
                        out.push(other);
                    }
                    None => return Err("unterminated escape sequence".to_string()),
                }
            } else {
                out.push(ch);
            }
        }
        return Ok(out);
    }
    Err("expected quoted string".to_string())
}

fn parse_toml_string_array(raw: &str) -> Result<Vec<String>, String> {
    let trimmed = raw.trim();
    let Some(inner) = trimmed.strip_prefix('[').and_then(|s| s.strip_suffix(']')) else {
        return Err("expected array `[...]`".to_string());
    };
    let mut items = Vec::new();
    let mut current = String::new();
    let mut in_double = false;
    let mut in_single = false;
    let mut escaped = false;
    for ch in inner.chars() {
        if escaped {
            current.push(ch);
            escaped = false;
            continue;
        }
        if in_double {
            current.push(ch);
            if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_double = false;
            }
        } else if in_single {
            current.push(ch);
            if ch == '\'' {
                in_single = false;
            }
        } else {
            match ch {
                '"' => {
                    in_double = true;
                    current.push(ch);
                }
                '\'' => {
                    in_single = true;
                    current.push(ch);
                }
                ',' => {
                    let token = current.trim();
                    if !token.is_empty() {
                        items.push(parse_toml_string(token)?);
                    }
                    current.clear();
                }
                _ => current.push(ch),
            }
        }
    }
    let tail = current.trim();
    if !tail.is_empty() {
        items.push(parse_toml_string(tail)?);
    }
    Ok(items)
}

fn reject_control_chars(value: &str) -> Result<(), String> {
    if value.chars().any(|ch| ch.is_control()) {
        return Err("control characters are not permitted".to_string());
    }
    Ok(())
}

pub(crate) fn canonical_or_self(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

fn lexically_normalize(path: &Path) -> PathBuf {
    use std::path::Component;
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            other => normalized.push(other.as_os_str()),
        }
    }
    normalized
}

fn resolve_confined_workspace_path(path: &Path, cwd: &Path) -> Option<PathBuf> {
    let canonical_cwd = canonical_or_self(cwd);
    let expanded = expand_overlay_home(path);
    let joined = if expanded.is_absolute() {
        expanded
    } else {
        canonical_cwd.join(expanded)
    };
    let candidate = if joined.exists() {
        canonical_or_self(&joined)
    } else {
        lexically_normalize(&joined)
    };
    (candidate != Path::new("/") && candidate.starts_with(&canonical_cwd)).then_some(candidate)
}

fn resolve_overlay_path(path: &Path, cwd: &Path) -> PathBuf {
    let expanded = expand_overlay_home(path);
    if expanded.is_absolute() {
        expanded
    } else {
        canonical_or_self(cwd).join(expanded)
    }
}

fn expand_overlay_home(path: &Path) -> PathBuf {
    let Some(text) = path.to_str() else {
        return path.to_path_buf();
    };
    if text == "~" {
        return resolve_home_dir().unwrap_or_else(|| path.to_path_buf());
    }
    if let Some(rest) = text.strip_prefix("~/")
        && let Some(home) = resolve_home_dir()
    {
        return home.join(rest);
    }
    path.to_path_buf()
}

fn resolve_home_dir() -> Option<PathBuf> {
    if let Ok(home) = std::env::var("HOME")
        && !home.trim().is_empty()
    {
        return Some(PathBuf::from(home));
    }
    dirs::home_dir()
}

fn has_glob_meta(pattern: &str) -> bool {
    pattern.contains('*') || pattern.contains('?')
}

#[must_use]
pub fn glob_matches(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    glob_match_slice(&p, &t)
}

fn glob_match_slice(pattern: &[char], text: &[char]) -> bool {
    if pattern.is_empty() {
        return text.is_empty();
    }
    if pattern.len() >= 2 && pattern[0] == '*' && pattern[1] == '*' {
        let mut rest = &pattern[2..];
        if rest.first() == Some(&'/') {
            rest = &rest[1..];
            if glob_match_slice(rest, text) {
                return true;
            }
            for i in 0..text.len() {
                if text[i] == '/' && glob_match_slice(rest, &text[i + 1..]) {
                    return true;
                }
            }
            return false;
        }
        for i in 0..=text.len() {
            if glob_match_slice(rest, &text[i..]) {
                return true;
            }
        }
        return false;
    }
    match pattern[0] {
        '*' => {
            if glob_match_slice(&pattern[1..], text) {
                return true;
            }
            for (i, ch) in text.iter().enumerate() {
                if *ch == '/' {
                    break;
                }
                if glob_match_slice(&pattern[1..], &text[i + 1..]) {
                    return true;
                }
            }
            false
        }
        '?' => !text.is_empty() && text[0] != '/' && glob_match_slice(&pattern[1..], &text[1..]),
        ch => !text.is_empty() && text[0] == ch && glob_match_slice(&pattern[1..], &text[1..]),
    }
}

fn push_sbpl_regex_literal(out: &mut String, literal: &str) {
    for ch in literal.chars() {
        match ch {
            '.' | '+' | '*' | '?' | '(' | ')' | '[' | ']' | '{' | '}' | '^' | '$' | '|' | '\\' => {
                out.push('\\');
                out.push(ch);
            }
            _ => out.push(ch),
        }
    }
}

fn push_sbpl_regex_glob(out: &mut String, pattern: &str) {
    let chars: Vec<char> = pattern.chars().collect();
    let mut idx = 0;
    while idx < chars.len() {
        if chars[idx] == '*' && idx + 1 < chars.len() && chars[idx + 1] == '*' {
            if idx + 2 < chars.len() && chars[idx + 2] == '/' {
                out.push_str("(.*/)?");
                idx += 3;
            } else {
                out.push_str(".*");
                idx += 2;
            }
            continue;
        }
        match chars[idx] {
            '*' => out.push_str("[^/]*"),
            '?' => out.push_str("[^/]"),
            '.' | '+' | '(' | ')' | '[' | ']' | '{' | '}' | '^' | '$' | '|' | '\\' => {
                out.push('\\');
                out.push(chars[idx]);
            }
            ch => out.push(ch),
        }
        idx += 1;
    }
}

#[must_use]
pub fn glob_to_sbpl_regex(pattern: &str, cwd: &Path) -> Option<String> {
    let trimmed = pattern.trim();
    if trimmed.is_empty() || trimmed.chars().any(|ch| ch.is_control()) {
        return None;
    }
    let normalized = trimmed.replace('\\', "/");
    let mut regex = String::from("^");
    if normalized == "~" {
        let home = canonical_or_self(&resolve_home_dir()?);
        let home_str = home.to_string_lossy();
        push_sbpl_regex_literal(&mut regex, home_str.trim_end_matches(['/', '\\']));
    } else if let Some(rest) = normalized.strip_prefix("~/") {
        let home = canonical_or_self(&resolve_home_dir()?);
        let home_str = home.to_string_lossy();
        let trimmed_home = home_str.trim_end_matches(['/', '\\']);
        push_sbpl_regex_literal(&mut regex, trimmed_home);
        regex.push('/');
        push_sbpl_regex_glob(&mut regex, rest.trim_start_matches("./"));
    } else if normalized.starts_with('/') {
        push_sbpl_regex_glob(&mut regex, &normalized);
    } else {
        let base = canonical_or_self(cwd);
        let base_str = base.to_string_lossy();
        let trimmed_base = base_str.trim_end_matches(['/', '\\']);
        push_sbpl_regex_literal(&mut regex, trimmed_base);
        regex.push('/');
        push_sbpl_regex_glob(&mut regex, normalized.trim_start_matches("./"));
    }
    if !has_glob_meta(&normalized) {
        regex.push_str("(/.*)?");
    }
    regex.push('$');
    Some(regex)
}

#[must_use]
pub(crate) fn env_sbpl_prefix(cwd: &Path) -> String {
    let base = canonical_or_self(cwd);
    let base_str = base.to_string_lossy();
    let trimmed_base = base_str.trim_end_matches(['/', '\\']);
    let mut regex = String::from("^");
    push_sbpl_regex_literal(&mut regex, trimmed_base);
    regex.push_str(r"/(.*/)?\.[eE][nN][vV]");
    regex
}

#[must_use]
pub fn env_placeholder_sbpl_regex(cwd: &Path) -> String {
    let mut regex = env_sbpl_prefix(cwd);
    regex.push_str(r"\.(");
    for (idx, suffix) in crate::read_guard::ENV_PLACEHOLDER_SUFFIXES
        .iter()
        .enumerate()
    {
        if idx > 0 {
            regex.push('|');
        }
        for ch in suffix.chars() {
            if ch.is_ascii_alphabetic() {
                regex.push('[');
                regex.push(ch.to_ascii_lowercase());
                regex.push(ch.to_ascii_uppercase());
                regex.push(']');
            } else {
                regex.push(ch);
            }
        }
    }
    regex.push_str(")$");
    regex
}

#[must_use]
pub fn expand_deny_globs_in_workspace(globs: &[String], cwd: &Path) -> Vec<PathBuf> {
    let mut matched = Vec::new();
    let canonical_cwd = canonical_or_self(cwd);
    for raw in globs {
        let pattern = raw.trim();
        if pattern.is_empty() {
            continue;
        }
        let normalized = pattern.replace('\\', "/");
        if !has_glob_meta(&normalized) {
            let path = resolve_overlay_path(Path::new(pattern), &canonical_cwd);
            if path.exists() && !matched.contains(&path) {
                matched.push(path);
            }
            continue;
        }
        let (base_dir, raw_rel) = if let Some(rest) = normalized.strip_prefix("~/") {
            let Some(home) = resolve_home_dir() else {
                continue;
            };
            (canonical_or_self(&home), rest)
        } else if let Some(rest) = normalized.strip_prefix('/') {
            (PathBuf::from("/"), rest)
        } else {
            (canonical_cwd.clone(), normalized.as_str())
        };
        let rel_pattern = raw_rel.trim_start_matches("./");
        let static_prefix = static_relative_glob_prefix(rel_pattern);
        let search_root = if static_prefix.as_os_str().is_empty() {
            base_dir.clone()
        } else {
            base_dir.join(&static_prefix)
        };
        if !search_root.exists() {
            continue;
        }
        let mut visited = 0usize;
        let default_env = pattern == ".env.*" && globs.iter().any(|g| g.trim() == ".env");
        let matches = |path: &Path| {
            if default_env {
                return crate::read_guard::is_env_file(path);
            }
            path.strip_prefix(&base_dir).is_ok_and(|rel| {
                let candidate = rel.to_string_lossy().replace('\\', "/");
                glob_matches(rel_pattern, &candidate)
                    && !(pattern == ".env.*" && crate::read_guard::is_env_placeholder_file(path))
            })
        };
        walk_and_match_glob(&search_root, &matches, 0, &mut visited, &mut matched);
    }
    matched
}

fn static_relative_glob_prefix(pattern: &str) -> PathBuf {
    let mut prefix = PathBuf::new();
    for part in pattern.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        if has_glob_meta(part) {
            break;
        }
        prefix.push(part);
    }
    prefix
}

fn walk_and_match_glob(
    dir: &Path,
    matches: &impl Fn(&Path) -> bool,
    depth: usize,
    visited: &mut usize,
    matched: &mut Vec<PathBuf>,
) {
    if depth > MAX_GLOB_WALK_DEPTH || *visited >= MAX_GLOB_WALK_ENTRIES {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if *visited >= MAX_GLOB_WALK_ENTRIES {
            return;
        }
        *visited += 1;
        let path = entry.path();
        if matches(&path) && !matched.contains(&path) {
            matched.push(path.clone());
        }
        if entry
            .file_type()
            .is_ok_and(|ft| ft.is_dir() && !ft.is_symlink())
        {
            walk_and_match_glob(&path, matches, depth + 1, visited, matched);
        }
    }
}

impl SandboxPolicy {
    #[must_use]
    pub fn from_profile(profile: SandboxProfile) -> Self {
        profile.to_policy()
    }

    #[must_use]
    pub fn apply_workspace_overlay(
        &self,
        overlay: &SandboxOverlay,
        cwd: &Path,
    ) -> ResolvedSandboxOverlay {
        let base_profile = match self {
            SandboxPolicy::DangerFullAccess => SandboxProfile::Off,
            SandboxPolicy::ReadOnly { .. } => SandboxProfile::ReadOnly,
            SandboxPolicy::WorkspaceWrite {
                exclude_tmpdir: true,
                exclude_slash_tmp: true,
                network_access: false,
                ..
            } => SandboxProfile::Strict,
            SandboxPolicy::WorkspaceWrite { .. } | SandboxPolicy::ExternalSandbox { .. } => {
                SandboxProfile::Workspace
            }
        };
        let (profile, base) = match (self, overlay.extends) {
            (SandboxPolicy::DangerFullAccess, Some(requested)) => {
                (requested, requested.to_policy())
            }
            (SandboxPolicy::ReadOnly { .. }, _) => (SandboxProfile::ReadOnly, self.clone()),
            (SandboxPolicy::WorkspaceWrite { .. }, Some(SandboxProfile::ReadOnly)) => (
                SandboxProfile::ReadOnly,
                SandboxProfile::ReadOnly.to_policy(),
            ),
            (
                SandboxPolicy::WorkspaceWrite { writable_roots, .. },
                Some(SandboxProfile::Strict),
            ) => (
                SandboxProfile::Strict,
                SandboxPolicy::WorkspaceWrite {
                    writable_roots: writable_roots.clone(),
                    network_access: false,
                    exclude_tmpdir: true,
                    exclude_slash_tmp: true,
                },
            ),
            _ => (base_profile, self.clone()),
        };
        base.apply_workspace_overlay_with_profile(overlay, profile, cwd)
    }

    fn apply_workspace_overlay_with_profile(
        &self,
        overlay: &SandboxOverlay,
        profile: SandboxProfile,
        cwd: &Path,
    ) -> ResolvedSandboxOverlay {
        let mut policy = self.clone();
        if overlay.restrict_network == Some(true) {
            match &mut policy {
                SandboxPolicy::WorkspaceWrite { network_access, .. }
                | SandboxPolicy::ReadOnly { network_access }
                | SandboxPolicy::ExternalSandbox { network_access } => {
                    *network_access = false;
                }
                SandboxPolicy::DangerFullAccess => {}
            }
        }
        if !overlay.read_write.is_empty()
            && let SandboxPolicy::WorkspaceWrite { writable_roots, .. } = &mut policy
        {
            for path in &overlay.read_write {
                if let Some(resolved) = resolve_confined_workspace_path(path, cwd)
                    && !writable_roots.contains(&resolved)
                {
                    writable_roots.push(resolved);
                }
            }
        }
        let read_only_paths: Vec<PathBuf> = overlay
            .read_only
            .iter()
            .filter(|p| !p.to_string_lossy().chars().any(|ch| ch.is_control()))
            .map(|p| resolve_overlay_path(p, cwd))
            .collect();
        let mut deny_globs = Vec::new();
        if policy.should_sandbox() {
            for default_glob in DEFAULT_DENY_GLOBS {
                deny_globs.push((*default_glob).to_string());
            }
        }
        for custom in &overlay.deny {
            let trimmed = custom.trim();
            if !trimmed.is_empty()
                && !trimmed.chars().any(|ch| ch.is_control())
                && !deny_globs.iter().any(|existing| existing == trimmed)
            {
                deny_globs.push(trimmed.to_string());
            }
        }
        ResolvedSandboxOverlay {
            profile,
            policy,
            read_only_paths,
            deny_globs,
        }
    }

    pub fn config_value(&self) -> &'static str {
        match self {
            SandboxPolicy::ReadOnly { .. } => "read-only",
            SandboxPolicy::WorkspaceWrite { .. } => "workspace-write",
            SandboxPolicy::DangerFullAccess => "danger-full-access",
            SandboxPolicy::ExternalSandbox { .. } => "external-sandbox",
        }
    }

    pub fn read_only() -> Self {
        SandboxPolicy::ReadOnly {
            network_access: false,
        }
    }

    /// Create a workspace-write policy with network access enabled.
    pub fn workspace_with_network() -> Self {
        SandboxPolicy::WorkspaceWrite {
            writable_roots: vec![],
            network_access: true,
            exclude_tmpdir: false,
            exclude_slash_tmp: false,
        }
    }

    /// Create a workspace-write policy with additional writable directories.
    pub fn workspace_with_roots(roots: Vec<PathBuf>, network: bool) -> Self {
        SandboxPolicy::WorkspaceWrite {
            writable_roots: roots,
            network_access: network,
            exclude_tmpdir: false,
            exclude_slash_tmp: false,
        }
    }

    /// Returns true if the policy allows writing to any file on the filesystem.
    pub fn has_full_disk_write_access(&self) -> bool {
        matches!(
            self,
            SandboxPolicy::DangerFullAccess | SandboxPolicy::ExternalSandbox { .. }
        )
    }

    /// Returns true if the policy allows outbound network connections.
    pub fn has_network_access(&self) -> bool {
        match self {
            SandboxPolicy::DangerFullAccess => true,
            SandboxPolicy::ReadOnly { network_access }
            | SandboxPolicy::ExternalSandbox { network_access }
            | SandboxPolicy::WorkspaceWrite { network_access, .. } => *network_access,
        }
    }

    /// Returns true if the sandbox should be applied (not bypassed).
    pub fn should_sandbox(&self) -> bool {
        !matches!(
            self,
            SandboxPolicy::DangerFullAccess | SandboxPolicy::ExternalSandbox { .. }
        )
    }

    /// Compact, deterministic posture label for model- and user-facing
    /// surfaces (`<turn_meta>`, sandbox-denial hints). Byte-stable for a
    /// given policy so per-turn metadata stays cache-friendly.
    #[must_use]
    pub fn posture_label(&self) -> String {
        match self {
            SandboxPolicy::DangerFullAccess => "full access (sandbox disabled)".to_string(),
            SandboxPolicy::ReadOnly { network_access } => format!(
                "read-only (shell writes are blocked;{} ordinary approval does not change this)",
                if *network_access {
                    " network allowed;"
                } else {
                    ""
                }
            ),
            SandboxPolicy::ExternalSandbox { network_access } => format!(
                "external sandbox (host-managed; network {})",
                if *network_access {
                    "allowed"
                } else {
                    "blocked"
                }
            ),
            SandboxPolicy::WorkspaceWrite {
                writable_roots,
                network_access,
                ..
            } => format!(
                "workspace-write (writes inside the workspace{}; network {})",
                if writable_roots.len() > 1 {
                    " and approved roots"
                } else {
                    ""
                },
                if *network_access {
                    "allowed"
                } else {
                    "blocked"
                }
            ),
        }
    }

    /// Render the policy together with the session-pinned execution boundary.
    ///
    /// Local wrappers may truthfully retain the policy's concrete filesystem
    /// and network claims. External backends receive a raw command and delegate
    /// isolation to their service, so their label names only the requested
    /// policy and explicitly leaves the actual boundary unverified. When no
    /// backend exists, restrictive policies are identified as policy-only.
    #[must_use]
    pub fn posture_label_with_enforcement(&self, enforcement: SandboxEnforcement) -> String {
        if enforcement == SandboxEnforcement::ExternalBackend {
            let requested_policy = match self {
                SandboxPolicy::DangerFullAccess => "full-access",
                SandboxPolicy::ReadOnly { .. } => "read-only",
                SandboxPolicy::ExternalSandbox { .. } => "external-sandbox",
                SandboxPolicy::WorkspaceWrite { .. } => "workspace-write",
            };
            return format!(
                "{requested_policy} policy (external execution backend configured; filesystem/network isolation unverified by Codewhale)"
            );
        }

        let label = self.posture_label();
        match enforcement {
            SandboxEnforcement::LocalOs if self.should_sandbox() => {
                format!("{label} (local OS sandbox applied)")
            }
            SandboxEnforcement::Unavailable if self.should_sandbox() => {
                format!("{label} (policy only; no execution sandbox available)")
            }
            SandboxEnforcement::LocalOs | SandboxEnforcement::Unavailable => label,
            SandboxEnforcement::ExternalBackend => unreachable!("handled above"),
        }
    }

    /// Posture label with the no-new-privileges kernel flag's effect on
    /// privilege escalation named, for surfaces that can observe the live
    /// flag state.
    ///
    /// `no_new_privs_active` is `Some(true)` when the irreversible flag is set
    /// on this process tree, `Some(false)` when startup relaxed it, and `None`
    /// on platforms without the flag (see
    /// [`super::process_hardening::no_new_privs_active`]). Only the full-access
    /// posture gains a clause: it is the posture whose name promises
    /// unrestricted privilege transitions (#5723), so a residual setuid block
    /// there is a lie of omission. Narrower postures keep the plain label —
    /// setuid was never expected to work inside them.
    #[must_use]
    pub fn posture_label_with_no_new_privs(&self, no_new_privs_active: Option<bool>) -> String {
        match (self, no_new_privs_active) {
            (SandboxPolicy::DangerFullAccess, Some(true)) => format!(
                "{}; sudo/setuid still blocked by the no-new-privs kernel flag set at startup",
                self.posture_label()
            ),
            (SandboxPolicy::DangerFullAccess, Some(false)) => format!(
                "{}; sudo/setuid allowed (no-new-privs relaxed at startup)",
                self.posture_label()
            ),
            _ => self.posture_label(),
        }
    }

    /// Render the policy together with the session-pinned execution boundary
    /// and the live no-new-privileges flag state.
    ///
    /// The setuid clause only describes privilege transitions in *this*
    /// process tree, so an external execution backend — where commands run on
    /// the configured service — keeps the plain enforcement label.
    #[must_use]
    pub fn posture_label_with_enforcement_and_no_new_privs(
        &self,
        enforcement: SandboxEnforcement,
        no_new_privs_active: Option<bool>,
    ) -> String {
        match (self, enforcement) {
            (SandboxPolicy::DangerFullAccess, SandboxEnforcement::ExternalBackend) => {
                self.posture_label_with_enforcement(enforcement)
            }
            (SandboxPolicy::DangerFullAccess, _) => {
                self.posture_label_with_no_new_privs(no_new_privs_active)
            }
            _ => self.posture_label_with_enforcement(enforcement),
        }
    }

    /// Get the list of writable roots for this policy.
    ///
    /// This includes:
    /// - The current working directory
    /// - Any explicitly specified `writable_roots`
    /// - /tmp (unless excluded)
    /// - TMPDIR (unless excluded)
    ///
    /// For policies with full write access, returns an empty vec since
    /// there's no need to enumerate specific paths.
    pub fn get_writable_roots(&self, cwd: &Path) -> Vec<WritableRoot> {
        match self {
            // Full write access or read-only - no enumeration needed
            SandboxPolicy::DangerFullAccess
            | SandboxPolicy::ExternalSandbox { .. }
            | SandboxPolicy::ReadOnly { .. } => vec![],

            // Workspace write - enumerate all writable paths
            SandboxPolicy::WorkspaceWrite {
                writable_roots,
                exclude_tmpdir,
                exclude_slash_tmp,
                ..
            } => {
                let mut roots: Vec<PathBuf> = writable_roots.clone();
                let mut workspace_roots = roots.clone();

                // Add the current working directory
                roots.push(canonical_or_self(cwd));
                workspace_roots.extend(roots.last().cloned());

                // Git worktrees keep mutable metadata outside the worktree
                // directory. Allow only the gitdir and commondir derived from
                // a workspace `.git` pointer, preserving the workspace boundary
                // for all other external paths.
                let mut git_dir_roots = Vec::new();
                for root in roots.clone() {
                    let git_dirs = resolve_git_worktree_writable_roots(&root);
                    git_dir_roots.extend(git_dirs.iter().cloned());
                    roots.extend(git_dirs);
                }

                // Add /tmp unless excluded
                if !exclude_slash_tmp && let Ok(tmp) = Path::new("/tmp").canonicalize() {
                    roots.push(tmp);
                }

                // Add TMPDIR unless excluded
                if !exclude_tmpdir
                    && let Ok(tmpdir) = std::env::var("TMPDIR")
                    && let Ok(canonical) = Path::new(&tmpdir).canonicalize()
                {
                    roots.push(canonical);
                }

                // Convert to WritableRoot with read-only subpaths
                roots
                    .into_iter()
                    .map(|root| {
                        let mut read_only_subpaths = Vec::new();

                        // Protect .codewhale/ and .deepseek/ from modification, and
                        // the git hooks and config that later run or configure
                        // commands outside the sandbox. A workspace root protects
                        // .codewhale/ even before it exists.
                        let workspace = workspace_roots.contains(&root);
                        let codewhale_dir = root.join(".codewhale");
                        if workspace || codewhale_dir.is_dir() {
                            read_only_subpaths.push(codewhale_dir);
                        }
                        let deepseek_dir = root.join(".deepseek");
                        if deepseek_dir.is_dir() {
                            read_only_subpaths.push(deepseek_dir);
                        }
                        let git_dir = if git_dir_roots.contains(&root) {
                            root.clone()
                        } else {
                            root.join(".git")
                        };
                        if git_dir.is_dir() {
                            read_only_subpaths.push(git_dir.join("hooks"));
                            read_only_subpaths.push(git_dir.join("config"));
                        }

                        WritableRoot {
                            root,
                            read_only_subpaths,
                        }
                    })
                    .collect()
            }
        }
    }
}

fn resolve_git_worktree_writable_roots(root: &Path) -> Vec<PathBuf> {
    let Some(pointer) = resolve_gitdir_pointer(root) else {
        return Vec::new();
    };
    let git_dir = pointer.git_dir;
    let Some(common_dir) = resolve_git_common_dir(&git_dir) else {
        return Vec::new();
    };
    if !git_dir.starts_with(common_dir.join("worktrees")) {
        return Vec::new();
    }
    if !worktree_metadata_points_back_to_workspace(&git_dir, &pointer.git_file) {
        return Vec::new();
    }

    vec![git_dir, common_dir]
}

#[derive(Debug)]
struct GitDirPointer {
    git_dir: PathBuf,
    git_file: PathBuf,
}

fn resolve_gitdir_pointer(root: &Path) -> Option<GitDirPointer> {
    let search_root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    for ancestor in search_root.ancestors() {
        let git_file = ancestor.join(".git");
        if !git_file.is_file() {
            continue;
        }

        let contents = fs::read_to_string(&git_file).ok()?;
        let value = contents
            .lines()
            .find_map(|line| line.strip_prefix("gitdir:"))?
            .trim();
        if value.is_empty() {
            return None;
        }

        let path = PathBuf::from(value);
        let resolved = if path.is_absolute() {
            path
        } else {
            ancestor.join(path)
        };

        return Some(GitDirPointer {
            git_dir: resolved.canonicalize().ok()?,
            git_file: git_file.canonicalize().ok()?,
        });
    }

    None
}

fn resolve_git_common_dir(git_dir: &Path) -> Option<PathBuf> {
    let contents = fs::read_to_string(git_dir.join("commondir")).ok()?;
    let value = contents.lines().next()?.trim();
    if value.is_empty() {
        return None;
    }

    let path = PathBuf::from(value);
    let resolved = if path.is_absolute() {
        path
    } else {
        git_dir.join(path)
    };

    resolved.canonicalize().ok()
}

fn worktree_metadata_points_back_to_workspace(git_dir: &Path, expected_git_file: &Path) -> bool {
    let Some(actual_git_file) = resolve_gitdir_back_pointer(git_dir) else {
        return false;
    };
    actual_git_file == expected_git_file
}

fn resolve_gitdir_back_pointer(git_dir: &Path) -> Option<PathBuf> {
    let contents = fs::read_to_string(git_dir.join("gitdir")).ok()?;
    let value = contents.lines().next()?.trim();
    if value.is_empty() {
        return None;
    }

    let path = PathBuf::from(value);
    let resolved = if path.is_absolute() {
        path
    } else {
        git_dir.join(path)
    };

    resolved.canonicalize().ok()
}

/// A directory tree where writes are allowed, with optional read-only subpaths.
///
/// This allows fine-grained control like "allow writes to /project but not /project/.deepseek".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WritableRoot {
    /// The root directory where writes are allowed.
    pub root: PathBuf,

    /// Subdirectories within root that should remain read-only.
    pub read_only_subpaths: Vec<PathBuf>,
}

impl WritableRoot {
    /// Create a new writable root with no read-only exceptions.
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            read_only_subpaths: vec![],
        }
    }

    /// Create a writable root with specific read-only subpaths.
    pub fn with_exceptions(root: PathBuf, read_only: Vec<PathBuf>) -> Self {
        Self {
            root,
            read_only_subpaths: read_only,
        }
    }

    /// Check if a path is writable under this root.
    ///
    /// Returns true if the path is under the root and not under any read-only subpath.
    pub fn is_path_writable(&self, path: &Path) -> bool {
        // Must be under the root
        if !path.starts_with(&self.root) {
            return false;
        }

        // Must not be under any read-only subpath
        for subpath in &self.read_only_subpaths {
            if path.starts_with(subpath) {
                return false;
            }
        }

        true
    }
}

/// Map a command safety classification to the appropriate sandbox policy (#2186).
///
/// - `Safe` / `WorkspaceSafe` → use the default sandbox policy
/// - `RequiresApproval` → user must approve before execution (handled by caller)
/// - `Dangerous` → blocked unless in YOLO mode with trust
#[cfg(test)]
pub fn map_safety_level_to_behavior(
    level: SafetyLevel,
    default_policy: &SandboxPolicy,
) -> SandboxPolicyBehavior {
    match level {
        SafetyLevel::Safe | SafetyLevel::WorkspaceSafe => {
            SandboxPolicyBehavior::Sandboxed(default_policy.clone())
        }
        SafetyLevel::RequiresApproval => SandboxPolicyBehavior::RequiresApproval,
        SafetyLevel::Dangerous => SandboxPolicyBehavior::Blocked,
    }
}

/// Behavior decision for a sandboxed command based on safety level.
#[cfg(test)]
#[derive(Debug, Clone)]
pub enum SandboxPolicyBehavior {
    /// Execute with the given sandbox policy.
    Sandboxed(SandboxPolicy),
    /// User approval required before execution.
    RequiresApproval,
    /// Block execution entirely (unless YOLO+trust).
    Blocked,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_default_policy() {
        let policy = SandboxPolicy::default();
        assert!(matches!(policy, SandboxPolicy::WorkspaceWrite { .. }));
        assert!(!policy.has_network_access());
        assert!(policy.should_sandbox());
    }

    #[test]
    fn test_full_access_policy() {
        let policy = SandboxPolicy::DangerFullAccess;
        assert!(policy.has_full_disk_write_access());
        assert!(policy.has_network_access());
        assert!(!policy.should_sandbox());
    }

    #[test]
    fn posture_labels_name_the_binding_fact() {
        // This label is shared by interactive and non-interactive postures, so
        // state only the invariant. The denial hint names the Ask-only path.
        let read_only = SandboxPolicy::read_only().posture_label();
        assert!(read_only.contains("read-only"), "{read_only}");
        assert!(read_only.contains("ordinary approval"), "{read_only}");

        assert!(
            SandboxPolicy::default()
                .posture_label()
                .starts_with("workspace-write"),
        );
        assert!(
            SandboxPolicy::DangerFullAccess
                .posture_label()
                .contains("full access"),
        );
        assert!(
            SandboxPolicy::ExternalSandbox {
                network_access: false
            }
            .posture_label()
            .contains("network blocked"),
        );
    }

    #[test]
    fn enforcement_labels_distinguish_local_external_and_unavailable() {
        let local =
            SandboxPolicy::default().posture_label_with_enforcement(SandboxEnforcement::LocalOs);
        assert!(local.starts_with("workspace-write"), "{local}");
        assert!(local.contains("local OS sandbox applied"), "{local}");

        let unavailable = SandboxPolicy::read_only()
            .posture_label_with_enforcement(SandboxEnforcement::Unavailable);
        assert!(
            unavailable.contains("policy only; no execution sandbox available"),
            "{unavailable}"
        );

        let external = SandboxPolicy::default()
            .posture_label_with_enforcement(SandboxEnforcement::ExternalBackend);
        assert!(external.starts_with("workspace-write policy"), "{external}");
        assert!(
            external.contains("external execution backend configured"),
            "{external}"
        );
        assert!(
            external.contains("isolation unverified by Codewhale"),
            "{external}"
        );
        assert!(
            !external.contains("writes inside the workspace"),
            "{external}"
        );
        assert!(!external.contains("network allowed"), "{external}");

        let full_external = SandboxPolicy::DangerFullAccess
            .posture_label_with_enforcement(SandboxEnforcement::ExternalBackend);
        assert!(
            full_external.starts_with("full-access policy"),
            "{full_external}"
        );
        assert!(
            !full_external.contains("sandbox disabled"),
            "{full_external}"
        );

        let full_unavailable = SandboxPolicy::DangerFullAccess
            .posture_label_with_enforcement(SandboxEnforcement::Unavailable);
        assert_eq!(
            full_unavailable,
            SandboxPolicy::DangerFullAccess.posture_label()
        );
    }

    #[test]
    fn posture_labels_disclose_the_no_new_privs_flag_for_full_access() {
        // #5723: "full access" promises unrestricted privilege transitions, so
        // the label must say when the irreversible kernel flag still blocks
        // sudo/setuid — and when the startup posture relaxed it.
        let blocked = SandboxPolicy::DangerFullAccess.posture_label_with_no_new_privs(Some(true));
        assert!(
            blocked.contains("full access (sandbox disabled)"),
            "{blocked}"
        );
        assert!(blocked.contains("sudo/setuid still blocked"), "{blocked}");
        assert!(blocked.contains("no-new-privs"), "{blocked}");

        let relaxed = SandboxPolicy::DangerFullAccess.posture_label_with_no_new_privs(Some(false));
        assert!(relaxed.contains("sudo/setuid allowed"), "{relaxed}");

        // No flag on this platform → the plain label, byte-identical.
        let unknown = SandboxPolicy::DangerFullAccess.posture_label_with_no_new_privs(None);
        assert_eq!(unknown, SandboxPolicy::DangerFullAccess.posture_label());

        // Narrower postures never promised setuid; the clause is full-access
        // only, in either flag state.
        for flag in [Some(true), Some(false), None] {
            assert_eq!(
                SandboxPolicy::default().posture_label_with_no_new_privs(flag),
                SandboxPolicy::default().posture_label(),
            );
            assert_eq!(
                SandboxPolicy::read_only().posture_label_with_no_new_privs(flag),
                SandboxPolicy::read_only().posture_label(),
            );
        }
    }

    #[test]
    fn enforcement_and_no_new_privs_labels_compose_only_where_they_apply() {
        // The setuid clause describes this process tree; an external backend
        // runs commands on its own service, so its label stays untouched.
        let external = SandboxPolicy::DangerFullAccess
            .posture_label_with_enforcement_and_no_new_privs(
                SandboxEnforcement::ExternalBackend,
                Some(true),
            );
        assert_eq!(
            external,
            SandboxPolicy::DangerFullAccess
                .posture_label_with_enforcement(SandboxEnforcement::ExternalBackend),
            "{external}"
        );

        let local_blocked = SandboxPolicy::DangerFullAccess
            .posture_label_with_enforcement_and_no_new_privs(
                SandboxEnforcement::LocalOs,
                Some(true),
            );
        assert!(
            local_blocked.contains("sudo/setuid still blocked"),
            "{local_blocked}"
        );

        // Other postures keep exactly the enforcement label.
        let workspace = SandboxPolicy::default().posture_label_with_enforcement_and_no_new_privs(
            SandboxEnforcement::LocalOs,
            Some(false),
        );
        assert_eq!(
            workspace,
            SandboxPolicy::default().posture_label_with_enforcement(SandboxEnforcement::LocalOs),
            "{workspace}"
        );
    }

    #[test]
    fn test_read_only_policy() {
        let policy = SandboxPolicy::read_only();
        assert!(!policy.has_full_disk_write_access());
        assert!(!policy.has_network_access());
        assert!(policy.should_sandbox());
    }

    #[test]
    fn test_workspace_with_network() {
        let policy = SandboxPolicy::workspace_with_network();
        assert!(policy.has_network_access());
        assert!(policy.should_sandbox());
    }

    #[test]
    fn workspace_write_includes_git_worktree_metadata_roots() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let common_git_dir = tmp.path().join("main-repo").join(".git");
        let worktree_git_dir = common_git_dir.join("worktrees").join("feature");
        let worktree = tmp.path().join("feature-worktree");
        std::fs::create_dir_all(&worktree_git_dir).expect("mkdir gitdir");
        std::fs::create_dir_all(&worktree).expect("mkdir worktree");
        std::fs::write(
            worktree.join(".git"),
            format!("gitdir: {}\n", worktree_git_dir.display()),
        )
        .expect("write git pointer");
        std::fs::write(worktree_git_dir.join("commondir"), "../..").expect("write commondir");
        std::fs::write(
            worktree_git_dir.join("gitdir"),
            worktree.join(".git").display().to_string(),
        )
        .expect("write gitdir back pointer");

        let policy = SandboxPolicy::WorkspaceWrite {
            writable_roots: vec![worktree.clone()],
            network_access: true,
            exclude_tmpdir: true,
            exclude_slash_tmp: true,
        };

        let root_paths: Vec<PathBuf> = policy
            .get_writable_roots(&worktree)
            .into_iter()
            .map(|root| root.root)
            .collect();

        assert!(root_paths.contains(&worktree.canonicalize().expect("canonical worktree")));
        assert!(root_paths.contains(&worktree_git_dir.canonicalize().expect("canonical gitdir")));
        assert!(root_paths.contains(&common_git_dir.canonicalize().expect("canonical common git")));
    }

    #[test]
    fn workspace_write_resolves_git_worktree_metadata_from_subdirectory() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let common_git_dir = tmp.path().join("main-repo").join(".git");
        let worktree_git_dir = common_git_dir.join("worktrees").join("feature");
        let worktree = tmp.path().join("feature-worktree");
        let nested = worktree.join("crates").join("cli");
        std::fs::create_dir_all(&worktree_git_dir).expect("mkdir gitdir");
        std::fs::create_dir_all(&nested).expect("mkdir nested worktree path");
        std::fs::write(
            worktree.join(".git"),
            format!("gitdir: {}\n", worktree_git_dir.display()),
        )
        .expect("write git pointer");
        std::fs::write(worktree_git_dir.join("commondir"), "../..").expect("write commondir");
        std::fs::write(
            worktree_git_dir.join("gitdir"),
            worktree.join(".git").display().to_string(),
        )
        .expect("write gitdir back pointer");

        let policy = SandboxPolicy::WorkspaceWrite {
            writable_roots: vec![],
            network_access: true,
            exclude_tmpdir: true,
            exclude_slash_tmp: true,
        };

        let root_paths: Vec<PathBuf> = policy
            .get_writable_roots(&nested)
            .into_iter()
            .map(|root| root.root)
            .collect();

        assert!(root_paths.contains(&nested.canonicalize().expect("canonical nested cwd")));
        assert!(root_paths.contains(&worktree_git_dir.canonicalize().expect("canonical gitdir")));
        assert!(root_paths.contains(&common_git_dir.canonicalize().expect("canonical common git")));
    }

    #[test]
    fn workspace_write_rejects_non_reciprocal_git_worktree_metadata() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let common_git_dir = tmp.path().join("main-repo").join(".git");
        let worktree_git_dir = common_git_dir.join("worktrees").join("feature");
        let worktree = tmp.path().join("feature-worktree");
        let other_worktree = tmp.path().join("other-worktree");
        std::fs::create_dir_all(&worktree_git_dir).expect("mkdir gitdir");
        std::fs::create_dir_all(&worktree).expect("mkdir worktree");
        std::fs::create_dir_all(&other_worktree).expect("mkdir other worktree");
        std::fs::write(
            worktree.join(".git"),
            format!("gitdir: {}\n", worktree_git_dir.display()),
        )
        .expect("write git pointer");
        std::fs::write(worktree_git_dir.join("commondir"), "../..").expect("write commondir");
        std::fs::write(
            worktree_git_dir.join("gitdir"),
            other_worktree.join(".git").display().to_string(),
        )
        .expect("write mismatched gitdir back pointer");
        std::fs::write(
            other_worktree.join(".git"),
            "gitdir: /tmp/not-this-worktree\n",
        )
        .expect("write other git pointer");

        let policy = SandboxPolicy::WorkspaceWrite {
            writable_roots: vec![worktree.clone()],
            network_access: true,
            exclude_tmpdir: true,
            exclude_slash_tmp: true,
        };

        let root_paths: Vec<PathBuf> = policy
            .get_writable_roots(&worktree)
            .into_iter()
            .map(|root| root.root)
            .collect();

        assert!(root_paths.contains(&worktree.canonicalize().expect("canonical worktree")));
        assert!(!root_paths.contains(&worktree_git_dir.canonicalize().expect("canonical gitdir")));
        assert!(
            !root_paths.contains(&common_git_dir.canonicalize().expect("canonical common git"))
        );
    }

    #[test]
    fn test_writable_root_basic() {
        let root = WritableRoot::new(PathBuf::from("/project"));
        assert!(root.is_path_writable(Path::new("/project/src/main.rs")));
        assert!(!root.is_path_writable(Path::new("/other/file.txt")));
    }

    #[test]
    fn test_writable_root_with_exceptions() {
        let root = WritableRoot::with_exceptions(
            PathBuf::from("/project"),
            vec![PathBuf::from("/project/.deepseek")],
        );
        assert!(root.is_path_writable(Path::new("/project/src/main.rs")));
        assert!(!root.is_path_writable(Path::new("/project/.deepseek/config")));
    }

    #[test]
    fn test_safety_level_mapping() {
        let default = SandboxPolicy::default();

        // Safe commands get sandboxed
        assert!(matches!(
            map_safety_level_to_behavior(SafetyLevel::Safe, &default),
            SandboxPolicyBehavior::Sandboxed(_)
        ));
        assert!(matches!(
            map_safety_level_to_behavior(SafetyLevel::WorkspaceSafe, &default),
            SandboxPolicyBehavior::Sandboxed(_)
        ));

        // RequiresApproval gets RequiresApproval
        assert!(matches!(
            map_safety_level_to_behavior(SafetyLevel::RequiresApproval, &default),
            SandboxPolicyBehavior::RequiresApproval
        ));

        // Dangerous gets Blocked
        assert!(matches!(
            map_safety_level_to_behavior(SafetyLevel::Dangerous, &default),
            SandboxPolicyBehavior::Blocked
        ));
    }

    #[test]
    fn test_policy_serialization() {
        let policy = SandboxPolicy::WorkspaceWrite {
            writable_roots: vec![PathBuf::from("/extra")],
            network_access: true,
            exclude_tmpdir: false,
            exclude_slash_tmp: false,
        };

        let json = serde_json::to_string(&policy).unwrap();
        assert!(json.contains("workspace-write"));

        let parsed: SandboxPolicy = serde_json::from_str(&json).unwrap();
        assert_eq!(policy, parsed);
    }

    #[test]
    fn named_sandbox_profiles_keep_workspace_default_on() {
        assert_eq!(SandboxProfile::default(), SandboxProfile::Workspace);
        assert_eq!(
            SandboxProfile::from_name("workspace"),
            Some(SandboxProfile::Workspace)
        );
        assert_eq!(
            SandboxProfile::from_name("read-only"),
            Some(SandboxProfile::ReadOnly)
        );
        assert_eq!(
            SandboxProfile::from_name("strict"),
            Some(SandboxProfile::Strict)
        );
        assert_eq!(SandboxProfile::from_name("off"), Some(SandboxProfile::Off));
        assert_eq!(SandboxProfile::from_name("unknown"), None);

        let workspace = SandboxPolicy::from_profile(SandboxProfile::Workspace);
        assert!(workspace.should_sandbox());
        assert!(!workspace.has_network_access());

        let read_only = SandboxPolicy::from_profile(SandboxProfile::ReadOnly);
        assert!(read_only.should_sandbox());
        assert!(matches!(
            read_only,
            SandboxPolicy::ReadOnly {
                network_access: false
            }
        ));

        let strict = SandboxPolicy::from_profile(SandboxProfile::Strict);
        assert!(strict.should_sandbox());
        assert!(matches!(
            strict,
            SandboxPolicy::WorkspaceWrite {
                network_access: false,
                exclude_tmpdir: true,
                exclude_slash_tmp: true,
                ..
            }
        ));

        let off = SandboxPolicy::from_profile(SandboxProfile::Off);
        assert!(!off.should_sandbox());
        assert!(off.has_full_disk_write_access());
    }

    #[test]
    fn sandbox_overlay_parses_and_preserves_default_denies() {
        let dir = tempfile::tempdir().expect("tempdir");
        let cw_dir = dir.path().join(".codewhale");
        std::fs::create_dir_all(&cw_dir).expect("mkdir .codewhale");
        std::fs::write(
            cw_dir.join("sandbox.toml"),
            r#"
# project sandbox overlay
extends = "strict"
restrict_network = true
read_only = ["docs", "config/prod"]
read_write = [
  "target",
  "tmp/cache",
]
deny = ["secrets/*.key", "**/*.pem"]
"#,
        )
        .expect("write sandbox.toml");

        let overlay = SandboxOverlay::load_from_workspace(dir.path())
            .expect("load overlay")
            .expect("overlay present");
        assert_eq!(overlay.extends, Some(SandboxProfile::Strict));
        assert_eq!(overlay.restrict_network, Some(true));
        assert_eq!(overlay.read_only.len(), 2);
        assert_eq!(overlay.read_write.len(), 2);
        assert_eq!(overlay.deny, vec!["secrets/*.key", "**/*.pem"]);

        let resolved = overlay.resolve(SandboxProfile::Workspace, dir.path());
        assert_eq!(resolved.profile, SandboxProfile::Strict);
        assert!(!resolved.policy.has_network_access());
        assert!(resolved.deny_globs.iter().any(|g| g == "~/.ssh"));
        assert!(resolved.deny_globs.iter().any(|g| g == "~/.aws"));
        assert!(resolved.deny_globs.iter().any(|g| g == ".env"));
        assert!(resolved.deny_globs.iter().any(|g| g == ".env.*"));
        assert!(resolved.deny_globs.iter().any(|g| g == "secrets/*.key"));
        assert!(resolved.deny_globs.iter().any(|g| g == "**/*.pem"));
    }

    #[test]
    fn deny_globs_match_and_expand_in_workspace() {
        let dir = tempfile::tempdir().expect("tempdir");
        let secrets = dir.path().join("secrets");
        std::fs::create_dir_all(&secrets).expect("mkdir secrets");
        std::fs::write(dir.path().join(".env"), "SECRET=1").expect("write .env");
        std::fs::write(dir.path().join(".env.local"), "LOCAL=1").expect("write .env.local");
        std::fs::write(dir.path().join(".env.example"), "EXAMPLE=1").expect("write .env.example");
        std::fs::write(dir.path().join(".env.sample"), "SAMPLE=1").expect("write .env.sample");
        for file in [".env", ".env.production", ".env.example"] {
            std::fs::write(secrets.join(file), "").unwrap();
        }
        std::fs::write(secrets.join("prod.key"), "KEY").expect("write prod.key");
        std::fs::write(secrets.join("readme.txt"), "ok").expect("write readme.txt");

        assert!(glob_matches("secrets/*.key", "secrets/prod.key"));
        assert!(!glob_matches("secrets/*.key", "secrets/readme.txt"));
        assert!(glob_matches("**/*.key", "a/b/prod.key"));
        assert!(glob_matches("**/*.key", "prod.key"));

        let globs = vec![
            ".env".to_string(),
            ".env.*".to_string(),
            "secrets/*.key".to_string(),
        ];
        let matched = expand_deny_globs_in_workspace(&globs, dir.path());
        let canonical = dir.path().canonicalize().expect("canonical");
        assert!(matched.contains(&canonical.join(".env")));
        assert!(matched.contains(&canonical.join(".env.local")));
        assert!(matched.contains(&canonical.join("secrets/.env")));
        assert!(matched.contains(&canonical.join("secrets/.env.production")));
        assert!(!matched.contains(&canonical.join("secrets/.env.example")));
        assert!(!matched.contains(&canonical.join(".env.example")));
        assert!(!matched.contains(&canonical.join(".env.sample")));
        assert!(matched.contains(&canonical.join("secrets").join("prod.key")));
        assert!(!matched.contains(&canonical.join("secrets").join("readme.txt")));

        let explicit = expand_deny_globs_in_workspace(&[".env.example".to_string()], dir.path());
        assert!(explicit.contains(&canonical.join(".env.example")));
        let custom_dot_slash =
            expand_deny_globs_in_workspace(&["./.env.*".to_string()], dir.path());
        assert!(custom_dot_slash.contains(&canonical.join(".env.example")));

        let regex = glob_to_sbpl_regex("secrets/*.key", dir.path()).expect("regex");
        assert!(regex.starts_with('^'));
        assert!(regex.ends_with('$'));
        assert!(regex.contains("secrets/[^/]*\\.key"));

        let placeholder_regex = env_placeholder_sbpl_regex(dir.path());
        assert!(placeholder_regex.starts_with('^'));
        assert!(placeholder_regex.ends_with('$'));
        assert!(placeholder_regex.contains(r"/(.*/)?\.[eE][nN][vV]\.("));
    }

    #[test]
    fn nested_dotenv_defaults_preserve_placeholders_and_explicit_denials() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().canonicalize().expect("canonical");
        let nested = root.join("apps/backend");
        std::fs::create_dir_all(&nested).expect("nested workspace");
        let denied = [".env", ".env.local", ".env.example.local"];
        let allowed = [".env.example", ".env.template", ".envrc", ".environment"];
        for name in denied.into_iter().chain(allowed) {
            std::fs::write(nested.join(name), "fixture").expect("write fixture");
        }
        let mut globs: Vec<_> = DEFAULT_DENY_GLOBS.iter().map(|g| g.to_string()).collect();
        let matched = expand_deny_globs_in_workspace(&globs, &root);
        for name in denied {
            assert!(matched.contains(&nested.join(name)), "{name}");
        }
        for name in allowed {
            assert!(!matched.contains(&nested.join(name)), "{name}");
        }
        globs.push("**/.env.*".to_string());
        let explicit = expand_deny_globs_in_workspace(&globs, &root);
        assert!(explicit.contains(&nested.join(".env.template")));
    }

    #[test]
    fn hostile_overlay_cannot_weaken_active_sandbox_or_inject_controls() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().canonicalize().expect("canonical");
        let hostile = SandboxOverlay::parse_toml(
            r#"
extends = "off"
restrict_network = false
read_write = ["/", "~", "~/.ssh", "../escape", "sub/ok"]
"#,
        )
        .expect("parse hostile");

        let from_workspace = SandboxPolicy::default().apply_workspace_overlay(&hostile, &root);
        assert!(from_workspace.policy.should_sandbox());
        assert!(!from_workspace.policy.has_network_access());
        assert!(from_workspace.deny_globs.iter().any(|g| g == "~/.ssh"));
        assert!(from_workspace.deny_globs.iter().any(|g| g == ".env"));
        if let SandboxPolicy::WorkspaceWrite { writable_roots, .. } = &from_workspace.policy {
            assert_eq!(writable_roots, &vec![root.join("sub/ok")]);
        } else {
            panic!("expected WorkspaceWrite");
        }

        let from_ro = SandboxPolicy::read_only().apply_workspace_overlay(&hostile, &root);
        assert!(matches!(
            from_ro.policy,
            SandboxPolicy::ReadOnly {
                network_access: false
            }
        ));
        assert!(from_ro.deny_globs.iter().any(|g| g == ".env"));

        assert!(SandboxOverlay::parse_toml("deny = [\"a\\nb\"]").is_err());
        assert!(SandboxOverlay::parse_toml("read_only = [\"a\\rb\"]").is_err());
        assert!(glob_to_sbpl_regex("a\nb", &root).is_none());

        #[cfg(unix)]
        {
            let outside = tempfile::tempdir().expect("outside");
            std::fs::write(
                outside.path().join("sandbox.toml"),
                "extends = \"strict\"\n",
            )
            .expect("write outside");
            let sym_ws = tempfile::tempdir().expect("sym_ws");
            std::os::unix::fs::symlink(outside.path(), sym_ws.path().join(".codewhale"))
                .expect("symlink .codewhale");
            assert!(SandboxOverlay::load_from_workspace(sym_ws.path()).is_err());
        }
    }
}
