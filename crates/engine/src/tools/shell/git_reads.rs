use codewhale_execpolicy::command_safety::{agent_readonly_verdict, split_leading_cd};

use super::{Result, anyhow, hardened_readonly_argv, normalize_windows_command_paths};

pub(super) fn command_first_program(command: &str) -> Option<String> {
    shell_words::split(&normalize_windows_command_paths(command))
        .ok()
        .and_then(|argv| argv.into_iter().next())
}

pub(super) fn command_is_admitted_readonly_git(command: &str) -> bool {
    agent_readonly_verdict(command).is_ok_and(|segments| {
        segments.iter().any(|segment| {
            command_first_program(&segment.command).is_some_and(|program| program == "git")
        })
    })
}

pub(super) fn has_git_dir_ancestor(start: &std::path::Path) -> bool {
    start.ancestors().any(|dir| dir.join(".git").exists())
}

pub(super) fn hardened_git_read_script(command: &str) -> Result<Option<String>> {
    let mut reads = command.trim().to_string();
    for _ in 0..4 {
        let Some((_, rest)) = split_leading_cd(&reads) else {
            break;
        };
        reads = rest;
    }
    let Some(prefix) = command.trim().strip_suffix(reads.as_str()) else {
        return Ok(None);
    };
    let Ok(segments) = agent_readonly_verdict(&reads) else {
        return Ok(None);
    };
    let is_git = |text: &str| command_first_program(text).as_deref() == Some("git");
    if !segments.iter().any(|segment| is_git(&segment.command)) {
        return Ok(None);
    }
    let mut script = prefix.to_string();
    for (index, segment) in segments.iter().enumerate() {
        if index > 0 {
            script.push(' ');
        }
        if is_git(&segment.command) {
            script.push_str(&hardened_git_stage(&segment.command)?);
        } else {
            script.push_str(segment.command.trim());
        }
        for redirect in &segment.redirects {
            script.push(' ');
            script.push_str(redirect);
        }
        if let Some(join) = segment.join {
            script.push(' ');
            script.push_str(join.as_str());
        }
    }
    Ok(Some(script))
}

fn hardened_git_stage(stage: &str) -> Result<String> {
    let unreadable =
        || anyhow!("could not place the read-only Git flags; run this read on its own");
    let stage = stage.trim();
    let words = shell_words::split(&normalize_windows_command_paths(stage))?;
    let (_, hardened) = hardened_readonly_argv(stage)?;
    let added = (hardened.len() + 1)
        .checked_sub(words.len())
        .ok_or_else(unreadable)?;
    let at = git_subcommand_index(&words);
    let end = stage
        .char_indices()
        .map(|(index, _)| index)
        .chain([stage.len()])
        .find(|end| {
            stage[*end..].chars().next().is_none_or(char::is_whitespace)
                && shell_words::split(&normalize_windows_command_paths(&stage[..*end]))
                    .is_ok_and(|head| head == words[..=at])
        })
        .ok_or_else(unreadable)?;
    let mut text = stage[..end].to_string();
    for flag in &hardened[at..at + added] {
        text.push(' ');
        text.push_str(flag);
    }
    text.push_str(&stage[end..]);
    Ok(text)
}

fn git_subcommand_index(words: &[String]) -> usize {
    let mut index = 1;
    while let Some(flag) = words.get(index) {
        match flag.as_str() {
            "--no-pager" => index += 1,
            "-C" => index += 2,
            _ => break,
        }
    }
    index
}

#[cfg(test)]
mod tests {
    use super::hardened_git_read_script;

    const DIFF: &str = "--no-ext-diff --no-textconv --submodule=short --ignore-submodules=dirty";

    fn script(command: &str) -> Option<String> {
        hardened_git_read_script(command).expect("hardened")
    }

    #[test]
    fn flags_are_added_to_git_stages_and_nothing_else_changes() {
        for (command, expected) in [
            (
                "cd src && git status && rg -n foo lib/*.rs",
                "cd src && git status --ignore-submodules=dirty && rg -n foo lib/*.rs".to_string(),
            ),
            (
                "git -C 'my dir' diff -- a.txt 2>/dev/null | head -n 5",
                format!("git -C 'my dir' diff {DIFF} -- a.txt 2>/dev/null | head -n 5"),
            ),
            (
                "echo 'git diff'; git --no-pager log -n 1",
                format!("echo 'git diff' ; git --no-pager log {DIFF} --no-show-signature -n 1"),
            ),
            ("git ls-files && pwd", "git ls-files && pwd".to_string()),
            (
                "git diff --ignore-submodules -- 'diff'",
                format!("git diff {DIFF} --ignore-submodules -- 'diff'"),
            ),
        ] {
            assert_eq!(script(command), Some(expected), "{command}");
        }
        for command in [
            "ls && pwd",
            "git commit -m x && git status",
            "git status && make",
            "echo git status",
        ] {
            assert_eq!(script(command), None, "{command}");
        }
    }
}
