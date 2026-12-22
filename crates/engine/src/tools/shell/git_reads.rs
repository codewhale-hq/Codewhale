use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};

use codewhale_dependencies::Git;
use codewhale_execpolicy::command_safety::{
    FloorCommand, agent_readonly_verdict, exact_windows_text, floor_command,
    is_parallel_readonly_command, platform_command_words, trim_shell_blanks,
};
use codewhale_sandbox::shell_dispatcher::global_dispatcher;

use super::{GIT_HARDENING_ENV_MARKER, Result, anyhow, normalize_windows_command_paths};
use crate::tools::spec::ToolError;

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

pub(super) fn has_git_dir_ancestor(start: &Path) -> bool {
    start.ancestors().any(|dir| dir.join(".git").exists())
}

const MAX_DIRECTORIES: usize = 16;

fn unreadable() -> anyhow::Error {
    anyhow!("could not place the read-only Git settings; run this Git read on its own")
}

fn starts_with_git(text: &str) -> bool {
    command_first_program(text).as_deref() == Some("git")
}

fn is_git_read(text: &str) -> bool {
    starts_with_git(text)
        && (agent_readonly_verdict(text).is_ok() || floor_command(text) == Some(FloorCommand::Read))
}

fn is_git_probe(text: &str) -> bool {
    matches!(
        text.split_whitespace().collect::<Vec<_>>().as_slice(),
        ["git", "rev-parse", "--show-toplevel" | "HEAD"]
    )
}

fn runs_under_read_settings(text: &str) -> bool {
    text.is_empty()
        || text.starts_with('#')
        || is_git_probe(text)
        || agent_readonly_verdict(text).is_ok()
        || match floor_command(text) {
            Some(FloorCommand::Read | FloorCommand::ChangeDirectory(_)) => true,
            Some(FloorCommand::WorkspaceWrite(_)) => !starts_with_git(text),
            None => false,
        }
}

fn platform_words(text: &str) -> Option<Vec<String>> {
    if cfg!(windows) {
        shell_words::split(&exact_windows_text(text, true)?).ok()
    } else {
        shell_words::split(text).ok()
    }
}

/// The arguments of a lone Git read that runs without asking. The exact words
/// were judged a read too, so a relative Windows path keeps its backslashes.
pub(super) fn admitted_git_argv(command: &str) -> Result<(String, Vec<String>)> {
    if cfg!(windows)
        && is_parallel_readonly_command(command)
        && let Some(words) = platform_command_words(trim_shell_blanks(command))
    {
        return hardened_argv(words);
    }
    hardened_readonly_argv(command)
}

pub(super) fn hardened_readonly_argv(command: &str) -> Result<(String, Vec<String>)> {
    let argv = shell_words::split(&normalize_windows_command_paths(command))
        .map_err(|error| anyhow!("could not parse classifier-approved read command: {error}"))?;
    hardened_argv(argv)
}

fn hardened_argv(mut argv: Vec<String>) -> Result<(String, Vec<String>)> {
    if argv.is_empty() {
        return Err(anyhow!("classifier-approved read command was empty"));
    }

    // Even when repository/user configuration names a diff or signature
    // helper, these flags make Git keep the read inside its own process.
    if argv.first().is_some_and(|program| program == "git") {
        // `-C` targets were already workspace-checked by
        // `enforce_readonly_workspace_operands`.
        harden_git_argv(&mut argv)?;
    }

    let program = argv.remove(0);
    Ok((program, argv))
}

pub(super) fn shell_accepts_assignments() -> bool {
    global_dispatcher().kind().is_posix()
}

pub(super) fn shell_splits_as_judged(command: &str) -> bool {
    global_dispatcher().kind().splits_as_judged(command)
}

struct Piece<'a> {
    source: &'a str,
    join: &'a str,
    hardened: Option<String>,
}

pub(super) struct GitReadLine<'a> {
    pieces: Vec<Piece<'a>>,
    /// Settings are assigned to each read, so other commands keep the user's.
    per_read: bool,
    on_floor: bool,
}

/// `None` when the line holds no recognized Git read, or holds one this
/// cannot place and Auto-Review would not accept the line on its own. A line
/// Auto-Review can accept is an error instead, so it never runs unhardened.
pub(super) fn hardened_git_read_line(
    command: &str,
    assignments: bool,
) -> Result<Option<GitReadLine<'_>>> {
    let review = command
        .split([';', '\n'])
        .flat_map(|part| part.split("&&"))
        .flat_map(|part| part.split("||"))
        .map(str::trim)
        .filter(|segment| !segment.is_empty())
        .collect::<Vec<_>>();
    let as_judged = shell_splits_as_judged(command);
    let on_floor = as_judged
        && review
            .iter()
            .all(|segment| is_git_probe(segment) || floor_command(segment).is_some());
    let expected = review.iter().filter(|segment| is_git_read(segment)).count();
    let refuse = || {
        if on_floor && expected > 0 {
            Err(unreadable())
        } else {
            Ok(None)
        }
    };
    let Some(parts) = split_line(command) else {
        return refuse();
    };
    let reads = parts
        .iter()
        .filter(|(source, _)| is_git_read(trim_shell_blanks(source)))
        .count();
    if on_floor && reads != expected {
        return Err(unreadable());
    }
    let exact = |text: &str| {
        shell_splits_as_judged(text)
            && platform_words(text)
                .is_some_and(|words| !is_git_read(text) || read_was_judged_by(text, &words))
    };
    if cfg!(windows)
        && !parts
            .iter()
            .map(|(source, _)| trim_shell_blanks(source))
            .filter(|text| text.starts_with("cd") || is_git_read(text))
            .all(exact)
    {
        return refuse();
    }
    if reads == 0 {
        return Ok(None);
    }
    let per_read = !parts
        .iter()
        .all(|(source, _)| runs_under_read_settings(trim_shell_blanks(source)));
    if per_read && !assignments {
        return refuse();
    }
    let pieces = parts
        .into_iter()
        .map(|(source, join)| {
            let stage = trim_shell_blanks(source);
            Ok(Piece {
                source,
                join,
                hardened: is_git_read(stage)
                    .then(|| hardened_git_stage(stage))
                    .transpose()?,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(Some(GitReadLine {
        pieces,
        per_read,
        on_floor,
    }))
}

impl GitReadLine<'_> {
    /// The script to run in place of the line, with the settings its reads
    /// need added to `extra_env` or to the script itself. `None` leaves a
    /// line that was approved with its other commands as it was written.
    pub(super) async fn prepare(
        self,
        start: &Path,
        extra_env: &mut HashMap<String, String>,
    ) -> Result<Option<String>, ToolError> {
        let directories = self
            .directories(start)
            .map_err(|error| ToolError::permission_denied(error.to_string()))?;
        let env = match git_read_env(directories).await {
            Ok(env) => env,
            Err(_) if self.per_read && !self.on_floor => return Ok(None),
            Err(error) => return Err(error),
        };
        if self.per_read {
            return Ok(Some(self.render(&env)));
        }
        apply_git_read_env(extra_env, env);
        Ok(Some(self.render(&[])))
    }

    fn render(&self, env: &[(String, String)]) -> String {
        let assignments = env
            .iter()
            .map(|(key, value)| format!("{key}={} ", shell_words::quote(value)))
            .collect::<String>();
        let mut script = String::new();
        for piece in &self.pieces {
            if let Some(hardened) = &piece.hardened {
                let body = piece.source.trim_start();
                script.push_str(&piece.source[..piece.source.len() - body.len()]);
                script.push_str(&assignments);
                script.push_str(hardened);
                script.push_str(&body[body.trim_end().len()..]);
            } else {
                script.push_str(piece.source);
            }
            script.push_str(piece.join);
        }
        script
    }

    /// Every existing directory a read may run in, whether or not each
    /// earlier `cd` succeeds.
    fn directories(&self, start: &Path) -> Result<Vec<PathBuf>> {
        let mut known = vec![start.to_path_buf()];
        let mut found: Vec<PathBuf> = Vec::new();
        let mut placed = true;
        let mut contents_moved = false;
        for piece in &self.pieces {
            let words = platform_words(trim_shell_blanks(piece.source)).unwrap_or_default();
            let program = words.first().map(String::as_str);
            if piece.hardened.is_some() {
                if self.on_floor && !placed {
                    return Err(unreadable());
                }
                for base in &known {
                    let mut dir = base.clone();
                    for hop in words[1..git_subcommand_index(&words).min(words.len())]
                        .windows(2)
                        .filter(|pair| pair[0] == "-C")
                    {
                        dir.push(expanded_path(piece.source, &hop[1]).ok_or_else(|| {
                            anyhow!("could not tell which folder `git -C` names; use its full path")
                        })?);
                    }
                    if !found.contains(&dir) {
                        found.push(dir);
                    }
                }
            } else if program == Some("cd") {
                let target = cd_target(piece.source, &words);
                placed &= target.is_some() && !contents_moved;
                if let Some(target) = target {
                    for base in known.clone() {
                        let dir = base.join(&target);
                        for dir in [without_dots(&dir), dir] {
                            if !known.contains(&dir) {
                                known.push(dir);
                            }
                        }
                    }
                }
                if known.len() > MAX_DIRECTORIES {
                    known.truncate(MAX_DIRECTORIES);
                    placed = false;
                }
            } else if !matches!(program, Some("mkdir" | "touch")) {
                contents_moved |= matches!(
                    floor_command(piece.source),
                    Some(FloorCommand::WorkspaceWrite(_))
                );
            }
        }
        found.retain(|dir| dir.is_dir());
        Ok(found)
    }
}

fn expanded_path(source: &str, target: &str) -> Option<PathBuf> {
    if target.contains(['$', '*', '?', '[', '{', '`']) {
        return None;
    }
    match target.strip_prefix('~') {
        None => Some(PathBuf::from(target)),
        Some(_) if source.contains(['\'', '"', '\\']) => None,
        Some("") => dirs::home_dir(),
        Some(rest) => Some(dirs::home_dir()?.join(rest.strip_prefix('/')?)),
    }
}

fn cd_target(source: &str, words: &[String]) -> Option<PathBuf> {
    let target = match words {
        [_] => "~",
        [_, target] => target.as_str(),
        _ => return None,
    };
    if target.starts_with('-') {
        return None;
    }
    let path = expanded_path(source, target)?;
    (!path
        .components()
        .any(|part| part.as_os_str().eq_ignore_ascii_case(".git")))
    .then_some(path)
}

fn without_dots(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            part => out.push(part),
        }
    }
    out
}

/// Split a line at its unquoted command separators, keeping every byte, or
/// `None` when it holds a construct whose extent this does not track.
fn split_line(command: &str) -> Option<Vec<(&str, &str)>> {
    let bytes = command.as_bytes();
    let expansion_end = |at: usize| match bytes.get(at + 1) {
        Some(b'(' | b'\'') => None,
        Some(b'{') => {
            let length = bytes[at + 2..].iter().position(|byte| *byte == b'}')?;
            bytes[at + 2..at + 2 + length]
                .iter()
                .all(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
                .then_some(at + 3 + length)
        }
        _ => Some(at + 1),
    };
    let mut parts = Vec::new();
    let mut start = 0;
    let mut index = 0;
    let mut word_start = true;
    while let Some(&byte) = bytes.get(index) {
        let next = bytes.get(index + 1).copied();
        let previous = index.checked_sub(1).map(|at| bytes[at]);
        let width = match byte {
            b'\\' if !cfg!(windows) => {
                if matches!(next, None | Some(b'\n')) {
                    return None;
                }
                index += 2;
                word_start = false;
                continue;
            }
            b'\'' => {
                index += 2 + bytes[index + 1..].iter().position(|byte| *byte == b'\'')?;
                word_start = false;
                continue;
            }
            b'"' => {
                index += 1;
                loop {
                    match bytes.get(index)? {
                        b'"' => break,
                        b'`' => return None,
                        b'\\' if !cfg!(windows) => index += 2,
                        b'$' if bytes.get(index + 1) == Some(&b'\'') => index += 1,
                        b'$' => index = expansion_end(index)?,
                        _ => index += 1,
                    }
                }
                index += 1;
                word_start = false;
                continue;
            }
            b'$' => {
                index = expansion_end(index)?;
                word_start = false;
                continue;
            }
            b'`' | b'(' | b')' => return None,
            b'<' if next == Some(b'<') => return None,
            b'#' if word_start => {
                index += bytes[index..]
                    .iter()
                    .position(|byte| *byte == b'\n')
                    .unwrap_or(bytes.len() - index);
                continue;
            }
            b';' | b'\n' => 1,
            b'|' if previous == Some(b'>') => 0,
            b'|' if matches!(next, Some(b'|' | b'&')) => 2,
            b'|' => 1,
            b'&' if next == Some(b'&') => 2,
            b'&' if matches!(previous, Some(b'>' | b'<')) || next == Some(b'>') => 0,
            b'&' => 1,
            _ => 0,
        };
        if width == 0 {
            word_start = byte.is_ascii_whitespace();
            index += 1;
            continue;
        }
        parts.push((&command[start..index], &command[index..index + width]));
        index += width;
        start = index;
        word_start = true;
    }
    parts.push((&command[start..], ""));
    Some(parts)
}

fn read_was_judged_by(stage: &str, words: &[String]) -> bool {
    if cfg!(windows) && floor_command(stage) == Some(FloorCommand::Read) {
        return true;
    }
    let bare = |words: &[String]| {
        words
            .iter()
            .map(|word| word.replace('\\', ""))
            .collect::<Vec<_>>()
    };
    shell_words::split(&normalize_windows_command_paths(stage))
        .is_ok_and(|judged| bare(words) == bare(&judged))
}

fn hardened_git_stage(stage: &str) -> Result<String> {
    let words = platform_words(stage).ok_or_else(unreadable)?;
    if !read_was_judged_by(stage, &words) {
        return Err(unreadable());
    }
    let flags = git_read_flags(&words)?;
    let first = word_end(stage, &words[..flags.first_at]).ok_or_else(unreadable)?;
    let last = word_end(stage, &words[..flags.last_at]).ok_or_else(unreadable)?;
    let mut text = stage[..first].to_string();
    for flag in &flags.first {
        text.push(' ');
        text.push_str(flag);
    }
    text.push_str(&stage[first..last]);
    for flag in &flags.last {
        text.push(' ');
        text.push_str(flag);
    }
    text.push_str(&stage[last..]);
    Ok(text)
}

fn word_end(stage: &str, head: &[String]) -> Option<usize> {
    stage
        .char_indices()
        .map(|(index, _)| index)
        .chain([stage.len()])
        .find(|end| {
            stage[*end..].chars().next().is_none_or(char::is_whitespace)
                && platform_words(&stage[..*end]).is_some_and(|words| words == head)
        })
}

struct GitReadFlags {
    first_at: usize,
    first: Vec<&'static str>,
    last_at: usize,
    /// Repeated after the last of the read's own options that undoes `first`.
    last: Vec<&'static str>,
}

fn git_read_flags(words: &[String]) -> Result<GitReadFlags> {
    let subcommand_index = git_subcommand_index(words);
    let mut first_at = subcommand_index + 1;
    let subcommand = words
        .get(subcommand_index)
        .map(String::as_str)
        .ok_or_else(|| {
            anyhow!("classifier-approved Git read was missing its literal subcommand")
        })?;
    let log_flags = || {
        Git::REVIEW_DIFF_ARGS
            .into_iter()
            .chain(["--no-show-signature"])
            .collect::<Vec<_>>()
    };
    let first = match subcommand {
        "diff" => Git::REVIEW_DIFF_ARGS.to_vec(),
        "log" | "show" => log_flags(),
        "stash" if words.get(first_at).is_some_and(|word| word == "list") => {
            first_at += 1;
            log_flags()
        }
        "blame" => vec!["--no-textconv"],
        "status" => vec!["--ignore-submodules=dirty"],
        "ls-files" | "grep" | "branch" | "tag" | "remote" => Vec::new(),
        _ => {
            return Err(anyhow!(
                "classifier-approved Git read did not keep its subcommand in place"
            ));
        }
    };
    let options = words[first_at..]
        .iter()
        .take_while(|word| *word != "--")
        .collect::<Vec<_>>();
    let undone = options.iter().rposition(|word| undoes_read_flags(word));
    let last_at = undone.map_or(first_at, |at| first_at + at + 1);
    let last = if undone.is_some() {
        first.clone()
    } else {
        Vec::new()
    };
    Ok(GitReadFlags {
        first_at,
        first,
        last_at,
        last,
    })
}

fn undoes_read_flags(word: &str) -> bool {
    let (name, value) = match word.split_once('=') {
        Some((name, value)) => (name, Some(value)),
        None => (word, None),
    };
    let is = |option: &str| name.len() >= 4 && option.starts_with(name);
    (is("--ignore-submodules") && !matches!(value, None | Some("all" | "dirty")))
        || (is("--submodule") && !matches!(value, None | Some("short" | "log")))
        || is("--ext-diff")
        || is("--textconv")
        || is("--show-signature")
}

/// Insert the flags that keep a classifier-approved Git read inside Git's own
/// process into its argument list, `git` included.
fn harden_git_argv(argv: &mut Vec<String>) -> Result<()> {
    let flags = git_read_flags(argv)?;
    argv.splice(
        flags.last_at..flags.last_at,
        flags.last.into_iter().map(String::from),
    );
    argv.splice(
        flags.first_at..flags.first_at,
        flags.first.into_iter().map(String::from),
    );
    Ok(())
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

/// Settings that ignore user and system Git configuration and replace every
/// program the repositories at `git_dirs` name with a fixed inert one.
/// Repository config and attributes are attacker-controlled evidence inputs;
/// a nominal read must not turn them into programs.
pub(super) async fn git_read_env(
    git_dirs: Vec<PathBuf>,
) -> Result<Vec<(String, String)>, ToolError> {
    let overrides = tokio::task::spawn_blocking(move || {
        let mut overrides = std::collections::BTreeMap::new();
        for dir in git_dirs {
            overrides.extend(Git::review_shell_config_overrides(&dir)?);
        }
        anyhow::Ok(overrides)
    })
    .await
    .map_err(|e| ToolError::execution_failed(format!("git task panicked: {e}")))?
    .map_err(|e| {
        ToolError::permission_denied(format!(
            "Read-only shell could not inspect the repository's Git configuration: {e:#}"
        ))
    })?;
    let null_device = if cfg!(windows) { "NUL" } else { "/dev/null" };
    let mut env = [
        ("GIT_OPTIONAL_LOCKS", "0"),
        ("GIT_NO_LAZY_FETCH", "1"),
        ("GIT_NO_REPLACE_OBJECTS", "1"),
        ("GIT_PAGER", ""),
        ("PAGER", ""),
        ("GIT_CONFIG_NOSYSTEM", "1"),
        ("GIT_CONFIG_GLOBAL", null_device),
        ("GIT_CONFIG_PARAMETERS", ""),
        ("GIT_EXTERNAL_DIFF", Git::INERT_HELPER),
        ("GIT_ATTR_NOSYSTEM", "1"),
        ("GIT_SSH_COMMAND", Git::INERT_HELPER),
        ("GIT_EDITOR", Git::INERT_HELPER),
        ("GIT_ASKPASS", Git::INERT_HELPER),
    ]
    .map(|(key, value)| (key.to_string(), value.to_string()))
    .to_vec();
    let config = Git::REVIEW_BASE_CONFIG
        .into_iter()
        .chain(Git::READ_ONLY_CONFIG)
        .map(|(key, value)| (key.to_string(), value))
        .chain(overrides);
    let mut count = 0usize;
    for (key, value) in config {
        env.push((format!("GIT_CONFIG_KEY_{count}"), key));
        env.push((format!("GIT_CONFIG_VALUE_{count}"), value.to_string()));
        count += 1;
    }
    env.push(("GIT_CONFIG_COUNT".to_string(), count.to_string()));
    Ok(env)
}

pub(super) fn apply_git_read_env(
    extra_env: &mut HashMap<String, String>,
    env: Vec<(String, String)>,
) {
    extra_env.retain(|key, _| {
        let upper = key.to_ascii_uppercase();
        !upper.starts_with("GIT_CONFIG_KEY_") && !upper.starts_with("GIT_CONFIG_VALUE_")
    });
    extra_env.extend(env);
    extra_env.insert(GIT_HARDENING_ENV_MARKER.to_string(), "1".to_string());
}

#[cfg(test)]
mod tests {
    use super::*;

    const DIFF: &str = "--no-ext-diff --no-textconv --submodule=short --ignore-submodules=dirty";

    fn line(command: &str) -> Option<GitReadLine<'_>> {
        hardened_git_read_line(command, true).expect("hardened")
    }

    fn script(command: &str) -> Option<String> {
        line(command).map(|line| line.render(&[("X".to_string(), "a b".to_string())]))
    }

    fn plain(command: &str) -> Option<String> {
        line(command).map(|line| {
            assert!(!line.per_read, "{command}");
            line.render(&[])
        })
    }

    #[cfg(windows)]
    #[test]
    fn a_git_read_keeps_the_backslashes_of_a_relative_path() {
        let (_, args) = admitted_git_argv(r"git diff src\main.rs").expect("diff argv");
        assert_eq!(args.last().map(String::as_str), Some(r"src\main.rs"));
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
                format!("echo 'git diff'; git --no-pager log {DIFF} --no-show-signature -n 1"),
            ),
            ("git ls-files && pwd", "git ls-files && pwd".to_string()),
            (
                "git diff --ignore-submodules -- 'diff'",
                format!("git diff {DIFF} --ignore-submodules -- 'diff'"),
            ),
            (
                r"rg 'e:\s+x' src && git status",
                r"rg 'e:\s+x' src && git status --ignore-submodules=dirty".to_string(),
            ),
            (
                "git diff --ignore-submodules=none HEAD -- a",
                format!("git diff {DIFF} --ignore-submodules=none {DIFF} HEAD -- a"),
            ),
            (
                "git diff --submodule=diff",
                format!("git diff {DIFF} --submodule=diff {DIFF}"),
            ),
        ] {
            assert_eq!(plain(command), Some(expected), "{command}");
        }
        for command in [
            "ls && pwd",
            "git commit -m 'a; git status'",
            "echo git status",
            "git rev-parse HEAD",
            "cat <<EOF\ngit status\nEOF",
        ] {
            assert!(line(command).is_none(), "{command}");
        }
    }

    #[test]
    fn every_read_the_floor_accepts_is_hardened() {
        let with = |head: &str, flags: &str, rest: &str| format!("{head} {flags}{rest}");
        let log = format!("{DIFF} --no-show-signature");
        for (read, expected) in [
            (
                "git status -sb",
                with("git status", "--ignore-submodules=dirty", " -sb"),
            ),
            (
                "git status -uno",
                with("git status", "--ignore-submodules=dirty", " -uno"),
            ),
            (
                "git status --ignore-submodules=none",
                "git status --ignore-submodules=dirty --ignore-submodules=none \
                 --ignore-submodules=dirty"
                    .to_string(),
            ),
            ("git diff", with("git diff", DIFF, "")),
            ("git diff --minimal", with("git diff", DIFF, " --minimal")),
            ("git diff -M90% HEAD", with("git diff", DIFF, " -M90% HEAD")),
            (
                "git log --oneline -5",
                with("git log", &log, " --oneline -5"),
            ),
            ("git log -p --cc", with("git log", &log, " -p --cc")),
            ("git show HEAD", with("git show", &log, " HEAD")),
            ("git stash list", with("git stash list", &log, "")),
            ("git stash list -p", with("git stash list", &log, " -p")),
            ("git branch", "git branch".to_string()),
            ("git branch -vv", "git branch -vv".to_string()),
            ("git tag -l", "git tag -l".to_string()),
            ("git remote -v", "git remote -v".to_string()),
        ] {
            assert_eq!(floor_command(read), Some(FloorCommand::Read), "{read}");
            assert_eq!(plain(read), Some(expected.clone()), "{read}");
            for (before, after) in [
                ("cd sub; ", ""),
                ("", " && touch z"),
                ("", " && git branch"),
                ("echo \"$HOME\"\n", " || pwd"),
                ("git rev-parse HEAD && ", ""),
            ] {
                assert_eq!(
                    plain(&format!("{before}{read}{after}")),
                    Some(format!("{before}{expected}{after}")),
                    "{before}{read}{after}"
                );
            }
            for (before, after) in [("git switch topic; ", ""), ("", " && git merge topic")] {
                let command = format!("{before}{read}{after}");
                assert_eq!(
                    script(&command),
                    Some(format!("{before}X='a b' {expected}{after}")),
                    "{command}"
                );
                assert!(hardened_git_read_line(&command, false).is_err());
            }
        }
    }

    #[test]
    fn other_commands_keep_the_users_git_settings() {
        for command in ["git commit -m x && git status", "make; git status"] {
            let (before, _) = command.split_once("git status").expect("read");
            assert_eq!(
                script(command),
                Some(format!(
                    "{before}X='a b' git status --ignore-submodules=dirty"
                )),
                "{command}"
            );
            assert!(
                hardened_git_read_line(command, false)
                    .expect("approved as written")
                    .is_none()
            );
        }
    }

    #[test]
    fn reads_whose_directory_is_unknown_are_refused() {
        let root = tempfile::tempdir().expect("root");
        std::fs::create_dir(root.path().join("sub")).expect("sub");
        let directories = |command: &str| line(command).expect("read").directories(root.path());
        assert_eq!(
            directories("cd sub; git diff").expect("known"),
            [root.path().to_path_buf(), root.path().join("sub")]
        );
        assert_eq!(
            directories("cd missing; git diff").expect("known"),
            [root.path().to_path_buf()]
        );
        assert_eq!(
            directories("git -C sub diff | cat").expect("known"),
            [root.path().join("sub")]
        );
        if cfg!(windows) {
            assert_eq!(floor_command("cd $X"), None);
        } else {
            assert!(directories("cd $X; git diff").is_err());
        }
        for command in [
            "cd .git; git diff",
            "cp -r a sub; cd sub; git diff",
            "git switch topic; cd sub; git diff",
            "git -C ~other diff | cat",
            "git -C su* diff",
        ] {
            assert!(directories(command).is_err(), "{command}");
        }
        assert_eq!(
            directories("git -C ~ diff | cat").expect("known"),
            [dirs::home_dir().expect("home")]
        );
        assert!(directories("cp a b && git diff").is_ok());
        assert!(!matches!(
            hardened_git_read_line(r#"git diff e:\"x --output=a e:\""#, true),
            Ok(Some(_))
        ));
        assert!(directories("make; cd $X; git diff").is_ok());
    }
}
