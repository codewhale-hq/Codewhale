use std::collections::HashSet;
use std::path::Path;

use super::{Skill, SkillRegistry, SkillSource};

#[derive(Debug, PartialEq, Eq)]
pub struct Mention<'a> {
    pub name: &'a str,
    pub path: Option<&'a str>,
}

fn name_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '-' | '_' | ':' | '.')
}

pub fn parse(text: &str) -> Vec<Mention<'_>> {
    let mut mentions = Vec::new();
    let mut rest = text;
    while mentions.len() < 32
        && let Some(offset) = rest.find(['[', '$'])
    {
        let marker = &rest[offset..];
        if let Some(label) = marker.strip_prefix('[') {
            let name = label.strip_prefix('$').unwrap_or(label);
            let end = name.find(|c| !name_char(c)).unwrap_or(name.len());
            if end > 0
                && let Some(target) = name[end..].strip_prefix("](")
            {
                if let Some(close) = target.find([')', '\n', '[', ']'])
                    && target.as_bytes()[close] == b')'
                {
                    let path = &target[..close];
                    let path = path
                        .strip_prefix('<')
                        .and_then(|p| p.strip_suffix('>'))
                        .unwrap_or(path);
                    if Path::new(path)
                        .file_name()
                        .is_some_and(|file| file == "SKILL.md")
                    {
                        mentions.push(Mention {
                            name: &name[..end],
                            path: Some(path),
                        });
                    }
                    rest = &target[close + 1..];
                    continue;
                }
                rest = target;
                continue;
            }
            rest = label;
            continue;
        }
        let tail = &marker[1..];
        let end = tail.find(|c| !name_char(c)).unwrap_or(tail.len());
        let name = tail[..end].trim_end_matches('.');
        if !name.is_empty()
            && name.chars().any(|c| c.is_lowercase() || !c.is_ascii())
            && !rest[..offset].ends_with(|c: char| c == '\\' || c.is_alphanumeric())
        {
            mentions.push(Mention { name, path: None });
        }
        rest = &tail[end..];
    }
    mentions
}

#[derive(Default)]
pub struct Selection<'a> {
    pub skills: Vec<&'a Skill>,
    pub ambiguous: Vec<String>,
}

pub fn select<'a>(
    registry: &'a SkillRegistry,
    workspace: &Path,
    mentions: &[Mention<'_>],
) -> Selection<'a> {
    let mut selected = Selection::default();
    let mut seen = HashSet::new();
    let mut ambiguous = HashSet::new();
    for mention in mentions {
        let name_matches = |skill: &&Skill| {
            skill.name.eq_ignore_ascii_case(mention.name)
                || skill
                    .aliases
                    .iter()
                    .any(|alias| alias.eq_ignore_ascii_case(mention.name))
        };
        let mut matches: Vec<_> = registry
            .skills
            .iter()
            .chain(&registry.shadowed)
            .filter(|skill| skill.invocation.user_invocable())
            .filter(name_matches)
            .collect();
        if let Some(path) = mention.path {
            let path = workspace.join(path);
            matches
                .retain(|skill| matches!(skill.source, SkillSource::Native) && skill.path == path);
        } else if matches
            .iter()
            .any(|skill| skill.name.eq_ignore_ascii_case(mention.name))
        {
            matches.retain(|skill| skill.name.eq_ignore_ascii_case(mention.name));
        }
        match matches.as_slice() {
            [skill] if seen.insert((skill.name.as_str(), skill.path.as_path())) => {
                selected.skills.push(skill)
            }
            [_, _, ..] if ambiguous.insert(mention.name) => {
                selected.ambiguous.push(mention.name.to_owned())
            }
            _ => {}
        }
    }
    selected.ambiguous.retain(|name| {
        !selected.skills.iter().any(|skill| {
            skill.name.eq_ignore_ascii_case(name)
                || skill
                    .aliases
                    .iter()
                    .any(|alias| alias.eq_ignore_ascii_case(name))
        })
    });
    selected
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_select_exact_discovered_paths_when_names_collide() {
        let tmp = tempfile::tempdir().unwrap();
        let first = tmp.path().join("project");
        let second = tmp.path().join("personal");
        for root in [&first, &second] {
            let path = root.join("proof");
            std::fs::create_dir_all(&path).unwrap();
            std::fs::write(
                path.join("SKILL.md"),
                "---\nname: proof\ndescription: Write a proof\n---\nExample body",
            )
            .unwrap();
            let policy = path.join("agents/openai.yaml");
            std::fs::create_dir_all(policy.parent().unwrap()).unwrap();
            std::fs::write(policy, "policy:\n  allow_implicit_invocation: false\n").unwrap();
        }
        let registry = crate::discover_from_directories_with_plugins([first, second], None);
        let prompt = "$proof then [proof](personal/proof/SKILL.md) and [proof](../proof/SKILL.md)";
        let selection = select(&registry, tmp.path(), &parse(prompt));
        assert_eq!(
            select(&registry, tmp.path(), &parse("$proof")).ambiguous,
            ["proof"]
        );
        assert!(selection.ambiguous.is_empty());
        assert_eq!(selection.skills.len(), 1);
        let skill = selection.skills[0];
        assert_eq!(skill.path, tmp.path().join("personal/proof/SKILL.md"));
        assert!(skill.invocation.user_invocable());
        assert!(!skill.invocation.model_invocable());
    }

    #[test]
    fn ignores_escaped_sigils_and_environment_variables() {
        let result =
            parse(r"Run $review. Leave \$review and $PATH alone. [Git](https://example.test)");
        assert_eq!(
            result,
            [Mention {
                name: "review",
                path: None
            }]
        );
    }
}
