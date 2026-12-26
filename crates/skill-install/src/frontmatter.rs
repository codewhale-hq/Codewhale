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
    let lines: Vec<&str> = frontmatter.lines().collect();
    let mut i = 0;
    let mut maps: Vec<(usize, String)> = Vec::new();
    while i < lines.len() {
        let raw = lines[i];
        let raw_leading = yaml_trim_start(raw);
        let line = yaml_trim_end(raw_leading);
        if line.is_empty() || line.starts_with('#') {
            i += 1;
            continue;
        }
        if let Some((key, raw_after_colon)) = raw_leading.split_once(':') {
            let indent = line_indentation(raw);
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
            let raw_value_preserved = yaml_trim_start(raw_after_colon);
            let raw_value = yaml_trim_end(raw_value_preserved);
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
                let base_indent = line_indentation(raw);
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
                    let line_indent = line_indentation(raw_line);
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
                            let indent = line_indentation(raw);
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
                    line_indentation(lines[next_idx]) >= indent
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
                    if line_indentation(next) < indent || !is_block_sequence_item(next) {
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
                && let Some(next) = next_non_comment_index(&lines, i + 1)
                && line_indentation(lines[next]) > indent
                && yaml_trim_start(lines[next]).starts_with('[')
            {
                let (sequence, end) =
                    collect_flow_sequence(yaml_trim_start(lines[next]), &lines, next);
                metadata.insert(key.clone(), parse_flow_sequence(&key, &sequence)?);
                i = end;
            } else if value.is_empty()
                && let Some((parsed, next_i, _)) =
                    next_non_comment_index(&lines, i + 1).and_then(|next_idx| {
                        let next = lines[next_idx];
                        (line_indentation(next) > indent)
                            .then(|| {
                                parse_quoted_scalar(
                                    yaml_trim_start(next),
                                    &lines,
                                    next_idx + 1,
                                    indent,
                                )
                            })
                            .flatten()
                            .filter(|(_, after_i, is_multiline)| {
                                *is_multiline
                                    && !next_non_comment_index(&lines, *after_i)
                                        .is_some_and(|idx| line_indentation(lines[idx]) > indent)
                            })
                    })
            {
                let parsed = if key == "tools" {
                    normalize_tools_scalar(parsed)
                } else {
                    parsed
                };
                metadata.insert(key, parsed);
                i = next_i;
            } else if value.is_empty()
                && next_non_comment_index(&lines, i + 1).is_some_and(|next_idx| {
                    let next = lines[next_idx];
                    line_indentation(next) > indent && is_next_line_scalar(yaml_trim(next))
                })
            {
                let first_idx = next_non_comment_index(&lines, i + 1).unwrap();
                let first_raw = yaml_trim(lines[first_idx]);
                i = first_idx + 1;
                if first_raw.starts_with(['"', '\'']) {
                    if let Ok(documents) = yaml_rust2::YamlLoader::load_from_str(first_raw)
                        && let [yaml_rust2::Yaml::String(parsed)] = documents.as_slice()
                    {
                        metadata.insert(key, parsed.clone());
                    }
                } else {
                    let stripped = strip_yaml_inline_comment(first_raw);
                    let mut text = stripped.to_string();
                    if stripped.len() == first_raw.len() {
                        while let Some(next) = lines.get(i) {
                            let trimmed = yaml_trim(next);
                            if trimmed.is_empty() || line_indentation(next) <= indent {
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
                                    i += 1;
                                    break;
                                }
                            }
                            i += 1;
                        }
                    }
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
                let (seq_raw, next_i) = collect_flow_sequence(raw_value_preserved, &lines, i);
                metadata.insert(key.clone(), parse_flow_sequence(&key, &seq_raw)?);
                i = next_i;
            } else {
                let (text, next_i) = if let Some((parsed, next_i, is_multiline)) =
                    parse_quoted_scalar(raw_value_preserved, &lines, i + 1, indent).filter(
                        |(_, after_i, _)| {
                            *after_i == i + 1
                                || !next_non_comment_index(&lines, *after_i)
                                    .is_some_and(|idx| line_indentation(lines[idx]) > indent)
                        },
                    ) {
                    let parsed = if key == "tools" && is_multiline {
                        normalize_tools_scalar(parsed)
                    } else {
                        parsed
                    };
                    (parsed, next_i)
                } else {
                    let unquoted = match value {
                        v if (v.starts_with('"') && v.ends_with('"') && v.len() >= 2)
                            || (v.starts_with('\'') && v.ends_with('\'') && v.len() >= 2) =>
                        {
                            &v[1..v.len() - 1]
                        }
                        _ => value,
                    };
                    (unquoted.to_string(), i + 1)
                };
                i = next_i;
                let mut text = text;
                // Wrapped plain scalars continue at a deeper indentation.
                // A colon in that continuation belongs to the value, not a
                // new metadata key. Quoted/flow values retain their grammar.
                if !value.is_empty()
                    && !had_inline_comment
                    && !value.starts_with(['"', '\'', '[', '{', '&', '!'])
                {
                    while let Some(next) = lines.get(i) {
                        let trimmed = yaml_trim(next);
                        if trimmed.is_empty() || line_indentation(next) <= line_indentation(raw) {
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

fn line_indentation(line: &str) -> usize {
    line.chars().take_while(|ch| ch.is_whitespace()).count()
}

#[derive(Default)]
struct FlowSequenceScanner {
    depth: usize,
    in_double: bool,
    in_single: bool,
    expect_value: bool,
    after_json_key: bool,
}

impl FlowSequenceScanner {
    fn scan_line(&mut self, line: &str) -> bool {
        let mut escaped = false;
        let mut prev_ws = true;
        let mut chars = line.chars().peekable();
        while let Some(ch) = chars.next() {
            if self.in_double {
                if escaped {
                    escaped = false;
                } else if ch == '\\' {
                    escaped = true;
                } else if ch == '"' {
                    self.in_double = false;
                    self.after_json_key = true;
                    prev_ws = false;
                }
            } else if self.in_single {
                if ch == '\'' {
                    if chars.peek() == Some(&'\'') {
                        chars.next();
                    } else {
                        self.in_single = false;
                        self.after_json_key = true;
                        prev_ws = false;
                    }
                }
            } else if ch == '#' && prev_ws {
                for next in chars.by_ref() {
                    if next == '\r' {
                        prev_ws = true;
                        break;
                    }
                }
            } else if matches!(ch, ' ' | '\t' | '\r') {
                prev_ws = true;
            } else if self.expect_value && ch == '"' {
                self.in_double = true;
                self.expect_value = false;
                self.after_json_key = false;
            } else if self.expect_value && ch == '\'' {
                self.in_single = true;
                self.expect_value = false;
                self.after_json_key = false;
            } else if self.expect_value && matches!(ch, '&' | '!') {
                if ch == '!' && chars.peek() == Some(&'<') {
                    chars.next();
                    while let Some(&next) = chars.peek() {
                        if matches!(next, ' ' | '\t' | '\r') {
                            break;
                        }
                        chars.next();
                        if next == '>' {
                            break;
                        }
                    }
                } else {
                    while let Some(&next) = chars.peek() {
                        if matches!(next, ' ' | '\t' | '\r' | ',' | '[' | ']' | '{' | '}') {
                            break;
                        }
                        chars.next();
                    }
                }
                self.after_json_key = false;
                prev_ws = false;
            } else if ch == '[' {
                self.depth += 1;
                self.expect_value = true;
                self.after_json_key = false;
                prev_ws = false;
            } else if ch == ']' {
                self.depth = self.depth.saturating_sub(1);
                self.expect_value = false;
                self.after_json_key = true;
                prev_ws = false;
                if self.depth == 0 {
                    return true;
                }
            } else if ch == '}' {
                self.expect_value = false;
                self.after_json_key = true;
                prev_ws = false;
            } else if matches!(ch, ',' | '{')
                || (ch == ':'
                    && (self.after_json_key
                        || chars.peek().is_none_or(|next| {
                            matches!(next, ' ' | '\t' | '\r' | ',' | ']' | '}')
                        })))
                || (ch == '?'
                    && self.expect_value
                    && chars
                        .peek()
                        .is_none_or(|next| matches!(next, ' ' | '\t' | '\r')))
            {
                self.expect_value = true;
                self.after_json_key = false;
                prev_ws = false;
            } else {
                self.expect_value = false;
                self.after_json_key = false;
                prev_ws = false;
            }
        }
        false
    }
}

fn collect_flow_sequence(first_line: &str, lines: &[&str], start_idx: usize) -> (String, usize) {
    let mut buf = String::from(first_line);
    let mut idx = start_idx + 1;
    let mut scanner = FlowSequenceScanner::default();
    if scanner.scan_line(first_line) {
        return (buf, idx);
    }
    while let Some(raw) = lines.get(idx) {
        buf.push('\n');
        buf.push_str(raw);
        idx += 1;
        if scanner.scan_line(raw) {
            return (buf, idx);
        }
    }
    (buf, idx)
}

fn is_boolean_frontmatter_key(key: &str) -> bool {
    matches!(
        key,
        "disable-model-invocation"
            | "user-invocable"
            | "allow_implicit_invocation"
            | "explicit_only"
    )
}

fn is_blank_tools_value(value: &str) -> bool {
    value
        .split([',', ' ', '\t', '\n', '\r'])
        .all(|tool| tool.trim().trim_matches(['[', ']', '"', '\'']).is_empty())
}

fn normalize_tools_scalar(value: String) -> String {
    if is_blank_tools_value(&value) {
        "[]".to_string()
    } else {
        value.replace(['\r', '\n'], " ")
    }
}

fn parse_flow_sequence(key: &str, value: &str) -> Result<String, String> {
    let documents = yaml_rust2::YamlLoader::load_from_str(value)
        .map_err(|err| format!("invalid frontmatter sequence `{key}`: {err}"))?;
    let items = documents
        .first()
        .and_then(yaml_rust2::Yaml::as_vec)
        .ok_or_else(|| format!("frontmatter `{key}` must be a flow sequence"))?;
    let values: Result<Vec<_>, _> = items
        .iter()
        .map(|item| {
            item.as_str()
                .ok_or_else(|| format!("frontmatter `{key}` sequence items must be strings"))
        })
        .collect();
    let joined = values?.join(", ");
    if key == "tools" && is_blank_tools_value(&joined) {
        return Ok("[]".to_string());
    }
    if is_boolean_frontmatter_key(key) {
        return Ok(String::new());
    }
    Ok(joined)
}

fn find_quoted_scalar_close(line: &str, quote: char) -> (bool, bool) {
    let mut chars = line.chars().peekable();
    let mut escaped = false;
    let mut saw_cr = false;
    while let Some(ch) = chars.next() {
        if ch == '\r' {
            saw_cr = true;
        }
        if quote == '"' {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                return (true, saw_cr);
            }
        } else if ch == '\'' {
            if chars.peek() == Some(&'\'') {
                chars.next();
            } else {
                return (true, saw_cr);
            }
        }
    }
    (false, saw_cr)
}

fn parse_quoted_scalar(
    first_line: &str,
    lines: &[&str],
    next_idx: usize,
    key_indent: usize,
) -> Option<(String, usize, bool)> {
    let quote = first_line.chars().next()?;
    if !matches!(quote, '"' | '\'') {
        return None;
    }
    let mut buf = String::from(first_line);
    let mut idx = next_idx;
    let (mut closed, mut has_line_break) =
        find_quoted_scalar_close(&first_line[quote.len_utf8()..], quote);
    while !closed {
        let raw = lines.get(idx)?;
        let trimmed = yaml_trim(raw);
        if !trimmed.is_empty() && line_indentation(raw) <= key_indent {
            return None;
        }
        has_line_break = true;
        buf.push('\n');
        buf.push_str(raw);
        idx += 1;
        let (now_closed, saw_cr) = find_quoted_scalar_close(raw, quote);
        closed = now_closed;
        has_line_break |= saw_cr;
    }
    match yaml_rust2::YamlLoader::load_from_str(&buf).as_deref() {
        Ok([yaml_rust2::Yaml::String(text)]) => Some((text.clone(), idx, has_line_break)),
        _ => None,
    }
}

fn yaml_trim(value: &str) -> &str {
    value.trim_matches([' ', '\t'])
}

fn yaml_trim_start(value: &str) -> &str {
    value.trim_start_matches([' ', '\t'])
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

fn is_next_line_scalar(line: &str) -> bool {
    if line.starts_with(['{', '[', '&', '!']) {
        return false;
    }
    if line.starts_with(['"', '\'']) {
        return matches!(
            yaml_rust2::YamlLoader::load_from_str(line).as_deref(),
            Ok([yaml_rust2::Yaml::String(_)])
        );
    }
    !strip_yaml_inline_comment(line)
        .split(':')
        .skip(1)
        .any(|rest| rest.is_empty() || rest.starts_with([' ', '\t']))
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

    #[test]
    fn nested_maps_stay_nested_whatever_their_first_child_looks_like() {
        for header in [
            "metadata:\n  \"author\": x\n  name: evil",
            "metadata:\n  {\n    \"openclaw\": {}\n  }\n  name: evil",
            "metadata:\n  x:y: 1\n  name: evil",
        ] {
            let (metadata, _) = parse_frontmatter(&format!("---\nname: real\n{header}\n---\nbody"))
                .unwrap()
                .unwrap();
            assert_eq!(metadata["name"], "real", "{header}");
        }

        let (wrapped, _) = parse_frontmatter(
            "---\nname: real\ndescription:\n  \"first line\n  second line\"\n---\nbody",
        )
        .unwrap()
        .unwrap();
        assert_eq!(wrapped["description"], "first line second line");
    }

    #[test]
    fn multiline_flow_sequences_and_quoted_scalars_parse_cleanly() {
        let (metadata, _) = parse_frontmatter(
            "---\nname: demo\ndescription: \"Use when:\n  reviewing pull requests\n\n  with \\\"strict\\\" checks\" # trailing\nargument-hint: 'line one\n  ''quoted'' two'\nallowed-tools: [\n  \"Read\", # read files\n  'Bash(ls *)',\n  \"Grep, [Glob]\"\n] # end\n---\nbody",
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            metadata["description"],
            "Use when: reviewing pull requests\nwith \"strict\" checks"
        );
        assert_eq!(metadata["argument-hint"], "line one 'quoted' two");
        assert_eq!(metadata["allowed-tools"], "Read, Bash(ls *), Grep, [Glob]");

        let (nested, _) = parse_frontmatter(
            "---\nname: real\nmetadata:\n  \"multi\n  key\": \"1\"\n  name: evil\n---\nbody",
        )
        .unwrap()
        .unwrap();
        assert_eq!(nested["name"], "real");

        let (unclosed, _) =
            parse_frontmatter("---\ndescription: \"unclosed\nname: real\n---\nbody")
                .unwrap()
                .unwrap();
        assert_eq!(unclosed["name"], "real");

        assert!(parse_frontmatter("---\nname: demo\nallowed-tools: [\n  Read\n---\nbody").is_err());

        let (escaped_space, _) = parse_frontmatter(
            "---\nname: demo\naliases-for: \"alpha\\ \n  beta\"\ndescription:\n  \"gamma\\ \n  delta\"\nlicense: \"one\\\n  two\"\nallowed-tools: [\n  C#, # comment with ] bracket\n  F#\n]\n---\nbody",
        )
        .unwrap()
        .unwrap();
        assert_eq!(escaped_space["aliases-for"], "alpha  beta");
        assert_eq!(escaped_space["description"], "gamma  delta");
        assert_eq!(escaped_space["license"], "onetwo");
        assert_eq!(escaped_space["allowed-tools"], "C#, F#");

        let (plain_quotes, _) = parse_frontmatter(
            "---\nallowed-tools: [Bash(echo it's-ready), Bash(echo \"ok\"), \"Grep, [Glob]\"]\nname: demo\ndescription: A valid skill\n---\nbody",
        )
        .unwrap()
        .unwrap();
        assert_eq!(plain_quotes["name"], "demo");
        assert_eq!(plain_quotes["description"], "A valid skill");
        assert_eq!(
            plain_quotes["allowed-tools"],
            "Bash(echo it's-ready), Bash(echo \"ok\"), Grep, [Glob]"
        );

        let (anchored_flow, _) = parse_frontmatter(
            "---\nallowed-tools: [&search \"Grep [Glob\", !!str 'Read [Write', !<tag:yaml.org,2002:str> \"Edit [View\", *search]\nname: demo\ndescription: A valid skill\n---\nbody",
        )
        .unwrap()
        .unwrap();
        assert_eq!(anchored_flow["name"], "demo");
        assert_eq!(anchored_flow["description"], "A valid skill");
        assert_eq!(
            anchored_flow["allowed-tools"],
            "Grep [Glob, Read [Write, Edit [View, Grep [Glob"
        );

        let (bool_seq, _) = parse_frontmatter(
            "---\nname: demo\ndescription: Routing\ndisable-model-invocation: [\n  \"false\"\n]\nuser-invocable: [\n  \"true\"\n]\n---\nbody",
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            parse_frontmatter_bool(&bool_seq["disable-model-invocation"]),
            None
        );
        assert_eq!(parse_frontmatter_bool(&bool_seq["user-invocable"]), None);
        assert!(
            validate_skill_frontmatter(Some(&bool_seq), None, SkillValidationMode::Strict).is_err()
        );

        let (comment_only_tools, _) = parse_frontmatter(
            "---\nname: agent\ndescription: Read-only\ntools: [\n  # No tools\n]\n---\nbody",
        )
        .unwrap()
        .unwrap();
        assert_eq!(comment_only_tools["tools"], "[]");
        let (blank_item_tools, _) = parse_frontmatter(
            "---\nname: agent\ndescription: Read-only\ntools: [\n  \"\"\n]\n---\nbody",
        )
        .unwrap()
        .unwrap();
        assert_eq!(blank_item_tools["tools"], "[]");
        let (inline_nested_malformed, _) = parse_frontmatter(
            "---\nname: demo\ndescription: \"Review\n  metadata: # \"\n    name: other\n---\nbody",
        )
        .unwrap()
        .unwrap();
        assert_eq!(inline_nested_malformed["name"], "demo");
        assert_eq!(inline_nested_malformed["metadata.name"], "other");
        let (single_empty_tools, _) =
            parse_frontmatter("---\nname: demo\ndescription: Routing\ntools: []\n---\nbody")
                .unwrap()
                .unwrap();
        assert_eq!(single_empty_tools["tools"], "[]");
        let (blank_inline_tools, _) = parse_frontmatter(
            "---\nname: agent\ndescription: Read-only\ntools: \"\n  \"\n---\nbody",
        )
        .unwrap()
        .unwrap();
        assert_eq!(blank_inline_tools["tools"], "[]");
        let (blank_next_tools, _) = parse_frontmatter(
            "---\nname: agent\ndescription: Read-only\ntools:\n  \"\n  \"\n---\nbody",
        )
        .unwrap()
        .unwrap();
        assert_eq!(blank_next_tools["tools"], "[]");
        let (multiline_read_tools, _) = parse_frontmatter(
            "---\nname: agent\ndescription: Read-only\ntools: \"Read\n\n  Grep\"\n---\nbody",
        )
        .unwrap()
        .unwrap();
        assert_eq!(multiline_read_tools["tools"], "Read Grep");
        let (single_next_empty_tools, _) = parse_frontmatter(
            "---\nname: agent\ndescription: Read-only\ntools:\n  \"\"\n---\nbody",
        )
        .unwrap()
        .unwrap();
        assert_eq!(single_next_empty_tools["tools"], "");
        let (quoted_then_opt_out, _) = parse_frontmatter(
            "---\nname: demo\ndescription:\n  \"Review\"\n  disable-model-invocation: true\n---\nbody",
        )
        .unwrap()
        .unwrap();
        assert_eq!(quoted_then_opt_out["description"], "Review");
        assert_eq!(quoted_then_opt_out["disable-model-invocation"], "true");
        assert!(
            parse_frontmatter(
                "---\nname: demo\ndescription: Review\nallowed-tools: [Read,# note ]\n  Grep]\n---\nbody",
            )
            .is_err()
        );
        let (cr_comment_seq, _) = parse_frontmatter(
            "---\nallowed-tools: [Read, # note\rGrep]\nname: demo\ndescription: Review\n---\nbody",
        )
        .unwrap()
        .unwrap();
        assert_eq!(cr_comment_seq["allowed-tools"], "Read, Grep");
        assert_eq!(cr_comment_seq["name"], "demo");
        let (cr_anchor_seq, _) = parse_frontmatter(
            "---\nallowed-tools: [&tool\r\"Read [Write\"]\nname: demo\ndescription: Review\n---\nbody",
        )
        .unwrap()
        .unwrap();
        assert_eq!(cr_anchor_seq["allowed-tools"], "Read [Write");
        assert_eq!(cr_anchor_seq["name"], "demo");
        let (cr_empty_tools, _) = parse_frontmatter(
            "---\nname: agent\ndescription: Read-only\ntools: [\r  # No tools\r]\n---\nbody",
        )
        .unwrap()
        .unwrap();
        assert_eq!(cr_empty_tools["tools"], "[]");
        let (cr_trailing_empty_list, _) = parse_frontmatter(
            "---\nname: agent\ndescription: General\ntools: []\r  # comment\n---\nbody",
        )
        .unwrap()
        .unwrap();
        assert_eq!(cr_trailing_empty_list["tools"], "[]");
        let (cr_trailing_empty_quote, _) = parse_frontmatter(
            "---\nname: agent\ndescription: General\ntools: \"\"\r  # comment\n---\nbody",
        )
        .unwrap()
        .unwrap();
        assert_eq!(cr_trailing_empty_quote["tools"], "");
        let (cr_next_line_blank, _) = parse_frontmatter(
            "---\nname: agent\ndescription: Read-only\ntools:\n  \"\r  \"\n---\nbody",
        )
        .unwrap()
        .unwrap();
        assert_eq!(cr_next_line_blank["tools"], "[]");

        let (nested_malformed, _) = parse_frontmatter(
            "---\nname: demo\ndescription: Routing\nmetadata:\n  \"first\n  second\"\n  name: other\n---\nbody",
        )
        .unwrap()
        .unwrap();
        assert_eq!(nested_malformed["name"], "demo");
        assert_eq!(nested_malformed["metadata.name"], "other");

        let (indented_tools, _) = parse_frontmatter(
            "---\nname: demo\ndescription: Search files\ntools:\n  [Read, Glob]\n---\nbody",
        )
        .unwrap()
        .unwrap();
        assert_eq!(indented_tools["name"], "demo");
        assert_eq!(indented_tools["description"], "Search files");
        assert_eq!(indented_tools["tools"], "Read, Glob");
        assert!(
            parse_frontmatter("---\nname: demo\ntools:\n  [*unknown, Glob]\n---\nbody").is_err()
        );
    }
}
