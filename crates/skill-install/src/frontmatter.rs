//! Shared frontmatter reader for Skills, agent profiles, and installation.
//! This leaf is also included by the installation acceptance harness.

use std::collections::HashMap;
use std::path::{Component, Path};

/// Parsed frontmatter: lowercased metadata keys and the body after the fence.
pub type Frontmatter<'a> = (HashMap<String, String>, &'a str);

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SkillDependencies {
    pub mcp_servers: Vec<String>,
    pub tools: Vec<String>,
}

pub struct CodexSkillMetadata {
    pub allows_implicit_invocation: bool,
    pub dependencies: SkillDependencies,
}

impl Default for CodexSkillMetadata {
    fn default() -> Self {
        Self {
            allows_implicit_invocation: true,
            dependencies: SkillDependencies::default(),
        }
    }
}

pub fn codex_skill_metadata(yaml: &str) -> Result<CodexSkillMetadata, String> {
    use yaml_rust2::{Yaml, YamlLoader};
    let documents = YamlLoader::load_from_str(yaml).map_err(|error| error.to_string())?;
    let [document] = documents.as_slice() else {
        return Err("Expected one skill policy document".into());
    };
    if !matches!(document, Yaml::Hash(_)) {
        return Err("Expected a mapping for the skill policy document".into());
    }
    let allows_implicit_invocation = match &document["policy"] {
        Yaml::BadValue => true,
        policy @ Yaml::Hash(_) => match &policy["allow_implicit_invocation"] {
            Yaml::BadValue => true,
            Yaml::Boolean(allowed) => *allowed,
            _ => return Err("Expected a boolean allow_implicit_invocation policy".into()),
        },
        _ => return Err("Expected a mapping for the skill policy".into()),
    };
    let mut dependencies = SkillDependencies::default();
    if let Some(tools) = document["dependencies"]["tools"].as_vec() {
        for tool in tools.iter().take(16) {
            let Some(name) = tool["value"].as_str().filter(|name| {
                !name.is_empty()
                    && name.len() <= 64
                    && name
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
            }) else {
                continue;
            };
            let destination = match tool["type"].as_str() {
                Some("mcp") => &mut dependencies.mcp_servers,
                Some("tool") => &mut dependencies.tools,
                _ => continue,
            };
            if !destination.iter().any(|existing| existing == name) {
                destination.push(name.to_owned());
            }
        }
    }
    Ok(CodexSkillMetadata {
        allows_implicit_invocation,
        dependencies,
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SkillValidationMode {
    Lenient,
    Strict,
}

/// Runtime accepts incomplete authoring metadata with visible warnings;
/// installation requires frontmatter, a path-safe name, and a description.
/// Neither mode grants tools, model selection, execution, or fork authority.
pub fn validate_skill_frontmatter(
    metadata: Option<&HashMap<String, String>>,
    path: Option<&Path>,
    mode: SkillValidationMode,
) -> Result<Vec<String>, String> {
    let Some(metadata) = metadata else {
        return match mode {
            SkillValidationMode::Strict => {
                Err("SKILL.md is missing the leading '---' frontmatter fence".into())
            }
            SkillValidationMode::Lenient => Ok(vec![
                "missing frontmatter; using the Markdown heading as the skill name".into(),
                "missing description".into(),
            ]),
        };
    };
    let name = metadata
        .get("name")
        .filter(|name| !name.trim().is_empty())
        .ok_or_else(|| "missing required frontmatter field: name".to_string())?;
    if mode == SkillValidationMode::Strict && !is_path_safe_skill_name(name) {
        return Err(format!(
            "SKILL.md `name` must be a single path-safe segment (got '{name}')"
        ));
    }
    let mut warnings = Vec::new();
    if !metadata
        .get("description")
        .is_some_and(|value| !value.trim().is_empty())
    {
        if mode == SkillValidationMode::Strict {
            return Err("missing required frontmatter field: description".into());
        }
        warnings.push("missing description".into());
    }
    if let Some(directory) = path
        .and_then(Path::parent)
        .and_then(Path::file_name)
        .and_then(|name| name.to_str())
        && directory != name
    {
        warnings.push(format!(
            "frontmatter name `{name}` differs from directory `{directory}`"
        ));
    }
    let mut keys: Vec<_> = metadata.keys().collect();
    keys.sort();
    for key in keys {
        if key.starts_with("metadata.") || key.starts_with("x-") || key.starts_with("description_")
        {
            continue;
        }
        let warning = match key.as_str() {
            "name" | "description" | "invocation" | "aliases-for" | "license" | "compatibility"
            | "metadata" | "when_to_use" | "argument-hint" => None,
            "disable-model-invocation"
            | "user-invocable"
            | "allow_implicit_invocation"
            | "explicit_only" => {
                if parse_frontmatter_bool(&metadata[key]).is_none() {
                    let warning = format!("invalid boolean `{key}`; invocation fails closed");
                    if mode == SkillValidationMode::Strict {
                        return Err(warning);
                    }
                    Some(warning)
                } else {
                    None
                }
            }
            "allowed-tools" | "disallowed-tools" => Some(format!(
                "`{key}` ignored: skills grant no tool or approval authority"
            )),
            "model" => Some("`model` ignored: skills do not select providers or models".into()),
            "context" | "agent" => Some(format!(
                "`{key}` unsupported: skills do not create a separate execution context"
            )),
            _ => Some(format!("unknown frontmatter key `{key}` ignored")),
        };
        if let Some(warning) = warning {
            warnings.push(warning);
        }
    }
    Ok(warnings)
}

pub fn parse_frontmatter_bool(value: &str) -> Option<bool> {
    match value.trim().to_ascii_lowercase().as_str() {
        "true" | "yes" | "on" | "1" => Some(true),
        "false" | "no" | "off" | "0" => Some(false),
        _ => None,
    }
}

pub fn is_path_safe_skill_name(name: &str) -> bool {
    if name.is_empty()
        || name.trim() != name
        || name.chars().any(char::is_whitespace)
        || name.contains(['/', '\\'])
    {
        return false;
    }
    let mut components = Path::new(name).components();
    matches!(components.next(), Some(Component::Normal(_))) && components.next().is_none()
}

/// Split a Markdown file into its `---` frontmatter metadata and body.
///
/// Returns `Ok(None)` when the file does not open with a `---` fence. Keys are
/// lowercased; values are unquoted, and YAML block scalars (`>`, `|`, with
/// chomping) are folded the way `SKILL.md` has always read them. This is the
/// one frontmatter reader: skills and Claude Code agent files both use it.
pub fn parse_frontmatter(content: &str) -> std::result::Result<Option<Frontmatter<'_>>, String> {
    let content = content
        .strip_prefix('\u{feff}')
        .unwrap_or(content)
        .trim_start();
    let opening = content.split_inclusive('\n').next().unwrap_or_default();
    if opening.trim_end() != "---" {
        return Ok(None);
    }
    let rest = &content[opening.len()..];
    let mut offset = 0;
    let end = rest
        .split_inclusive('\n')
        .find_map(|line| {
            let start = offset;
            offset += line.len();
            (line.trim_end() == "---").then_some(start)
        })
        .ok_or_else(|| "missing frontmatter closing delimiter".to_string())?;
    let frontmatter = &rest[..end];
    let body = &rest[end + 3..];

    let mut metadata = HashMap::new();
    let indentation = |line: &str| line.chars().take_while(|ch| ch.is_whitespace()).count();
    let lines: Vec<&str> = frontmatter.lines().collect();
    let mut i = 0;
    let mut maps: Vec<(usize, String)> = Vec::new();
    while i < lines.len() {
        let raw = lines[i];
        let line = yaml_trim(raw);
        if line.is_empty() || line.starts_with('#') {
            i += 1;
            continue;
        }
        if let Some((key, value)) = line.split_once(':') {
            let indent = indentation(raw);
            while maps
                .last()
                .is_some_and(|(parent_indent, _)| *parent_indent >= indent)
            {
                maps.pop();
            }
            let key = key.trim().to_ascii_lowercase();
            let key = maps
                .last()
                .map_or_else(|| key.clone(), |(_, parent)| format!("{parent}.{key}"));
            let raw_value = yaml_trim(value);
            let (value, had_inline_comment) =
                if raw_value.starts_with(['"', '\'', '[', '{', '&', '!']) {
                    (raw_value, false)
                } else {
                    let stripped = strip_yaml_inline_comment(raw_value);
                    (stripped, stripped.len() < raw_value.len())
                };
            // Check for YAML block scalar indicators: > (folded), | (literal),
            // optionally with chomping: >-, >+, |-, |+
            if let Some((is_folded, chomp, explicit_indent)) = parse_block_scalar_header(value) {
                // Determine the base indentation from the key line
                let base_indent = indentation(raw);
                let mut block_lines: Vec<&str> = Vec::new();
                let mut content_indent: Option<usize> = explicit_indent.map(|n| base_indent + n);
                i += 1;
                while i < lines.len() {
                    let raw_line = lines[i];
                    if yaml_trim(raw_line).is_empty() {
                        // Empty lines are part of the block
                        block_lines.push("");
                        i += 1;
                        continue;
                    }
                    let line_indent = indentation(raw_line);
                    let outdented_comment = content_indent.is_some_and(|expected| {
                        line_indent < expected && yaml_trim(raw_line).starts_with('#')
                    });
                    if line_indent > base_indent && !outdented_comment {
                        // Track content indent from the first non-empty
                        // line so we strip only that one level of
                        // leading whitespace, preserving any deeper
                        // relative indentation (YAML §8.1.2).
                        if content_indent.is_none() {
                            content_indent = Some(line_indent);
                        }
                        block_lines.push(raw_line);
                        i += 1;
                    } else {
                        break;
                    }
                }
                let content_indent = content_indent.unwrap_or(base_indent);
                // Strip only the content indent from each non-empty
                // line so nested indentation survives.
                let block_lines: Vec<&str> = block_lines
                    .iter()
                    .map(|raw| {
                        if raw.is_empty() {
                            ""
                        } else {
                            let indent = indentation(raw);
                            let strip = std::cmp::min(indent, content_indent);
                            let byte = raw.char_indices().nth(strip).map_or(raw.len(), |(i, _)| i);
                            &raw[byte..]
                        }
                    })
                    .collect();
                // Apply chomping to trailing empty lines before folding.
                // Chomping operates on the raw block_lines (before join), so
                // strip / keep / clip behave per the YAML spec.
                let block_lines = if matches!(chomp, "strip") {
                    // strip: remove all trailing empty lines
                    let mut lines = block_lines;
                    while lines.last().is_some_and(|s| s.is_empty()) {
                        lines.pop();
                    }
                    lines
                } else if matches!(chomp, "keep") {
                    // keep: no modification
                    block_lines
                } else {
                    // clip: keep at most one trailing empty line
                    let mut lines = block_lines;
                    while lines.len() >= 2
                        && lines[lines.len() - 1].is_empty()
                        && lines[lines.len() - 2].is_empty()
                    {
                        lines.pop();
                    }
                    lines
                };
                let description = if is_folded {
                    // Folded: join non-empty lines with spaces; empty
                    // lines become paragraph breaks.
                    let mut result = String::new();
                    let mut pending_space = false;
                    for line in &block_lines {
                        if line.is_empty() {
                            result.push('\n');
                            pending_space = false;
                        } else {
                            if pending_space {
                                result.push(' ');
                            }
                            result.push_str(line);
                            pending_space = true;
                        }
                    }
                    result
                } else {
                    // Literal: join with newlines.
                    block_lines.join("\n")
                };
                metadata.insert(key, description);
            } else if value.is_empty()
                && next_non_comment_index(&lines, i + 1).is_some_and(|next_idx| {
                    indentation(lines[next_idx]) >= indent
                        && is_block_sequence_item(lines[next_idx])
                })
            {
                // A block sequence (`tools:` then `  - Read` lines) becomes
                // one comma-separated value, the same as the flow form
                // `tools: Read, Grep`. Dropping it would read as "no list".
                let mut items = Vec::new();
                i += 1;
                while let Some(next_idx) = next_non_comment_index(&lines, i) {
                    let next = lines[next_idx];
                    if indentation(next) < indent || !is_block_sequence_item(next) {
                        break;
                    }
                    let item = yaml_trim(&yaml_trim(next)[1..]);
                    let item = if item.starts_with(['"', '\'']) {
                        yaml_rust2::YamlLoader::load_from_str(item)
                            .ok()
                            .and_then(|documents| match documents.as_slice() {
                                [yaml_rust2::Yaml::String(text)] => Some(text.clone()),
                                _ => None,
                            })
                            .unwrap_or_else(|| {
                                item.strip_prefix('"')
                                    .and_then(|v| v.strip_suffix('"'))
                                    .or_else(|| {
                                        item.strip_prefix('\'').and_then(|v| v.strip_suffix('\''))
                                    })
                                    .unwrap_or(item)
                                    .to_string()
                            })
                    } else if item.starts_with(['&', '!']) {
                        item.to_string()
                    } else {
                        strip_yaml_inline_comment(item).to_string()
                    };
                    if !item.is_empty() {
                        items.push(item);
                    }
                    i = next_idx + 1;
                }
                metadata.insert(key, items.join(", "));
            } else if value.is_empty()
                && next_non_comment_index(&lines, i + 1).is_some_and(|next_idx| {
                    let next = lines[next_idx];
                    indentation(next) > indent && !looks_like_mapping_entry(yaml_trim(next))
                })
            {
                let first_idx = next_non_comment_index(&lines, i + 1).unwrap();
                let first_raw = yaml_trim(lines[first_idx]);
                i = first_idx + 1;
                if first_raw.starts_with(['"', '\'']) {
                    let parsed = yaml_rust2::YamlLoader::load_from_str(first_raw)
                        .ok()
                        .and_then(|documents| match documents.as_slice() {
                            [yaml_rust2::Yaml::String(text)] => Some(text.clone()),
                            _ => None,
                        })
                        .unwrap_or_else(|| {
                            first_raw
                                .strip_prefix('"')
                                .and_then(|v| v.strip_suffix('"'))
                                .or_else(|| {
                                    first_raw
                                        .strip_prefix('\'')
                                        .and_then(|v| v.strip_suffix('\''))
                                })
                                .unwrap_or(first_raw)
                                .to_string()
                        });
                    metadata.insert(key, parsed);
                } else {
                    let (stripped, mut ended_by_comment) =
                        if first_raw.starts_with(['[', '{', '&', '!']) {
                            (first_raw, true)
                        } else {
                            let s = strip_yaml_inline_comment(first_raw);
                            (s, s.len() < first_raw.len())
                        };
                    let mut text = stripped.to_string();
                    if !ended_by_comment {
                        while let Some(next) = lines.get(i) {
                            let trimmed = yaml_trim(next);
                            if trimmed.is_empty() || indentation(next) <= indent {
                                break;
                            }
                            if !trimmed.starts_with('#') {
                                let part = strip_yaml_inline_comment(trimmed);
                                if !part.is_empty() {
                                    if !text.is_empty() {
                                        text.push(' ');
                                    }
                                    text.push_str(part);
                                }
                                if part.len() < trimmed.len() {
                                    ended_by_comment = true;
                                    i += 1;
                                    break;
                                }
                            }
                            i += 1;
                        }
                    }
                    let _ = ended_by_comment;
                    metadata.insert(key, text);
                }
            } else if value.is_empty() {
                // Child fields retain their map path. In particular,
                // metadata.name must never replace the skill's own name.
                metadata.insert(key.clone(), String::new());
                maps.push((indent, key));
                i += 1;
            } else if value.starts_with('[') {
                // Reuse the installed YAML reader for quoted flow items rather
                // than splitting commas inside quoted tool names or aliases.
                let documents = yaml_rust2::YamlLoader::load_from_str(value)
                    .map_err(|err| format!("invalid frontmatter sequence `{key}`: {err}"))?;
                let items = documents
                    .first()
                    .and_then(yaml_rust2::Yaml::as_vec)
                    .ok_or_else(|| format!("frontmatter `{key}` must be a flow sequence"))?;
                let values: Result<Vec<_>, _> = items
                    .iter()
                    .map(|item| {
                        item.as_str().ok_or_else(|| {
                            format!("frontmatter `{key}` sequence items must be strings")
                        })
                    })
                    .collect();
                metadata.insert(key, values?.join(", "));
                i += 1;
            } else {
                let quoted = value
                    .starts_with(['"', '\''])
                    .then(|| yaml_rust2::YamlLoader::load_from_str(value).ok())
                    .flatten()
                    .and_then(|documents| match documents.as_slice() {
                        [yaml_rust2::Yaml::String(text)] => Some(text.clone()),
                        _ => None,
                    });
                let unquoted = match value {
                    v if (v.starts_with('"') && v.ends_with('"') && v.len() >= 2)
                        || (v.starts_with('\'') && v.ends_with('\'') && v.len() >= 2) =>
                    {
                        &v[1..v.len() - 1]
                    }
                    _ => value,
                };
                i += 1;
                let mut text = quoted.unwrap_or_else(|| unquoted.to_string());
                // Wrapped plain scalars continue at a deeper indentation.
                // A colon in that continuation belongs to the value, not a
                // new metadata key. Quoted/flow values retain their grammar.
                if !value.is_empty()
                    && !had_inline_comment
                    && !value.starts_with(['"', '\'', '[', '{', '&', '!'])
                {
                    while let Some(next) = lines.get(i) {
                        let trimmed = yaml_trim(next);
                        if trimmed.is_empty() || indentation(next) <= indentation(raw) {
                            break;
                        }
                        if !trimmed.starts_with('#') {
                            let stripped = strip_yaml_inline_comment(trimmed);
                            if !stripped.is_empty() {
                                text.push(' ');
                                text.push_str(stripped);
                            }
                            if stripped.len() < trimmed.len() {
                                i += 1;
                                break;
                            }
                        }
                        i += 1;
                    }
                }
                metadata.insert(key, text);
            }
        } else {
            i += 1;
        }
    }

    Ok(Some((metadata, body)))
}

fn yaml_trim(value: &str) -> &str {
    value.trim_matches([' ', '\t'])
}

fn yaml_trim_end(value: &str) -> &str {
    value.trim_end_matches([' ', '\t'])
}

fn parse_block_scalar_header(value: &str) -> Option<(bool, &'static str, Option<usize>)> {
    let mut chars = value.chars();
    let is_folded = match chars.next()? {
        '>' => true,
        '|' => false,
        _ => return None,
    };
    let mut chomp: Option<&'static str> = None;
    let mut explicit_indent: Option<usize> = None;
    for ch in chars {
        match ch {
            '-' if chomp.is_none() => chomp = Some("strip"),
            '+' if chomp.is_none() => chomp = Some("keep"),
            '1'..='9' if explicit_indent.is_none() => {
                explicit_indent = Some((ch as u8 - b'0') as usize);
            }
            _ => return None,
        }
    }
    Some((is_folded, chomp.unwrap_or("clip"), explicit_indent))
}

fn next_non_comment_index(lines: &[&str], mut idx: usize) -> Option<usize> {
    while let Some(line) = lines.get(idx) {
        let trimmed = yaml_trim(line);
        if !trimmed.is_empty() && !trimmed.starts_with('#') {
            return Some(idx);
        }
        idx += 1;
    }
    None
}

fn looks_like_mapping_entry(line: &str) -> bool {
    if line.starts_with(['"', '\'', '[', '{', '&', '!']) {
        return false;
    }
    let bytes = line.as_bytes();
    for (idx, &b) in bytes.iter().enumerate() {
        if b == b':' {
            return idx + 1 == bytes.len() || matches!(bytes[idx + 1], b' ' | b'\t');
        }
    }
    false
}

fn strip_yaml_inline_comment(value: &str) -> &str {
    let mut prev_ws = true;
    for (idx, ch) in value.char_indices() {
        if ch == '#' && prev_ws {
            return yaml_trim_end(&value[..idx]);
        }
        prev_ws = matches!(ch, ' ' | '\t');
    }
    value
}

/// A YAML block-sequence entry: `- item` (or a bare `-`) on its own line.
fn is_block_sequence_item(line: &str) -> bool {
    let line = yaml_trim(line);
    line == "-" || line.starts_with("- ") || line.starts_with("-\t")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codex_metadata_keeps_policy_and_bounded_exact_dependency_names() {
        let metadata = codex_skill_metadata(
            r#"
policy:
  allow_implicit_invocation: false
dependencies:
  tools:
    - {type: mcp, value: local-docs}
    - {type: mcp, value: local-docs}
    - {type: mcp, value: 'https://invalid.test/remote'}
    - {type: tool, value: read}
"#,
        )
        .unwrap();
        assert!(!metadata.allows_implicit_invocation);
        assert_eq!(metadata.dependencies.mcp_servers, ["local-docs"]);
        assert_eq!(metadata.dependencies.tools, ["read"]);
    }

    #[test]
    fn nested_metadata_does_not_override_name_or_description() {
        let (metadata, _) = parse_frontmatter("---\nname: outer\ndescription: real routing\nmetadata:\n  name: impostor\n  description: hidden\n  nested:\n    name: deeper\nlicense: MIT\n---\nbody").unwrap().unwrap();
        assert_eq!(metadata["name"], "outer");
        assert_eq!(metadata["description"], "real routing");
        assert_eq!(metadata["metadata.name"], "impostor");
        assert_eq!(metadata["metadata.nested.name"], "deeper");
        assert_eq!(metadata["license"], "MIT");
    }

    #[test]
    fn quoted_scalars_follow_yaml_escapes_and_trailing_comments() {
        let (metadata, _) = parse_frontmatter(
            "---\nname: demo\ndescription: \"Run \\\"deploy\\\" first\"\nargument-hint: 'it''s a [path]'\nlicense: \"MIT\" # spdx\n---\nbody",
        )
        .unwrap()
        .unwrap();
        assert_eq!(metadata["description"], "Run \"deploy\" first");
        assert_eq!(metadata["argument-hint"], "it's a [path]");
        assert_eq!(metadata["license"], "MIT");
    }

    #[test]
    fn flow_list_parsed() {
        let (metadata, _) = parse_frontmatter("---\nname: demo\nallowed-tools: [Read, 'Bash(ls *)', \"Grep, Glob\"]\naliases-for: [other, another]\n---\nbody").unwrap().unwrap();
        assert_eq!(metadata["allowed-tools"], "Read, Bash(ls *), Grep, Glob");
        assert_eq!(metadata["aliases-for"], "other, another");
        assert!(parse_frontmatter("---\nname: demo\nallowed-tools: [Read\n---\nbody").is_err());
    }

    #[test]
    fn metadata_short_description_captured() {
        // Actual Codex sample frontmatter, retaining its nested metadata map.
        let (metadata, _) = parse_frontmatter(include_str!(
            "../tests/fixtures/skills/codex-skill-creator.md"
        ))
        .unwrap()
        .unwrap();
        assert_eq!(
            metadata["metadata.short-description"],
            "Create or update a skill"
        );
        assert!(!metadata.contains_key("short-description"));
        assert!(
            validate_skill_frontmatter(Some(&metadata), None, SkillValidationMode::Strict)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn real_claude_fixture_preserves_block_sequence_and_authority_warning() {
        let (metadata, _) =
            parse_frontmatter(include_str!("../tests/fixtures/skills/claude-access.md"))
                .unwrap()
                .unwrap();
        assert_eq!(metadata["name"], "access");
        assert_eq!(
            metadata["allowed-tools"],
            "Read, Write, Bash(ls *), Bash(mkdir *)"
        );
        let warnings =
            validate_skill_frontmatter(Some(&metadata), None, SkillValidationMode::Strict).unwrap();
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("grant no tool or approval authority"));
    }

    #[test]
    fn runtime_and_install_validation_agree() {
        let (metadata, _) = parse_frontmatter("---\nname: valid\ndescription: routing\n---\nbody")
            .unwrap()
            .unwrap();
        assert_eq!(
            validate_skill_frontmatter(Some(&metadata), None, SkillValidationMode::Lenient),
            validate_skill_frontmatter(Some(&metadata), None, SkillValidationMode::Strict)
        );
        let mut missing = metadata.clone();
        missing.remove("description");
        assert_eq!(
            validate_skill_frontmatter(Some(&missing), None, SkillValidationMode::Lenient).unwrap(),
            vec!["missing description"]
        );
        assert!(
            validate_skill_frontmatter(Some(&missing), None, SkillValidationMode::Strict)
                .unwrap_err()
                .contains("description")
        );
        missing.remove("name");
        assert!(
            validate_skill_frontmatter(Some(&missing), None, SkillValidationMode::Lenient).is_err()
        );
        let mut unsafe_name = metadata;
        unsafe_name.insert("name".into(), "../escape".into());
        assert!(
            validate_skill_frontmatter(Some(&unsafe_name), None, SkillValidationMode::Strict)
                .is_err()
        );
    }

    #[test]
    fn unknown_keys_warn_once_spec_keys_silent() {
        let (metadata, _) = parse_frontmatter("---\nname: demo\ndescription: routing\nlicense: MIT\ncompatibility: Codewhale\nmetadata:\n  vendor-field: fine\nx-custom: fine\nallowed-tools: [Read]\nmodel: example\ncontext: fork\nmystery: ignored\n---\nbody").unwrap().unwrap();
        let warnings =
            validate_skill_frontmatter(Some(&metadata), None, SkillValidationMode::Lenient)
                .unwrap();
        assert_eq!(warnings.len(), 4, "{warnings:?}");
        for key in ["allowed-tools", "model", "context", "mystery"] {
            assert_eq!(
                warnings
                    .iter()
                    .filter(|warning| warning.contains(key))
                    .count(),
                1
            );
        }
    }

    #[test]
    fn invalid_invocation_booleans_fail_closed() {
        let (metadata, _) = parse_frontmatter(
            "---\nname: demo\ndescription: routing\nuser-invocable: maybe\n---\nbody",
        )
        .unwrap()
        .unwrap();
        assert!(
            validate_skill_frontmatter(Some(&metadata), None, SkillValidationMode::Lenient)
                .unwrap()[0]
                .contains("fails closed")
        );
        assert!(
            validate_skill_frontmatter(Some(&metadata), None, SkillValidationMode::Strict).is_err()
        );
        for value in ["yes", "on", "1", "true"] {
            assert_eq!(parse_frontmatter_bool(value), Some(true));
        }
        for value in ["no", "off", "0", "false"] {
            assert_eq!(parse_frontmatter_bool(value), Some(false));
        }
    }

    #[test]
    fn plain_scalars_strip_yaml_inline_comments_without_clobbering_hashes() {
        let (metadata, _) = parse_frontmatter(
            "---\nname: demo # skill id\ndescription: Work with C# and F# at https://example.com/docs#anchor # routing\nuser-invocable: true # show in slash menu\ndisable-model-invocation: false\t# allow auto\nmetadata: # nested map\n  short-description: First line\n    second line # trailing note\nallowed-tools: # list\n  - Read # file read\n  - \"Grep #1\" # quoted hash\n---\nbody",
        )
        .unwrap()
        .unwrap();
        assert_eq!(metadata["name"], "demo");
        assert_eq!(
            metadata["description"],
            "Work with C# and F# at https://example.com/docs#anchor"
        );
        assert_eq!(metadata["user-invocable"], "true");
        assert_eq!(metadata["disable-model-invocation"], "false");
        assert_eq!(
            metadata["metadata.short-description"],
            "First line second line"
        );
        assert_eq!(metadata["allowed-tools"], "Read, Grep #1");
        let warnings =
            validate_skill_frontmatter(Some(&metadata), None, SkillValidationMode::Strict).unwrap();
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("allowed-tools"));
    }

    #[test]
    fn block_scalar_headers_allow_inline_comments_and_keep_body_hashes() {
        let (metadata, _) = parse_frontmatter(
            "---\nname: demo\ndescription: >- # folded header comment\n  Keep # literal inside block\n---\nbody",
        )
        .unwrap()
        .unwrap();
        assert_eq!(metadata["description"], "Keep # literal inside block");
        assert!(
            validate_skill_frontmatter(Some(&metadata), None, SkillValidationMode::Strict)
                .unwrap()
                .is_empty()
        );

        let (indented, _) = parse_frontmatter(
            "---\nname: real\ndescription: |2- # explicit indent header\n  name: sample\n # outer comment\n---\nbody",
        )
        .unwrap()
        .unwrap();
        assert_eq!(indented["name"], "real");
        assert_eq!(indented["description"], "name: sample");

        let (outdented, _) = parse_frontmatter(
            "---\nname: real\ndescription: |- # header\n  literal\n # outer comment\n---\nbody",
        )
        .unwrap()
        .unwrap();
        assert_eq!(outdented["description"], "literal");
    }

    #[test]
    fn inline_comments_handle_next_line_scalars_sequence_comments_anchors_and_nbsp() {
        let (next_line, _) = parse_frontmatter(
            "---\nname: demo\ndescription: # note\n  Deploy apps\nallowed-tools: # note\n  # before first\n  - Read\n  # between\n  -\tEdit # inline\n---\nbody",
        )
        .unwrap()
        .unwrap();
        assert_eq!(next_line["description"], "Deploy apps");
        assert_eq!(next_line["allowed-tools"], "Read, Edit");

        let (anchored, _) =
            parse_frontmatter("---\nname: demo\ndescription: &d \"Issue #1\"\n---\nbody")
                .unwrap()
                .unwrap();
        assert_eq!(anchored["description"], "&d \"Issue #1\"");

        let (nbsp, _) = parse_frontmatter(
            "---\nname: demo\ndescription: \u{00a0}#docs\nlicense: caf\u{00e9}\u{00a0} # note\n---\nbody",
        )
        .unwrap()
        .unwrap();
        assert_eq!(nbsp["description"], "\u{00a0}#docs");
        assert_eq!(nbsp["license"], "caf\u{00e9}\u{00a0}");
    }
}
