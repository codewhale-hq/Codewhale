use super::{normalize_windows_command_paths, readonly_tokens_admitted, trim_shell_blanks};

/// Rewrite one command so POSIX word splitting yields the exact words
/// PowerShell passes on Windows, or `None` when PowerShell or the program it
/// starts may split the text differently. `redirects` admits redirections.
#[must_use]
pub fn exact_windows_text(command: &str, redirects: bool) -> Option<String> {
    if command.chars().any(changes_words)
        || command
            .split([' ', '\t'])
            .any(|word| word == "--%" || word.starts_with('@'))
    {
        return None;
    }
    let mut text = String::with_capacity(command.len());
    let mut rest = command;
    let mut previous = ' ';
    let mut word = String::new();
    while let Some(ch) = rest.chars().next() {
        rest = &rest[ch.len_utf8()..];
        match ch {
            '"' | '\'' => {
                let option_value = previous == ':'
                    && word.starts_with("--")
                    && word
                        .chars()
                        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '=' | ':'));
                if !matches!(previous, ' ' | '\t' | '=') && !option_value {
                    return None;
                }
                let (content, after) = rest.split_once(ch)?;
                if content.is_empty()
                    || content.ends_with('\\')
                    || (ch == '\'' && content.contains('"'))
                    || (ch == '"' && content.contains('`'))
                    || after.starts_with(|next| !matches!(next, ' ' | '\t'))
                {
                    return None;
                }
                text.push(ch);
                if ch == '"' {
                    text.push_str(&content.replace('\\', r"\\"));
                } else {
                    text.push_str(content);
                }
                text.push(ch);
                rest = after;
            }
            '(' | ')' | '{' | '}' | '`' | ';' | '|' => return None,
            '<' | '>' | '&' if !redirects => return None,
            ',' if matches!(previous, ' ' | '\t')
                || rest.is_empty()
                || rest.starts_with([' ', '\t']) =>
            {
                return None;
            }
            '.' | ',' if word.starts_with('-') && !word.starts_with("--") && word.len() > 1 => {
                return None;
            }
            '\\' => text.push_str(r"\\"),
            _ => text.push(ch),
        }
        if matches!(ch, ' ' | '\t') {
            word.clear();
        } else {
            word.push(ch);
        }
        previous = ch;
    }
    Some(text)
}

fn changes_words(ch: char) -> bool {
    (ch.is_control() && ch != '\t')
        || (!ch.is_ascii() && ch.is_whitespace())
        || matches!(
            ch,
            '\u{2010}'..='\u{2015}'
                | '\u{2018}'..='\u{201F}'
                | '\u{2212}'
                | '\u{FF02}'
                | '\u{FF07}'
                | '\u{FF0D}'
                | '\u{FF3C}'
        )
}

/// The words the platform's own shell passes for one command.
#[must_use]
pub fn platform_command_words(command: &str) -> Option<Vec<String>> {
    if cfg!(windows) {
        shlex::split(&exact_windows_text(command, false)?)
    } else {
        shlex::split(command)
    }
}

/// Whether the named shell splits the text into the words command safety
/// judged: PowerShell's on Windows, a POSIX shell's elsewhere.
#[must_use]
pub fn shell_splits_as_judged(shell: &str, command: &str, windows: bool) -> bool {
    let name = shell.rsplit(['/', '\\']).next().unwrap_or_default();
    let name = name.to_ascii_lowercase();
    let plain = |also: &[char]| {
        command.chars().all(|ch| {
            ch.is_ascii_alphanumeric()
                || matches!(ch, ' ' | '-' | '_' | '.' | '/' | ':' | '=' | '+' | ',')
                || also.contains(&ch)
        })
    };
    if name.contains("pwsh") || name.contains("powershell") {
        return windows || plain(&[]);
    }
    let family = name
        .split(|ch: char| !ch.is_ascii_alphabetic())
        .next()
        .unwrap_or_default();
    match family {
        "sh" | "bash" | "zsh" | "dash" | "ksh" | "ash" | "mksh" => {
            !windows || !command.contains('\\')
        }
        "fish" => !command.contains(['\\', '^', '{']),
        "cmd" => !command.contains(['=', ',']) && plain(&['\\', '"']),
        _ => plain(&[]),
    }
}

/// Whether an exact Windows word may name another computer, which opening it
/// would contact and offer the user's sign-in to. Two separators together are
/// local only inside a path, after a drive or in a web address.
pub(super) fn names_a_network_path(word: &str) -> bool {
    let word = word.replace('\\', "/");
    let attached = word.starts_with('-') && !word.starts_with("--");
    if word.contains("/??/") {
        return true;
    }
    word.match_indices("//").any(|(at, _)| {
        let (before, rest) = (&word[..at], &word[at + 2..]);
        let drive = |text: &str| {
            text.starts_with(|ch: char| ch.is_ascii_alphabetic()) && text[1..].starts_with(':')
        };
        let local = rest.trim_start_matches('/').is_empty()
            || rest.starts_with(char::is_whitespace)
            || (rest.strip_prefix("?/").is_some_and(drive) && !rest.contains(".."))
            || (before.len() == 2 && drive(before))
            || (!attached
                && (before.ends_with("http:")
                    || before.ends_with("https:")
                    || before.ends_with(|ch: char| {
                        ch.is_alphanumeric() || matches!(ch, '_' | '.' | '-' | '/')
                    })));
        !local
    })
}

/// Whether Windows text has exact words and none of them names another
/// computer.
#[must_use]
pub fn windows_words_stay_local(command: &str, redirects: bool) -> bool {
    exact_windows_text(command, redirects)
        .and_then(|text| shlex::split(&text))
        .is_some_and(|words| !words.iter().any(|word| names_a_network_path(word)))
}

/// Whether PowerShell or Git Bash replaces a variable in the text, whose value
/// may then name any path.
pub(super) fn expands_a_variable(text: &str) -> bool {
    let (mut single, mut double, mut dollar) = (false, false, false);
    for ch in text.chars() {
        if dollar && (ch.is_alphanumeric() || "_{(:?^$@*!-#".contains(ch)) {
            return true;
        }
        match ch {
            '\'' if !double => single = !single,
            '"' if !single => double = !double,
            _ => {}
        }
        dollar = ch == '$' && !single;
    }
    false
}

/// The words of a command that a rule already grants, in every reading its
/// shell may give them, or `None` when that shell cannot be read.
pub(super) fn granted_readings(command: &str) -> Option<Vec<Vec<String>>> {
    if cfg!(windows) {
        return windows_readings(command);
    }
    let shell = std::env::var("SHELL").unwrap_or_default();
    let shell = shell.trim();
    if !shell.is_empty() && !shell_splits_as_judged(shell, command, false) {
        return None;
    }
    Some(vec![shlex::split(command)?])
}

/// Every way a Windows shell may split a command that a rule already grants.
/// Rules do not know which shell runs, so each reading must be harmless.
fn windows_readings(command: &str) -> Option<Vec<Vec<String>>> {
    let command = trim_shell_blanks(command);
    let bare = command.replace(['"', '\'', '^'], "");
    Some(vec![
        shlex::split(&exact_windows_text(command, false)?)?,
        shlex::split(&normalize_windows_command_paths(command))?,
        bare.split_whitespace().map(str::to_string).collect(),
    ])
}

/// Whether a POSIX shell, which runs the text as written, splits it into the
/// same words as the normalized text the classifiers judge.
pub(super) fn readings_agree(command: &str, normalized: &str) -> bool {
    if cfg!(windows) || command == normalized {
        return true;
    }
    let words = |text: &str| {
        shlex::split(text).map(|words| {
            words
                .into_iter()
                .map(|word| {
                    let word = word.replace('\\', "");
                    word.strip_prefix('?').map(str::to_string).unwrap_or(word)
                })
                .collect::<Vec<_>>()
        })
    };
    words(command) == words(normalized)
}

/// Return `true` when a shell command is safe to auto-approve and run in a
/// parallel read-only chunk.
pub fn is_parallel_readonly_command(command: &str) -> bool {
    let normalized = normalize_windows_command_paths(command);
    if !readings_agree(command, &normalized) {
        return false;
    }
    // Git and gh reads run from the normalized words and the rest from the
    // text itself, so on Windows both must be reads.
    if cfg!(windows)
        && !exact_windows_text(trim_shell_blanks(command), false).is_some_and(|text| {
            literal_read_is_admitted(&text)
                && shlex::split(&text)
                    .is_some_and(|words| !words.iter().any(|word| names_a_network_path(word)))
        })
    {
        return false;
    }
    literal_read_is_admitted(normalized.trim())
}

fn literal_read_is_admitted(trimmed: &str) -> bool {
    if trimmed.is_empty() {
        return false;
    }
    if trimmed.chars().any(|ch| {
        matches!(
            ch,
            '\n' | '\r'
                | ';'
                | '&'
                | '|'
                | '>'
                | '<'
                | '`'
                | '$'
                | '*'
                | '?'
                | '['
                | ']'
                | '{'
                | '}'
                // Grouping and, depending on the user's shell, glob
                // qualifiers (`zsh`: `.(e:'cmd':)`) or command substitution
                // (`fish`: `(cmd)`): never a literal read.
                | '('
                | ')'
        )
    }) {
        return false;
    }

    readonly_tokens_admitted(trimmed)
}

#[cfg(test)]
mod tests {
    use super::{
        exact_windows_text, expands_a_variable, names_a_network_path, shell_splits_as_judged,
        windows_readings,
    };

    fn words(command: &str) -> Option<Vec<String>> {
        shlex::split(&exact_windows_text(command, false)?)
    }

    #[test]
    fn ordinary_commands_keep_their_exact_words() {
        for (command, expected) in [
            (r"cat src\main.rs", &["cat", r"src\main.rs"][..]),
            (r"rg foo\ --pre=x .", &["rg", r"foo\", "--pre=x", "."]),
            (r"dir C:\", &["dir", r"C:\"]),
            (r"mkdir ..\..\evil", &["mkdir", r"..\..\evil"]),
            (r#"type "C:\a b.txt""#, &["type", r"C:\a b.txt"]),
            (r#"rg "\d+\.\d" src"#, &["rg", r"\d+\.\d", "src"]),
            (r"rg 'fn \w+|x' src", &["rg", r"fn \w+|x", "src"]),
            (
                r#"git log --format="%h %s" HEAD^"#,
                &["git", "log", "--format=%h %s", "HEAD^"],
            ),
            (
                r#"git log --pretty=format:"%h %s" -5"#,
                &["git", "log", "--pretty=format:%h %s", "-5"],
            ),
            ("cat a,b.txt ./c.d", &["cat", "a,b.txt", "./c.d"]),
            ("echo \"it's\"", &["echo", "it's"]),
            ("rg 你好 docs", &["rg", "你好", "docs"]),
        ] {
            assert_eq!(
                words(command).as_deref(),
                Some(&expected.iter().map(|w| w.to_string()).collect::<Vec<_>>()[..]),
                "{command}"
            );
        }
    }

    #[test]
    fn text_windows_may_split_differently_is_refused() {
        for command in [
            r#"rg e:\"x --pre=./x e:\" ."#,
            r#"rg "a\" --pre=./x "b" ."#,
            r"rg 'a\' --pre=./x 'b' .",
            r#"rg "a"--pre=./x ."#,
            r#"rg a"b" ."#,
            r#"rg 'a b" --pre=./x "c' ."#,
            r#"rg "a""b" ."#,
            r#"rg b, "a --pre=./x c" ."#,
            r#"rg b , 'a --pre=./x c' ."#,
            r#"rg b ,"a --pre=./x c" ."#,
            r#"fd . . b, "a -x calc z""#,
            "touch -d2020.env a",
            "rg -ea,--pre=./x .",
            r#"git log -p:"x""#,
            r#"rg e:"x" ."#,
            r#"rg -e "" -- --pre=./x ."#,
            "rg \"a\u{201d} --pre=./x \u{201c}b\" .",
            "rg a\u{a0}--pre=./x .",
            "rg a\u{85}--pre=./x .",
            "rg a\u{3000}--pre=./x .",
            "rg a\u{b}--pre=./x .",
            "rg a\u{c}--pre=./x .",
            "rg a \u{2013}-pre=./x .",
            "rg a \u{ff0d}-pre=./x .",
            "rg --% a --pre=./x .",
            "rg @x .",
            "echo (ni x)",
            "echo {ni x}",
            r"echo a\; ni x",
            r"echo a\| ni",
            r"echo a\& ni",
            "echo \"a`\" --pre\"",
            "echo a\nni x",
            "rg \"a",
        ] {
            assert_eq!(exact_windows_text(command, false), None, "{command:?}");
        }
        assert_eq!(exact_windows_text("git diff 2>&1", false), None);
        assert!(exact_windows_text("git diff 2>&1", true).is_some());
    }

    #[test]
    fn only_text_the_running_shell_splits_as_judged_is_recognized() {
        for (shell, command, windows, expected) in [
            ("pwsh.exe", r"rg 'a|b' src\lib", true, true),
            ("cmd.exe", "rg 'a --pre=./x b' .", true, false),
            ("cmd.exe", "rg ^--pre=./x .", true, false),
            ("cmd.exe", "rg %CD:~2,0%--pre=./x .", true, false),
            ("cmd.exe", "rg foo #--pre=./x .", true, false),
            ("cmd.exe", "rg foo; echo --pre=./x.cmd", true, false),
            ("cmd.exe", "mkdir a\nx", true, false),
            ("cmd.exe", r"mkdir a=\x", true, false),
            ("cmd.exe", r#"type "src\main.rs""#, true, true),
            ("bash", r"rg \--pre=./x .", true, false),
            ("bash", "rg 'a b' src", true, true),
            ("nu", r"rg \--pre=./x .", true, false),
            ("/bin/zsh", r"rg 'a\.b' src", false, true),
            ("/usr/local/bin/bash-5.2", r"rg 'a\.b' src", false, true),
            ("/bin/ksh93", "cd a && ls", false, true),
            (
                "/opt/homebrew/bin/fish",
                r"rg foo \x2d-pre=./x .",
                false,
                false,
            ),
            (
                "/opt/homebrew/bin/fish",
                "rg \"foo\" src && ls",
                false,
                true,
            ),
            ("/opt/homebrew/bin/nu", "rg `--pre=./x` .", false, false),
            ("/opt/homebrew/bin/nu", "rg foo src", false, true),
            ("/usr/bin/pwsh", "rg \"a\"--pre=./x .", false, false),
            ("/usr/bin/pwsh", "rg a src", false, true),
        ] {
            assert_eq!(
                shell_splits_as_judged(shell, command, windows),
                expected,
                "{shell} {command}"
            );
        }
    }

    #[test]
    fn network_paths_are_told_from_local_ones() {
        for word in [
            r"\\host\s\x",
            "//host/s",
            r"\/host/s",
            r"--file=\\host\s",
            r"\\?\UNC\host\s",
            r"FileSystem::\\host\s",
            r"a,\\host\s",
            "a,//host/s",
            r"-f\\host\s",
            "-f//host/s",
            r"-Path:\\host\s",
            r"-Path:https://host",
            "file://host/s",
            r"\??\UNC\host\s",
            "//?/C:/../UNC/host/s",
            r"\\?\C:\a\..\..\UNC\host\s",
        ] {
            assert!(names_a_network_path(word), "{word}");
        }
        for word in [
            r"\\?\C:\a",
            r"C:\a",
            "src/a",
            "// TODO",
            r"a\\b",
            "src//a",
            r"C:\\a",
            "--url=https://x.y",
            "https://x.y",
        ] {
            assert!(!names_a_network_path(word), "{word}");
        }
    }

    #[test]
    fn variables_are_found_where_a_windows_shell_replaces_them() {
        for text in [
            r"cat $x\\host\s",
            r"dir $env:LOGONSERVER\sysvol",
            "cat \"$x\"",
            "cat ${x}",
            "cat /$@/host/share/f",
            "cat /$*/host/share/f",
        ] {
            assert!(expands_a_variable(text), "{text}");
        }
        for text in [
            "grep -E '(a|b)$' a",
            "grep '$x' a",
            "cat a$",
            "echo \"a$ b\"",
        ] {
            assert!(!expands_a_variable(text), "{text}");
        }
    }

    #[test]
    fn granted_commands_are_read_the_way_each_shell_would() {
        let shows = |command: &str| {
            windows_readings(command).is_none_or(|readings| {
                readings
                    .iter()
                    .any(|words| words.iter().any(|word| word.starts_with("--pre")))
            })
        };
        for command in [
            r"rg foo\ --pre=./x .",
            r"rg \--pre=./x .",
            "rg ^--pre=./x .",
            "rg 'a --pre=./x b' .",
        ] {
            assert!(shows(command), "{command}");
        }
        assert!(!shows(r#"rg "a b" src"#));
    }
}
