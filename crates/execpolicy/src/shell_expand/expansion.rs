use std::collections::HashSet;

/// One command's words and whether the shell rewrites each at run time.
pub(super) type ArgumentWords = Vec<(String, bool)>;

/// The commands a shell line would run, plus what could not be resolved.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Expansion {
    /// Every command line found, as [`super::expanded_commands`] returns them.
    pub commands: Vec<String>,
    pub words: Vec<Vec<String>>,
    pub extra_deny_commands: Vec<String>,
    /// A command word (or a shell's script) is only known at run time, so no
    /// deny rule can be matched against it reliably.
    pub dynamic: bool,
    /// Some code runs nested inside another command: a command or process
    /// substitution, `eval`, a shell `-c` payload or stdin script, or a
    /// `find -exec` payload.
    pub nested: bool,
    /// An argument's value is resolved only at execution time. A prefix grant
    /// cannot check whether that value introduces a write/execute option.
    /// Unlike `dynamic`, this does not make the command head unknowable.
    pub arguments_dynamic: bool,
    /// Each command that has a run-time argument, from its command word on,
    /// with whether the shell rewrites each word.
    pub(super) argument_words: Vec<ArgumentWords>,
    /// Unquoted control operators or grouping. Recorded before command
    /// deduplication: `echo x; echo x` still contains a command list.
    pub control: bool,
    /// Unquoted redirection syntax, including descriptor duplication and
    /// heredocs. Quoted operator characters and heredoc body data are excluded.
    pub redirects: bool,
}

impl Expansion {
    pub fn deny_commands(&self) -> impl Iterator<Item = &str> {
        self.commands
            .iter()
            .chain(&self.extra_deny_commands)
            .map(String::as_str)
    }

    /// Whether a word that is only known at run time stands where `rule`
    /// needs a subcommand: `git $s` may be the `git push` a rule names, while
    /// `git log $FLAGS` is not. Option and path words of a rule are matched
    /// against the text as written.
    pub(crate) fn may_complete_rule(&self, rule: &str) -> bool {
        let rule = crate::normalize_command(rule);
        let rule = rule.split(' ').collect::<Vec<_>>();
        rule.len() > 1
            && self
                .argument_words
                .iter()
                .any(|words| words_may_complete_rule(&rule, words))
    }
}

fn words_may_complete_rule(rule: &[&str], words: &[(String, bool)]) -> bool {
    if !crate::command_word_matches(rule[0], &words[0].0.to_ascii_lowercase()) {
        return false;
    }
    let mut seen = HashSet::new();
    let mut stack = vec![(1usize, 1usize)];
    while let Some((needed, index)) = stack.pop() {
        let (Some(want), Some((written, dynamic))) = (rule.get(needed), words.get(index)) else {
            continue;
        };
        if !seen.insert((needed, index))
            || !want.starts_with(|ch: char| ch.is_ascii_alphanumeric())
            || want.contains(['/', '*'])
        {
            continue;
        }
        let word = written.to_ascii_lowercase();
        let fixed = if *dynamic {
            word.split(['$', '`', '{', '*', '?', '[', '\\', '~', '='])
                .next()
                .unwrap_or_default()
        } else {
            word.as_str()
        };
        if fixed.starts_with('-') {
            let value = option_value(rule[0], written, needed == 1);
            if value != OptionValue::Separate {
                stack.push((needed, index + 1));
            }
            if value != OptionValue::None {
                stack.push((needed, index + 2));
            }
        } else if *dynamic {
            if want.starts_with(fixed) {
                return true;
            }
        } else if word == *want {
            stack.push((needed + 1, index + 1));
        }
    }
    false
}

#[derive(PartialEq, Eq)]
enum OptionValue {
    None,
    Separate,
    Unknown,
}

fn option_value(program: &str, option: &str, before_subcommand: bool) -> OptionValue {
    if option.contains('=') {
        OptionValue::None
    } else if before_subcommand && takes_separate_value(program, option) {
        OptionValue::Separate
    } else if before_subcommand && program == "git" {
        OptionValue::None
    } else {
        OptionValue::Unknown
    }
}

/// Options before the subcommand whose value is the next word, so a run-time
/// value there (`git -C "$repo" status`) is not read as the subcommand.
fn takes_separate_value(program: &str, option: &str) -> bool {
    let options: &[&str] = match program {
        "git" => &[
            "-C",
            "-c",
            "--git-dir",
            "--work-tree",
            "--namespace",
            "--config-env",
            "--attr-source",
            "--super-prefix",
        ],
        "docker" | "podman" => &[
            "-H",
            "--host",
            "-c",
            "--context",
            "--config",
            "-l",
            "--log-level",
        ],
        "kubectl" | "helm" => &[
            "-n",
            "--namespace",
            "--context",
            "--kube-context",
            "--kubeconfig",
            "--cluster",
            "--user",
            "-s",
            "--server",
        ],
        "npm" | "pnpm" | "yarn" => &[
            "--prefix",
            "-C",
            "--dir",
            "--cwd",
            "-w",
            "--workspace",
            "-F",
            "--filter",
        ],
        "gh" => &["-R", "--repo"],
        "aws" => &["--profile", "--region", "--output", "--endpoint-url"],
        "cargo" => &["-C", "--config", "--color", "--manifest-path"],
        _ => &[],
    };
    options.contains(&option)
}
