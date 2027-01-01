use super::*;
use std::collections::{BTreeMap, BTreeSet};

type Offers = BTreeSet<String>;

fn collect(command: &Command, path: Vec<String>, tree: &mut BTreeMap<Vec<String>, Offers>) {
    let mut offers = Offers::new();
    for arg in command.get_arguments().filter(|arg| !arg.is_hide_set()) {
        offers.extend(
            arg.get_long_and_visible_aliases()
                .into_iter()
                .flatten()
                .map(|long| format!("--{long}")),
        );
        offers.extend(
            arg.get_short_and_visible_aliases()
                .into_iter()
                .flatten()
                .map(|short| format!("-{short}")),
        );
    }
    for sub in command.get_subcommands().filter(|sub| !sub.is_hide_set()) {
        offers.extend(
            sub.get_name_and_visible_aliases()
                .into_iter()
                .map(str::to_string),
        );
        if sub.get_name() != "help" {
            let path = path
                .iter()
                .cloned()
                .chain([sub.get_name().to_string()])
                .collect();
            collect(sub, path, tree);
        }
    }
    tree.insert(path, offers);
}

fn real_tree() -> BTreeMap<Vec<String>, Offers> {
    let mut command = documented_command();
    command.build();
    let mut tree = BTreeMap::new();
    collect(&command, vec!["codewhale".to_string()], &mut tree);
    tree
}

fn block<'a>(script: &'a str, open: &str, close: &str) -> &'a str {
    let start = script
        .find(open)
        .unwrap_or_else(|| panic!("completions have no `{open}`"))
        + open.len();
    let end = script[start..].find(close).expect("closed block");
    &script[start..start + end]
}

fn quoted_after<'a>(text: &'a str, marker: &str) -> Vec<&'a str> {
    text.match_indices(marker)
        .map(|(index, _)| {
            let rest = &text[index + marker.len()..];
            &rest[..rest.find('\'').expect("closing quote")]
        })
        .collect()
}

fn zsh_long_options(script: &str) -> BTreeMap<Vec<String>, Offers> {
    let mut commands = BTreeMap::<Vec<String>, Offers>::new();
    let mut path = vec!["codewhale".to_owned()];
    let mut cases = Vec::new();
    for line in script.lines().map(str::trim) {
        if line.starts_with("case $line[") {
            cases.push(true);
            path.push(String::new());
        } else if line == "case $state in" {
            cases.push(false);
        } else if line == "esac" {
            if cases.pop().expect("opened case") {
                path.pop();
            }
        } else if cases.last() == Some(&true)
            && let Some(name) = line.strip_prefix('(').and_then(|s| s.strip_suffix(')'))
        {
            *path.last_mut().expect("command name") = name.to_owned();
        } else if let Some((flag, _)) = line.strip_prefix('\'').and_then(|s| s.split_once('[')) {
            let option = flag
                .rsplit(')')
                .next()
                .unwrap_or_default()
                .trim_start_matches('*')
                .trim_end_matches('=');
            if option.starts_with("--") {
                commands
                    .entry(path.clone())
                    .or_default()
                    .insert(option.to_owned());
            }
        }
    }
    assert!(cases.is_empty());
    commands
}

#[test]
fn every_shell_completes_the_whole_command_tree() {
    let tree = real_tree();
    for path in [
        &["codewhale", "exec"][..],
        &["codewhale", "doctor"],
        &["codewhale", "serve"],
        &["codewhale", "receipts"],
        &["codewhale", "mcp", "add"],
        &["codewhale", "plugins", "status"],
        &["codewhale", "features", "list"],
        &["codewhale", "sandbox", "run"],
        &["codewhale", "review", "init"],
        &["codewhale", "sessions", "archive", "compact"],
    ] {
        let path: Vec<String> = path.iter().map(ToString::to_string).collect();
        assert!(tree.contains_key(&path), "{path:?} is not in the tree");
    }
    let doctor = &tree[&vec!["codewhale".to_string(), "doctor".to_string()]];
    for flag in ["--brief", "--json", "--fix"] {
        assert!(doctor.contains(flag), "doctor lacks {flag}");
    }

    let bash = render_completion_script(Shell::Bash);
    let bash_blocks = &bash[bash.find("case \"${cmd}\" in").expect("bash dispatch")..];
    let powershell = render_completion_script(Shell::PowerShell);
    let elvish = render_completion_script(Shell::Elvish);
    let fish = render_completion_script(Shell::Fish);
    let zsh = render_completion_script(Shell::Zsh);
    let zsh_options = zsh_long_options(&zsh);

    for (path, offers) in &tree {
        let label = path.join("__subcmd__").replace('-', "__subcmd__");
        let bash_offers: Offers = block(
            bash_blocks,
            &format!("\n        {label})\n            opts=\""),
            "\"",
        )
        .split_whitespace()
        .filter(|word| word.starts_with('-') || offers.contains(*word) || !word.starts_with('['))
        .filter(|word| !word.starts_with('<'))
        .map(str::to_string)
        .collect();
        let missing: Vec<_> = offers.difference(&bash_offers).collect();
        assert!(missing.is_empty(), "bash {path:?} misses {missing:?}");
        let extra: Vec<_> = bash_offers
            .difference(offers)
            .filter(|word| word.starts_with('-'))
            .collect();
        assert!(extra.is_empty(), "bash {path:?} invents {extra:?}");

        let key = path.join(";");
        let shell_offers: Offers = quoted_after(
            block(
                &powershell,
                &format!("\n        '{key}' {{"),
                "\n            break",
            ),
            "[CompletionResult]::new('",
        )
        .into_iter()
        .map(|word| word.trim_end().to_string())
        .collect();
        assert_eq!(&shell_offers, offers, "powershell {path:?}");

        let elvish_offers: Offers =
            block(&elvish, &format!("\n        &'{key}'= {{"), "\n        }")
                .lines()
                .filter_map(|line| line.trim().strip_prefix("cand "))
                .filter_map(|line| line.split_whitespace().next())
                .map(str::to_string)
                .collect();
        assert_eq!(&elvish_offers, offers, "elvish {path:?}");

        let expected: Offers = offers
            .iter()
            .filter(|offer| offer.starts_with("--"))
            .cloned()
            .collect();
        assert_eq!(
            zsh_options.get(path).cloned().unwrap_or_default(),
            expected,
            "zsh {path:?}"
        );

        let condition = match path.as_slice() {
            [_] => "\"__fish_codewhale_needs_command\"".to_string(),
            [_, command] => format!("\"__fish_codewhale_using_subcommand {command}"),
            [_, command, nested] => format!(
                "\"__fish_codewhale_using_subcommand {command}; and __fish_seen_subcommand_from {nested}\""
            ),
            _ => continue,
        };
        let lines: Vec<&str> = fish
            .lines()
            .filter(|line| line.contains(&condition))
            .collect();
        for offer in offers {
            let wanted = if let Some(long) = offer.strip_prefix("--") {
                format!(" -l {long}")
            } else if let Some(short) = offer.strip_prefix('-') {
                format!(" -s {short}")
            } else {
                format!(" -a \"{offer}\"")
            };
            assert!(
                lines.iter().any(|line| {
                    line.find(&wanted).is_some_and(|at| {
                        line[at + wanted.len()..]
                            .chars()
                            .next()
                            .is_none_or(|next| next == ' ')
                    })
                }),
                "fish {path:?} misses {offer}"
            );
        }
    }

    for path in tree.keys().filter(|path| path.len() > 1) {
        let parent = path[..path.len() - 1].join("__subcmd__");
        let name = path.last().expect("command name");
        let children = block(&zsh, &format!("_{parent}_commands() {{"), "\n}");
        assert!(
            children.contains(&format!("'{name}:")),
            "zsh lacks {path:?}"
        );
    }

    for (script, binding) in [
        (
            &bash,
            "complete -F _codewhale -o bashdefault -o default codew",
        ),
        (&zsh, "compdef _codewhale codew"),
        (&fish, "complete -c codew -w codewhale"),
        (
            &powershell,
            "Register-ArgumentCompleter -Native -CommandName 'codewhale','codew' -ScriptBlock {",
        ),
        (
            &elvish,
            "set edit:completion:arg-completer[codew] = $edit:completion:arg-completer[codewhale]",
        ),
    ] {
        for hidden in [
            "workflow-tool",
            "lane-log-proxy",
            "output-mode",
            "verify-manifest",
        ] {
            assert!(!script.contains(hidden), "completions offer `{hidden}`");
        }
        assert!(
            script.lines().any(|line| line.trim() == binding),
            "missing {binding}"
        );
    }
}

#[test]
fn every_forwarded_command_has_an_engine_definition() {
    let root = Cli::command();
    let forwarded: Vec<&str> = root
        .get_subcommands()
        .filter(|command| is_forwarded(command))
        .map(Command::get_name)
        .collect();
    assert!(forwarded.len() > 15, "{forwarded:?}");
    for name in forwarded {
        assert_eq!(
            codewhale_tui::forwarded_command(name).is_some(),
            name != "rc",
            "{name}"
        );
    }
}

fn help(words: &[&str]) -> String {
    let argv: Vec<OsString> = std::iter::once("codewhale")
        .chain(words.iter().copied())
        .map(OsString::from)
        .collect();
    let error = matches_from(user_facing_command(), &argv)
        .expect_err(&format!("{words:?} should print help"));
    assert_eq!(error.kind(), ErrorKind::DisplayHelp, "{words:?}: {error}");
    error.to_string()
}

fn requested_help(words: &[&str]) -> String {
    let argv: Vec<OsString> = std::iter::once("codewhale")
        .chain(words.iter().copied())
        .map(OsString::from)
        .collect();
    match matches_from(user_facing_command(), &argv) {
        Err(error) => error.to_string(),
        Ok(_) => {
            let args: Vec<String> = words.iter().map(ToString::to_string).collect();
            codewhale_tui::parse_outcome(&args)
                .unwrap_or_else(|| panic!("{words:?} should print help"))
                .to_string()
        }
    }
}

#[test]
fn nested_help_works_for_every_command_and_agrees_with_the_flag() {
    let usage = |text: &str| {
        text.lines()
            .find(|line| line.starts_with("Usage:"))
            .map(str::to_string)
    };
    for path in real_tree().keys().filter(|path| path.len() > 1) {
        let words: Vec<&str> = path[1..].iter().map(String::as_str).collect();
        let nested = help(&[&["help"], &words[..]].concat());
        assert!(
            nested.contains(&format!("Usage: codewhale {}", words.join(" "))),
            "{words:?}: {nested}"
        );
        if words[..2.min(words.len())] == ["review", "init"] {
            continue;
        }
        let flagged = requested_help(&[&words[..], &["--help"]].concat());
        assert_eq!(usage(&nested), usage(&flagged), "{words:?}");
    }
}

#[test]
fn recovery_key_is_shown_only_where_it_applies() {
    for path in real_tree().keys().filter(|path| path.len() > 1) {
        let words: Vec<&str> = path[1..].iter().map(String::as_str).collect();
        let shown = help(&[&["help"], &words[..]].concat()).contains("--operation-key");
        let recovers = matches!(
            words[..],
            ["resume" | "fork" | "dispatch"]
                | ["thread", "resume" | "fork"]
                | ["account", "session"]
                | ["account", "projects", "create"]
                | ["account", "handoff", "start"]
                | [
                    "account",
                    "agents",
                    "create" | "dispatch" | "send" | "new-thread" | "work-quote" | "work-launch"
                ]
        );
        assert_eq!(shown, recovers, "{words:?}");
    }
}

#[test]
fn an_unknown_nested_command_is_still_an_error() {
    let argv = ["codewhale", "help", "agents", "lst"].map(OsString::from);
    let error = matches_from(user_facing_command(), &argv).expect_err("unknown command");
    assert_eq!(error.kind(), ErrorKind::InvalidSubcommand);
    assert!(error.to_string().contains("list"), "{error}");
}

#[test]
fn delegated_help_points_to_each_subcommands_options() {
    for group in ["mcp", "fleet", "sandbox"] {
        let hint = format!("codewhale {group} <COMMAND> --help");
        for text in [
            help(&["help", group]),
            requested_help(&[group, "-h"]),
            requested_help(&[group, "--help"]),
        ] {
            assert!(text.contains(&hint), "{group}: {text}");
        }
    }
}
