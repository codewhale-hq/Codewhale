use std::path::Path;

use crate::manifest::{credential_argument_key, validate_environment_name};

use super::connectors::looks_like_secret;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Folder {
    Plugin,
    Data,
    Project,
}

impl Folder {
    const ALL: [Self; 3] = [Self::Plugin, Self::Data, Self::Project];

    pub(super) fn named(name: &str) -> Option<Self> {
        match name {
            "PLUGIN_ROOT" | "CLAUDE_PLUGIN_ROOT" | "COPILOT_PLUGIN_ROOT" => Some(Self::Plugin),
            "PLUGIN_DATA" | "CLAUDE_PLUGIN_DATA" | "COPILOT_PLUGIN_DATA" => Some(Self::Data),
            "CLAUDE_PROJECT_DIR" | "COPILOT_PROJECT_DIR" => Some(Self::Project),
            _ => None,
        }
    }

    #[must_use]
    pub fn token(self) -> &'static str {
        match self {
            Self::Plugin => "${PLUGIN_ROOT}",
            Self::Data => "${PLUGIN_DATA}",
            Self::Project => "${CLAUDE_PROJECT_DIR}",
        }
    }
}

fn split_at_folder(text: &str) -> Option<(&str, Folder, &str)> {
    text.match_indices("${").find_map(|(start, _)| {
        let after = &text[start + 2..];
        let end = after.find('}')?;
        let name = after[..end].split(":-").next()?;
        Some((&text[..start], Folder::named(name)?, &after[end + 1..]))
    })
}

#[must_use]
pub fn fill_folders(text: &str, path: impl Fn(Folder) -> String) -> String {
    let mut filled = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, folder, after)) = split_at_folder(rest) {
        filled.push_str(before);
        filled.push_str(&path(folder));
        rest = after;
    }
    filled.push_str(rest);
    filled
}

#[must_use]
pub fn fill_staged_text(text: &str, staged_root: &Path, skill_folder: Option<&Path>) -> String {
    let shown = |path: &Path| {
        let path = path.to_string_lossy();
        match path.strip_prefix(r"\\?\") {
            Some(plain) if plain.get(1..2) == Some(":") => plain.to_string(),
            _ => path.into_owned(),
        }
    };
    let text = match skill_folder {
        Some(folder) => text.replace("${CLAUDE_SKILL_DIR}", &shown(folder)),
        None => text.to_string(),
    };
    fill_folders(&text, |folder| match folder {
        Folder::Plugin => shown(staged_root),
        other => other.token().to_string(),
    })
}

#[must_use]
pub fn mentions_folder(text: &str, folder: Folder) -> bool {
    let mut rest = text;
    while let Some((_, named, after)) = split_at_folder(rest) {
        if named == folder {
            return true;
        }
        rest = after;
    }
    false
}

#[must_use]
pub fn folder_path(text: &str) -> Option<(Folder, &str)> {
    Folder::ALL.into_iter().find_map(|folder| {
        let rest = text.strip_prefix(folder.token())?;
        if rest.is_empty() {
            return Some((folder, rest));
        }
        rest.strip_prefix(['/', '\\']).map(|rest| (folder, rest))
    })
}

pub(crate) fn leaves_plugin_folders(text: &str) -> bool {
    (mentions_folder(text, Folder::Plugin) || mentions_folder(text, Folder::Data))
        && text
            .split(|ch: char| "/\\:;,=\"' ".contains(ch))
            .any(|part| part == "..")
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Piece<'a> {
    Text(&'a str),
    Folder(Folder),
    Variable {
        name: &'a str,
        fallback: Option<&'a str>,
    },
}

pub(super) fn pieces(value: &str) -> Result<Vec<Piece<'_>>, String> {
    let mut pieces = Vec::new();
    let mut rest = value;
    while let Some(start) = rest.find("${") {
        if start > 0 {
            pieces.push(Piece::Text(&rest[..start]));
        }
        let after = &rest[start + 2..];
        let end = after
            .find('}')
            .ok_or_else(|| "it has a `${` without a closing `}`".to_string())?;
        let (name, fallback) = match after[..end].split_once(":-") {
            Some((name, fallback)) => (name, Some(fallback)),
            None => (&after[..end], None),
        };
        pieces.push(match Folder::named(name) {
            Some(folder) => Piece::Folder(folder),
            None => Piece::Variable { name, fallback },
        });
        rest = &after[end + 1..];
    }
    if !rest.is_empty() {
        pieces.push(Piece::Text(rest));
    }
    Ok(pieces)
}

#[must_use]
pub fn environment_names(value: &str) -> Vec<String> {
    pieces(value)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|piece| match piece {
            Piece::Variable { name, .. } => Some(name.to_string()),
            Piece::Text(_) | Piece::Folder(_) => None,
        })
        .collect()
}

pub(super) fn exact_variable(value: &str) -> Result<Option<String>, String> {
    let pieces = pieces(value)?;
    let [
        Piece::Variable {
            name,
            fallback: None | Some(""),
        },
    ] = pieces.as_slice()
    else {
        return Ok(None);
    };
    Ok(Some((*name).to_string()))
}

fn check_folders(subject: &str, value: String) -> Result<String, String> {
    if leaves_plugin_folders(&value) {
        return Err(format!("{subject} points outside the plugin"));
    }
    Ok(value)
}

pub(super) fn settle_text(
    subject: &str,
    value: &str,
    notices: &mut Vec<String>,
) -> Result<String, String> {
    let mut settled = String::new();
    for piece in pieces(value)? {
        match piece {
            Piece::Text(text) => settled.push_str(text),
            Piece::Folder(folder) => settled.push_str(folder.token()),
            Piece::Variable { name, fallback } => {
                let Some(fallback) = fallback else {
                    return Err(format!(
                        "{subject} needs the environment variable `{name}`, and Codewhale fills in environment variables only in `env` and `headers`"
                    ));
                };
                notices.push(format!(
                    "{subject} uses the plugin's built-in value. Codewhale does not read `{name}` there"
                ));
                settled.push_str(fallback);
            }
        }
    }
    check_folders(subject, settled)
}

pub(super) fn settle_environment_value(subject: &str, value: &str) -> Result<String, String> {
    pieces(value)?;
    check_folders(
        subject,
        fill_folders(value, |folder| folder.token().to_string()),
    )
}

pub(crate) fn check_environment_value(destination: &str, value: &str) -> Result<(), String> {
    let mut fixed_text = false;
    let mut follows_folder = false;
    for piece in pieces(value)? {
        let is_path = std::mem::take(&mut follows_folder);
        match piece {
            Piece::Text(text) => {
                fixed_text |= !(is_path && text.starts_with(['/', '\\']));
                if looks_like_secret(text) {
                    return Err(fixed_credential(destination));
                }
            }
            Piece::Folder(_) => follows_folder = true,
            Piece::Variable { name, fallback } => {
                validate_environment_name("the variable it reads", name)?;
                if let Some(fallback) = fallback.filter(|fallback| !fallback.is_empty()) {
                    fixed_text = true;
                    if looks_like_secret(fallback) {
                        return Err(fixed_credential(destination));
                    }
                }
            }
        }
    }
    if fixed_text && credential_argument_key(destination) {
        return Err(fixed_credential(destination));
    }
    Ok(())
}

pub(super) fn fixed_credential(place: &str) -> String {
    format!(
        "sets `{place}` to a fixed value that looks like a credential. A plugin must read credentials from the environment"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_spelling_of_a_folder_is_filled_once_and_the_rest_stays() {
        let path = |folder| match folder {
            Folder::Plugin => "/stage".to_string(),
            Folder::Data => "/data/${PLUGIN_ROOT}".to_string(),
            Folder::Project => "/project".to_string(),
        };
        for (text, filled) in [
            ("${CLAUDE_PLUGIN_ROOT}/server.js", "/stage/server.js"),
            ("${COPILOT_PLUGIN_ROOT}/server.js", "/stage/server.js"),
            ("--db=${PLUGIN_DATA}", "--db=/data/${PLUGIN_ROOT}"),
            ("${PLUGIN_ROOT}:${CLAUDE_PROJECT_DIR:-.}", "/stage:/project"),
            ("${TOKEN}", "${TOKEN}"),
            ("${PLUGIN_ROOTS} ${", "${PLUGIN_ROOTS} ${"),
            ("$PLUGIN_ROOT", "$PLUGIN_ROOT"),
        ] {
            assert_eq!(fill_folders(text, path), filled, "{text}");
        }
    }

    #[test]
    fn staged_text_names_the_reviewed_copy_and_nothing_else() {
        let root = Path::new("/stage");
        for (text, skill, filled) in [
            (
                "sh \"${CLAUDE_PLUGIN_ROOT}/a.sh\" ${CLAUDE_SKILL_DIR}/b $HOME ${TOKEN}",
                Some(Path::new("/stage/skills/x")),
                "sh \"/stage/a.sh\" /stage/skills/x/b $HOME ${TOKEN}",
            ),
            (
                "${CLAUDE_SKILL_DIR} ${PLUGIN_DATA}",
                None,
                "${CLAUDE_SKILL_DIR} ${PLUGIN_DATA}",
            ),
        ] {
            assert_eq!(fill_staged_text(text, root, skill), filled);
        }
        assert_eq!(
            fill_staged_text("${PLUGIN_ROOT}", Path::new(r"\\?\C:\stage"), None),
            r"C:\stage"
        );
    }

    #[test]
    fn a_path_out_of_a_plugin_folder_is_seen_wherever_it_is_written() {
        for (text, leaves) in [
            ("${PLUGIN_ROOT}/a/../../b", true),
            ("--config=${CLAUDE_PLUGIN_DATA}/..", true),
            ("${PLUGIN_ROOT}/a:${PLUGIN_ROOT}/../b", true),
            ("${PLUGIN_ROOT}/a..b/c", false),
            ("${CLAUDE_PROJECT_DIR}/../b", false),
            ("../b", false),
        ] {
            assert_eq!(leaves_plugin_folders(text), leaves, "{text}");
        }
    }
}
